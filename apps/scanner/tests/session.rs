//! Runs `hdv-session` against a fake Zellij that records how it was called.
#![cfg(unix)]

use std::{env, fs, io, os::unix::fs::PermissionsExt, path::Path, process::Command};

use pretty_assertions::assert_eq;

/// Write an executable shell script.
fn script(path: &Path, body: &str) -> io::Result<()> {
    fs::write(path, format!("#!/bin/sh\n{body}\n"))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

/// Launch from a shell whose variables name the session `mine`, and return the Zellij call.
fn launch(test: &str, sessions: &str) -> io::Result<Vec<String>> {
    let dir = env::temp_dir().join(format!("hdv-session-{test}-{}", std::process::id()));
    fs::create_dir(&dir)?;
    script(
        &dir.join("zellij"),
        &format!("if [ \"$1\" = list-sessions ]; then\n{sessions}\nfi\nprintf '%s\\n' \"$@\""),
    )?;
    script(&dir.join("hdv-sniffer"), "exit 0")?;
    let output = Command::new(env!("CARGO_BIN_EXE_hdv-session"))
        .env("PATH", &dir)
        .env("XDG_RUNTIME_DIR", &dir)
        .env("ZELLIJ", "0")
        .env("ZELLIJ_SESSION_NAME", "mine")
        .output()?;
    fs::remove_dir_all(&dir)?;
    assert!(output.status.success(), "{output:?}");
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect())
}

#[test]
fn starts_a_new_session_when_none_runs() -> io::Result<()> {
    let call = launch("none", "exit 1")?;
    assert_eq!(call[0], "--session");
    assert_eq!(call[2], "--new-session-with-layout");
    assert_eq!(call.len(), 4);
    Ok(())
}

#[test]
fn starts_a_new_session_when_the_shell_outlived_its_own() -> io::Result<()> {
    let call = launch(
        "dead",
        "echo 'other [Created 1m ago] '\necho 'mine [Created 2h ago] (EXITED - attach to resurrect)'\nexit 0",
    )?;
    assert_eq!(call[0], "--session");
    assert_eq!(call[2], "--new-session-with-layout");
    Ok(())
}

#[test]
fn opens_a_tab_in_the_running_session() -> io::Result<()> {
    let call = launch("live", "echo 'mine [Created 1m ago] (current)'; exit 0")?;
    assert_eq!(
        call[..5],
        ["action", "new-tab", "--name", "HDV", "--layout"]
    );
    Ok(())
}
