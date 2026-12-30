//! Passive capture of Dofus game traffic.
//!
//! This only ever *reads* copies of packets the kernel hands to libpcap: it
//! never sends, injects or changes anything, so the game can't tell it's
//! there. Each packet goes through three steps:
//!
//! 1. [`packet`] peels the link, IP and TCP headers off, keeping the data;
//! 2. [`stream`] glues each connection's data back together and cuts it into
//!    length-prefixed frames, one game message each;
//! 3. [`proto`] decodes each frame as protobuf, without a schema, so we can
//!    see its type names and numbers.

mod cache;
mod hdv;
mod packet;
pub(crate) mod proto;
pub(crate) mod stream;

use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use pcap::{Activated, Capture, Linktype};
use serde::Deserialize;

use self::{
    packet::{Endpoint, Segment},
    proto::{Tree, hex},
    stream::{Push, Stream},
};
use crate::{
    prelude::*,
    upload::{Averages, Lot, PriceDay, Record, SalesHour},
};

/// How long to nap when no packet is waiting, before checking again (and
/// checking for Ctrl-C). libpcap's own read timeout never fires on a quiet
/// Linux link, so we poll in non-blocking mode instead.
const IDLE: Duration = Duration::from_millis(20);

/// Prefix Ankama puts on the protobuf type name of every message.
const TYPE_PREFIX: &str = "type.ankama.com/";

/// The `[capture]` table of the config file.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct CaptureConfig {
    /// Network interface to listen on; `any` means all of them (Linux).
    pub(crate) interface: String,
    /// Configured market identity for chart hints, independent of gateway IP.
    pub(crate) cache_world_id: std::num::NonZeroU32,
    /// TCP port of the Dofus game server.
    pub(crate) port: u16,
    /// Type name of the message carrying HDV prices (it changes with game
    /// updates; find the new one with `--find <price>`).
    pub(crate) prices_message: String,
    /// Type name of the message carrying every item's average HDV price,
    /// sent once when the HDV opens.
    pub(crate) averages_message: String,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            interface: "any".to_owned(),
            cache_world_id: std::num::NonZeroU32::new(3).unwrap_or(std::num::NonZeroU32::MIN),
            port: 5555,
            prices_message: "csrv".to_owned(),
            averages_message: "isr".to_owned(),
        }
    }
}

/// Capture events used to gate session startup.
#[derive(Debug)]
pub(crate) enum Startup {
    /// Filter installed, with the number of prices available on disk.
    Listening(usize),
    /// A server table arrived during this capture.
    Live(usize),
}

/// Everything one capture run needs, from the config and the command line.
#[derive(Clone, Debug)]
pub(crate) struct Options {
    /// Optional nonblocking, session-local scanner feed.
    pub(crate) hints: Option<Arc<std::os::unix::net::UnixDatagram>>,
    /// Signal capture startup and the first usable table.
    pub(crate) ready: Option<tokio::sync::mpsc::UnboundedSender<Startup>>,
    /// Interface and port.
    pub(crate) config: CaptureConfig,
    /// Replay this pcap file instead of listening live.
    pub(crate) read: Option<PathBuf>,
    /// Numbers to look for in every frame (a price, an item id…).
    pub(crate) find: Vec<u64>,
    /// Where to write the average price table as CSV, when it's seen.
    pub(crate) averages_csv: Option<PathBuf>,
    /// Where to send what's read, to store it.
    pub(crate) records: Option<std::sync::mpsc::Sender<Record>>,
}

/// Captures until the input ends or `stop` is set, then logs a summary.
///
/// # Errors
///
/// Returns an error if libpcap can't open the interface or file (often a
/// missing `CAP_NET_RAW` permission), or rejects the filter.
pub(crate) async fn run(options: Options, stop: Arc<AtomicBool>) -> Result<()> {
    tokio::task::spawn_blocking(move || capture(&options, &stop)).await?
}

