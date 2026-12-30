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
    /// World assigned by the operator. Old snapshots have no assignment.
    #[serde(default)]
    world_id: Option<u32>,
    /// Original endpoint for diagnostics. Only the port must remain stable.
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

/// Keep independent files across world and capture port changes.
fn location(dir: &Path, world: u32, port: u16) -> std::path::PathBuf {
    dir.join(format!("averages-v2-{world}-{port}.json"))
}

impl Snapshot {
    /// Number of usable item prices when capture starts.
    pub(super) fn len(&self) -> usize {
        self.prices.len()
    }

    /// Only read once at live capture startup.
    pub(super) fn load(world: u32, port: u16) -> Option<Self> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?;
        let dir = dirs::cache_dir()?.join("hdv");
        let import = std::env::var("HDV_IMPORT_WORLD_ID")
            .ok()
            .and_then(|s| s.parse().ok());
        match Self::restore(
            &dir,
            world,
            port,
            i64::try_from(now.as_millis()).ok()?,
            import,
        ) {
            Ok(table) => {
                table.announce("loaded");
                Some(table)
            }
            Err(reason) => {
                tracing::debug!(world, port, reason, "HDV chart cache unavailable");
                report(&format!("World {world} · {reason}"));
                None
            }
        }
    }

    /// Only import an untagged file when the user explicitly assigns its world.
    fn restore(
        dir: &Path,
        world: u32,
        port: u16,
        now: i64,
        import: Option<u32>,
    ) -> Result<Self, &'static str> {
        let path = location(dir, world, port);
        let legacy = dir.join("averages-v1.json");
        let migrating = !path.try_exists().map_err(|_| "cache inaccessible")? && legacy.is_file();
        if migrating && import != Some(world) {
            return Err("legacy cache needs world confirmation");
        }
        let source = if migrating { &legacy } else { &path };
        let metadata = fs::metadata(source).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                "no cache"
            } else {
                "cache inaccessible"
            }
        })?;
        if metadata.len() > 8_388_608 {
            return Err("oversized cache");
        }
        let bytes = fs::read(source).map_err(|_| "cache read failed")?;
        let mut table: Self = serde_json::from_slice(&bytes).map_err(|_| "invalid cache JSON")?;
        if migrating && table.world_id.is_none() {
            table.world_id = Some(world);
        }
        table.validate(world, port, now)?;
        if table.prices.len() < MIN_AVERAGES
            || table
                .prices
                .iter()
                .any(|(&id, &price)| id == 0 || price == 0)
        {
            return Err("invalid price table");
        }
        if migrating {
            table.write(&path).map_err(|_| "cache import failed")?;
            tracing::info!(world, port, "Imported legacy average prices");
        }
        Ok(table)
    }

    /// Publish only substantial server tables. Keep the live map on disk errors.
    pub(super) fn save(
        world: u32,
        server: Endpoint,
        at: i64,
        items: &[(u64, u64)],
    ) -> Option<Self> {
        let path = location(&dirs::cache_dir()?.join("hdv"), world, server.port);
        let prices: HashMap<_, _> = items
            .iter()
            .copied()
            .filter(|&(id, p)| id > 0 && p > 0)
            .collect();
        if prices.len() < MIN_AVERAGES {
            return None;
        }
        let table = Self {
            world_id: Some(world),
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
        let world = self.world_id.unwrap_or_default();
        tracing::info!(world, "Average cache {source} ({count} prices)");
        report(&format!(
            "{} {count} prices · world {world} · {source}",
            self.at
        ));
    }

    /// Recheck expiry on every lookup, even during long sessions.
    fn validate(&self, world: u32, port: u16, now: i64) -> Result<(), &'static str> {
        if self.world_id != Some(world) {
            return Err("world mismatch");
        }
        if self.server.port() != port {
            return Err("port mismatch");
        }
        if now < self.at {
            return Err("future timestamp");
        }
        if now.saturating_sub(self.at) >= DAY {
            return Err("expired cache");
        }
        Ok(())
    }

    /// Allow a new gateway for the configured world.
    pub(super) fn lookup(
        &self,
        world: u32,
        server: Endpoint,
        now: i64,
        id: u64,
    ) -> Result<u64, &'static str> {
        self.validate(world, server.port, now)?;
        self.prices
            .get(&id)
            .copied()
            .ok_or("item missing from cache")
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
            world_id: Some(3),
            server: SocketAddr::from(([192, 0, 2, 1], server.port)),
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
        assert_eq!(sniffer.stats.cache_hits, 1);
        sniffer
            .prices_by_flow
            .insert((server, client), HashMap::from([(13713, 12)]));
        sniffer.selection(&(server, client), &[item]);
        let n = reader.recv(&mut buf)?;
        assert_eq!(&buf[..n], b"item 250 40000 13713 12\n");
        assert_eq!(sniffer.stats.live_hits, 1);
        Ok(())
    }

    #[test]
    fn separate_world_files_keep_their_own_prices() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("hdv-separate-{}", std::process::id()));
        fs::create_dir(&dir)?;
        for world in [3, 4] {
            let table = Snapshot {
                world_id: Some(world),
                server: SocketAddr::from(([192, 0, 2, 1], 5555)),
                at: 100,
                prices: (1..=100).map(|id| (id, u64::from(world) * 10)).collect(),
            };
            table.write(&location(&dir, world, 5555))?;
        }
        for world in [3, 4] {
            let restored =
                Snapshot::restore(&dir, world, 5555, 101, None).map_err(io::Error::other)?;
            assert_eq!(
                restored.prices.get(&17).copied(),
                Some(u64::from(world) * 10)
            );
        }
        fs::remove_dir_all(dir)
    }

    #[test]
    fn only_recent_valid_snapshots_match_the_server() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("hdv-world-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let server = Endpoint {
            ip: std::net::Ipv4Addr::new(192, 0, 2, 2).into(),
            port: 5555,
        };
        let mut prices: HashMap<_, _> = (1..=100).map(|id| (id, 11)).collect();
        prices.extend([(13528, 162), (6736, 4167), (34879, 14603)]);
        let legacy = dir.join("averages-v1.json");
        fs::write(
            &legacy,
            serde_json::to_vec(
                &serde_json::json!({"server":"192.0.2.1:5555","at":100,"prices":prices}),
            )?,
        )?;
        let restore = |now, import| Snapshot::restore(&dir, 3, 5555, now, import);
        assert!(restore(101, None).is_err());
        assert!(restore(101, Some(4)).is_err());
        assert!(restore(101, Some(3)).is_ok());
        let saved = restore(102, None).map_err(io::Error::other)?;
        assert_eq!(saved.at, 100);
        for (id, price) in [(13528, 162), (6736, 4167), (34879, 14603)] {
            assert_eq!(saved.lookup(3, server, 102, id), Ok(price));
        }
        assert_eq!(saved.lookup(4, server, 102, 17), Err("world mismatch"));
        assert_eq!(
            saved.lookup(
                3,
                Endpoint {
                    port: 5556,
                    ..server
                },
                102,
                17
            ),
            Err("port mismatch")
        );
        assert_eq!(saved.lookup(3, server, DAY + 100, 17), Err("expired cache"));
        assert_eq!(
            saved.lookup(3, server, 101, 999),
            Err("item missing from cache")
        );
        assert!(restore(99, None).is_err());
        assert!(restore(DAY + 100, None).is_err());
        assert!(Snapshot::restore(&dir, 4, 5555, 101, None).is_err());
        fs::write(location(&dir, 3, 5555), b"{")?;
        assert!(restore(101, None).is_err());
        assert!(legacy.exists());
        fs::remove_dir_all(dir)
    }
}
