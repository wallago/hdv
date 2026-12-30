//! Fixed-height session display. The child processes never write terminal escapes.
use std::{
    collections::{HashMap, VecDeque},
    io::{self, Write},
    process::{Command, ExitCode, Stdio},
    time::{Duration, Instant, SystemTime},
};

use tokio::io::{AsyncBufReadExt, BufReader};

/// Most recent value for each row and a bounded tail of diagnostics.
#[derive(Default)]
struct Panel {
    /// Named rows received from the scanner and sniffer.
    rows: HashMap<String, String>,
    /// Messages kept for the final report, including errors and resume instructions.
    messages: VecDeque<String>,
}

impl Panel {
    /// Protocol lines are independent of tracing's presentation and timestamps.
    fn consume(&mut self, line: &str) {
        if let Some((key, value)) = line.strip_prefix("@hdv ").and_then(|s| s.split_once(' ')) {
            if key == "item"
                && self
                    .messages
                    .back()
                    .is_some_and(|s| s.starts_with("Switch to Dofus"))
            {
                self.messages.pop_back();
            }
            self.rows.insert(key.to_owned(), value.to_owned());
        } else if !line.is_empty() {
            if self.messages.len() == 16 {
                self.messages.pop_front();
            }
            self.messages.push_back(line.to_owned());
        }
    }

    /// Missing counters start at zero.
    fn count(&self, key: &str) -> usize {
        self.rows
            .get(key)
            .and_then(|s| s.parse().ok())
            .unwrap_or_default()
    }

    /// Layout stays the same height while inputs arrive independently.
    fn render(&self, elapsed: Duration, phase: &str, width: usize) -> String {
        let value = |key: &str| self.rows.get(key).map_or("waiting", String::as_str);
        let saved = self.count("saved");
        let uploaded = self.count("uploaded");
        let seconds = elapsed.as_secs();
        let spinner = ["|", "/", "-", "\\"][(elapsed.subsec_millis() / 250) as usize];
        let (row, total) = value("row")
            .split_once(' ')
            .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
            .unwrap_or_default();
        let rows = [
            format!(
                "HDV   {spinner}  {phase}   {:02}:{:02}",
                seconds / 60,
                seconds % 60
            ),
            format!("Item      {}", value("item")),
            format!("Page      {} {row}/{total} visible rows", bar(row, total)),
            format!("Scan      {}", value("scan")),
            format!("Rows      {}", value("rows")),
            format!("Sniffer   {}", value("link")),
            format!(
                "Cache     {}",
                cache_status(value("cache"), SystemTime::now())
            ),
            format!("Lookups   {}", value("lookups")),
            format!("Averages  {}", value("averages")),
            format!("Charts    {}", value("charts")),
            format!("OCR       {}", value("ocr")),
            format!(
                "Supabase  {} {uploaded}/{saved} waves",
                bar(uploaded, saved)
            ),
            format!("Astrub    {}", value("astrub")),
            format!(
                "Status    {}",
                self.messages.back().map_or("Running", String::as_str)
            ),
        ];
        let mut frame = String::new();
        for (index, line) in rows.iter().enumerate() {
            let text: String = line
                .chars()
                .filter(|ch| !ch.is_control())
                .take(width)
                .collect();
            let style = if index == 0 { "\x1b[1;36m" } else { "" };
            frame.push_str("\r\x1b[2K");
            frame.push_str(style);
            frame.push_str(&text);
            frame.push_str("\x1b[0m\n");
        }
        frame
    }
}

/// Render the age from the original capture timestamp on every redraw.
fn cache_status(value: &str, now: SystemTime) -> String {
    let Some((at, label)) = value
        .split_once(' ')
        .and_then(|(at, label)| Some((at.parse::<u128>().ok()?, label)))
    else {
        return value.to_owned();
    };
    let minutes = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .saturating_sub(at)
        / 60_000;
    format!("{label} · {}h {:02}m old", minutes / 60, minutes % 60)
}

/// Fraction of already journaled waves accepted by Supabase.
fn bar(done: usize, total: usize) -> String {
    let filled = done
        .min(total)
        .saturating_mul(16)
        .checked_div(total)
        .unwrap_or(0);
    format!("[{}{}]", "█".repeat(filled), "·".repeat(16 - filled))
}