/// Opens the capture and pumps packets through a [`Sniffer`].
fn capture(options: &Options, stop: &AtomicBool) -> Result<()> {
    let filter = format!("tcp port {}", options.config.port);
    let mut sniffer = Sniffer::new(
        options.config.port,
        options.find.clone(),
        options.config.prices_message.clone(),
    );
    sniffer
        .averages_message
        .clone_from(&options.config.averages_message);
    sniffer.averages_csv.clone_from(&options.averages_csv);
    sniffer.records.clone_from(&options.records);
    sniffer.hints.clone_from(&options.hints);
    if let Some(path) = &options.read {
        tracing::info!("Reading {} ({filter})", path.display());
        let mut cap = Capture::from_file(path)?;
        cap.filter(&filter, true)?;
        pump(&mut cap, &mut sniffer, stop)?;
    } else {
        sniffer.live = true;
        sniffer.world = options.config.cache_world_id.get();
        sniffer.cached = cache::Snapshot::load(sniffer.world, sniffer.server_port);
        let interface = &options.config.interface;
        tracing::info!("Listening on {interface} ({filter}); browse the HDV in game");
        let mut cap = Capture::from_device(interface.as_str())?
            .promisc(false)
            .buffer_size(16 * 1024 * 1024)
            .snaplen(262_144)
            .immediate_mode(true)
            .open()?
            .setnonblock()?;
        cap.filter(&filter, true)?;
        if let Some(ready) = &options.ready {
            let count = sniffer.cached.as_ref().map_or(0, cache::Snapshot::len);
            let _ = ready.send(Startup::Listening(count));
            sniffer.ready = Some(ready.clone());
        }
        pump(&mut cap, &mut sniffer, stop)?;
        if let Ok(stats) = cap.stats()
            && stats.dropped > 0
        {
            tracing::warn!(dropped = stats.dropped, "Capture dropped packets");
        }
    }
    sniffer.summary();
    Ok(())
}

