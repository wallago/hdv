//! Select one Dofus window, then guard pointer events against focus changes.

use std::{process::Command, time::Duration};

use serde_json::Value;

use super::capture::{self, WindowInfo, ensure_success, response_payload};
use crate::prelude::*;

/// Stable target for the lifetime of a scan.
#[derive(Clone, Debug)]
pub(crate) struct Game {
    /// Niri executable, also used for focus checks.
    niri: String,
    /// Window identity, independent of character or title changes.
    id: u64,
    /// Workspace containing the selected game.
    workspace: u64,
    /// Connector to capture and interact with.
    pub(crate) output: String,
    /// Local display number for the selected rootful Xwayland instance.
    pub(crate) x_display: Option<u32>,
}

/// Avoid matching unrelated titles such as a browser tab about Dofus.
fn matches_game(app: &str, title: &str) -> bool {
    let app = app.to_ascii_lowercase();
    let title = title.trim().to_ascii_lowercase();
    let name = app.rsplit('/').next().unwrap_or_default();
    if matches!(
        name,
        "dofus" | "dofus.exe" | "dofus.x64" | "dofus.x86_64" | "dofus unity"
    ) || name.rsplit('.').next() == Some("dofus")
    {
        return true;
    }
    let generic = matches!(name, "" | "unity" | "wine" | "wine64" | "gamescope");
    generic && (title == "dofus" || title.ends_with(" - dofus") || title.contains(" - dofus 3."))
}

/// Rootful Xwayland exposes the whole X desktop as a single Niri window.
fn nested_display(window: &WindowInfo) -> Option<u32> {
    if window.app_id.as_deref() != Some("org.freedesktop.Xwayland") {
        return None;
    }
    window
        .title
        .as_deref()?
        .strip_prefix("Xwayland on :")?
        .parse()
        .ok()
}

/// Pin the manually selected window to its current workspace and connector.
/// The HDV must still be recognized before the scanner can send input.
fn select(
    niri: &str,
    output: &str,
    id: Option<u64>,
    focused: u64,
    windows: &[WindowInfo],
    workspaces: &Value,
) -> Result<Game> {
    if id.is_some_and(|wanted| wanted != focused) {
        return Err(Error::Input(
            "The focused window does not match --window-id".into(),
        ));
    }
    let window = windows
        .iter()
        .find(|window| window.id == focused)
        .ok_or_else(|| Error::Input("Focused window disappeared".into()))?;
    let x_display = nested_display(window);
    if x_display.is_none()
        && !matches_game(
            window.app_id.as_deref().unwrap_or_default(),
            window.title.as_deref().unwrap_or_default(),
        )
    {
        return Err(Error::Input(
            "Focus Dofus within five seconds of the prompt".into(),
        ));
    }
    let workspace = window
        .workspace_id
        .ok_or_else(|| Error::Input("No workspace for focused window".into()))?;
    let connector = workspaces
        .as_array()
        .and_then(|list| list.iter().find(|row| row["id"] == workspace))
        .and_then(|row| row["output"].as_str())
        .ok_or_else(|| Error::Input("No output for focused workspace".into()))?;
    if output != "auto" && connector != output {
        return Err(Error::Input(format!(
            "Dofus is on {connector}, expected {output}"
        )));
    }
    Ok(Game {
        niri: niri.to_owned(),
        id: focused,
        workspace,
        x_display,
        output: connector.to_owned(),
    })
}

impl Game {
    /// Check the exact window and workspace rather than the mutable title.
    fn focused(&self, value: &Value) -> bool {
        value["id"] == self.id && value["workspace_id"] == self.workspace
    }

    /// Called in the blocking pointer path. Never steal focus back during a scan.
    pub(crate) fn check(&self) -> Result<()> {
        let reply = Command::new(&self.niri)
            .args(["msg", "--json", "focused-window"])
            .output()?;
        ensure_success(&self.niri, reply.status, &reply.stderr)?;
        let value = serde_json::from_slice(&reply.stdout)
            .map_err(|error| Error::Input(format!("Invalid Niri focus response: {error}")))?;
        if !self.focused(&response_payload(value, "FocusedWindow")) {
            return Err(Error::Input(
                "Dofus lost focus or changed workspace. Scan stopped.".into(),
            ));
        }
        Ok(())
    }
}

/// Identify the initiating HDV pane independently of the shell's working directory.
fn terminal_id(window: &Value, output: &str) -> Option<u64> {
    let title = window["title"].as_str()?;
    let pane = title.trim();
    if window["app_id"] == "com.mitchellh.ghostty"
        && pane.contains(&format!("HDV · Prices → Enter → Dofus in 5s ({output})"))
    {
        return window["id"].as_u64();
    }
    None
}

/// Remember the active session before switching to the game, even if its title changes later.
pub(crate) async fn session_terminal(niri: &str, output: &str) -> Option<u64> {
    let current = capture::niri_json(niri, "focused-window").await.ok()?;
    let current = response_payload(current, "FocusedWindow");
    terminal_id(&current, output).or_else(|| {
        // Direct launches and changing Zellij titles still have a focused Ghostty owner.
        if current["app_id"] == "com.mitchellh.ghostty" && std::env::var_os("HDV_SESSION").is_some()
        {
            current["id"].as_u64()
        } else {
            None
        }
    })
}

