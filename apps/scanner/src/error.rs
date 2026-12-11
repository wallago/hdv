//! Error handler implementation.

use thiserror::Error as ThisError;

/// Errors that can occur while running the scanner.
#[derive(Debug, ThisError)]
pub enum Error {
    /// I/O error.
    #[error("IO error: `{0}`")]
    Io(#[from] std::io::Error),
    /// Config file error.
    #[error("Config file error: `{0}`")]
    Config(String),
    /// Invalid invocation.
    #[error("{0}")]
    Input(String),
    /// External command failed.
    #[error("Command `{program}` failed ({status}): {stderr}")]
    Command {
        /// Command name.
        program: String,
        /// Exit status.
        status: String,
        /// Standard error output.
        stderr: String,
    },
    /// OCR output could not be parsed.
    #[error("OCR error: {0}")]
    Ocr(String),
}

/// Type alias for the standard Result type.
pub type Result<T> = std::result::Result<T, Error>;