/// Feeds every packet of `cap` to `sniffer` until it ends or `stop` is set.
fn pump<T: Activated + ?Sized>(
    cap: &mut Capture<T>,
    sniffer: &mut Sniffer,
    stop: &AtomicBool,
) -> Result<()> {
    let linktype = cap.get_datalink();
    tracing::debug!("Link type {:?}", linktype.get_name());
    while !stop.load(Ordering::Relaxed) {
        match cap.next_packet() {
            Ok(raw) => {
                let ts = raw.header.ts;
                // `tv_usec` is an `i32` on macOS and an `i64` on Linux.
                #[allow(clippy::useless_conversion)]
                let usec = i64::from(ts.tv_usec);
                sniffer.now = ts.tv_sec * 1000 + usec / 1000;
                sniffer.packet(linktype, raw.data);
            }
            Err(pcap::Error::TimeoutExpired) => std::thread::sleep(IDLE),
            Err(pcap::Error::NoMorePackets) => break,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Which way a frame travelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    /// From the game client to the server.
    ToServer,
    /// From the server to the game client.
    ToClient,
}

impl Direction {
    /// A short arrow for log lines.
    fn arrow(self) -> &'static str {
        match self {
            Self::ToServer => "client → server",
            Self::ToClient => "server → client",
        }
    }
}

/// A message the sniffer reads, for reporting renames.
#[derive(Clone, Copy, Debug)]
enum Watched {
    /// The HDV price list of an item.
    Prices,
    /// The average price table.
    Averages,
}

/// Counters for the end-of-run summary.
#[derive(Debug, Default)]
struct Stats {
    /// TCP packets carrying data.
    packets: u64,
    /// Frames cut from the streams.
    frames: u64,
    /// Frames that decoded as protobuf.
    decoded: u64,
    /// Times a stream lost step and was reset.
    resyncs: u64,
    /// HDV item prices read.
    prices: u64,
    /// Items in the last average price table seen.
    averages: usize,
    /// Hints resolved from a saved world table.
    cache_hits: usize,
    /// Hints resolved from the active connection.
    live_hits: usize,
    /// Individual selections without a price.
    misses: usize,
    /// Days of item price history read.
    history: usize,
}

/// The decoding state for every connection seen so far.
#[derive(Debug)]
struct Sniffer {
    /// The game server's port, to tell the two directions apart.
    server_port: u16,
    /// Numbers to flag, from `--find`.
    find: Vec<u64>,
    /// Type name of the HDV price message.
    prices_message: String,
    /// Type name of the average price table message.
    averages_message: String,
    /// Where to save the average price table.
    averages_csv: Option<PathBuf>,
    /// One stream per direction per connection.
    streams: HashMap<(Endpoint, Endpoint), Stream>,
    /// How many times each message type was seen, by name.
    types: BTreeMap<String, u64>,
    /// Where to send what's read, to store it.
    records: Option<std::sync::mpsc::Sender<Record>>,
    /// Capture time of the packet being handled, in milliseconds since the
    /// Unix epoch.
    now: i64,
    /// Renamed messages already reported, as `(config key, name)`.
    renames: std::collections::HashSet<(&'static str, String)>,
    /// Optional scanner feed. Dropped hints never delay persistence.
    hints: Option<Arc<std::os::unix::net::UnixDatagram>>,
    /// Notify the session once, after installing live prices.
    ready: Option<tokio::sync::mpsc::UnboundedSender<Startup>>,
    /// Latest average table per server-to-client connection.
    prices_by_flow: HashMap<(Endpoint, Endpoint), HashMap<u64, u64>>,
    /// Disk writes are disabled for offline replay and unit tests.
    live: bool,
    /// Configured market identity.
    world: u32,
    /// Last session's prices for chart hints only.
    cached: Option<cache::Snapshot>,
    /// The last average table sent, not to send the same one twice.
    last_averages: Vec<(u64, u64)>,
    /// Running counters.
    stats: Stats,
}

impl Sniffer {
    /// A sniffer for a server on `server_port`.
    fn new(server_port: u16, find: Vec<u64>, prices_message: String) -> Self {
        Self {
            server_port,
            find,
            prices_message,
            averages_message: CaptureConfig::default().averages_message,
            averages_csv: None,
            records: None,
            now: 0,
            hints: None,
            ready: None,
            prices_by_flow: HashMap::new(),
            live: false,
            world: CaptureConfig::default().cache_world_id.get(),
            cached: None,
            last_averages: Vec::new(),
            renames: std::collections::HashSet::new(),
            streams: HashMap::new(),
            types: BTreeMap::new(),
            stats: Stats::default(),
        }
    }

    /// Handles one captured packet.
    fn packet(&mut self, linktype: Linktype, data: &[u8]) {
        let Some(segment) = packet::parse(linktype, data) else {
            return;
        };
        let key = (segment.from, segment.to);
        if segment.rst || segment.syn || segment.fin {
            self.prices_by_flow.remove(&key);
            self.prices_by_flow.remove(&(key.1, key.0));
        }
        if segment.rst {
            self.streams.remove(&key);
            return;
        }
        let stream = self.streams.entry(key).or_default();
        if segment.syn {
            stream.syn(segment.seq);
            return;
        }
        if !segment.payload.is_empty() {
            self.stats.packets += 1;
            let direction = if segment.from.port == self.server_port {
                Direction::ToClient
            } else {
                Direction::ToServer
            };
            self.segment(&key, direction, &segment);
        }
        // A FIN can carry the last bytes, so drop the stream only after them.
        if segment.fin {
            self.streams.remove(&key);
        }
    }

    /// Adds a data segment to its stream and handles the frames it completes.
    fn segment(&mut self, key: &(Endpoint, Endpoint), direction: Direction, segment: &Segment<'_>) {
        let Some(stream) = self.streams.get_mut(key) else {
            return;
        };
        match stream.push(segment.seq, segment.payload, self.now) {
            Push::Gap => {
                self.stats.resyncs += 1;
                tracing::debug!("{}: missed packets, resyncing", direction.arrow());
            }
            Push::Duplicate | Push::Buffered => return,
            Push::InOrder => {}
        }
        let mut frames = Vec::new();
        let mut desynced = false;
        while let Some(next) = stream.next_frame() {
            let frame = match next {
                Ok(frame) => frame,
                Err(len) => {
                    tracing::debug!("{}: length {len} is too big, resyncing", direction.arrow());
                    desynced = true;
                    break;
                }
            };
            if let Some(fields) = proto::decode(&frame) {
                frames.push((frame.len(), fields));
                continue;
            }
            // Not protobuf: we're mid-message, or the framing guess is
            // wrong. Drop the rest and wait for the next packet to start
            // clean.
            self.stats.frames += 1;
            tracing::debug!(
                "{}: {} B frame isn't protobuf: {}",
                direction.arrow(),
                frame.len(),
                hex(&frame[..frame.len().min(32)])
            );
            desynced = true;
            stream.reset();
            break;
        }
        if desynced {
            self.stats.resyncs += 1;
        }
        for (len, fields) in frames {
            self.frame(key, direction, len, &fields);
        }
    }

    /// Logs one decoded frame.
    fn frame(
        &mut self,
        key: &(Endpoint, Endpoint),
        direction: Direction,
        len: usize,
        fields: &[proto::Field],
    ) {
        self.stats.frames += 1;
        self.stats.decoded += 1;
        let names: Vec<&str> = proto::texts(fields)
            .into_iter()
            .filter_map(|text| text.strip_prefix(TYPE_PREFIX))
            .collect();
        for name in &names {
            let count = self.types.entry((*name).to_owned()).or_default();
            if *count == 0 {
                tracing::debug!("New message type: {name}");
            }
            *count += 1;
        }
        let label = if names.is_empty() {
            "?".to_owned()
        } else {
            names.join(" > ")
        };
        tracing::debug!("{} {len:>6} B  {label}", direction.arrow());
        tracing::trace!("\n{}", Tree(fields));

        for found in hdv::prices(fields, &self.prices_message) {
            self.renamed(&found.name, Watched::Prices);
            if direction == Direction::ToClient && self.hints.is_some() {
                self.selection(key, &found.items);
            }
            for item in found.items {
                self.stats.prices += 1;
                tracing::debug!("HDV {item}");
                self.record(Record::Lot(Lot {
                    at: self.now,
                    item: item.item,
                    kind: item.kind,
                    prices: item.prices,
                }));
            }
        }
        for found in hdv::history(fields) {
            let (Some(first), Some(last)) = (found.items.first(), found.items.last()) else {
                continue;
            };
            if direction == Direction::ToClient
                && found.items.iter().all(|day| day.item == first.item)
            {
                self.hint("history", key.1.port, first.item, 0);
            }
            self.stats.history += found.items.len();
            tracing::debug!(
                "HDV item {} history: {} days, average {} and {} sold on the last one",
                first.item,
                found.items.len(),
                last.price,
                last.sold
            );
            for day in &found.items {
                self.record(Record::Day(PriceDay {
                    item: day.item,
                    day: day.day,
                    price: day.price,
                    sold: day.sold,
                }));
            }
        }
        for found in hdv::hourly(fields) {
            let sold: u64 = found.items.iter().map(|hour| hour.sold).sum();
            if let Some(first) = found.items.first() {
                tracing::debug!(
                    "HDV item {} sales: {sold} sold over the last {} hours with sales",
                    first.item,
                    found.items.len()
                );
            }
            for hour in found.items {
                self.record(Record::Hour(SalesHour {
                    item: hour.item,
                    hour: hour.hour,
                    price: hour.price,
                    sold: hour.sold,
                }));
            }
        }
        if direction == Direction::ToClient {
            self.server_averages(key, fields);
        }

        for needle in &self.find {
            let paths = proto::find_number(fields, *needle);
            if !paths.is_empty() {
                tracing::warn!(
                    "Found {needle} in {label} ({}) at field {}\n{}",
                    direction.arrow(),
                    paths.join(", "),
                    Tree(fields)
                );
            }
        }
    }

    /// Update live hints and persist only newly observed server data.
    fn server_averages(&mut self, key: &(Endpoint, Endpoint), fields: &[proto::Field]) {
        for found in hdv::averages(fields, &self.averages_message) {
            if !found.name.is_empty() {
                self.renamed(&found.name, Watched::Averages);
            }
            if self.live
                && let Some(snapshot) =
                    cache::Snapshot::save(self.world, key.0, self.now, &found.items)
            {
                self.cached = Some(snapshot);
            }
            if self.hints.is_some() {
                self.prices_by_flow
                    .insert(*key, found.items.iter().copied().collect());
            }
            if let Some(ready) = self.ready.take() {
                let _ = ready.send(Startup::Live(found.items.len()));
            }
            self.averages(&found.items);
        }
    }

    /// Associate a single-item reply with its own connection's average table.
    fn selection(&mut self, key: &(Endpoint, Endpoint), items: &[hdv::ItemPrices]) {
        // A list is not an acknowledgement of one clicked item.
        let id = match items {
            [item] => item.item,
            _ => 0,
        };
        let (price, source) = if id == 0 {
            (0, "ambiguous selection")
        } else if let Some(prices) = self.prices_by_flow.get(key) {
            if let Some(&price) = prices.get(&id).filter(|&&price| price > 0) {
                self.stats.live_hits += 1;
                (price, "live")
            } else {
                self.stats.misses += 1;
                (0, "item missing from live table")
            }
        } else {
            match self
                .cached
                .as_ref()
                .ok_or("no usable cache")
                .and_then(|table| table.lookup(self.world, key.0, self.now, id))
            {
                Ok(price) => {
                    self.stats.cache_hits += 1;
                    (price, "cache")
                }
                Err(reason) => {
                    self.stats.misses += 1;
                    (0, reason)
                }
            }
        };
        self.hint("item", key.1.port, id, price);
        tracing::debug!(world = self.world, id, price, source, "HDV chart lookup");
        if id != 0 && std::env::var_os("HDV_PANEL").is_some() {
            eprintln!(
                "@hdv lookups {} cached · {} live · {} missing",
                self.stats.cache_hits, self.stats.live_hits, self.stats.misses
            );
        }
    }

    /// One short newline-terminated datagram per response, never per history day.
    fn hint(&self, kind: &str, port: u16, item: u64, average: u64) {
        if let Some(socket) = &self.hints {
            let line = format!("{kind} {} {port} {item} {average}\n", self.now);
            if let Err(error) = socket.send(line.as_bytes()) {
                tracing::debug!(%error, "Dropped optional scanner hint");
            }
        }
    }

    /// Says, once per name, when a watched message came in under another
    /// type name than the configured one (the game renamed it).
    fn renamed(&mut self, name: &str, watched: Watched) {
        let (configured, key) = match watched {
            Watched::Prices => (&self.prices_message, "prices_message"),
            Watched::Averages => (&self.averages_message, "averages_message"),
        };
        if name == configured || !self.renames.insert((key, name.to_owned())) {
            return;
        }
        tracing::warn!(
            "Read {name} by its shape: the game seems to have renamed it. \
            Set `{key} = \"{name}\"` under [capture] to match it by name."
        );
    }

    /// Hands `record` to the uploader, if there is one.
    fn record(&mut self, record: Record) {
        let Some(records) = &self.records else {
            return;
        };
        if records.send(record).is_err() {
            tracing::error!("The uploader stopped: prices are no longer stored");
            self.records = None;
        }
    }

    /// Reports an average price table, saves it if asked to, and sends it
    /// unless it's the same as the last one.
    fn averages(&mut self, averages: &[(u64, u64)]) {
        self.stats.averages = averages.len();
        if self.last_averages != averages {
            self.last_averages = averages.to_vec();
            self.record(Record::Averages(Averages {
                at: self.now,
                items: averages.to_vec(),
            }));
        }
        let Some(path) = &self.averages_csv else {
            tracing::info!(
                "HDV average prices for {} items (save them with --averages <FILE>)",
                averages.len()
            );
            return;
        };
        let mut csv = String::from("item,average_price\n");
        for (item, price) in averages {
            // Writing to a String can't fail.
            let _ = writeln!(csv, "{item},{price}");
        }
        match std::fs::write(path, csv) {
            Ok(()) => tracing::warn!(
                "HDV average prices for {} items saved to {}",
                averages.len(),
                path.display()
            ),
            Err(error) => tracing::error!("Can't write {}: {error}", path.display()),
        }
    }

    /// Logs what the run saw, most frequent message types first.
    fn summary(&self) {
        let Stats {
            packets,
            frames,
            decoded,
            resyncs,
            prices,
            averages,
            history,
            cache_hits,
            live_hits,
            misses,
        } = self.stats;
        tracing::debug!(cache_hits, live_hits, misses, "HDV chart lookup totals");
        tracing::debug!(
            "{packets} data packets, {frames} frames, {decoded} decoded as protobuf, {resyncs} resyncs"
        );
        tracing::debug!(
            "{prices} HDV item prices read, {history} days of price history, {averages} average prices"
        );
        if prices == 0 {
            tracing::info!(
                "No prices read: click an item in the HDV to open its price list. \
                If you did, rerun with `--find <a price you see>` to find where it went."
            );
        }
        let mut types: Vec<_> = self.types.iter().collect();
        types.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        for (name, count) in types {
            tracing::debug!("{count:>6} × {name}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};

    use super::*;

    /// A client and a server endpoint on the game port.
    fn endpoints() -> (Endpoint, Endpoint) {
        let client = Endpoint {
            ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 2)),
            port: 40000,
        };
        let server = Endpoint {
            ip: IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
            port: 5555,
        };
        (client, server)
    }

    #[test]
    fn hints_only_join_prices_on_the_same_connection() -> std::io::Result<()> {
        let (client, server) = endpoints();
        let (writer, reader) = std::os::unix::net::UnixDatagram::pair()?;
        reader.set_nonblocking(true)?;
        let mut sniffer = Sniffer::new(5555, vec![], "csrv".to_owned());
        sniffer.hints = Some(Arc::new(writer));
        sniffer.now = 1234;
        sniffer
            .prices_by_flow
            .insert((server, client), HashMap::from([(17, 300_000_000)]));
        let item = hdv::ItemPrices {
            item: 17,
            kind: None,
            prices: vec![30],
        };
        let mut bytes = [0; 128];
        sniffer.selection(&(server, client), std::slice::from_ref(&item));
        let n = reader.recv(&mut bytes)?;
        assert_eq!(&bytes[..n], b"item 1234 40000 17 300000000\n");
        sniffer.selection(&(client, server), std::slice::from_ref(&item));
        let n = reader.recv(&mut bytes)?;
        assert_eq!(&bytes[..n], b"item 1234 5555 17 0\n");
        sniffer.selection(&(server, client), &[item.clone(), item]);
        let n = reader.recv(&mut bytes)?;
        assert_eq!(&bytes[..n], b"item 1234 40000 0 0\n");
        Ok(())
    }

    #[test]
    fn counts_type_names_across_split_segments() {
        let (client, server) = endpoints();
        let mut sniffer = Sniffer::new(5555, vec![42], "jzs".to_owned());
        let key = (server, client);
        sniffer.streams.insert(key, Stream::default());

        // { 1: "type.ankama.com/abc", 2: 42 } with its varint length first.
        let mut message = vec![0x0a, 19];
        message.extend_from_slice(b"type.ankama.com/abc");
        message.extend_from_slice(&[0x10, 42]);
        let mut wire = vec![u8::try_from(message.len()).unwrap()];
        wire.extend_from_slice(&message);

        let (head, tail) = wire.split_at(5);
        let first = Segment {
            from: server,
            to: client,
            seq: 1,
            syn: false,
            fin: false,
            rst: false,
            payload: head,
        };
        sniffer.segment(&key, Direction::ToClient, &first);
        assert_eq!(sniffer.stats.decoded, 0);
        let second = Segment {
            from: server,
            to: client,
            seq: 6,
            syn: false,
            fin: false,
            rst: false,
            payload: tail,
        };
        sniffer.segment(&key, Direction::ToClient, &second);

        assert_eq!(sniffer.stats.decoded, 1);
        assert_eq!(sniffer.types.get("abc"), Some(&1));
    }

    #[test]
    fn non_protobuf_frames_resync() {
        let (client, server) = endpoints();
        let mut sniffer = Sniffer::new(5555, Vec::new(), "jzs".to_owned());
        let key = (client, server);
        sniffer.streams.insert(key, Stream::default());
        // Length 2, then a tag for field 0, which protobuf forbids.
        let bad = Segment {
            from: client,
            to: server,
            seq: 1,
            syn: false,
            fin: false,
            rst: false,
            payload: &[2, 0x00, 0x00],
        };
        sniffer.segment(&key, Direction::ToServer, &bad);
        assert_eq!(sniffer.stats.decoded, 0);
        assert_eq!(sniffer.stats.resyncs, 1);
    }

    #[test]
    fn sends_each_average_table_once() {
        let mut sniffer = Sniffer::new(5555, Vec::new(), "jzs".to_owned());
        let (sender, receiver) = std::sync::mpsc::channel();
        sniffer.records = Some(sender);
        sniffer.now = 1_765_120_000_000;
        sniffer.averages(&[(16487, 1222)]);
        sniffer.averages(&[(16487, 1222)]);
        sniffer.averages(&[(16487, 1300)]);
        drop(sniffer);
        let sent: Vec<Record> = receiver.iter().collect();
        assert_eq!(
            sent,
            vec![
                Record::Averages(Averages {
                    at: 1_765_120_000_000,
                    items: vec![(16487, 1222)]
                }),
                Record::Averages(Averages {
                    at: 1_765_120_000_000,
                    items: vec![(16487, 1300)]
                }),
            ]
        );
    }
}
