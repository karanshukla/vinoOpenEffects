//! GUI-only settings in `~/.config/vinoopeneffects/gui.toml`, apart from the
//! daemon's state. A failed load gives defaults; a failed save is logged.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GuiConfig {
    /// When true, closing the window leaves the daemon running. When false
    /// (and boot-autostart is off), closing the window stops the daemon.
    pub keep_running_in_background: bool,
    /// Last window width in logical points, persisted across launches.
    pub window_width: Option<f32>,
    /// Last window height in logical points, persisted across launches.
    pub window_height: Option<f32>,
}

impl GuiConfig {
    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("vinoopeneffects/gui.toml"))
    }

    pub fn load_or_default() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|err| {
                tracing::warn!(%err, "failed to parse gui.toml, using defaults");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            tracing::warn!("no config dir; cannot save gui.toml");
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match toml::to_string_pretty(self) {
            Ok(text) => {
                if let Err(err) = std::fs::write(&path, text) {
                    tracing::warn!(%err, "failed to write gui.toml");
                }
            }
            Err(err) => tracing::warn!(%err, "failed to serialize gui config"),
        }
    }

    /// Initial window size clamped to sane bounds, defaulting to `960 x 680`.
    pub fn initial_size(&self) -> [f32; 2] {
        let w = self.window_width.unwrap_or(960.0).clamp(340.0, 3840.0);
        let h = self.window_height.unwrap_or(680.0).clamp(320.0, 2160.0);
        [w, h]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_size_fits_laptop_displays() {
        let cfg = GuiConfig::default();
        assert_eq!(cfg.initial_size(), [960.0, 680.0]);
    }

    #[test]
    fn saved_size_clamps_extremes_and_round_trips_toml() {
        let cfg = GuiConfig {
            keep_running_in_background: true,
            window_width: Some(100.0),
            window_height: Some(9000.0),
        };
        assert_eq!(cfg.initial_size(), [340.0, 2160.0]);
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: GuiConfig = toml::from_str(&text).unwrap();
        assert_eq!(parsed, cfg);
    }
}
