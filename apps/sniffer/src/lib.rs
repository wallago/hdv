//! Personal Dofus HDV price tracker.

/// Main application.
pub mod app;
/// Command-line arguments parser.
pub mod args;
/// Passive capture and decoding of game traffic.
pub(crate) mod capture;
/// Config file.
pub mod config;
/// Error handler implementation.
pub mod error;
/// Helper functions.
pub mod help;
/// Common types that can be glob-imported for convenience.
pub mod prelude;
/// Sending prices to Supabase.
pub(crate) mod upload;

mod session;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use prelude::*;

use crate::{capture::Options, config::Config};

/// Runs `hdv`.
///
/// # Errors
///
/// Returns an [`Error`] if the config can't be loaded or a component fails
/// to start.
pub async fn run(args: &Args) -> Result<()> {
    better_panic::install();
    let config = Config::load(args.config.as_deref())?;
    tracing::debug!("Loaded {config:?}");

    let mut capture_config = config.capture.clone();
    if let Some(interface) = &args.interface {
        capture_config.interface.clone_from(interface);
    }
    if let Some(port) = args.port {
        capture_config.port = port;
    }
    let mut options = Options {
        ready: None,
        hints: None,
        config: capture_config,
        read: args.read.clone(),
        find: args.find.clone(),
        averages_csv: args.averages.clone(),
        records: None,
    };
    if args.scan_output.is_some() || args.verify.is_some() || !args.manual.is_empty() {
        return session::run(args, options, &config).await;
    }
    let uploader = if let Some((task, records)) = upload::start(&config.supabase)? {
        options.records = Some(records);
        Some(task)
    } else {
        None
    };
    let stop = Arc::new(AtomicBool::new(false));
    let capture = capture::run(options, Arc::clone(&stop));
    tokio::pin!(capture);

    // Runs until Ctrl-C or until any component stops.
    tokio::select! {
        result = &mut capture => result?,
        result = tokio::signal::ctrl_c() => {
            tracing::info!("Interrupted: {:?}", result);
            // Let the capture finish its current read and log its summary.
            stop.store(true, Ordering::Relaxed);
            capture.await?;
        },
    }
    // The capture is done, so the uploader's channel is closed: wait for it
    // to send (or save) the last batch.
    if let Some(uploader) = uploader {
        uploader.await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn example_config_loads() -> Result<()> {
        // Only written when an option adds settings.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.example.toml");
        if path.exists() {
            Config::from_file(&path)?;
        }
        Ok(())
    }
}
