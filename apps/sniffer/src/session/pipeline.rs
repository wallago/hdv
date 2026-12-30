//! Journal, database, and Astrub stages run independently of capture.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Write},
    path::Path,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{check, collect, compact, differences, publish};
use crate::{
    capture::Options,
    error::{Error, Result},
    upload::{Batch, Client, Record, Sink, SupabaseConfig},
};

/// Captured records and number of waves persisted locally.
#[derive(Debug)]
struct Journal {
    /// Final observation of each item, plus all chart records.
    batch: Batch,
    /// Number of nonempty waves.
    waves: usize,
}

/// Database results, counted by wave.
#[derive(Debug, Default)]
struct Database {
    /// Waves accepted by Supabase.
    accepted: usize,
    /// Waves that could not be uploaded.
    failed: usize,
    /// Time spent uploading.
    spent: Duration,
}

/// Cumulative Astrub submission and read-back counters.
#[derive(Debug, Default)]
pub(super) struct Totals {
    /// Lots accepted by Astrub.
    pub(super) submitted: usize,
    /// Submitted lots confirmed by a fresh read-back.
    pub(super) verified: usize,
}

/// Astrub work performed on database-accepted waves.
#[derive(Debug, Default)]
struct Astrub {
    /// Unique captured items with a successful comparison.
    checked: BTreeSet<u64>,
    /// All changed lots encountered across waves, including failed submissions.
    changes: Vec<Value>,
    /// Submission counters.
    totals: Totals,
    /// Failed checks, publications, or queue requests.
    failed: usize,
    /// Items not checked after repeated failures.
    skipped: usize,
    /// Time spent reading Astrub prices to find the differences.
    compare: Duration,
    /// Time spent publishing differences and reading them back.
    update: Duration,
    /// Consecutive failures; stop remote work after three to avoid hammering an outage.
    consecutive: usize,
}

/// Start the journal and both network stages before starting capture.
/// Always drain the stages, even when the scanner or capture fails.
pub(super) async fn run(
    options: Options,
    output: &str,
    window_id: Option<u64>,
    no_top: bool,
    client: Client,
    config: &SupabaseConfig,
) -> Result<()> {
    let dir = dirs::data_dir()
        .ok_or_else(|| Error::Config("Missing data directory".into()))?
        .join("hdv/scans");
    fs::create_dir_all(&dir)?;
    let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    let id = id.trim();
    let journal_path = dir.join(format!("{id}.waves.jsonl"));
    let file = File::create_new(&journal_path)?;
    let every = Duration::from_secs(config.every.unwrap_or(10).max(1));
    let db_client = Client::new(&config.url, &config.key()?);
    let device = std::env::var("HDV_ASTRUB_DRACONIROS_ID").ok();
    let (records, incoming) = mpsc::channel();
    let (waves, saved) = mpsc::channel();
    let (db_accepted, ready) = mpsc::channel();
    let journal =
        tokio::task::spawn_blocking(move || journal_waves(&file, &incoming, &waves, every));
    let database =
        tokio::task::spawn_blocking(move || database_waves(&db_client, saved, &db_accepted));
    let astrub =
        tokio::task::spawn_blocking(move || astrub_waves(&client, ready, device.as_deref()));

    let outcome = collect(options, output, window_id, no_top, records).await;
    let partial = !matches!(&outcome, Ok(status) if status.success());
    // Save the final snapshot before waiting for slow network requests.
    let journal = journal.await;
    let archive = match &journal {
        Ok(Ok(saved)) => save_snapshot(&dir, id, saved, partial),
        _ => Ok(()),
    };
    let database = database.await;
    let astrub = astrub.await;
    let saved = journal??;
    let database = database?;
    let astrub = astrub?;
    archive?;
    let suffix = if partial { ".partial" } else { "" };
    fs::write(
        dir.join(format!("{id}{suffix}.changes.json")),
        serde_json::to_vec_pretty(&astrub.changes).map_err(io::Error::other)?,
    )?;
    eprintln!(
        "HDV totals: {} items, {} average tables, {} days, {} hours; {} waves saved",
        saved.batch.lots.len(),
        saved.batch.averages.len(),
        saved.batch.days.len(),
        saved.batch.hours.len(),
        saved.waves
    );
    eprintln!(
        "Supabase: {} waves accepted, {} failed. Astrub: {} items compared, {} differing lots, {} submitted, {} verified, {} failures, {} skipped",
        database.accepted,
        database.failed,
        astrub.checked.len(),
        astrub.changes.len(),
        astrub.totals.submitted,
        astrub.totals.verified,
        astrub.failed,
        astrub.skipped
    );
    if std::env::var_os("HDV_PANEL").is_none() {
        eprintln!(
            "Time: Supabase {} s, Astrub comparison {} s, Astrub updates {} s",
            database.spent.as_secs(),
            astrub.compare.as_secs(),
            astrub.update.as_secs()
        );
    }
    tracing::debug!(path = %journal_path.display(), "Wave journal");
    let status = outcome?;
    if !status.success() {
        return Err(Error::Scan(format!(
            "Scanner stopped ({status}). Partial waves saved. Close any open chart and run hdv-session --resume with the same filters."
        )));
    }
    if saved.batch.lots.is_empty() {
        return Err(Error::Config("No lot prices captured".into()));
    }
    if database.failed > 0 || astrub.failed > 0 || astrub.skipped > 0 {
        return Err(Error::Config(
            "Incomplete synchronization; wave journal retained".into(),
        ));
    }
    Ok(())
}

