//! Sending the prices the capture reads to Supabase.
//!
//! The capture hands each [`Record`] to an [`Uploader`] thread through a
//! channel. The uploader gathers them into a [`Batch`] and posts it to the
//! `ingest` SQL function every few seconds. A batch that can't be sent (no
//! network, Supabase paused…) is appended to a local file, one JSON line per
//! batch, and sent again first on the next try, so nothing is lost.

mod client;

use std::{
    fs::{self, OpenOptions},
    io::Write as _,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

pub(crate) use self::client::{AstrubConfig, Client};
use crate::prelude::*;

/// Environment variable holding the Supabase secret key, when no
/// `key_file` is set.
pub(crate) const KEY_ENV: &str = "SUPABASE_SECRET_KEY";

/// The `[supabase]` table of the config file.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SupabaseConfig {
    /// Project URL, like `https://<ref>.supabase.co`. Empty: don't upload.
    pub(crate) url: String,
    /// File holding the secret key (a sops-nix or agenix secret, say). When
    /// unset, the key comes from `$SUPABASE_SECRET_KEY`.
    pub(crate) key_file: Option<PathBuf>,
    /// Where to keep batches that couldn't be sent yet. Defaults to
    /// `$XDG_DATA_HOME/hdv/pending.jsonl`.
    pub(crate) pending_file: Option<PathBuf>,
    /// Seconds between two uploads. Defaults to 10.
    pub(crate) every: Option<u64>,
}

impl SupabaseConfig {
    /// Whether uploading is turned on.
    pub(crate) fn enabled(&self) -> bool {
        !self.url.is_empty()
    }

    /// Reads the secret key from `key_file`, else from `$SUPABASE_SECRET_KEY`.
    ///
    /// # Errors
    ///
    /// Returns an error if the file can't be read, or if neither gives a key.
    pub(crate) fn key(&self) -> Result<String> {
        let key = match &self.key_file {
            Some(path) => fs::read_to_string(path)
                .map_err(|error| Error::Config(format!("{}: {error}", path.display())))?,
            None => std::env::var(KEY_ENV).unwrap_or_default(),
        };
        let key = key.trim().to_owned();
        if key.is_empty() {
            return Err(Error::Config(format!(
                "[supabase] url is set, but no secret key: set `key_file` or ${KEY_ENV}"
            )));
        }
        Ok(key)
    }

    /// Where pending batches are kept.
    fn pending_path(&self) -> PathBuf {
        self.pending_file.clone().unwrap_or_else(|| {
            dirs::data_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join(env!("CARGO_PKG_NAME"))
                .join("pending.jsonl")
        })
    }
}

/// The cheapest prices of one item, when it was opened in the HDV.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Lot {
    /// When it was seen, in milliseconds since the Unix epoch.
    pub(crate) at: i64,
    /// Item id.
    pub(crate) item: u64,
    /// Item type, if sent.
    pub(crate) kind: Option<u64>,
    /// Cheapest price per lot of 1, 10, 100 and 1000; `0` is none on sale.
    pub(crate) prices: Vec<u64>,
}

/// The game's average price table, sent when the HDV opens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Averages {
    /// When it was seen, in milliseconds since the Unix epoch.
    pub(crate) at: i64,
    /// `(item id, average price per unit)` pairs.
    pub(crate) items: Vec<(u64, u64)>,
}

/// One day of an item's price history, from its HDV chart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PriceDay {
    /// Item id.
    pub(crate) item: u64,
    /// Noon UTC of that day, in milliseconds since the Unix epoch.
    pub(crate) day: i64,
    /// Average price per unit that day.
    pub(crate) price: u64,
    /// Units sold that day in the whole HDV.
    pub(crate) sold: u64,
}

/// One hour of an item's sales, from its HDV chart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SalesHour {
    /// Item id.
    pub(crate) item: u64,
    /// Start of that hour, in milliseconds since the Unix epoch.
    pub(crate) hour: i64,
    /// Average price per unit that hour.
    pub(crate) price: u64,
    /// Units sold that hour in the whole HDV.
    pub(crate) sold: u64,
}

