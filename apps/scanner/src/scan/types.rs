//! OCR result types.

use serde::Serialize;

/// A recognised word and its bounding box in the source screenshot.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct OcrWord {
    /// Tesseract page number.
    pub page: u32,
    /// Tesseract block number.
    pub block: u32,
    /// Tesseract paragraph number.
    pub paragraph: u32,
    /// Tesseract line number.
    pub line: u32,
    /// Recognised word.
    pub text: String,
    /// Left coordinate in pixels.
    pub left: u32,
    /// Top coordinate in pixels.
    pub top: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// OCR confidence from 0 to 100.
    pub confidence: f32,
}

/// A visual line assembled from OCR words.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct OcrLine {
    /// Tesseract page number.
    pub page: u32,
    /// Tesseract block number.
    pub block: u32,
    /// Tesseract paragraph number.
    pub paragraph: u32,
    /// Tesseract line number.
    pub line: u32,
    /// Joined line text.
    pub text: String,
    /// Words making up the line.
    pub words: Vec<OcrWord>,
}

impl OcrLine {
    /// Returns the key used to group words from the same visual line.
    pub(crate) fn key(&self) -> (u32, u32, u32, u32) {
        (self.page, self.block, self.paragraph, self.line)
    }
}

/// OCR output, including both joined lines and individual word boxes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct OcrResult {
    /// Joined text lines.
    pub lines: Vec<OcrLine>,
    /// Individual recognised word boxes.
    pub words: Vec<OcrWord>,
}
