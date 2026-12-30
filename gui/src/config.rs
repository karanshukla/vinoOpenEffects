//! GUI-only settings in `~/.config/vinoopeneffects/gui.toml`, apart from the
//! daemon's state. A failed load gives defaults; a failed save is logged.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Room for a preview over 800 points wide beside the controls.
pub const DEFAULT_SIZE: [f32; 2] = [1280.0, 760.0];
const OLD_DEFAULT_SIZE: [f32; 2] = [960.0, 680.0];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GuiConfig {
    /// When true, closing the window leaves the daemon running. When false
    /// (and boot-autostart is off), closing the window stops the daemon.
    pub keep_running_in_background: bool,
    /// Last window width in logical points, persisted across launches.
    pub window_width: Option<f32>,
    /// Last window height in logical points, persisted across launches.
    pub window_height: Option<f32>,
    /// Light/dark/system theme preference (`"system"`, `"light"`, or `"dark"`).
    pub theme: String,
    /// The desktop's title bar on the window instead of its own.
    pub system_title_bar: bool,
    /// The desktop's colours in the window instead of vinoOpenEffects's.
    pub system_colors: bool,
    /// Ask GitHub once a day for a newer release.
    pub update_reminders: bool,
    /// Install it too.
    pub auto_update: bool,
}

impl Default for GuiConfig {
    fn default() -> Self {
        Self {
            keep_running_in_background: false,
            window_width: None,
            window_height: None,
            theme: "system".into(),
            system_title_bar: false,
            system_colors: false,
            update_reminders: false,
            auto_update: false,
        }
    }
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

    /// The saved window size clamped to sane bounds, or [`DEFAULT_SIZE`]. Closing
    /// saves the size even if it was never changed, so [`OLD_DEFAULT_SIZE`] is
    /// not a choice (pinned by `tests::an_untouched_old_default_size_is_replaced`).
    pub fn initial_size(&self) -> [f32; 2] {
        match (self.window_width, self.window_height) {
            (Some(w), Some(h)) if [w, h] != OLD_DEFAULT_SIZE => {
                [w.clamp(340.0, 3840.0), h.clamp(320.0, 2160.0)]
            }
            _ => DEFAULT_SIZE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untouched_old_default_size_is_replaced() {
        assert_eq!(GuiConfig::default().initial_size(), DEFAULT_SIZE);
        let mut cfg = GuiConfig {
            window_width: Some(960.0),
            window_height: Some(680.0),
            ..GuiConfig::default()
        };
        assert_eq!(cfg.initial_size(), DEFAULT_SIZE);
        cfg.window_height = Some(700.0);
        assert_eq!(cfg.initial_size(), [960.0, 700.0]);
    }

    #[test]
    fn saved_size_clamps_extremes_and_round_trips_toml() {
        let cfg = GuiConfig {
            keep_running_in_background: true,
            window_width: Some(100.0),
            window_height: Some(9000.0),
            theme: "dark".into(),
            system_title_bar: true,
            system_colors: true,
            update_reminders: true,
            auto_update: true,
        };
        assert_eq!(cfg.initial_size(), [340.0, 2160.0]);
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: GuiConfig = toml::from_str(&text).unwrap();
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn existing_toml_without_theme_defaults_to_system() {
        let parsed: GuiConfig = toml::from_str("system_title_bar = true\n").unwrap();
        assert_eq!(parsed.theme, "system");
        assert!(parsed.system_title_bar);
    }
}
