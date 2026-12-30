//! What happened to every row the scanner saw, so a missed item can be traced.
use std::{
    collections::HashMap,
    fmt, fs,
    io::{self, Write},
    path::Path,
};

use crate::scan::items::{Ink, ItemRow, Reading};

/// Normalized item name and category.
type Key = (String, String);

/// Why a row was clicked or left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The chart was opened and closed.
    Opened,
    /// The item has no usable chart.
    NoChart,
    /// The item details never appeared.
    Unconfirmed,
    /// The same item was handled on an earlier page or before a resume.
    Seen,
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Opened => "opened",
            Self::NoChart => "no chart",
            Self::Unconfirmed => "not confirmed",
            Self::Seen => "already seen",
        })
    }
}

/// Counts and an optional log file, replaced by each scan.
#[derive(Default)]
pub(super) struct Journal {
    /// Log file, when it could be created.
    file: Option<fs::File>,
    /// Result pages read.
    pages: usize,
    /// Rows on the fullest page.
    most: usize,
    /// Rows found on all pages, including repeats.
    rows: usize,
    /// Rows left alone because their item was already handled.
    seen: usize,
    /// Rows whose name could not be read. They are still clicked.
    unreadable: usize,
    /// Rows clicked although another item was read under the same name.
    homonyms: usize,
    /// Pages sharing no row with the page before.
    gaps: usize,
    /// How each handled item looked, by the name read for it.
    looks: HashMap<Key, Vec<Ink>>,
}

impl Journal {
    /// Log to the scan folder. A scan continues without a log if that fails.
    pub(super) fn start() -> Self {
        let file = dirs::data_dir().and_then(|dir| {
            let path = dir.join("hdv/scans/last-scan.log");
            Self::create(&path)
                .inspect(|_| tracing::info!(path = %path.display(), "Logging every row"))
                .inspect_err(|error| tracing::warn!(%error, "Could not create the row log"))
                .ok()
        });
        Self {
            file,
            ..Self::default()
        }
    }

