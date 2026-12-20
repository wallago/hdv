//! Runs the built binary the way a user would.

use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_hdv-scan");
const VERSION: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

fn run(args: &[&str]) -> std::io::Result<Output> {
    Command::new(BIN).args(args).output()
}

#[test]
fn version_names_the_binary() -> std::io::Result<()> {
    let output = run(&["--version"])?;
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).starts_with(VERSION));
    Ok(())
}

#[test]
fn help_lists_the_live_output_option() -> std::io::Result<()> {
    let output = run(&["--help"])?;
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    for flag in [
        "--output",
        "--list-outputs",
        "--ocr-tool",
        "--scan-item",
        "--check-categories",
        "--top",
    ] {
        assert!(stdout.contains(flag), "{flag} missing from:\n{stdout}");
    }
    assert!(!stdout.contains("--json"));
    Ok(())
}

#[test]
fn missing_input_exits_with_error() -> std::io::Result<()> {
    let output = run(&[])?;
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--scan-item"));
    Ok(())
}

#[test]
fn rejects_removed_static_scan_flags() -> std::io::Result<()> {
    for args in [
        &["--image", "market.png"][..],
        &["--capture"][..],
        &["--scan-categories", "--dry-run"][..],
        &["--output", "DP-2", "--scan-item", "--json"][..],
    ] {
        let output = run(args)?;
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
    Ok(())
}

#[test]
fn requires_one_mode_for_live_scans() -> std::io::Result<()> {
    for args in [
        &["--output", "DP-2"][..],
        &["--output", "DP-2", "--scan-item", "--check-categories"][..],
        &["--scan-item", "--probe-item"][..],
        &["--scan-item", "--list-windows"][..],
        &["--list-outputs", "--top"][..],
    ] {
        let output = run(args)?;
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
    Ok(())
}