/// Persist a compact wave before passing it on; keep capturing while HTTP is slow.
fn journal_waves(
    mut file: &File,
    incoming: &Receiver<Record>,
    outgoing: &Sender<Batch>,
    every: Duration,
) -> Result<Journal> {
    let mut all = Vec::new();
    let mut pending = Vec::new();
    let mut waves = 0;
    let mut due = Instant::now() + every;
    loop {
        let closed = if Instant::now() >= due {
            false
        } else {
            match incoming.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(record) => {
                    all.push(record.clone());
                    pending.push(record);
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => true,
            }
        };
        if !pending.is_empty() {
            let wave = compact(std::mem::take(&mut pending));
            serde_json::to_writer(&mut file, &wave).map_err(io::Error::other)?;
            writeln!(file)?;
            file.sync_data()?;
            waves += 1;
            if std::env::var_os("HDV_PANEL").is_some() {
                eprintln!("@hdv saved {waves}");
            }
            // Keep journaling even if a network worker unexpectedly stops.
            let _ = outgoing.send(wave);
        }
        if closed {
            break;
        }
        due = Instant::now() + every;
    }
    Ok(Journal {
        batch: compact(all),
        waves,
    })
}

/// Send the time spent on one task to the panel.
fn report_time(task: &str, spent: Duration) {
    if std::env::var_os("HDV_PANEL").is_some() {
        eprintln!("@hdv {task}_ms {}", spent.as_millis());
    }
}

/// Upload each wave in capture order. Failures stay in the local journal.
fn database_waves(
    client: &impl Sink,
    incoming: Receiver<Batch>,
    outgoing: &Sender<Batch>,
) -> Database {
    let mut result = Database::default();
    for wave in incoming {
        let started = Instant::now();
        let sent = client.send(&wave);
        result.spent += started.elapsed();
        report_time("database", result.spent);
        match sent {
            Ok(()) => {
                result.accepted += 1;
                if std::env::var_os("HDV_PANEL").is_some() {
                    eprintln!("@hdv uploaded {}", result.accepted);
                }
                tracing::debug!(
                    wave = result.accepted + result.failed,
                    items = wave.lots.len(),
                    "Supabase accepted wave"
                );
                let _ = outgoing.send(wave);
            }
            Err(error) => {
                result.failed += 1;
                tracing::warn!(%error, "Supabase wave failed; kept in local journal");
            }
        }
    }
    result
}

/// Compare and publish one item at a time, retaining the existing Astrub rate limiter.
fn astrub_waves(client: &Client, incoming: Receiver<Batch>, device: Option<&str>) -> Astrub {
    let mut report = Astrub::default();
    if device.is_none() {
        eprintln!("Astrub read-only. Set HDV_ASTRUB_DRACONIROS_ID to enable publishing.");
    }
    let mut had_lots = false;
    for wave in incoming {
        for lot in wave.lots {
            had_lots = true;
            if report.consecutive >= 3 {
                report.skipped += 1;
                continue;
            }
            let item = lot.item;
            match compare_item(client, lot, device, &mut report) {
                Ok(()) => report.consecutive = 0,
                Err(error) => {
                    report.failed += 1;
                    report.consecutive += 1;
                    tracing::warn!(%error, item, "Astrub item unverified");
                }
            }
            if std::env::var_os("HDV_PANEL").is_some() {
                eprintln!(
                    "@hdv astrub {} checked   {} verified   {} failed",
                    report.checked.len(),
                    report.totals.verified,
                    report.failed
                );
            }
        }
    }
    if had_lots && report.consecutive < 3 {
        verify_queue(client, &mut report);
    }
    report
}

/// Compare a captured item, publish only differing positive totals, and verify them.
fn compare_item(
    client: &Client,
    lot: crate::upload::Lot,
    device: Option<&str>,
    report: &mut Astrub,
) -> Result<()> {
    let item = lot.item;
    let started = Instant::now();
    let rows = check(client, item);
    client.pause();
    report.compare += started.elapsed();
    report_time("compare", report.compare);
    let rows = rows?;
    report.checked.insert(item);
    let batch = Batch {
        lots: vec![lot],
        ..Batch::default()
    };
    let remote = BTreeMap::from([(item, rows)]);
    let changes = differences(&batch, &remote);
    report.changes.extend(changes.iter().cloned());
    if let Some(device) = device {
        let started = Instant::now();
        let published = publish(client, &changes, device.trim(), &mut report.totals);
        report.update += started.elapsed();
        report_time("update", report.update);
        published?;
    }
    Ok(())
}

