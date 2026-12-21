//! Config file setup.

use std::path::Path;

use serde::Deserialize;

use crate::prelude::*;

/// Configuration loaded from config.toml.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Config {
    /// Time to settle over an item before pressing.
    pub(crate) item_settle_ms: u64,
    /// Time to settle over a chart control before pressing.
    pub(crate) chart_settle_ms: u64,
    /// How long Xwayland holds the left button.
    pub(crate) hold_ms: u64,
    /// Time before observing item or chart changes.
    pub(crate) refresh_ms: u64,
    /// Wheel notches per results page.
    pub(crate) scroll_steps: u8,
    /// Wheel notches toward the top of the results.
    pub(crate) rewind_steps: u8,
    /// Wheel notches per category sidebar scroll.
    pub(crate) category_steps: u8,
    /// Time after scrolling before reading the page.
    pub(crate) scroll_wait_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            item_settle_ms: 80,
            chart_settle_ms: 40,
            hold_ms: 80,
            refresh_ms: 80,
            scroll_steps: 8,
            rewind_steps: 12,
            category_steps: 12,
            scroll_wait_ms: 180,
        }
    }
}

impl Config {
    /// Loads an explicit config file, or the user's XDG config if present.
    ///
    /// # Errors
    ///
    /// Returns an error if a config file is found but cannot be read or parsed.
    pub(crate) fn load(cli_path: Option<&Path>) -> Result<Self> {
        if let Some(path) = cli_path {
            return Self::from_file(path);
        }
        match dirs::config_dir()
            .map(|dir| dir.join(format!("{}/config.toml", env!("CARGO_PKG_NAME"))))
        {
            Some(path) if path.exists() => Self::from_file(&path),
            _ => Ok(Self::default()),
        }
    }

    /// Reads and parses a config file.
    ///
    /// # Errors
    ///
    /// Returns an error if the file cannot be read or parsed.
    pub(crate) fn from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .map_err(|error| Error::Config(format!("{}: {error}", path.display())))?;
        Self::parse(&raw).map_err(|error| Error::Config(format!("{}: {error}", path.display())))
    }

    /// Reject unusable timings and wheel distances before taking focus.
    fn parse(raw: &str) -> std::result::Result<Self, String> {
        let config: Self = toml::from_str(raw).map_err(|e| e.to_string())?;
        for (name, value) in [
            ("item_settle_ms", config.item_settle_ms),
            ("chart_settle_ms", config.chart_settle_ms),
            ("hold_ms", config.hold_ms),
            ("refresh_ms", config.refresh_ms),
            ("scroll_wait_ms", config.scroll_wait_ms),
        ] {
            if !(1..=5000).contains(&value) {
                return Err(format!("{name} must be 1..=5000 ms"));
            }
        }
        for (name, value) in [
            ("scroll_steps", config.scroll_steps),
            ("rewind_steps", config.rewind_steps),
            ("category_steps", config.category_steps),
        ] {
            if !(1..=24).contains(&value) {
                return Err(format!("{name} must be 1..=24 wheel steps"));
            }
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_config_is_valid() -> Result<()> {
        let path = std::env::temp_dir().join(format!(
            "{}-{}-config.toml",
            env!("CARGO_PKG_NAME"),
            std::process::id()
        ));
        std::fs::write(&path, "")?;
        Config::from_file(&path)?;
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn example_matches_defaults_and_partial_overrides_work() -> std::result::Result<(), String> {
        assert_eq!(
            Config::parse(include_str!("../../config.example.toml"))?,
            Config::default()
        );
        let custom = Config::parse("hold_ms=500\nscroll_steps=6\nscroll_wait_ms=300")?;
        assert_eq!(
            (custom.hold_ms, custom.scroll_steps, custom.scroll_wait_ms),
            (500, 6, 300)
        );
        assert_eq!(custom.chart_settle_ms, 40);
        for invalid in [
            "scroll_steps=0",
            "rewind_steps=25",
            "category_steps=-1",
            "hold_ms=0",
            "scroll_wait_ms=5001",
        ] {
            assert!(Config::parse(invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn unknown_config_keys_are_rejected() {
        assert!(toml::from_str::<Config>("unknown = true").is_err());
    }
}
