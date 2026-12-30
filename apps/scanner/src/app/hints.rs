//! Optional live HDV responses from the parent sniffer.
use std::{
    collections::HashMap,
    io::BufRead,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until, timeout_at},
};

/// Server response timestamped by libpcap, before decoding and queueing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hint {
    /// History response rather than selection.
    history: bool,
    /// Capture time, milliseconds since the Unix epoch.
    at: u128,
    /// Client port identifies the connection within this session.
    port: u16,
    /// Selected item. Zero marks an ambiguous multi-item list.
    item: u64,
    /// Average from the same connection. Zero means unavailable.
    average: u64,
}

impl Hint {
    /// Parse one complete record from the inherited Unix socket.
    fn parse(line: &str) -> Option<Self> {
        let mut words = line.split_ascii_whitespace();
        let history = match words.next()? {
            "history" => true,
            "item" => false,
            _ => return None,
        };
        let event = Self {
            history,
            at: words.next()?.parse().ok()?,
            port: words.next()?.parse().ok()?,
            item: words.next()?.parse().ok()?,
            average: words.next()?.parse().ok()?,
        };
        words.next().is_none().then_some(event)
    }

    /// Reject old packets even when the decoder or reader is behind.
    fn matches(self, since: u128, selected: Option<Self>) -> bool {
        self.at >= since
            && self.at <= now()
            && match selected {
                None => !self.history,
                Some(item) => self.history && self.port == item.port && self.item == item.item,
            }
    }

    /// Use measured widths for the entire formatted amount, including spaces.
    fn layout(self) -> Option<(u32, u32)> {
        let digits = self.average.checked_ilog10()? + 1;
        Some((digits, (digits - 1) / 3))
    }
}

/// Estimated amount width in thousandths of the rendered label width.
/// Digits and grouping spaces have different advances in the HDV font.
fn advance((digits, spaces): (u32, u32)) -> i64 {
    i64::from(digits) * 92 + i64::from(spaces) * 41
}

/// Epoch shared with pcap timestamps.
fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

/// Fast-path coverage and time spent waiting for game responses.
#[derive(Default, Debug)]
pub(super) struct Stats {
    /// Selections with a unique server response.
    selections: usize,
    /// Selections with an available average.
    averages: usize,
    /// Chart openings that skipped the item screenshot.
    pub(super) predicted: usize,
    /// Predictions requiring a fresh visual attempt.
    pub(super) misses: usize,
    /// Item screenshots taken, including retries.
    pub(super) captures: usize,
    /// Matching history replies received before the refresh deadline.
    histories: usize,
    /// Total time spent in the item and history refresh windows.
    wait_ms: u128,
}

/// Retain the source of a learned click for diagnosing later misses.
#[derive(Clone, Copy)]
struct Calibration {
    /// Successful visual target in screenshot pixels.
    point: (u32, u32),
    /// Server response paired with that visual target.
    source: Hint,
}

/// Per-scan positions never cross a session or change of display.
#[derive(Default)]
pub(super) struct Live {
    /// Bounded queue. Missing events always fall back to normal scanning.
    events: Option<mpsc::Receiver<Hint>>,
    /// Successful chart centers by digit count and thousands separator count.
    centers: HashMap<(u32, u32), Calibration>,
    /// Last confirmed visual center and measured width of the French price label.
    anchor: Option<(Calibration, u32)>,
    /// Current selection, used to correlate chart replies.
    selected: Option<Hint>,
    /// Diagnostic counters reported at scan completion.
    pub(super) stats: Stats,
}