/// Use the controlling terminal size when available, including in Zellij.
fn width() -> usize {
    Command::new("stty")
        .arg("size")
        .stdin(Stdio::inherit())
        .output()
        .ok()
        .and_then(|out| {
            String::from_utf8_lossy(&out.stdout)
                .split_whitespace()
                .nth(1)?
                .parse::<usize>()
                .ok()
        })
        .filter(|&n| n > 0)
        .unwrap_or(72)
        .saturating_sub(1)
}

/// Read both programs' stderr from one pipe. Redraw only on the timer, never per packet.
pub(super) async fn run(mut command: Command) -> io::Result<ExitCode> {
    command.env("HDV_PANEL", "1").stderr(Stdio::piped());
    let mut child = tokio::process::Command::from(command)
        .kill_on_drop(true)
        .spawn()?;
    let pipe = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("Missing session output"))?;
    let mut lines = BufReader::new(pipe).lines();
    let mut display = Panel::default();
    let started = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut phase = "Starting";
    let mut previous = 0;
    let mut resize = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())?;
    let mut columns = width();
    let mut draw = |panel: &Panel, phase: &str, columns: usize| -> io::Result<()> {
        let frame = panel.render(started.elapsed(), phase, columns);
        let mut out = io::stderr().lock();
        if previous != 0 {
            write!(out, "\x1b[{previous}A")?;
        }
        previous = frame.lines().count();
        out.write_all(frame.as_bytes())?;
        out.flush()
    };
    loop {
        tokio::select! {
            result = lines.next_line() => {
                let Some(line) = result? else { break };
                if line.starts_with("@hdv listening ") { phase = "Waiting for login prices"; }
                if line.starts_with("@hdv prompted ") { phase = "Press Enter when ready"; }
                if let Some(seconds) = line.strip_prefix("@hdv countdown ") {
                    phase = match seconds {
                        "5" => "Switch to Dofus · 5s",
                        "4" => "Switch to Dofus · 4s",
                        "3" => "Switch to Dofus · 3s",
                        "2" => "Switch to Dofus · 2s",
                        "1" => "Switch to Dofus · 1s",
                        _ => "Checking focus",
                    };
                }
                if line.starts_with("@hdv item ") { phase = "Scanning"; }
                if line.starts_with("@hdv draining ") { phase = "Finishing sync"; }
                display.consume(&line);
            }
            _ = tick.tick() => draw(&display, phase, columns)?,
            Some(()) = resize.recv() => columns = width(),
            // The foreground process group also delivers Ctrl-C to the sniffer.
            Ok(()) = tokio::signal::ctrl_c() => phase = "Stopping",
        }
    }
    let status = child.wait().await?;
    draw(
        &display,
        if status.success() {
            "Complete"
        } else {
            "Stopped"
        },
        columns,
    )?;
    for message in display.messages {
        if !message.starts_with("Switch to Dofus") {
            writeln!(io::stderr(), "{message}")?;
        }
    }
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_replaces_rows_and_counts_only_saved_waves() {
        let mut p = Panel::default();
        p.consume("@hdv item Old");
        p.consume("@hdv item Foulard du Sparo");
        p.consume("@hdv cache 1000 5000 prices · loaded");
        assert_eq!(
            cache_status(
                "1000 5000 prices · loaded",
                SystemTime::UNIX_EPOCH + Duration::from_secs(3721)
            ),
            "5000 prices · loaded · 1h 02m old"
        );
        p.consume("@hdv lookups 3 cached · 2 live · 1 missing");
        p.consume("@hdv saved 4");
        p.consume("@hdv uploaded 2");
        p.consume("Dofus lost focus");
        let frame = p.render(Duration::from_secs(65), "Scanning", 72);
        assert!(frame.contains("01:05") && frame.contains("Foulard du Sparo"));
        assert!(!frame.contains("Old"));
        assert!(frame.contains("████████········") && frame.contains("2/4 waves"));
        assert!(frame.contains("Dofus lost focus"));
        assert!(frame.contains("Cache     5000 prices · loaded"));
        assert!(frame.contains("Lookups   3 cached · 2 live · 1 missing"));
        assert_eq!(frame.lines().count(), 14);
        assert_eq!(bar(0, 0), "[················]");
    }
}
