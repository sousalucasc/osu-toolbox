//! What the app remembers between launches.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::platform;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The osu! folder the player picked.
    pub osu_dir: Option<PathBuf>,
}

impl Settings {
    /// The saved settings, or the defaults if there are none or they are broken.
    pub fn load() -> Self {
        Self::load_from(&settings_file())
    }

    // Nothing saves a picked folder yet: the folder picker comes next.
    #[allow(dead_code)]
    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&settings_file())
    }

    fn load_from(file: &Path) -> Self {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    fn save_to(&self, file: &Path) -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(file, json)
    }
}

fn settings_file() -> PathBuf {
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
        };
        settings.save_to(&file).unwrap();
        assert_eq!(Settings::load_from(&file), settings);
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