/// One thing read off the wire, to store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Record {
    /// An item's lot prices.
    Lot(Lot),
    /// The average price table.
    Averages(Averages),
    /// A day of an item's price history.
    Day(PriceDay),
    /// An hour of an item's sales.
    Hour(SalesHour),
}

/// What one call to `ingest` stores.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Batch {
    /// Lot prices.
    pub(crate) lots: Vec<Lot>,
    /// Average price tables.
    pub(crate) averages: Vec<Averages>,
    /// Days of item price history; missing from batches saved by older
    /// versions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) days: Vec<PriceDay>,
    /// Hours of item sales; missing from batches saved by older versions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) hours: Vec<SalesHour>,
}

impl Batch {
    /// Whether there's nothing to send.
    fn is_empty(&self) -> bool {
        self.lots.is_empty()
            && self.averages.is_empty()
            && self.days.is_empty()
            && self.hours.is_empty()
    }

    /// Adds one record.
    pub(crate) fn push(&mut self, record: Record) {
        match record {
            Record::Lot(lot) => self.lots.push(lot),
            Record::Averages(averages) => self.averages.push(averages),
            Record::Day(day) => self.days.push(day),
            Record::Hour(hour) => self.hours.push(hour),
        }
    }
}

/// Something that can store a batch.
pub(crate) trait Sink {
    /// Stores `batch`.
    ///
    /// # Errors
    ///
    /// Returns a description of what went wrong if it wasn't stored.
    fn send(&self, batch: &Batch) -> std::result::Result<(), String>;
}

/// Gathers records and sends them in batches, keeping what fails.
#[derive(Debug)]
pub(crate) struct Uploader<S> {
    /// Where batches go.
    sink: S,
    /// File of batches still to send, one JSON line each.
    pending: PathBuf,
    /// Time between two sends.
    every: Duration,
}

impl<S: Sink> Uploader<S> {
    /// An uploader sending to `sink`, keeping failures in `pending`.
    pub(crate) fn new(sink: S, pending: PathBuf, every: Duration) -> Self {
        Self {
            sink,
            pending,
            every,
        }
    }

    /// Receives records until every sender is gone, sending a batch every
    /// `every`, and a last one at the end.
    pub(crate) fn run(&self, records: &Receiver<Record>) {
        self.flush(Batch::default());
        let mut batch = Batch::default();
        let mut due = Instant::now() + self.every;
        loop {
            let wait = due.saturating_duration_since(Instant::now());
            match records.recv_timeout(wait) {
                Ok(record) => batch.push(record),
                Err(RecvTimeoutError::Timeout) => {
                    self.flush(std::mem::take(&mut batch));
                    due = Instant::now() + self.every;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.flush(batch);
                    return;
                }
            }
        }
    }

    /// Sends the pending batches, then `batch`; keeps whatever fails.
    fn flush(&self, batch: Batch) {
        let mut queue = read_pending(&self.pending);
        let had_pending = !queue.is_empty();
        if !batch.is_empty() {
            queue.push(batch);
        }
        if queue.is_empty() {
            return;
        }
        let mut failed = Vec::new();
        for batch in queue {
            // Once one fails, the rest would too: keep them without trying.
            if failed.is_empty() {
                match self.sink.send(&batch) {
                    Ok(()) => {
                        tracing::info!(
                            "Uploaded {} lot prices, {} average tables, {} days and {} hours of history",
                            batch.lots.len(),
                            batch.averages.len(),
                            batch.days.len(),
                            batch.hours.len()
                        );
                        continue;
                    }
                    Err(error) => tracing::warn!("Upload failed, keeping it for later: {error}"),
                }
            }
            failed.push(batch);
        }
        if failed.is_empty() && !had_pending {
            return;
        }
        if let Err(error) = write_pending(&self.pending, &failed) {
            tracing::error!("Can't save {}: {error}", self.pending.display());
        } else if !failed.is_empty() {
            tracing::warn!(
                "{} batches waiting in {}",
                failed.len(),
                self.pending.display()
            );
        }
    }
}

