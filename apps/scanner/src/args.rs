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
pub struct Args {
    /// Increase logging verbosity (-v, -vv, -vvv).
    #[arg(short, long, action = clap::ArgAction::Count)]
    pub verbose: u8,
    /// Path to the application config file (TOML).
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,
    /// Scan the live HDV category panel on the named Wayland output.
    #[arg(long, value_name = "OUTPUT", conflicts_with_all = ["list_outputs", "list_windows"])]
    pub output: Option<String>,
    /// Open and close available charts for the visible HDV items.
    #[arg(long, requires = "output")]
    pub scan_items: bool,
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
    /// Emit recognised text and word coordinates as JSON.
    #[arg(long)]
    pub json: bool,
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
    fn accepts_a_live_output() -> Result<(), clap::Error> {
        let args = Args::try_parse_from([BIN, "--output", "DP-2", "--json"])?;
        assert_eq!(args.output.as_deref(), Some("DP-2"));
        assert!(args.json);
        Ok(())
    }

    #[test]
    fn rejects_live_scan_and_output_listing_together() {
        assert!(Args::try_parse_from([BIN, "--output", "DP-2", "--list-outputs"]).is_err());
    }
}
