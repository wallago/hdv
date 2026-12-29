//! Session-only visit log. Prices are saved separately by the sniffer.
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::PathBuf,
};

/// Normalized item name and category, independent of screen position.
type Key = (String, String);

/// One local checkpoint for the most recent session.
pub(super) struct Visits {
    /// File to remove after reaching the bottom.
    path: PathBuf,
    /// Append only after confirming the chart has closed.
    file: fs::File,
}

impl Visits {
    /// Standalone scans must not replace session progress.
    pub(super) fn start(visited: &mut HashSet<Key>) -> io::Result<Option<Self>> {
        if std::env::var_os("HDV_SESSION").is_none() {
            return Ok(None);
        }
        let dir = dirs::data_dir()
            .ok_or_else(|| io::Error::other("Missing data directory"))?
            .join("hdv/scans");
        fs::create_dir_all(&dir)?;
        let resume = std::env::var("HDV_RESUME").as_deref() == Ok("1");
        Self::open(dir.join("visits.jsonl"), resume, visited).map(Some)
    }

    /// Ignore an incomplete final record from a killed scanner. Revisit it instead.
    fn open(path: PathBuf, resume: bool, visited: &mut HashSet<Key>) -> io::Result<Self> {
        if resume {
            let text = fs::read_to_string(&path).map_err(|e| {
                io::Error::new(e.kind(), format!("Cannot resume {}: {e}", path.display()))
            })?;
            visited.extend(
                text.lines()
                    .filter_map(|line| serde_json::from_str::<Key>(line).ok()),
            );
            tracing::info!(count = visited.len(), "Resuming confirmed charts");
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .truncate(!resume)
            .create(!resume)
            .append(resume)
            .open(&path)?;
        if resume {
            writeln!(file)?;
        }
        Ok(Self { path, file })
    }

    /// Write one complete record without buffering the rest of the scan.
    pub(super) fn record(&mut self, key: &Key) -> io::Result<()> {
        let line = serde_json::to_string(key).map_err(io::Error::other)?;
        writeln!(self.file, "{line}")
    }

    /// A completed scan cannot be resumed.
    pub(super) fn finish(self) -> io::Result<()> {
        fs::remove_file(self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_resume_reuses_previous_visits() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("hdv-{}-visits.jsonl", std::process::id()));
        let mut visited = HashSet::new();
        let key = ("ferrite".into(), "alliage".into());
        Visits::open(path.clone(), false, &mut visited)?.record(&key)?;
        drop(Visits::open(path.clone(), true, &mut visited)?);
        assert!(visited.contains(&key));
        visited.clear();
        drop(Visits::open(path.clone(), false, &mut visited)?);
        Visits::open(path.clone(), true, &mut visited)?.finish()?;
        assert!(visited.is_empty() && !path.exists());
        Ok(())
    }
}