/// Reads the batches waiting in `path`, skipping lines that don't parse.
fn read_pending(path: &Path) -> Vec<Batch> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| match serde_json::from_str(line) {
            Ok(batch) => Some(batch),
            Err(error) => {
                tracing::error!("Dropping a bad line of {}: {error}", path.display());
                None
            }
        })
        .collect()
}

/// Replaces the content of `path` with `batches`; removes it when empty.
fn write_pending(path: &Path, batches: &[Batch]) -> std::io::Result<()> {
    if batches.is_empty() {
        return match fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("jsonl.tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp)?;
    for batch in batches {
        let line = serde_json::to_string(batch).map_err(std::io::Error::other)?;
        writeln!(file, "{line}")?;
    }
    file.sync_all()?;
    fs::rename(&tmp, path)
}

/// Starts the uploader thread, if `[supabase] url` is set, and returns it
/// with the sender the capture feeds.
///
/// # Errors
///
/// Returns an error if uploading is on but no secret key can be found.
pub(crate) fn start(
    config: &SupabaseConfig,
) -> Result<Option<(tokio::task::JoinHandle<()>, Sender<Record>)>> {
    if !config.enabled() {
        tracing::info!("No [supabase] url in the config: prices aren't uploaded");
        return Ok(None);
    }
    let client = Client::new(&config.url, &config.key()?);
    let uploader = Uploader::new(
        client,
        config.pending_path(),
        Duration::from_secs(config.every.unwrap_or(10).max(1)),
    );
    let (sender, receiver) = std::sync::mpsc::channel();
    tracing::info!("Uploading prices to {}", config.url);
    let handle = tokio::task::spawn_blocking(move || uploader.run(&receiver));
    Ok(Some((handle, sender)))
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::VecDeque};

    use pretty_assertions::assert_eq;

    use super::*;

    /// A sink that answers from a script and remembers what it got.
    #[derive(Debug, Default)]
    struct Script {
        /// Whether each next send succeeds; succeeds once it runs out.
        answers: RefCell<VecDeque<bool>>,
        /// Every batch stored.
        stored: RefCell<Vec<Batch>>,
    }

    impl Sink for &Script {
        fn send(&self, batch: &Batch) -> std::result::Result<(), String> {
            if self.answers.borrow_mut().pop_front().unwrap_or(true) {
                self.stored.borrow_mut().push(batch.clone());
                Ok(())
            } else {
                Err("offline".to_owned())
            }
        }
    }

    /// A pending file path unique to `test`.
    fn pending(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "{}-{}-upload-{test}",
            env!("CARGO_PKG_NAME"),
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir.join("pending.jsonl")
    }

    /// A lot record for item `item`.
    fn lot(item: u64) -> Lot {
        Lot {
            at: 1_765_120_000_000,
            item,
            kind: Some(38),
            prices: vec![999, 11662, 167_659, 0],
        }
    }

    #[test]
    fn serializes_the_way_ingest_reads_it() -> std::result::Result<(), serde_json::Error> {
        let batch = Batch {
            lots: vec![lot(16487)],
            averages: vec![Averages {
                at: 1_765_120_000_000,
                items: vec![(16487, 1222)],
            }],
            days: vec![PriceDay {
                item: 16211,
                day: 1_765_195_200_000,
                price: 9898,
                sold: 194,
            }],
            hours: vec![SalesHour {
                item: 16211,
                hour: 1_765_206_000_000,
                price: 9983,
                sold: 7,
            }],
        };
        assert_eq!(
            serde_json::to_string(&batch)?,
            r#"{"lots":[{"at":1765120000000,"item":16487,"kind":38,"prices":[999,11662,167659,0]}],"averages":[{"at":1765120000000,"items":[[16487,1222]]}],"days":[{"item":16211,"day":1765195200000,"price":9898,"sold":194}],"hours":[{"item":16211,"hour":1765206000000,"price":9983,"sold":7}]}"#
        );
        Ok(())
    }

    #[test]
    fn reads_batches_saved_before_days() -> std::result::Result<(), serde_json::Error> {
        let batch: Batch = serde_json::from_str(r#"{"lots":[],"averages":[]}"#)?;
        assert_eq!(batch.days, Vec::<PriceDay>::new());
        Ok(())
    }

    #[test]
    fn sends_everything_at_the_end() {
        let script = Script::default();
        let path = pending("end");
        let uploader = Uploader::new(&script, path.clone(), Duration::from_secs(3600));
        let (sender, receiver) = std::sync::mpsc::channel();
        for item in [1, 2, 3] {
            sender.send(Record::Lot(lot(item))).ok();
        }
        drop(sender);
        uploader.run(&receiver);
        let stored = script.stored.borrow();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored.first().map(|batch| batch.lots.len()), Some(3));
        assert!(!path.exists());
    }

    #[test]
    fn keeps_failed_batches_and_sends_them_first_next_time() {
        let script = Script::default();
        script.answers.borrow_mut().extend([false]);
        let path = pending("retry");
        let uploader = Uploader::new(&script, path.clone(), Duration::from_secs(3600));

        uploader.flush(Batch {
            lots: vec![lot(1)],
            averages: Vec::new(),
            days: Vec::new(),
            hours: Vec::new(),
        });
        assert!(script.stored.borrow().is_empty());
        assert_eq!(read_pending(&path).len(), 1);

        uploader.flush(Batch {
            lots: vec![lot(2)],
            averages: Vec::new(),
            days: Vec::new(),
            hours: Vec::new(),
        });
        let items: Vec<u64> = script
            .stored
            .borrow()
            .iter()
            .flat_map(|batch| batch.lots.iter().map(|lot| lot.item))
            .collect();
        assert_eq!(items, vec![1, 2]);
        assert!(!path.exists());
    }

    #[test]
    fn stops_trying_after_the_first_failure() {
        let script = Script::default();
        let path = pending("stop");
        let uploader = Uploader::new(&script, path.clone(), Duration::from_secs(3600));
        let three = [lot(1), lot(2), lot(3)].map(|lot| Batch {
            lots: vec![lot],
            averages: Vec::new(),
            days: Vec::new(),
            hours: Vec::new(),
        });
        assert!(write_pending(&path, &three[..2]).is_ok());
        script.answers.borrow_mut().extend([true, false]);
        uploader.flush(three[2].clone());
        assert_eq!(script.stored.borrow().len(), 1);
        let left: Vec<u64> = read_pending(&path)
            .iter()
            .flat_map(|batch| batch.lots.iter().map(|lot| lot.item))
            .collect();
        assert_eq!(left, vec![2, 3]);
    }

    #[test]
    fn disabled_without_url() -> Result<()> {
        assert!(start(&SupabaseConfig::default())?.is_none());
        Ok(())
    }

    #[test]
    fn key_comes_from_the_key_file() -> std::io::Result<()> {
        let path = pending("key").with_file_name("key");
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&path, "sb_secret_abc\n")?;
        let config = SupabaseConfig {
            url: "https://example.supabase.co".to_owned(),
            key_file: Some(path),
            ..SupabaseConfig::default()
        };
        assert_eq!(config.key().ok().as_deref(), Some("sb_secret_abc"));
        Ok(())
    }

    #[test]
    fn empty_key_file_is_an_error() -> std::io::Result<()> {
        let path = pending("empty-key").with_file_name("key");
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&path, "\n")?;
        let config = SupabaseConfig {
            url: "https://example.supabase.co".to_owned(),
            key_file: Some(path),
            ..SupabaseConfig::default()
        };
        assert!(matches!(config.key(), Err(Error::Config(_))));
        Ok(())
    }
}
