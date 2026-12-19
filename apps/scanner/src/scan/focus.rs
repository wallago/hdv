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

/// Resolve the workspace to its connector before focusing, including hidden workspaces.
fn select(
    niri: &str,
    output: &str,
    id: Option<u64>,
    windows: &[WindowInfo],
    workspaces: &Value,
) -> Result<Game> {
    let mut candidates = windows.iter().filter_map(|window| {
        if !id.map_or_else(
            || {
                matches_game(
                    window.app_id.as_deref().unwrap_or_default(),
                    window.title.as_deref().unwrap_or_default(),
                )
            },
            |wanted| window.id == wanted,
        ) {
            return None;
        }
        let workspace = window.workspace_id?;
        let connector = workspaces
            .as_array()?
            .iter()
            .find(|row| row["id"] == workspace)?["output"]
            .as_str()?;
        if output != "auto" && connector != output {
            return None;
        }
        Some(Game {
            niri: niri.to_owned(),
            id: window.id,
            workspace,
            output: connector.to_owned(),
        })
    });
    let selected = candidates.next().ok_or_else(|| Error::Input(format!(
        "No matching Dofus window on {output}. Check hdv-scan --list-windows and pass --window-id ID."
    )))?;
    if candidates.next().is_some() {
        return Err(Error::Input(
            "Several Dofus windows match. Use hdv-scan --list-windows and pass --window-id ID."
                .into(),
        ));
    }
    Ok(selected)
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

/// Focus once, wait for the switch animation and confirm before the first screenshot.
pub(crate) async fn activate(niri: &str, output: &str, id: Option<u64>) -> Result<Game> {
    let windows = capture::windows(niri).await?;
    let spaces = response_payload(capture::niri_json(niri, "workspaces").await?, "Workspaces");
    let game = select(niri, output, id, &windows, &spaces)?;
    tracing::info!(window = game.id, output = %game.output, "Focusing Dofus");
    let result = tokio::process::Command::new(niri)
        .args([
            "msg",
            "action",
            "focus-window",
            "--id",
            &game.id.to_string(),
        ])
        .output()
        .await?;
    ensure_success(niri, result.status, &result.stderr)?;
    for _ in 0..20 {
        let current = response_payload(
            capture::niri_json(niri, "focused-window").await?,
            "FocusedWindow",
        );
        if game.focused(&current) {
            tokio::time::sleep(Duration::from_millis(450)).await;
            game.check()?;
            return Ok(game);
        }
        tokio::time::sleep(Duration::from_millis(75)).await;
    }
    Err(Error::Input(
        "Niri did not focus Dofus. Scan cancelled.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn distinguishes_game_and_unrelated_windows() {
        assert!(matches_game("Dofus.x64", "Hugo"));
        assert!(matches_game("", "Hugo - Dofus 3.8"));
        assert!(!matches_game("firefox", "Hugo - Dofus"));
        assert!(!matches_game("Ankama Launcher", "Dofus"));
    }

    #[test]
    fn auto_output_and_window_pinning() -> Result<()> {
        let mut game = WindowInfo::default();
        game.id = 42;
        game.app_id = Some("Dofus".into());
        game.workspace_id = Some(8);
        let spaces = json!([{"id":8,"output":"eDP-1"}]);
        let windows = [game.clone()];
        let target = select("niri", "auto", None, &windows, &spaces)?;
        assert_eq!(target.output, "eDP-1");
        assert!(target.focused(&json!({"id":42,"workspace_id":8})));
        assert!(!target.focused(&json!({"id":43,"workspace_id":8})));
        assert!(!target.focused(&Value::Null));
        assert!(select("niri", "DP-2", None, &windows, &spaces).is_err());
        game.id = 43;
        let both = [windows[0].clone(), game];
        assert!(select("niri", "auto", None, &both, &spaces).is_err());
        assert_eq!(select("niri", "auto", Some(43), &both, &spaces)?.id, 43);
        Ok(())
    }
}
