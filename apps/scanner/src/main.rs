//! Command line entry point for `hdv-scan`.

use std::process::exit;

use hdv_scan::{prelude::*, version};

/// Runs the crate and maps the outcome to a process exit code.
#[tokio::main]
async fn main() {
    let args = <Args as clap::Parser>::parse();
    let fmt = tracing_subscriber::fmt()
        .with_max_level(args.log_level())
        .with_writer(std::io::stderr);
    if std::env::var_os("HDV_PANEL").is_some() {
        fmt.without_time()
            .with_target(false)
            .with_ansi(false)
            .init();
    } else if std::env::var_os("JOURNAL_STREAM").is_some() {
        fmt.without_time().with_ansi(false).init();
    } else {
        fmt.init();
    }

    tracing::info!("welcome into {}", version!());
    match hdv_scan::run(&args).await {
        Ok(()) => exit(0),
        Err(error) => {
            eprintln!("{error}");
            exit(1);
        }
    }
}
