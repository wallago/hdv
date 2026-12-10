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
fn help_lists_the_scan_inputs() -> std::io::Result<()> {
    let output = run(&["--help"])?;
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    for flag in ["--image", "--capture", "--screenshot", "--ocr-tool", "--json"] {
        assert!(stdout.contains(flag), "{flag} missing from:\n{stdout}");
    }
    Ok(())
}

#[test]
fn missing_input_exits_with_error() -> std::io::Result<()> {
    let output = run(&[])?;
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--image"));
    Ok(())
}

#[test]
fn save_image_requires_capture() -> std::io::Result<()> {
    let output = run(&["--save-image", "market.png"])?;
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--capture"));
    Ok(())
}

#[test]
fn detect_hdv_requires_an_image_or_capture() -> std::io::Result<()> {
    let output = run(&["--detect-hdv"])?;
    assert_eq!(output.status.code(), Some(2));

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--image"));
    assert!(stderr.contains("--capture"));
    Ok(())
}
