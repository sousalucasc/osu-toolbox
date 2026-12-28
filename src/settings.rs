//! What the app remembers between launches.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::platform;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The osu! folder the player picked.
    pub osu_dir: Option<PathBuf>,
    /// How wide the player made each side panel.
    #[serde(deserialize_with = "numbers_only")]
    pub panel_widths: BTreeMap<String, f32>,
}

impl Settings {
    /// The saved settings, or the defaults if there are none or they are broken.
    pub fn load() -> Self {
        Self::load_from(&settings_file())
    }

    pub fn load_from(file: &Path) -> Self {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, file: &Path) -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(file, json)
    }
}

/// Skips what isn't a number, so an odd width never loses the other settings.
fn numbers_only<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, f32>, D::Error> {
    let saved = serde_json::Value::deserialize(deserializer)?;
    let mut widths = BTreeMap::new();
    for (panel, width) in saved.as_object().into_iter().flatten() {
        if let Some(width) = width.as_f64() {
            widths.insert(panel.clone(), width as f32);
        }
    }
    Ok(widths)
}

/// Where the settings are kept.
pub fn settings_file() -> PathBuf {
    platform::data_dir().join("settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("inside/settings.json");
        let settings = Settings {
            osu_dir: Some(PathBuf::from("/games/osu!")),
            panel_widths: [("collections".to_owned(), 300.0)].into(),
        };
        settings.save_to(&file).unwrap();
        assert_eq!(Settings::load_from(&file), settings);
    }

    #[test]
    fn settings_from_before_panel_widths_keep_the_folder() {
        let settings: Settings = serde_json::from_str(r#"{"osu_dir": "/games/osu!"}"#).unwrap();
        assert_eq!(settings.osu_dir, Some(PathBuf::from("/games/osu!")));
    }

    #[test]
    fn nonsense_widths_keep_the_folder() {
        for widths in [r#"{"collections": null, "skin-mix": "wide"}"#, "7"] {
            let json = format!(r#"{{"osu_dir": "/games/osu!", "panel_widths": {widths}}}"#);
            let settings: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(settings.osu_dir, Some(PathBuf::from("/games/osu!")));
            assert!(settings.panel_widths.is_empty(), "{widths}");
        }
    }

    #[test]
    fn broken_settings_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(&file, "{ not json").unwrap();
        assert_eq!(Settings::load_from(&file), Settings::default());
        assert_eq!(
            Settings::load_from(&dir.path().join("missing.json")),
            Settings::default()
        );
    }
}
