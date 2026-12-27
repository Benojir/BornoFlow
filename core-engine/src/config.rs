//! Persistent cross-platform user configuration (`config.json`).

use crate::EngineError;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const MIN_FONT_SIZE: u16 = 12;
pub const MAX_FONT_SIZE: u16 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ToggleHotkey {
    #[default]
    Both,
    F12,
    CtrlSpace,
}

impl ToggleHotkey {
    pub fn as_u8(self) -> u8 {
        match self {
            ToggleHotkey::Both => 0,
            ToggleHotkey::F12 => 1,
            ToggleHotkey::CtrlSpace => 2,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => ToggleHotkey::F12,
            2 => ToggleHotkey::CtrlSpace,
            _ => ToggleHotkey::Both,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_font_size() -> u16 {
    16
}

/// User-facing persistent preferences saved in `config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserConfig {
    #[serde(default = "default_true")]
    pub bangla_numerals: bool,
    #[serde(default = "default_true")]
    pub next_word_prediction: bool,
    #[serde(default = "default_true")]
    pub auto_learn: bool,
    #[serde(default = "default_true")]
    pub emoji_suggestions: bool,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default = "default_font_size")]
    pub popup_font_size: u16,
    #[serde(default)]
    pub toggle_hotkey: ToggleHotkey,
    #[serde(default)]
    pub start_with_windows: bool,
}

impl Default for UserConfig {
    fn default() -> Self {
        Self {
            bangla_numerals: true,
            next_word_prediction: true,
            auto_learn: true,
            emoji_suggestions: true,
            theme: ThemeMode::Auto,
            popup_font_size: 16,
            toggle_hotkey: ToggleHotkey::Both,
            start_with_windows: false,
        }
    }
}

impl UserConfig {
    /// Enforce valid ranges before saving or applying.
    pub fn sanitized(mut self) -> Self {
        self.popup_font_size = self.popup_font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self
    }
}

/// Load `config.json`, falling back safely to [`UserConfig::default`] if missing or corrupt.
pub fn load_config(path: &Path) -> UserConfig {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return UserConfig::default();
    };
    serde_json::from_str::<UserConfig>(&raw)
        .map(UserConfig::sanitized)
        .unwrap_or_default()
}

/// Atomically persist `config.json` with pretty JSON formatting.
pub fn save_config(path: &Path, cfg: &UserConfig) -> Result<UserConfig, EngineError> {
    let clean = cfg.clone().sanitized();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(&clean)
        .map_err(|e| EngineError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn config_round_trip_and_corrupt_fallback() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("config.json");

        // Missing file -> defaults.
        assert_eq!(load_config(&path), UserConfig::default());

        // Save custom values including out-of-range font size (clamped to 24).
        let custom = UserConfig {
            bangla_numerals: false,
            next_word_prediction: false,
            auto_learn: false,
            emoji_suggestions: true,
            theme: ThemeMode::Dark,
            popup_font_size: 99,
            toggle_hotkey: ToggleHotkey::F12,
            start_with_windows: true,
        };
        let saved = save_config(&path, &custom).unwrap();
        assert_eq!(saved.popup_font_size, MAX_FONT_SIZE);
        assert_eq!(load_config(&path), saved);

        // Corrupt JSON -> safe defaults.
        std::fs::write(&path, "{broken json").unwrap();
        assert_eq!(load_config(&path), UserConfig::default());
    }
}
