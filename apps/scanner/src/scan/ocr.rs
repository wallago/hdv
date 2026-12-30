//! OCR through the Tesseract command-line interface.

use std::{
    process::Stdio,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use tokio::{
    io::AsyncWriteExt,
    process::{Child, Command},
};

use crate::{
    prelude::*,
    scan::types::{OcrLine, OcrResult, OcrWord},
};

/// Total Tesseract invocations in this process.
static CALLS: AtomicU64 = AtomicU64::new(0);
/// Time spent waiting for Tesseract in milliseconds.
static MILLIS: AtomicU64 = AtomicU64::new(0);

/// Snapshot for measuring OCR work during item scanning.
pub(crate) fn totals() -> (u64, u64) {
    (
        CALLS.load(Ordering::Relaxed),
        MILLIS.load(Ordering::Relaxed),
    )
}

/// Tesseract's page segmentation mode for a uniform block of text.
const BLOCK: &str = "6";
/// Tesseract's page segmentation mode for a single line of text.
const LINE: &str = "7";

/// Tesseract with one process started ahead of time.
///
/// Loading the language data takes longer than reading an HDV page. Tesseract
/// loads it before it reads stdin, so a waiting process can start on the image
/// at once. Each process reads one image, then the next one is started.
#[derive(Debug)]
pub(crate) struct Engine {
    /// Tesseract executable.
    program: String,
    /// Language model(s), such as fra or fra+eng.
    language: String,
    /// Process waiting for a block of text. Killed when the engine is dropped.
    spare: Mutex<Option<Child>>,
}

impl Engine {
    /// Prepares an engine without starting a process.
    pub(crate) fn new(program: &str, language: &str) -> Self {
        Self {
            program: program.to_string(),
            language: language.to_string(),
            spare: Mutex::new(None),
        }
    }

    /// Starts the next process early. A failure is left for the next read to report.
    pub(crate) fn warm(&self) {
        let mut spare = self.spare.lock().unwrap_or_else(PoisonError::into_inner);
        if spare.is_none() {
            *spare = self
                .spawn(BLOCK)
                .inspect_err(|error| tracing::debug!(%error, "Could not start Tesseract early"))
                .ok();
        }
    }

    /// Reads a block of text from encoded image bytes.
    pub(crate) async fn recognize(&self, image: &[u8]) -> Result<OcrResult> {
        let start = Instant::now();
        let spare = self
            .spare
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let result = match spare {
            Some(child) => match self.read(child, image).await {
                // The waiting process may have died since it was started.
                Err(error) => {
                    tracing::debug!(%error, "Waiting Tesseract failed, starting another");
                    self.read(self.spawn(BLOCK)?, image).await
                }
                result => result,
            },
            None => self.read(self.spawn(BLOCK)?, image).await,
        };
        record(start);
        self.warm();
        result
    }

    /// Reads a tightly cropped line of text.
    pub(crate) async fn recognize_line(&self, image: &[u8]) -> Result<OcrResult> {
        let start = Instant::now();
        let result = self.read(self.spawn(LINE)?, image).await;
        record(start);
        result
    }

    /// Starts Tesseract with TSV output. `--oem 1` leaves out the legacy engine,
    /// which is slow to load and does not improve HDV text.
    fn spawn(&self, psm: &str) -> Result<Child> {
        Ok(Command::new(&self.program)
            .args(["stdin", "stdout", "--oem", "1", "--psm", psm])
            .args(["-l", &self.language, "tsv"])
            // One thread is as fast on an HDV page and leaves the game its cores.
            .env("OMP_THREAD_LIMIT", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?)
    }

    /// Sends the image to a process and parses its answer.
    async fn read(&self, mut child: Child, image: &[u8]) -> Result<OcrResult> {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::Ocr("could not open Tesseract stdin".to_string()))?;
        let write_image = async move { stdin.write_all(image).await };
        let (written, output) = tokio::join!(write_image, child.wait_with_output());
        let result = parse_output(&self.program, &output?)?;
        // A program may exit without reading the whole image; its status, checked
        // above, says whether that was a failure.
        match written {
            Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => Err(error.into()),
            _ => Ok(result),
        }
    }
}

/// Adds one finished read to the totals.
fn record(start: Instant) {
    CALLS.fetch_add(1, Ordering::Relaxed);
    MILLIS.fetch_add(
        u64::try_from(start.elapsed().as_millis()).unwrap_or_default(),
        Ordering::Relaxed,
    );
}

/// Checks Tesseract's exit status and parses its TSV response.
fn parse_output(program: &str, output: &std::process::Output) -> Result<OcrResult> {
    if !output.status.success() {
        return Err(Error::Command {
            program: program.to_string(),
            status: output.status.code().map_or_else(
                || "terminated by signal".to_string(),
                |code| code.to_string(),
            ),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    parse_tsv(&String::from_utf8_lossy(&output.stdout))
}

/// Parses Tesseract TSV output, retaining word boxes and grouping words by line.
fn parse_tsv(tsv: &str) -> Result<OcrResult> {
    let mut words = Vec::new();

    for (index, row) in tsv.lines().enumerate().skip(1) {
        let columns: Vec<&str> = row.splitn(12, '\t').collect();
        if columns.len() != 12 {
            return Err(Error::Ocr(format!("invalid TSV row {}", index + 1)));
        }
        if parse_number::<u8>(columns[0], index)? != 5 || columns[11].trim().is_empty() {
            continue;
        }

        let page = parse_number(columns[1], index)?;
        let block = parse_number(columns[2], index)?;
        let paragraph = parse_number(columns[3], index)?;
        let line = parse_number(columns[4], index)?;
        let confidence = columns[10].parse::<f32>().map_err(|error| {
            Error::Ocr(format!("invalid confidence on row {}: {error}", index + 1))
        })?;

        words.push(OcrWord {
            page,
            block,
            paragraph,
            line,
            text: columns[11].trim().to_string(),
            left: parse_number(columns[6], index)?,
            top: parse_number(columns[7], index)?,
            width: parse_number(columns[8], index)?,
            height: parse_number(columns[9], index)?,
            confidence,
        });
    }

    let mut lines: Vec<OcrLine> = Vec::new();
    for word in &words {
        let key = (word.page, word.block, word.paragraph, word.line);
        if let Some(existing) = lines.last_mut().filter(|line| line.key() == key) {
            existing.text.push(' ');
            existing.text.push_str(&word.text);
            existing.words.push(word.clone());
        } else {
            lines.push(OcrLine {
                page: word.page,
                block: word.block,
                paragraph: word.paragraph,
                line: word.line,
                text: word.text.clone(),
                words: vec![word.clone()],
            });
        }
    }

    Ok(OcrResult { lines, words })
}

/// Parses a numeric TSV field and reports the row if it is invalid.
fn parse_number<T: std::str::FromStr>(value: &str, row: usize) -> Result<T> {
    value
        .parse()
        .map_err(|_| Error::Ocr(format!("invalid numeric field on row {}", row + 1)))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn parses_words_and_groups_them_by_line() -> Result<()> {
        let tsv = concat!(
            "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n",
            "5\t1\t1\t1\t1\t1\t10\t20\t30\t12\t96.5\tAmulette\n",
            "5\t1\t1\t1\t1\t2\t45\t20\t22\t12\t91.0\tAventurier\n",
            "5\t1\t1\t1\t2\t1\t10\t50\t30\t12\t88.0\tPrix\n"
        );

        let result = parse_tsv(tsv)?;
        assert_eq!(result.words.len(), 3);
        assert_eq!(result.lines.len(), 2);
        assert_eq!(result.lines[0].text, "Amulette Aventurier");
        assert_eq!(result.lines[1].text, "Prix");
        Ok(())
    }

    #[test]
    fn rejects_malformed_rows() {
        assert!(parse_tsv("header\n5\t1\tbroken").is_err());
    }

    #[tokio::test]
    async fn a_program_that_exits_without_reading_the_image_is_judged_by_its_status() {
        // Larger than a pipe's buffer, so the write always outlives the reader.
        let image = vec![0; 1 << 20];
        assert!(matches!(
            Engine::new("true", "fra").recognize(&image).await,
            Ok(result) if result.lines.is_empty()
        ));
        assert!(matches!(
            Engine::new("false", "fra").recognize(&image).await,
            Err(Error::Command { .. })
        ));
    }

    #[tokio::test]
    async fn a_dead_waiting_process_is_replaced() -> Result<()> {
        let engine = Engine::new("true", "fra");
        let mut dead = Engine::new("false", "fra").spawn(BLOCK)?;
        dead.wait().await?;
        *engine.spare.lock().unwrap_or_else(PoisonError::into_inner) = Some(dead);
        assert_eq!(engine.recognize(b"").await?.lines.len(), 0);
        Ok(())
    }
}
