//! A map ready to play in the preview: the map, the bot's plan and its whole
//! play recorded, and the background image. Made once, off the UI thread,
//! and shared.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use crate::osu::beatmap::{self, ParseError};

use super::autoplay::{AutoplaySettings, Plan};
use super::map::{NotPlayable, PlayMap};
use super::play::Replay;
use super::raster::Texture;

pub struct LoadedMap {
    pub map: Arc<PlayMap>,
    pub plan: Arc<Plan>,
    pub replay: Arc<Replay>,
    pub background: Option<Arc<Texture>>,
}

#[derive(Debug)]
pub enum LoadError {
    Read(std::io::Error),
    Parse(ParseError),
    NotPlayable(NotPlayable),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => write!(f, "could not read the map: {error}"),
            Self::Parse(error) => write!(f, "could not parse the map: {error}"),
            Self::NotPlayable(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl LoadedMap {
    /// Reads a `.osu` file; its audio and background are looked for beside it.
    pub fn load(path: &Path) -> Result<Self, LoadError> {
        let bytes = std::fs::read(path).map_err(LoadError::Read)?;
        let text = String::from_utf8_lossy(&bytes);
        let beatmap = beatmap::parse(&text).map_err(LoadError::Parse)?;
        let folder = path.parent().unwrap_or(Path::new(""));
        let map = PlayMap::from_beatmap(&beatmap, folder).map_err(LoadError::NotPlayable)?;
        Ok(Self::from_map(map))
    }

    /// The built-in map, which needs no file.
    pub fn demo() -> Self {
        Self::from_map(PlayMap::demo())
    }

    pub fn from_map(map: PlayMap) -> Self {
        let map = Arc::new(map);
        let plan = Arc::new(Plan::new(&map, &AutoplaySettings::default()));
        let replay = Arc::new(Replay::record(&map, Arc::clone(&plan)));
        // A missing or broken image just leaves the background dark.
        let background = map
            .background
            .as_deref()
            .and_then(Texture::load)
            .map(Arc::new);
        Self {
            map,
            plan,
            replay,
            background,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_an_error() {
        let result = LoadedMap::load(Path::new("/nowhere/at/all.osu"));
        assert!(matches!(result, Err(LoadError::Read(_))));
    }

    #[test]
    fn a_map_without_its_background_still_loads() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("map.osu");
        let text = include_str!("../osu/beatmap/fixtures/all_kinds.osu");
        std::fs::write(&path, text).unwrap();

        let loaded = LoadedMap::load(&path).unwrap();

        assert!(loaded.background.is_none());
        assert!(!loaded.replay.events().is_empty());
    }
}