/// Refresh manually requested items not already compared during live waves.
fn verify_queue(client: &Client, report: &mut Astrub) {
    let requested = client
        .rpc("requested_items", &json!({}))
        .map_err(Error::Config)
        .and_then(|value| {
            value
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_u64)
                        .collect::<BTreeSet<_>>()
                })
                .ok_or_else(|| Error::Config("Invalid queue".into()))
        });
    let ids = match requested {
        Ok(ids) => ids,
        Err(error) => {
            report.failed += 1;
            tracing::warn!(%error, "Could not load verification queue");
            return;
        }
    };
    for item in ids {
        if report.checked.contains(&item) {
            continue;
        }
        if report.consecutive >= 3 {
            report.skipped += 1;
            continue;
        }
        let started = Instant::now();
        let result = check(client, item);
        client.pause();
        report.compare += started.elapsed();
        report_time("compare", report.compare);
        match result {
            Ok(_) => report.consecutive = 0,
            Err(error) => {
                report.failed += 1;
                report.consecutive += 1;
                tracing::warn!(%error, item, "Requested item unverified");
            }
        }
    }
}

/// Keep the final scan artifact even if an upload later fails.
fn save_snapshot(dir: &Path, id: &str, saved: &Journal, partial: bool) -> Result<()> {
    let suffix = if partial { ".partial" } else { "" };
    let path = dir.join(format!("{id}{suffix}.json"));
    fs::write(
        &path,
        serde_json::to_vec(&saved.batch).map_err(io::Error::other)?,
    )?;
    eprintln!(
        "Saved {} items to {}",
        saved.batch.lots.len(),
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upload::Lot;

    /// A captured item with one positive lot total.
    fn sample(price: u64) -> Record {
        Record::Lot(Lot {
            item: 15,
            at: 1,
            kind: None,
            prices: vec![price, 0, 0, 0],
        })
    }

    #[test]
    fn sends_live_wave_and_flushes_tail_on_disconnect() -> Result<()> {
        let path =
            std::env::temp_dir().join(format!("hdv-wave-{}-journal.jsonl", std::process::id()));
        let (source, incoming) = mpsc::channel();
        let (outgoing, receiver) = mpsc::channel();
        let file = File::create(&path)?;
        let worker = std::thread::spawn(move || {
            journal_waves(&file, &incoming, &outgoing, Duration::from_millis(20))
        });
        source.send(sample(10)).map_err(io::Error::other)?;
        let first = receiver
            .recv_timeout(Duration::from_secs(2))
            .map_err(io::Error::other)?;
        assert_eq!(first.lots[0].prices[0], 10);
        let text = fs::read_to_string(&path)?;
        assert_eq!(text.lines().count(), 1);
        source.send(sample(20)).map_err(io::Error::other)?;
        drop(source);
        let saved = worker
            .join()
            .map_err(|_| io::Error::other("journal panicked"))??;
        let second = receiver.recv().map_err(io::Error::other)?;
        assert_eq!(second.lots[0].prices[0], 20);
        assert_eq!(saved.waves, 2);
        assert_eq!(saved.batch.lots.len(), 1);
        assert_eq!(saved.batch.lots[0].prices[0], 20);
        fs::remove_file(path)?;
        Ok(())
    }

    /// Reject the first wave and accept the next one.
    #[derive(Debug)]
    struct Flaky(std::cell::Cell<bool>);

    impl Sink for Flaky {
        fn send(&self, _: &Batch) -> std::result::Result<(), String> {
            if self.0.replace(true) {
                Ok(())
            } else {
                Err("offline".into())
            }
        }
    }

    #[test]
    fn database_failure_does_not_stop_later_waves() -> Result<()> {
        let (source, incoming) = mpsc::channel();
        let (outgoing, receiver) = mpsc::channel();
        source
            .send(compact([sample(10)]))
            .map_err(io::Error::other)?;
        source
            .send(compact([sample(20)]))
            .map_err(io::Error::other)?;
        drop(source);
        let result = database_waves(&Flaky(std::cell::Cell::new(false)), incoming, &outgoing);
        drop(outgoing);
        assert_eq!((result.accepted, result.failed), (1, 1));
        assert_eq!(
            receiver.recv().map_err(io::Error::other)?.lots[0].prices[0],
            20
        );
        assert!(receiver.recv().is_err());
        Ok(())
    }
}
