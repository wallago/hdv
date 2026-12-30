//! Launch the scan in a dedicated Zellij tab or session.

#[path = "hdv-session/panel.rs"]
mod panel;

use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

use clap::Parser;

/// Start before login. Wait for average prices, then press Enter to start the five-second switch.
#[derive(Parser, Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "Independent CLI switches for launch, cache, resume and scrolling"
)]
#[command(name = "hdv-session", version)]
struct Args {
    /// Output containing Dofus. Auto follows its Niri workspace.
    #[arg(default_value="auto",value_parser=connector)]
    output: String,
    /// Allow a recent cached table to unlock the Enter prompt without a new login.
    #[arg(long)]
    use_cache: bool,
    /// Select how the session is displayed.
    #[command(flatten)]
    display: DisplayOptions,
    /// Start immediately in this terminal without creating or attaching to Zellij.
    #[arg(long)]
    direct: bool,
    /// Skip confirmed charts from the last interrupted session on this machine.
    #[arg(long)]
    resume: bool,
    /// Start at the current results position instead of rewinding to the top.
    #[arg(long)]
    no_top: bool,
    /// Absolute sniffer path inherited from the launcher across Zellij sessions.
    #[arg(long, hide = true, requires = "direct")]
    sniffer: Option<PathBuf>,
    /// Optionally require a specific window when switching manually.
    #[arg(long)]
    window_id: Option<u64>,
}

/// Mutually exclusive alternatives to the default terminal panel.
#[derive(clap::Args, Debug)]
struct DisplayOptions {
    /// Print detailed scanner and sniffer logs instead of the live panel.
    #[arg(long, conflicts_with = "plain")]
    debug: bool,
    /// Use compact scrolling logs instead of terminal redraws.
    #[arg(long)]
    plain: bool,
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

/// Names of the running sessions. Zellij fails when there are none, and also lists dead ones.
fn live_sessions(zellij: &Path) -> io::Result<Vec<String>> {
    let list = Command::new(zellij)
        .args(["list-sessions", "--no-formatting"])
        .output()?;
    if !list.status.success() {
        return Ok(Vec::new());
    }
    Ok(String::from_utf8_lossy(&list.stdout)
        .lines()
        .filter(|line| !line.contains("(EXITED"))
        .filter_map(|line| line.split_once(" [Created "))
        .map(|(name, _)| name.to_owned())
        .collect())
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
        if self.use_cache {
            name.push_str("-cached");
        }
        if self.resume {
            name.push_str("-resume");
        }
        if self.no_top {
            name.push_str("-no-top");
        }
        if self.display.debug {
            name.push_str("-debug");
        }
        if self.display.plain {
            name.push_str("-plain");
        }
        name
    }

    /// Resolve the sniffer first so a local debug build cannot shadow a NixOS wrapper.
    fn sniffer_path(&self) -> io::Result<PathBuf> {
        if let Some(path) = &self.sniffer {
            return Ok(path.clone());
        }
        let wrapper = PathBuf::from("/run/wrappers/bin/hdv-sniffer");
        if wrapper.is_file() {
            return Ok(wrapper);
        }
        binary("hdv-sniffer")
    }

