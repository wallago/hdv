//! Read-only Dofus HDV UI scanner.
/// Main application.
pub mod app;
/// Command-line arguments parser.
pub mod args;
/// Config file.
pub mod config;
/// Error handler implementation.
pub mod error;
/// Helper functions.
pub mod help;
/// Common types that can be glob-imported for convenience.
pub mod prelude;
/// Screenshot capture and OCR pipeline.
pub mod scan;
use prelude::*;

/// Runs `hdv-scan`.
///
/// # Errors
/// Returns an error if configuration, screenshot capture, or OCR fails.
pub async fn run(args: &Args) -> Result<()> {
    better_panic::install();
    let config = config::Config::load(args.config.as_deref())?;
    tracing::debug!("Loaded {config:?}");
    app::run(args).await
}