impl Live {
    /// Only the parent sniffer assigns this private socket to stdin.
    pub(super) fn start() -> Self {
        let mut live = Self::default();
        if std::env::var("HDV_HINTS").as_deref() == Ok("1") {
            let (tx, rx) = mpsc::channel(64);
            std::thread::spawn(move || {
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    if line == "ready" {
                        tracing::info!("Scanner received the sniffer greeting");
                        if std::env::var_os("HDV_PANEL").is_some() {
                            eprintln!("@hdv link Connected · awaiting item data");
                        }
                    } else if let Some(hint) = Hint::parse(&line) {
                        let _ = tx.try_send(hint);
                    }
                }
            });
            live.events = Some(rx);
        }
        live
    }

    /// Use the supplied deadline. Leave a frame for rendering
    /// and coalesce conflicting replies before accepting one item.
    async fn response(&mut self, since: u128, selected: Option<Hint>, budget: u64) -> Option<Hint> {
        let start = Instant::now();
        let mut deadline = start + Duration::from_millis(budget);
        let mut found: Option<Hint> = None;
        let mut conflict = false;
        if let Some(events) = self.events.as_mut() {
            while let Ok(Some(event)) = timeout_at(deadline, events.recv()).await {
                if !event.matches(since, selected) {
                    continue;
                }
                if let Some(previous) = found {
                    conflict |= (previous.item, previous.port, previous.average)
                        != (event.item, event.port, event.average);
                } else {
                    found = Some(event);
                    deadline = deadline.min(Instant::now() + Duration::from_millis(20));
                }
                if Instant::now() >= deadline {
                    break;
                }
            }
        }
        if conflict || found.is_some_and(|event| event.item == 0) {
            deadline = start + Duration::from_millis(budget);
        }
        if Instant::now() < deadline {
            sleep_until(deadline).await;
        }
        self.stats.wait_ms += start.elapsed().as_millis();
        found.filter(|event| !conflict && event.item != 0)
    }

    /// Begin a new selection and discard all earlier identities.
    pub(super) async fn select(&mut self, since: u128, budget: u64) {
        // Extend only the wait for the first item packet. A matching reply
        // still shortens the deadline, and standalone scans retain their timing.
        let window = if self.events.is_some() { 250 } else { budget };
        self.selected = self.response(since, None, window).await;
        if let Some(event) = self.selected {
            self.stats.selections += 1;
            self.stats.averages += usize::from(event.average != 0);
            if self.stats.selections == 1 {
                tracing::info!(item = event.item, "First item matched to sniffer data");
                if event.average == 0 {
                    tracing::info!("Average unavailable for this item. Using visual targeting");
                }
            }
            if self.stats.averages == 1 && event.average != 0 {
                tracing::info!("Average received. Learning chart positions");
            }
            tracing::debug!(?event, "Fresh item response");
        }
    }

    /// History can accelerate a close check, but cannot prove a window is visible.
    pub(super) async fn history(&mut self, since: u128, budget: u64) -> bool {
        if let Some(selected) = self.selected {
            if self.response(since, Some(selected), budget).await.is_some() {
                self.stats.histories += 1;
                return true;
            }
        } else {
            tokio::time::sleep(Duration::from_millis(budget)).await;
            self.stats.wait_ms += u128::from(budget);
        }
        false
    }

    /// Distinguish IPC delivery from average availability and prediction success.
    pub(super) fn report(&self, finished: bool) {
        let s = &self.stats;
        if std::env::var_os("HDV_PANEL").is_some() {
            if s.selections > 0 {
                eprintln!(
                    "@hdv link Connected · {} items · {} histories matched",
                    s.selections, s.histories
                );
                if s.averages == 0 {
                    eprintln!("@hdv averages No matching averages · visual mode");
                } else {
                    eprintln!("@hdv averages {} matched · prediction enabled", s.averages);
                }
            } else if finished || s.captures >= 3 {
                eprintln!("@hdv link No matching items · visual mode");
            }
            eprintln!(
                "@hdv charts {} predicted · {} misses · {} captures",
                s.predicted, s.misses, s.captures
            );
        } else if finished {
            tracing::info!(
                "Sniffer matched {} items, {} histories and {} averages. Chart predictions {} with {} misses. Item captures {}",
                s.selections,
                s.histories,
                s.averages,
                s.predicted,
                s.misses,
                s.captures
            );
            tracing::debug!(?s, "Response timing");
        }
    }

    /// Trace the association and its calibration before a miss invalidates it.
    pub(super) fn trace_selection(&self, name: &str, since: u128) {
        let Some(event) = self.selected else {
            tracing::debug!(item = name, "HDV chart selection without a unique response");
            return;
        };
        let layout = event.layout();
        let learned = layout
            .and_then(|key| self.centers.get(&key))
            .or_else(|| self.anchor.as_ref().map(|(c, _)| c));
        tracing::debug!(item=name, id=event.item, average=event.average, ?layout,
            reply_ms=event.at.saturating_sub(since),
            predicted=?self.predict(),
            learned_from_id=?learned.map(|c|c.source.item),
            learned_from_average=?learned.map(|c|c.source.average),
            "HDV chart selection");
    }

    /// Time from the matched server packet to the chart press.
    pub(super) fn response_age(&self, press: u128) -> Option<u128> {
        press.checked_sub(self.selected?.at)
    }

    /// A price strip from the previous selection can still be on screen.
    /// Allow about two thirds of a digit for glyph and edge differences.
    pub(super) fn agrees(&self, widths: Option<(u32, u32)>) -> bool {
        let (Some((label, amount)), Some(layout)) = (widths, self.selected.and_then(Hint::layout))
        else {
            return true;
        };
        let expected = advance(layout) * i64::from(label);
        (i64::from(amount) * 1000 - expected).abs() <= 65 * i64::from(label)
    }

    /// Prefer a direct measurement, otherwise shift the confirmed anchor
    /// by the change in formatted text width. Round only the final delta.
    pub(super) fn predict(&self) -> Option<(u32, u32)> {
        let layout = self.selected?.layout()?;
        if let Some(center) = self.centers.get(&layout) {
            return Some(center.point);
        }
        // Avoid extrapolating beyond the game's 32-bit price range.
        if layout.0 > 10 {
            return None;
        }
        let (anchor, width) = self.anchor?;
        let delta = (advance(layout) - advance(anchor.source.layout()?)) * i64::from(width);
        let shift = (delta + delta.signum() * 500) / 1000;
        let x = u32::try_from(i64::from(anchor.point.0) + shift).ok()?;
        Some((x, anchor.point.1))
    }

    /// Only visual confirmations can train the model. Never compound predictions.
    pub(super) fn learn(&mut self, point: (u32, u32), widths: Option<(u32, u32)>) {
        if let Some(source) = self.selected
            && let Some(layout) = source.layout()
            && self.agrees(widths)
        {
            let calibration = Calibration { point, source };
            self.centers.insert(layout, calibration);
            if let Some((width, _)) = widths {
                self.anchor = Some((calibration, width));
                tracing::debug!(width, ?point, "HDV chart label calibrated");
            }
        }
    }

    /// A miss may indicate the panel moved. Discard all dependent positions.
    pub(super) fn invalidate(&mut self) {
        self.centers.clear();
        self.anchor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn inherited_socket_delivers_selection_and_history() -> std::io::Result<()> {
        use std::{
            os::{fd::OwnedFd, unix::net::UnixDatagram},
            process::{Command, Stdio},
        };
        if std::env::var_os("HDV_SOCKET_TEST_CHILD").is_some() {
            let mut live = Live::start();
            live.select(10, 500).await;
            assert_eq!(live.selected.and_then(Hint::layout), Some((9, 2)));
            std::io::Write::write_all(&mut std::io::stdout(), b"selection-ready\n")?;
            live.history(20, 1000).await;
            assert_eq!(live.stats.histories, 1);
            return Ok(());
        }
        let (writer, reader) = UnixDatagram::pair()?;
        writer.set_nonblocking(true)?;
        writer.send(b"item 12 40000 17 300000000\n")?;
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "app::hints::tests::inherited_socket_delivers_selection_and_history",
            ])
            .env("HDV_SOCKET_TEST_CHILD", "1")
            .env("HDV_HINTS", "1")
            .stdin(Stdio::from(OwnedFd::from(reader)))
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("missing child stdout"))?;
        let mut lines = std::io::BufReader::new(output).lines();
        assert!(lines.any(|line| line.is_ok_and(|text| text.contains("selection-ready"))));
        writer.send(b"history 22 40000 17 0\n")?;
        assert!(child.wait()?.success());
        Ok(())
    }

    #[tokio::test]
    async fn only_fresh_matching_replies_advance_the_scan() {
        let (tx, rx) = mpsc::channel(8);
        let mut live = Live {
            events: Some(rx),
            ..Live::default()
        };
        for line in ["item 2 44 99 300", "item 8 44 15 300000000"] {
            if let Some(event) = Hint::parse(line) {
                let _ = tx.try_send(event);
            }
        }
        live.select(5, 2).await;
        assert_eq!(live.selected.and_then(Hint::layout), Some((9, 2)));
        for line in [
            "history 10 45 15 0",
            "history 11 44 16 0",
            "history 9 44 15 0",
        ] {
            if let Some(event) = Hint::parse(line) {
                let _ = tx.try_send(event);
            }
        }
        assert!(!live.history(10, 2).await);
        assert_eq!(live.stats.histories, 0);
        if let Some(event) = Hint::parse("history 12 44 15 0") {
            let _ = tx.try_send(event);
        }
        assert!(live.history(10, 2).await);
        assert_eq!(live.stats.histories, 1);
    }

    #[tokio::test]
    async fn ambiguous_or_missing_events_never_reuse_the_last_item() {
        let (tx, rx) = mpsc::channel(8);
        let mut live = Live {
            events: Some(rx),
            ..Live::default()
        };
        for line in ["item 6 44 15 10", "item 7 44 16 20"] {
            if let Some(event) = Hint::parse(line) {
                let _ = tx.try_send(event);
            }
        }
        live.select(5, 4).await;
        assert!(live.selected.is_none());
        live.selected = Hint::parse("item 7 44 16 20");
        live.select(8, 2).await;
        assert!(live.selected.is_none());
    }

    #[tokio::test]
    async fn accepts_late_selection_without_waiting_the_entire_window() {
        let (tx, rx) = mpsc::channel(2);
        let mut live = Live {
            events: Some(rx),
            ..Live::default()
        };
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            if let Some(event) = Hint::parse("item 50 44 11175 6818") {
                let _ = tx.send(event).await;
            }
        });
        live.select(1, 10).await;
        assert_eq!(live.selected.map(|h| h.average), Some(6818));
        assert!(live.stats.wait_ms < 250);
    }

    #[test]
    fn predicts_each_laptop_and_desktop_price_from_every_anchor() {
        let prices = [18, 730, 9499, 27_579, 586_789, 1_796_187];
        for (width, y, centers, amounts) in [
            (
                99,
                253,
                [369, 379, 393, 400, 410, 423],
                [16, 27, 41, 48, 58, 71],
            ),
            (
                70,
                345,
                [531, 538, 548, 553, 560, 569],
                [11, 19, 29, 34, 41, 50],
            ),
        ] {
            for (i, &average) in prices.iter().enumerate() {
                let mut live = Live::default();
                let hint = |value| Hint::parse(&format!("item 1 44 15 {value}"));
                live.selected = hint(average);
                live.learn((centers[i], y), Some((width, amounts[i])));
                for (&price, &x) in prices.iter().zip(&centers) {
                    live.selected = hint(price);
                    assert!(
                        live.predict()
                            .is_some_and(|(px, py)| px.abs_diff(x) <= 2 && py == y)
                    );
                }
                live.invalidate();
                assert_eq!(live.predict(), None);
            }
        }
    }

    #[test]
    fn rejects_stale_four_digit_row_for_three_digit_reply() {
        let mut live = Live {
            selected: Hint::parse("item 1 44 26680 730"),
            ..Live::default()
        };
        assert!(!live.agrees(Some((99, 41))));
        live.learn((393, 255), Some((99, 41)));
        assert_eq!(live.predict(), None);
        live.learn((379, 255), Some((99, 27)));
        live.selected = Hint::parse("item 2 44 15 300000000");
        assert_eq!(live.predict(), Some((442, 255)));
    }

    #[test]
    fn without_label_width_only_predicts_measured_formats() {
        let mut live = Live {
            selected: Hint::parse("item 10 44 15 300000000"),
            ..Live::default()
        };
        live.learn((320, 100), None);
        live.selected = Hint::parse("item 11 44 16 987654321");
        assert_eq!(live.predict(), Some((320, 100)));
        assert_eq!(live.centers.get(&(9, 2)).map(|c| c.source.item), Some(15));
        assert_eq!(live.response_age(34), Some(23));
        live.invalidate();
        assert_eq!(live.predict(), None);
        live.learn((325, 100), None);
        for line in ["item 12 44 17 987151", "item 13 44 18 0", "invalid"] {
            live.selected = Hint::parse(line);
            assert_eq!(live.predict(), None);
        }
    }
}
