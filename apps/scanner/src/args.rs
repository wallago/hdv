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
    /// Read an existing screenshot instead of capturing the desktop.
    #[arg(
        short,
        long,
        value_name = "IMAGE",
        conflicts_with = "capture",
        group = "scan_input"
    )]
    pub image: Option<PathBuf>,
    /// Capture the desktop with `grim` before running OCR.
    #[arg(long, group = "scan_input")]
    pub capture: bool,
    /// Capture only the named output (for example DP-1 or HDMI-A-1).
    #[arg(long, value_name = "OUTPUT", requires = "capture", conflicts_with = "window")]
    pub output: Option<String>,
    /// Capture a visible Niri window whose title or `app_id` contains this value.
    #[arg(long, value_name = "MATCH", requires = "capture", conflicts_with = "output")]
    pub window: Option<String>,
    /// List connected Niri outputs and their logical geometry.
    #[arg(long, conflicts_with_all = ["capture", "image", "list_windows"])]
    pub list_outputs: bool,
    /// List Niri windows with their IDs, titles, and app IDs.
    #[arg(long, conflicts_with_all = ["capture", "image", "list_outputs"])]
    pub list_windows: bool,
    /// Locate the Hôtel de vente title in a capture or existing screenshot.
    #[arg(
        long,
        requires = "scan_input",
        conflicts_with_all = ["list_outputs", "list_windows"]
    )]
    pub detect_hdv: bool,
    /// Recognise the categories visible in one HDV screenshot.
    #[arg(
        long,
        requires = "scan_input",
        conflicts_with_all = ["detect_hdv", "list_outputs", "list_windows"]
    )]
    pub list_categories: bool,
    /// Destination for a screenshot captured with --capture.
    #[arg(long, value_name = "PATH", default_value = "hdv-scan.png")]
    pub screenshot: PathBuf,
    /// Save the captured screenshot to this path.
    #[arg(long, value_name = "PATH", requires = "capture", conflicts_with = "screenshot")]
    pub save_image: Option<PathBuf>,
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
        assert!(!args.capture);
        assert!(args.image.is_none());
        assert_eq!(args.screenshot, PathBuf::from("hdv-scan.png"));
        assert_eq!(args.capture_tool, "grim");
        assert_eq!(args.niri_tool, "niri");
        assert_eq!(args.ocr_tool, "tesseract");
        assert_eq!(args.language, "fra+eng");
        Ok(())
    }

    #[test]
    fn accepts_an_existing_image() -> Result<(), clap::Error> {
        let args = Args::try_parse_from([BIN, "--image", "market.png", "--json"])?;
        assert_eq!(args.image, Some(PathBuf::from("market.png")));
        assert!(args.json);
        Ok(())
    }

    #[test]
    fn accepts_output_capture() -> Result<(), clap::Error> {
        let args = Args::try_parse_from([BIN, "--capture", "--output", "DP-1"])?;
        assert_eq!(args.output.as_deref(), Some("DP-1"));
        Ok(())
    }

    #[test]
    fn accepts_window_capture() -> Result<(), clap::Error> {
        let args = Args::try_parse_from([BIN, "--capture", "--window", "dofus"])?;
        assert_eq!(args.window.as_deref(), Some("dofus"));
        Ok(())
    }

    #[test]
    fn rejects_capture_and_image_together() {
        assert!(Args::try_parse_from([BIN, "--capture", "--image", "market.png"]).is_err());
    }

    #[test]
    fn rejects_output_without_capture() {
        assert!(Args::try_parse_from([BIN, "--output", "DP-1"]).is_err());
    }

    #[test]
    fn rejects_window_and_output_together() {
        assert!(
            Args::try_parse_from([BIN, "--capture", "--output", "DP-1", "--window", "dofus"])
                .is_err()
        );
    }
}
