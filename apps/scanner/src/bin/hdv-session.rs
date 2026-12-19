//! Launch the scan in a dedicated Zellij tab or session.

use std::{
    env, fs, io,
    path::PathBuf,
    process::{Command, ExitCode},
};

use clap::Parser;

/// Open the HDV session. Press Enter when the game is ready.
#[derive(Parser, Debug)]
#[command(name = "hdv-session", version)]
struct Args {
    /// Output containing Dofus. Auto follows its Niri workspace.
    #[arg(default_value="auto",value_parser=connector)]
    output: String,
    /// Select a Niri window from hdv-scan --list-windows.
    #[arg(long)]
    window_id: Option<u64>,
}

/// Limit connector names to safe layout and filename characters.
fn connector(value: &str) -> Result<String, String> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return Err("Invalid output name".into());
    }
    Ok(value.to_owned())
}

/// Use the absolute path visible in the caller, including the NixOS capability wrapper.
fn binary(name: &str) -> io::Result<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .map(|p| p.join(name))
        .find(|p| p.is_absolute() && p.is_file())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("Missing {name} on PATH")))
}

impl Args {
    /// Reattach only to a session with the same target.
    fn session(&self) -> String {
        let mut name = if self.output == "auto" {
            "hdv".to_owned()
        } else {
            format!("hdv-{}", self.output)
        };
        if let Some(id) = self.window_id {
            name.push('-');
            name.push_str(&id.to_string());
        }
        name
    }

    /// Keep the pane suspended until the user is ready to give Dofus focus.
    fn layout(&self, sniffer: &str) -> String {
        let window = self
            .window_id
            .map_or_else(String::new, |id| format!(r#" "--window-id" "{id}""#));
        let output = &self.output;
        format!(
            r#"layout {{
    pane name="HDV · Enter to focus Dofus and scan ({output})" command={sniffer:?} start_suspended=true focus=true {{
        args "--scan-output" "{output}"{window} "-v"
    }}
}}
"#
        )
    }

    /// Avoid nesting Zellij when launched from an existing pane.
    fn launch(&self) -> io::Result<Command> {
        let mut zellij = Command::new(binary("zellij")?);
        let inside = env::var_os("ZELLIJ").is_some();
        let name = self.session();
        if !inside {
            let list = Command::new(zellij.get_program())
                .args(["list-sessions", "--short", "--no-formatting"])
                .output()?;
            if list.status.success()
                && String::from_utf8_lossy(&list.stdout)
                    .lines()
                    .any(|s| s == name)
            {
                zellij.args(["attach", &name]);
                return Ok(zellij);
            }
        }
        let sniffer = binary("hdv-sniffer")?;
        binary("hdv-scan")?;
        let dir = dirs::runtime_dir()
            .or_else(dirs::cache_dir)
            .ok_or_else(|| io::Error::other("Missing runtime directory"))?
            .join("hdv");
        fs::create_dir_all(&dir)?;
        let file = dir.join(format!("{name}.kdl"));
        fs::write(&file, self.layout(&sniffer.to_string_lossy()))?;
        if inside {
            zellij.args(["action", "new-tab", "--name", "HDV"]);
        } else {
            zellij.args(["--session", &name]);
        }
        zellij.arg("--layout").arg(file);
        Ok(zellij)
    }
}

/// Pass terminal control to Zellij.
fn main() -> io::Result<ExitCode> {
    let mut command = Args::parse().launch()?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(not(unix))]
    Ok(if command.status()?.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn laptop_uses_auto_and_waits_for_enter() -> Result<(), clap::Error> {
        let args = Args::try_parse_from(["hdv-session"])?;
        assert_eq!(args.session(), "hdv");
        let text = args.layout("/run/wrappers/bin/hdv-sniffer");
        assert!(text.contains("start_suspended=true"));
        assert!(text.contains(r#"args "--scan-output" "auto" "-v""#));
        Ok(())
    }
    #[test]
    fn explicit_target_and_layout_validation() -> Result<(), clap::Error> {
        let args = Args::try_parse_from(["hdv-session", "DP-2", "--window-id", "23"])?;
        assert_eq!(args.session(), "hdv-DP-2-23");
        assert!(
            args.layout("/bin/hdv-sniffer")
                .contains(r#""DP-2" "--window-id" "23""#)
        );
        assert!(Args::try_parse_from(["hdv-session", "bad\"output"]).is_err());
        Ok(())
    }
}
