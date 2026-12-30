//! Command line entry point for `hdv-sniffer`.

use std::process::exit;

// One crate import, so rustfmt's ordering doesn't depend on the crate name.
use hdv::{prelude::*, version};
use tracing_subscriber::{filter::Targets, layer::SubscriberExt, util::SubscriberInitExt};

/// Runs the crate and maps the outcome to a process exit code.
#[tokio::main]
async fn main() {
    let args = <Args as clap::Parser>::parse();
    let under_journal = std::env::var_os("JOURNAL_STREAM").is_some();
    // Never enable third-party HTTP wire tracing: it can expose API keys.
    // The HDV prefix also includes the hdv_sniffer binary target.
    let level = if std::env::var_os("HDV_PANEL").is_some() {
        tracing::Level::WARN
    } else {
        args.log_level()
    };
    let filter = Targets::new().with_target("hdv", level);
    let subscriber = tracing_subscriber::registry().with(filter);
    let fmt = tracing_subscriber::fmt::layer().with_writer(std::io::stderr);
    if std::env::var_os("HDV_PANEL").is_some() {
        subscriber
            .with(fmt.without_time().with_target(false).with_ansi(false))
            .init();
    } else if under_journal {
        subscriber.with(fmt.without_time().with_ansi(false)).init();
    } else {
        subscriber.with(fmt).init();
    }

    tracing::info!("welcome into {}", version!());
    match hdv::run(&args).await {
        Ok(()) => exit(0),
        Err(e) => {
            eprintln!("{e}");
            exit(1)
        }
    }
}