    /// Replace the log of the previous scan.
    fn create(path: &Path) -> io::Result<fs::File> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            // A capture from an older scan would be mistaken for this one's.
            let _ = fs::remove_file(parent.join("last-covered.png"));
        }
        fs::File::create(path)
    }

    /// Append one line. The log is a diagnostic, so errors never stop a scan.
    fn line(&mut self, text: &str) {
        tracing::debug!("{text}");
        if let Some(file) = &mut self.file
            && let Err(error) = writeln!(file, "{text}")
        {
            tracing::warn!(%error, "Row log stopped");
            self.file = None;
        }
    }

    /// Start a page. `overlaps` tells whether a row of the last page is still visible.
    pub(super) fn page(&mut self, rows: usize, overlaps: bool) {
        self.pages += 1;
        self.rows += rows;
        self.most = self.most.max(rows);
        let gap = if overlaps {
            ""
        } else {
            self.gaps += 1;
            " · NO ROW IN COMMON WITH THE PAGE BEFORE, some may be missed"
        };
        self.line(&format!("page {} · {rows} rows{gap}", self.pages));
    }

    /// Whether a page has too few rows to be a normal one. Depending on where
    /// the scroll stops, full pages differ by one row.
    pub(super) const fn looks_covered(&self, rows: usize) -> bool {
        rows + 1 < self.most
    }

    /// Record a second look at a page with too few rows. The capture is kept
    /// while the rows are still missing, to see what hides them.
    pub(super) fn recaptured(&mut self, before: usize, after: usize, parked: bool, png: &[u8]) {
        let how = if parked {
            "with the pointer off the list"
        } else {
            "after a short wait"
        };
        self.line(&format!(
            "too few rows ({before}), captured again {how}: {after} rows"
        ));
        if self.file.is_some()
            && self.looks_covered(after)
            && let Some(dir) = dirs::data_dir()
            && let Err(error) = fs::write(dir.join("hdv/scans/last-covered.png"), png)
        {
            tracing::warn!(%error, "Could not save the covered page");
        }
    }

    /// Whether this item was handled. Two items can be read under one name, so
    /// the row must also look the same. Resumed names have no look to compare.
    pub(super) fn handled(&mut self, item: &ItemRow, key: &Key, known_name: bool) -> bool {
        if !known_name {
            return false;
        }
        let same = self
            .looks
            .get(key)
            .is_none_or(|looks| looks.iter().any(|look| look.same(&item.ink)));
        if !same {
            self.homonyms += 1;
            self.line(&format!(
                "  the next row is read like an earlier item but looks different: {}",
                item.name
            ));
        }
        same
    }

    /// Record the outcome of one row.
    pub(super) fn row(&mut self, item: &ItemRow, key: &Key, outcome: Outcome) {
        if outcome == Outcome::Seen {
            self.seen += 1;
        } else {
            self.looks
                .entry(key.clone())
                .or_default()
                .push(item.ink.clone());
            self.unreadable += usize::from(item.reading == Reading::Unreadable);
        }
        let reading = match item.reading {
            Reading::Ocr => "read",
            Reading::Reused => "reused",
            Reading::Unreadable => "unreadable",
        };
        self.line(&format!(
            "  y {:>4}  {outcome:<13}  {reading:<10}  {} ({})",
            item.bounds.top, item.name, item.category
        ));
    }

    /// One line for the panel and the end of the log.
    pub(super) fn summary(&self) -> String {
        format!(
            "{} seen · {} repeats · {} unreadable · {} same name · {} page gaps",
            self.rows, self.seen, self.unreadable, self.homonyms, self.gaps
        )
    }

    /// Close the log with the totals.
    pub(super) fn finish(&mut self, scan: &str) {
        let rows = self.summary();
        self.line(&format!("{scan}\n{rows}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::hdv::Rect;

    fn item(name: &str, pattern: &[u8]) -> ItemRow {
        let bounds = Rect {
            left: 0,
            top: 40,
            right: 1,
            bottom: 41,
        };
        ItemRow::new(
            name.into(),
            "Clef".into(),
            bounds,
            Reading::Ocr,
            Ink::new(&vec![pattern.to_vec(); 20]),
        )
    }

    #[test]
    fn only_a_page_missing_several_rows_looks_covered() {
        let mut journal = Journal::default();
        assert!(!journal.looks_covered(1));
        journal.page(8, true);
        assert!(!journal.looks_covered(7));
        assert!(journal.looks_covered(6));
        // Later, shorter pages do not lower the reference.
        journal.page(1, false);
        assert!(journal.looks_covered(1));
    }

    #[test]
    fn a_misread_name_does_not_hide_another_item() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("hdv-{}-rows.log", std::process::id()));
        let mut journal = Journal {
            file: Some(Journal::create(&path)?),
            ..Journal::default()
        };
        let first = item("Clef", &[200, 0, 200, 0, 0, 0]);
        let other = item("Clef", &[0, 0, 0, 200, 0, 200]);
        let key = first.visit_key();
        journal.page(2, true);
        assert!(!journal.handled(&first, &key, false));
        journal.row(&first, &key, Outcome::Opened);
        assert!(journal.handled(&first, &key, true));
        assert!(!journal.handled(&other, &key, true));
        journal.row(&other, &key, Outcome::NoChart);
        assert!(journal.handled(&other, &key, true));
        journal.row(&other, &key, Outcome::Seen);
        // A resumed name has no look to compare.
        let resumed = item("Fer", &[200]);
        assert!(journal.handled(&resumed, &resumed.visit_key(), true));
        assert_eq!(
            journal.summary(),
            "2 seen · 1 repeats · 0 unreadable · 1 same name · 0 page gaps"
        );
        journal.finish("1 item");
        let log = fs::read_to_string(&path)?;
        fs::remove_file(path)?;
        assert!(log.contains("y   40  opened         read        Clef (Clef)"));
        assert!(log.ends_with("0 page gaps\n"));
        Ok(())
    }
}