/// Fall back to the unique named pane when the initial title was unavailable.
pub(crate) async fn restore(niri: &str, output: &str, initial: Option<u64>) -> Result<()> {
    let id = if let Some(id) = initial {
        id
    } else {
        let reply = response_payload(capture::niri_json(niri, "windows").await?, "Windows");
        let mut matches = reply
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| terminal_id(w, output));
        let Some(id) = matches.next() else {
            tracing::info!("No HDV Ghostty pane found for focus return");
            return Ok(());
        };
        if matches.next().is_some() {
            return Err(Error::Input("Multiple HDV terminals match".into()));
        }
        id
    };
    tracing::info!(window = id, "Returning focus to Ghostty");
    focus_window(niri, id).await?;
    for _ in 0..10 {
        let current = response_payload(
            capture::niri_json(niri, "focused-window").await?,
            "FocusedWindow",
        );
        if current["id"] == id {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(Error::Input(format!(
        "Niri did not confirm focus on window {id}"
    )))
}

/// Request focus for a specific live Niri window.
pub(crate) async fn focus_window(niri: &str, id: u64) -> Result<()> {
    let result = tokio::process::Command::new(niri)
        .args(["msg", "action", "focus-window", "--id", &id.to_string()])
        .output()
        .await?;
    ensure_success(niri, result.status, &result.stderr)
}

/// Give the user a full five seconds, then inspect focus without changing it.
#[allow(
    clippy::print_stderr,
    reason = "The switch prompt must stay visible at every log level"
)]
pub(crate) async fn wait_for_game(niri: &str, output: &str, id: Option<u64>) -> Result<Game> {
    let start = tokio::time::Instant::now();
    if std::env::var_os("HDV_PANEL").is_some() {
        for second in 0..5 {
            eprintln!("@hdv countdown {}", 5 - second);
            tokio::time::sleep_until(start + Duration::from_secs(second + 1)).await;
        }
        eprintln!("@hdv countdown 0");
    } else {
        eprintln!("Switch to Dofus now. Scanning starts in 5 seconds.");
        tokio::time::sleep_until(start + Duration::from_secs(5)).await;
    }
    let current = response_payload(
        capture::niri_json(niri, "focused-window").await?,
        "FocusedWindow",
    );
    let focused = current["id"]
        .as_u64()
        .ok_or_else(|| Error::Input("No focused window".into()))?;
    let windows = capture::windows(niri).await?;
    let spaces = response_payload(capture::niri_json(niri, "workspaces").await?, "Workspaces");
    let game = select(niri, output, id, focused, &windows, &spaces)?;
    game.check()?;
    Ok(game)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn terminal_uses_the_pane_title_and_live_window_id() {
        let mut window = json!({"id":3,"app_id":"com.mitchellh.ghostty",
            "title":"nix-config | HDV · Prices → Enter → Dofus in 5s (auto)"});
        assert_eq!(terminal_id(&window, "auto"), Some(3));
        window["id"] = json!(77);
        window["title"] = json!("elsewhere | HDV · Prices → Enter → Dofus in 5s (auto)");
        assert_eq!(terminal_id(&window, "auto"), Some(77));
        assert_eq!(terminal_id(&window, "DP-2"), None);
        window["title"] = json!("HDV · Prices → Enter → Dofus in 5s (DP-2)");
        assert_eq!(terminal_id(&window, "DP-2"), Some(77));
        window["app_id"] = json!("zen.static");
        assert_eq!(terminal_id(&window, "DP-2"), None);
        window["app_id"] = json!("com.mitchellh.ghostty");
        window["title"] = json!("nix-config | cargo");
        assert_eq!(terminal_id(&window, "auto"), None);
    }

    #[test]
    fn distinguishes_game_and_unrelated_windows() {
        assert!(matches_game("Dofus.x64", "Hugo"));
        assert!(matches_game("", "Hugo - Dofus 3.8"));
        assert!(!matches_game("firefox", "Hugo - Dofus"));
        assert!(!matches_game("Ankama Launcher", "Dofus"));
    }

    #[test]
    fn manually_focused_xwayland_supplies_display_and_output() -> Result<()> {
        let mut x = WindowInfo::default();
        x.id = 5;
        x.workspace_id = Some(3);
        x.app_id = Some("org.freedesktop.Xwayland".into());
        x.title = Some("Xwayland on :1".into());
        assert_eq!(nested_display(&x), Some(1));
        let windows = [x];
        let spaces = json!([{"id":3,"output":"eDP-1"}]);
        let selected = select("niri", "auto", None, 5, &windows, &spaces)?;
        assert_eq!(selected.output, "eDP-1");
        assert!(select("niri", "auto", Some(6), 5, &windows, &spaces).is_err());
        assert_eq!(selected.id, 5);
        assert_eq!(selected.x_display, Some(1));
        Ok(())
    }

    #[test]
    fn auto_output_and_window_pinning() -> Result<()> {
        let mut game = WindowInfo::default();
        game.id = 42;
        game.app_id = Some("Dofus".into());
        game.workspace_id = Some(8);
        let spaces = json!([{"id":8,"output":"eDP-1"}]);
        let windows = [game.clone()];
        let target = select("niri", "auto", None, 42, &windows, &spaces)?;
        assert_eq!(target.output, "eDP-1");
        assert!(target.focused(&json!({"id":42,"workspace_id":8})));
        assert!(!target.focused(&json!({"id":43,"workspace_id":8})));
        assert!(!target.focused(&Value::Null));
        assert!(select("niri", "DP-2", None, 42, &windows, &spaces).is_err());
        game.id = 43;
        let both = [windows[0].clone(), game];
        assert!(select("niri", "auto", None, 44, &both, &spaces).is_err());
        assert_eq!(select("niri", "auto", None, 43, &both, &spaces)?.id, 43);
        Ok(())
    }
}
