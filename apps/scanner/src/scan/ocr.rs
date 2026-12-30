//! OCR through the Tesseract command-line interface.

use std::{
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use tokio::{io::AsyncWriteExt, process::Command};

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

/// Runs Tesseract in TSV mode on encoded image bytes.
pub(crate) async fn recognize(program: &str, language: &str, image: &[u8]) -> Result<OcrResult> {
    recognize_with_layout(program, language, image, "6").await
}

/// Reads a tightly cropped line of text.
pub(crate) async fn recognize_line(
    program: &str,
    language: &str,
    image: &[u8],
) -> Result<OcrResult> {
    recognize_with_layout(program, language, image, "7").await
}

/// Runs the TSV recognizer with the selected page segmentation mode.
async fn recognize_with_layout(
    program: &str,
    language: &str,
    image: &[u8],
    psm: &str,
) -> Result<OcrResult> {
    let start = Instant::now();
    let mut child = Command::new(program)
        .args(["stdin", "stdout", "--psm", psm, "-l", language, "tsv"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| Error::Ocr("could not open Tesseract stdin".to_string()))?;
    let write_image = async move { stdin.write_all(image).await };
    let (written, output) = tokio::join!(write_image, child.wait_with_output());
    CALLS.fetch_add(1, Ordering::Relaxed);
    MILLIS.fetch_add(
        u64::try_from(start.elapsed().as_millis()).unwrap_or_default(),
        Ordering::Relaxed,
    );
    let result = parse_output(program, &output?)?;
    // A program may exit without reading the whole image; its status, checked
    // above, says whether that was a failure.
    match written {
        Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => Err(error.into()),
        _ => Ok(result),
    }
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
            recognize("true", "fra", &image).await,
            Ok(result) if result.lines.is_empty()
        ));
        assert!(matches!(
            recognize("false", "fra", &image).await,
            Err(Error::Command { .. })
        ));
    }
}
