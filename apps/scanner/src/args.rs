//! Command-line arguments parser.

use std::path::PathBuf;

use clap::Parser;
use tracing::Level;

/// Argument parser powered by `clap`.
#[derive(Clone, Debug, Default, Parser)]
#[clap(
    version,
    author = clap::crate_authors!("\n"),
    about,
    rename_all_env = "screaming-snake",
)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "Each switch represents a separate clap flag with explicit conflicts"
)]
pub struct Args {
    /// Increase logging verbosity (-v, -vv, -vvv).
    #[arg(short, long, action = clap::ArgAction::Count)]
    pub verbose: u8,
    /// Path to the application config file (TOML).
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,
    /// Choose a specific Niri window (see --list-windows).
    #[arg(long, requires = "output")]
    pub window_id: Option<u64>,
    /// Wait up to 15 seconds for manual focus and leave focus under user control.
    #[arg(long, requires = "output")]
    pub manual_focus: bool,
    /// Named Wayland output, or auto for the Dofus workspace.
    #[arg(
        long,
        value_name = "OUTPUT",
        requires = "scan_mode",
        conflicts_with_all = ["list_outputs", "list_windows"]
    )]
    pub output: Option<String>,
    /// Scan item results and visit available price charts.
    #[arg(long = "scan-item", requires = "output", group = "scan_mode")]
    pub scan_items: bool,
    /// Left-click two distinct visible items once each and stop before charts.
    #[arg(long, requires = "scan_items", conflicts_with_all = ["top", "check_categories"])]
    pub probe_item: bool,
    /// Correct Wayland movement using Xwayland cursor readings, then click with wlrctl.
    #[arg(long, requires = "scan_items", conflicts_with_all = ["x11_click", "check_categories"])]
    pub x11_move: bool,
    /// Use xdotool for item clicks inside rootful Xwayland instead of wlrctl.
    #[arg(long, requires = "scan_items", conflicts_with = "check_categories")]
    pub x11_click: bool,
    /// Legacy option. Item rows always receive one left-click.
    #[arg(long, requires = "scan_items", hide = true)]
    pub single_click: bool,
    /// Check resource categories in the live HDV sidebar.
    #[arg(long, requires = "output", group = "scan_mode")]
    pub check_categories: bool,
    /// Scroll the selected list to the top before scanning.
    #[arg(long, requires_all = ["output", "scan_mode"])]
    pub top: bool,
    /// List connected Niri outputs and their logical geometry.
    #[arg(long, conflicts_with = "list_windows")]
    pub list_outputs: bool,
    /// List Niri windows with their IDs, titles, and app IDs.
    #[arg(long)]
    pub list_windows: bool,
    /// Executable used to capture a Wayland screenshot.
    #[arg(long, default_value = "grim")]
    pub capture_tool: String,
    /// Executable used to query Niri's IPC.
    #[arg(long, default_value = "niri")]
    pub niri_tool: String,
    /// Executable used for OCR.
    #[arg(long, default_value = "tesseract")]
    pub ocr_tool: String,
    /// Tesseract language model(s), for example fra+eng.
    #[arg(long, default_value = "fra+eng")]
    pub language: String,
}

impl Args {
    /// Maps -v repetitions to the most verbose tracing level.
    #[must_use]
    pub fn log_level(&self) -> Level {
        match self.verbose {
            0 => Level::WARN,
            1 => Level::INFO,
            2 => Level::DEBUG,
            _ => Level::TRACE,
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use pretty_assertions::assert_eq;

    use super::*;

    const BIN: &str = "hdv-scan";

    #[test]
    fn command_definition_is_valid() {
        Args::command().debug_assert();
    }

    #[test]
    fn defaults_to_no_desktop_interaction() -> Result<(), clap::Error> {
        let args = Args::try_parse_from([BIN])?;
        assert!(args.output.is_none());
        assert_eq!(args.capture_tool, "grim");
        assert_eq!(args.niri_tool, "niri");
        assert_eq!(args.ocr_tool, "tesseract");
        assert_eq!(args.language, "fra+eng");
        Ok(())
    }

    #[test]
    fn probe_is_limited_to_item_scans_without_rewinding() {
        let parse = |mode| Args::try_parse_from([BIN, "--output", "auto", mode, "--probe-item"]);
        assert!(parse("--scan-item").is_ok());
        assert!(parse("--check-categories").is_err());
        assert!(
            Args::try_parse_from([
                BIN,
                "--output",
                "auto",
                "--scan-item",
                "--probe-item",
                "--top"
            ])
            .is_err()
        );
    }

    #[test]
    fn x11_movement_is_independent_of_x11_clicks() -> Result<(), clap::Error> {
        let args = [BIN, "--output", "auto", "--scan-item", "--x11-move"];
        let parsed = Args::try_parse_from(args)?;
        assert!(parsed.x11_move && !parsed.x11_click);
        assert!(Args::try_parse_from(args.into_iter().chain(["--x11-click"])).is_err());
        Ok(())
    }

    #[test]
    fn accepts_explicit_live_modes() -> Result<(), clap::Error> {
        let args = Args::try_parse_from([BIN, "--output", "DP-2", "--scan-item"])?;
        assert_eq!(args.output.as_deref(), Some("DP-2"));
        assert!(args.scan_items);
        assert!(!args.top);
        assert!(!args.x11_click);
        assert!(!args.probe_item);

        let args = Args::try_parse_from([BIN, "--output", "DP-2", "--check-categories", "--top"])?;
        assert!(args.check_categories);
        assert!(args.top);
        Ok(())
    }

    #[test]
    fn rejects_live_scan_and_output_listing_together() {
        assert!(
            Args::try_parse_from([BIN, "--output", "DP-2", "--scan-item", "--list-outputs",])
                .is_err()
        );
    }
}