    /// The installed sniffer launches hdv-scan by name. Pin the launcher sibling first.
    fn run_here(&self, launcher: &Path) -> io::Result<Command> {
        let scanner = launcher.with_file_name("hdv-scan");
        if !scanner.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Missing hdv-scan next to hdv-session. Run cargo build -p hdv-scan --bins",
            ));
        }
        let dir = scanner
            .parent()
            .ok_or_else(|| io::Error::other("Missing scanner directory"))?;
        let path = env::var_os("PATH").unwrap_or_default();
        let paths = env::join_paths(std::iter::once(dir.to_owned()).chain(env::split_paths(&path)))
            .map_err(io::Error::other)?;
        let mut cmd = Command::new(self.sniffer_path()?);
        if self.display.debug {
            eprintln!("HDV scanner: {}", scanner.display());
        }
        cmd.env("PATH", paths).env("HDV_SESSION", "1").args([
            "--scan-output",
            &self.output,
            if self.display.debug { "-vv" } else { "-v" },
        ]);
        if let Some(id) = self.window_id {
            cmd.args(["--window-id", &id.to_string()]);
        }
        if self.no_top {
            cmd.arg("--no-top");
        }
        cmd.env("HDV_USE_CACHE", if self.use_cache { "1" } else { "0" });
        cmd.env("HDV_RESUME", if self.resume { "1" } else { "0" });
        Ok(cmd)
    }

    /// Start listening immediately. The sniffer prompts after detecting averages.
    fn layout(&self, launcher: &str, sniffer: &str) -> String {
        let window = self
            .window_id
            .map_or_else(String::new, |id| format!(r#" "--window-id" "{id}""#));
        let cache = if self.use_cache {
            r#" "--use-cache""#
        } else {
            ""
        };
        let resume = if self.resume { r#" "--resume""# } else { "" };
        let no_top = if self.no_top { r#" "--no-top""# } else { "" };
        let debug = if self.display.debug {
            r#" "--debug""#
        } else {
            ""
        };
        let plain = if self.display.plain {
            r#" "--plain""#
        } else {
            ""
        };
        let output = &self.output;
        format!(
            r#"layout {{
    pane name="HDV · Prices → Enter → Dofus in 5s ({output})" command={launcher:?} focus=true {{
        args "--direct" "--sniffer" {sniffer:?} "{output}"{window}{resume}{no_top}{debug}{plain}{cache}
    }}
}}
"#
        )
    }

    /// Avoid nesting Zellij when launched from an existing pane.
    fn launch(&self) -> io::Result<Command> {
        let launcher = env::current_exe()?;
        if self.direct {
            return self.run_here(&launcher);
        }
        let program = binary("zellij")?;
        let live = live_sessions(&program)?;
        let mut zellij = Command::new(program);
        // A shell can outlive its session and keep the variables that name it.
        let inside = env::var_os("ZELLIJ").is_some()
            && env::var("ZELLIJ_SESSION_NAME").is_ok_and(|name| live.contains(&name));
        // Installed builds have distinct Nix paths. Never reattach to another build's pane.
        let mut build = DefaultHasher::new();
        launcher.hash(&mut build);
        let name = format!("{}-{:x}", self.session(), build.finish());
        if !inside && live.contains(&name) {
            zellij.args(["attach", &name]);
            return Ok(zellij);
        }
        let sniffer = self.sniffer_path()?;
        let dir = dirs::runtime_dir()
            .or_else(dirs::cache_dir)
            .ok_or_else(|| io::Error::other("Missing runtime directory"))?
            .join("hdv");
        fs::create_dir_all(&dir)?;
        let file = dir.join(format!("{name}.kdl"));
        fs::write(
            &file,
            self.layout(&launcher.to_string_lossy(), &sniffer.to_string_lossy()),
        )?;
        if inside {
            zellij.args(["action", "new-tab", "--name", "HDV", "--layout"]);
        } else {
            // With --session, --layout only adds a tab to a session that already exists.
            zellij.args(["--session", &name, "--new-session-with-layout"]);
        }
        zellij.arg(file);
        Ok(zellij)
    }
}

/// Pass terminal control to Zellij.
fn main() -> io::Result<ExitCode> {
    let args = Args::parse();
    let mut command = args.launch()?;
    if args.direct
        && !args.display.debug
        && !args.display.plain
        && io::stderr().is_terminal()
        && env::var("TERM").as_deref() != Ok("dumb")
    {
        return tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(panel::run(command));
    }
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
    fn log_modes_survive_zellij() -> Result<(), clap::Error> {
        for mode in ["--debug", "--plain"] {
            let args = Args::try_parse_from(["hdv-session", mode])?;
            assert!(args.layout("launcher", "sniffer").contains(mode));
            assert_ne!(args.session(), "hdv");
        }
        Ok(())
    }

    #[test]
    fn laptop_starts_capture_immediately() -> Result<(), clap::Error> {
        let args = Args::try_parse_from(["hdv-session"])?;
        assert_eq!(args.session(), "hdv");
        let text = args.layout("/bin/hdv-session", "/run/wrappers/bin/hdv-sniffer");
        assert!(!text.contains("start_suspended"));
        assert!(!text.contains("--use-cache"));
        let cached = Args::try_parse_from(["hdv-session", "--use-cache"])?;
        assert_ne!(cached.session(), args.session());
        assert!(
            cached
                .layout("/bin/hdv-session", "/bin/hdv-sniffer")
                .contains("--use-cache")
        );
        assert!(
            text.contains(r#"args "--direct" "--sniffer" "/run/wrappers/bin/hdv-sniffer" "auto""#)
        );
        Ok(())
    }
    #[test]
    fn direct_command_prefers_sibling_and_keeps_wrapper() -> io::Result<()> {
        let args = Args::try_parse_from([
            "hdv-session",
            "--direct",
            "--sniffer",
            "/run/wrappers/bin/hdv-sniffer",
            "--window-id",
            "5",
        ])
        .map_err(io::Error::other)?;
        let dir = env::temp_dir().join(format!("hdv-launch-{}", std::process::id()));
        fs::create_dir(&dir)?;
        fs::write(dir.join("hdv-scan"), [])?;
        let command = args.run_here(&dir.join("hdv-session"))?;
        let current = Args {
            no_top: true,
            ..args
        }
        .run_here(&dir.join("hdv-session"))?;
        let expected = [
            "--scan-output",
            "auto",
            "-v",
            "--window-id",
            "5",
            "--no-top",
        ];
        assert!(current.get_args().eq(expected));
        fs::remove_file(dir.join("hdv-scan"))?;
        fs::remove_dir(&dir)?;
        assert_eq!(command.get_program(), "/run/wrappers/bin/hdv-sniffer");
        let path = command
            .get_envs()
            .find(|(k, _)| *k == "PATH")
            .and_then(|(_, v)| v)
            .ok_or_else(|| io::Error::other("missing PATH"))?;
        assert_eq!(env::split_paths(path).next(), Some(dir));
        assert!(
            command
                .get_args()
                .eq(["--scan-output", "auto", "-v", "--window-id", "5"])
        );
        Ok(())
    }

    #[test]
    fn no_top_is_preserved_in_the_zellij_layout() -> Result<(), clap::Error> {
        let args = Args::try_parse_from(["hdv-session", "--no-top", "--resume"])?;
        assert_eq!(args.session(), "hdv-resume-no-top");
        let text = args.layout("launcher", "sniffer");
        assert!(text.contains(r#""--resume" "--no-top""#));
        let default = Args::try_parse_from(["hdv-session"])?;
        assert!(!default.layout("launcher", "sniffer").contains("--no-top"));
        Ok(())
    }

    #[test]
    fn resume_uses_a_separate_pane() -> Result<(), clap::Error> {
        let args = Args::try_parse_from(["hdv-session", "--resume"])?;
        assert_eq!(args.session(), "hdv-resume");
        assert!(args.layout("launcher", "sniffer").contains(r#""--resume""#));
        Ok(())
    }

    #[test]
    fn explicit_target_and_layout_validation() -> Result<(), clap::Error> {
        let args = Args::try_parse_from(["hdv-session", "DP-2", "--window-id", "23"])?;
        assert_eq!(args.session(), "hdv-DP-2-23");
        assert!(
            args.layout("/bin/hdv-session", "/bin/hdv-sniffer")
                .contains(r#""DP-2" "--window-id" "23""#)
        );
        assert!(Args::try_parse_from(["hdv-session", "bad\"output"]).is_err());
        Ok(())
    }
}
