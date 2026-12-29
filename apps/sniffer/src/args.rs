//! Command-line arguments parser.

use clap::Parser;
use tracing::Level;

/// Argument parser powered by [`clap`].
#[derive(Clone, Debug, Default, Parser)]
#[clap(
    version,
    name = "hdv-sniffer",
    author = clap::crate_authors!("\n"),
    about,
    rename_all_env = "screaming-snake",
    help_template = "\
{before-help}hdv-sniffer {version}
{author-with-newline}{about-with-newline}
{usage-heading}
  {usage}

{all-args}{after-help}
",
)]
pub struct Args {
    /// Increase logging verbosity (-v, -vv, -vvv)
    #[arg(short, long, action = clap::ArgAction::Count)]
    pub verbose: u8,

    /// Path to the application config file (TOML).
    #[arg(long, value_name = "PATH")]
    pub config: Option<std::path::PathBuf>,

    /// Network interface to listen on (overrides `[capture] interface`).
    #[arg(short, long, value_name = "NAME")]
    pub interface: Option<String>,

    /// TCP port of the game server (overrides `[capture] port`).
    #[arg(short, long, value_name = "PORT")]
    pub port: Option<u16>,

    /// Replay a pcap file (e.g. from tcpdump -w) instead of listening live.
    #[arg(short, long, value_name = "PCAP")]
    pub read: Option<std::path::PathBuf>,

    /// Flag every message holding this number, like a price seen in game.
    /// Repeat it to look for several.
    #[arg(short, long, value_name = "NUMBER")]
    pub find: Vec<u64>,

    /// Niri window ID passed to the scanner when several game windows are open.
    #[arg(long, requires = "scan_output")]
    pub window_id: Option<u64>,

    /// Capture an item scan and sync price waves while scanning.
    #[arg(long, conflicts_with = "read")]
    pub scan_output: Option<String>,

    /// Start a scan from the current scroll position instead of the top.
    #[arg(long, requires = "scan_output")]
    pub no_top: bool,

    /// Check one item against Astrub without running a scan.
    #[arg(long, conflicts_with_all = ["read", "scan_output"])]
    pub verify: Option<u32>,

    /// Record a manual, unverified observation: ITEM LOT TOTAL.
    #[arg(long, num_args = 3, conflicts_with_all = ["read", "scan_output", "verify"])]
    pub manual: Vec<u64>,

    /// Save every item's average HDV price to this CSV file, when the game
    /// receives them (on opening the HDV).
    #[arg(short, long, value_name = "FILE")]
    pub averages: Option<std::path::PathBuf>,
}

impl Args {
    /// Maps `-v` repetitions to the most verbose [`Level`] to log.
    #[must_use]
    pub fn log_level(&self) -> Level {
        match self.verbose {
            0 => Level::WARN, // default: warnings + errors only
            1 => Level::INFO,
            2 => Level::DEBUG,
            _ => Level::TRACE, // -vvv and beyond
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use clap::CommandFactory;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// `argv[0]`; any name does, a fixed one keeps rustfmt's layout stable.
    const BIN: &str = "app";

    #[test]
    fn test_args() {
        Args::command().debug_assert();
    }

    #[test]
    fn defaults_without_flags() -> Result<(), clap::Error> {
        let args = Args::try_parse_from([BIN])?;
        assert_eq!(args.verbose, 0);
        assert_eq!(args.config, None);
        assert_eq!(args.interface, None);
        assert_eq!(args.port, None);
        assert_eq!(args.read, None);
        assert_eq!(args.find, Vec::<u64>::new());
        Ok(())
    }

    #[test]
    fn parses_capture_flags() -> Result<(), clap::Error> {
        let args = Args::try_parse_from([
            BIN, "-i", "eth0", "-p", "443", "--read", "hdv.pcap", "-f", "12345", "-f", "99",
        ])?;
        assert_eq!(args.interface.as_deref(), Some("eth0"));
        assert_eq!(args.port, Some(443));
        assert_eq!(args.read.as_deref(), Some(Path::new("hdv.pcap")));
        assert_eq!(args.find, vec![12345, 99]);
        Ok(())
    }

    #[test]
    fn parses_config_path() -> Result<(), clap::Error> {
        let args = Args::try_parse_from([BIN, "--config", "app.toml"])?;
        assert_eq!(args.config.as_deref(), Some(Path::new("app.toml")));
        Ok(())
    }

    #[test]
    fn no_top_requires_a_scan_session() -> Result<(), clap::Error> {
        assert!(Args::try_parse_from([BIN, "--no-top"]).is_err());
        assert!(Args::try_parse_from([BIN, "--scan-output", "auto", "--no-top"])?.no_top);
        assert!(!Args::try_parse_from([BIN, "--scan-output", "auto"])?.no_top);
        Ok(())
    }

    #[test]
    fn rejects_unknown_flag() {
        assert!(Args::try_parse_from([BIN, "--nope"]).is_err());
    }

    #[rstest]
    #[case::default(&[], Level::WARN)]
    #[case::v(&["-v"], Level::INFO)]
    #[case::vv(&["-vv"], Level::DEBUG)]
    #[case::vvv(&["-vvv"], Level::TRACE)]
    #[case::beyond(&["-v", "-v", "-v", "--verbose"], Level::TRACE)]
    fn verbosity_sets_log_level(
        #[case] flags: &[&str],
        #[case] level: Level,
    ) -> Result<(), clap::Error> {
        let args = Args::try_parse_from(std::iter::once(BIN).chain(flags.iter().copied()))?;
        assert_eq!(args.log_level(), level);
        Ok(())
    }
}
