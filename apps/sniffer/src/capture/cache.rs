//! Local chart hints. Reusing an average never creates an upload record.

use std::io::Write as _;
use std::{collections::HashMap, fs, io, net::SocketAddr, path::Path, time::SystemTime};

use serde::{Deserialize, Serialize};

use super::{hdv::MIN_AVERAGES, packet::Endpoint};

/// Maximum age of a chart hint, in milliseconds.
const DAY: i64 = 86_400_000;

/// The most recent login table for this user.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Snapshot {
    /// Match the remote endpoint across reconnects, ignoring the local port.
    server: SocketAddr,
    /// Capture time, never refreshed by a read.
    at: i64,
    /// Positive averages indexed by game item ID.
    prices: HashMap<u64, u64>,
}

/// Offer the panel a count and timestamp independently of the scanner's hit rate.
fn report(value: &str) {
    if std::env::var_os("HDV_PANEL").is_some() {
        eprintln!("@hdv cache {value}");
    }
}

/// Cache location for both the standalone sniffer and the session wrapper.
fn location() -> Option<std::path::PathBuf> {
    Some(dirs::cache_dir()?.join("hdv/averages-v1.json"))
}

impl Snapshot {
    /// Number of usable item prices when capture starts.
    pub(super) fn len(&self) -> usize {
        self.prices.len()
    }

    /// Only read once at live capture startup.
    pub(super) fn load() -> Option<Self> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?;
        let cache =
            location().and_then(|path| Self::read(&path, i64::try_from(now.as_millis()).ok()?));
        if let Some(table) = &cache {
            table.announce("loaded");
        } else {
            report("No recent table");
        }
        cache
    }

    /// Reject truncated, stale or invalid files.
    fn read(path: &Path, now: i64) -> Option<Self> {
        if fs::metadata(path).ok()?.len() > 8_388_608 {
            return None;
        }
        let table: Self = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        (table.fresh(now)
            && table.prices.len() >= MIN_AVERAGES
            && table.prices.iter().all(|(&id, &price)| id > 0 && price > 0))
        .then_some(table)
    }

    /// Publish only substantial server tables. Keep the live map on disk errors.
    pub(super) fn save(server: Endpoint, at: i64, items: &[(u64, u64)]) -> Option<Self> {
        let path = location()?;
        let prices: HashMap<_, _> = items
            .iter()
            .copied()
            .filter(|&(id, p)| id > 0 && p > 0)
            .collect();
        if prices.len() < MIN_AVERAGES {
            return None;
        }
        let table = Self {
            server: SocketAddr::new(server.ip, server.port),
            at,
            prices,
        };
        if let Err(error) = table.write(&path) {
            tracing::warn!(%error,"Could not save average prices");
            table.announce("memory only");
        } else {
            table.announce("saved");
        }
        Some(table)
    }

    /// Atomic replacement keeps readers from observing a partial JSON document.
    fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&tmp)?;
        let result = file
            .write_all(&serde_json::to_vec(self)?)
            .and_then(|()| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }

    /// Include the original capture time so the dashboard can update the age.
    fn announce(&self, source: &str) {
        let count = self.prices.len();
        tracing::info!("Average cache {source} ({count} prices)");
        report(&format!("{} {count} prices · {source}", self.at));
    }

    /// Reject future timestamps as well as expired data.
    fn fresh(&self, now: i64) -> bool {
        (0..DAY).contains(&now.saturating_sub(self.at))
    }

    /// Never reuse a snapshot for a different server.
    pub(super) fn lookup(&self, server: Endpoint, now: i64, id: u64) -> Option<u64> {
        if self.server != SocketAddr::new(server.ip, server.port) || !self.fresh(now) {
            return None;
        }
        self.prices.get(&id).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_hint_reaches_scanner_without_creating_a_market_record() -> io::Result<()> {
        use super::super::{Sniffer, hdv::ItemPrices};
        let server = Endpoint {
            ip: std::net::Ipv4Addr::LOCALHOST.into(),
            port: 5555,
        };
        let client = Endpoint {
            port: 40000,
            ..server
        };
        let mut sniffer = Sniffer::new(5555, vec![], "csrv".to_owned());
        let (writer, reader) = std::os::unix::net::UnixDatagram::pair()?;
        reader.set_nonblocking(true)?;
        sniffer.hints = Some(std::sync::Arc::new(writer));
        sniffer.now = 250;
        sniffer.cached = Some(Snapshot {
            server: SocketAddr::new(server.ip, server.port),
            at: 100,
            prices: HashMap::from([(13713, 11)]),
        });
        let item = ItemPrices {
            item: 13713,
            kind: None,
            prices: vec![6, 99, 1500, 74998],
        };
        let mut buf = [0; 128];
        sniffer.selection(&(server, client), std::slice::from_ref(&item));
        let n = reader.recv(&mut buf)?;
        assert_eq!(&buf[..n], b"item 250 40000 13713 11\n");
        assert_eq!(sniffer.stats.averages, 0);
        sniffer
            .prices_by_flow
            .insert((server, client), HashMap::from([(13713, 12)]));
        sniffer.selection(&(server, client), &[item]);
        let n = reader.recv(&mut buf)?;
        assert_eq!(&buf[..n], b"item 250 40000 13713 12\n");
        Ok(())
    }

    #[test]
    fn only_recent_valid_snapshots_match_the_server() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("hdv-{}-cache.json", std::process::id()));
        let server = Endpoint {
            ip: std::net::Ipv4Addr::LOCALHOST.into(),
            port: 5555,
        };
        let table = Snapshot {
            server: SocketAddr::new(server.ip, server.port),
            at: 100,
            prices: (1..=100).map(|id| (id, 11)).collect(),
        };
        table.write(&path)?;
        let saved =
            Snapshot::read(&path, 101).ok_or_else(|| io::Error::other("missing snapshot"))?;
        assert_eq!(saved.lookup(server, 101, 17), Some(11));
        assert_eq!(
            saved.lookup(
                Endpoint {
                    port: 5556,
                    ..server
                },
                101,
                17
            ),
            None
        );
        assert_eq!(saved.lookup(server, DAY + 100, 17), None);
        assert!(Snapshot::read(&path, 99).is_none());
        assert!(Snapshot::read(&path, DAY + 100).is_none());
        fs::write(&path, b"{")?;
        assert!(Snapshot::read(&path, 101).is_none());
        fs::remove_file(path)
    }
}
