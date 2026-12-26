//! The osu! data shared by every screen, loaded once.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::*;

use crate::osu::collection_db::{self, Collection};
use crate::osu::install;
use crate::osu::osu_db::{self, Beatmap};
use crate::osu::skin::{self, Skin};

#[derive(Default)]
pub struct Library {
    pub osu_dir: Option<PathBuf>,
    songs_dir: PathBuf,
    pub maps: Vec<Beatmap>,
    pub collections: Vec<Collection>,
    pub skins: Vec<Arc<Skin>>,
    pub errors: Vec<String>,
    by_md5: HashMap<String, usize>,
    missing: Vec<usize>,
    missing_total: usize,
    set_ids: HashSet<i32>,
    map_ids: HashSet<i32>,
}

impl Library {
    fn load() -> Self {
        let Some(dir) = install::find() else {
            return Self {
                errors: vec![
                    "osu! stable was not found. Set the OSU_PATH environment variable to its folder."
                        .into(),
                ],
                ..Self::default()
            };
        };

        let mut errors = Vec::new();
        let mut keep = |file: &str, error: std::io::Error| {
            errors.push(format!("Could not read {file}: {error}"));
        };
        let maps = osu_db::read(&dir.join("osu!.db"))
            .map_err(|e| keep("osu!.db", e))
            .unwrap_or_default();
        let collections = collection_db::read(&dir.join("collection.db"))
            .map_err(|e| keep("collection.db", e))
            .unwrap_or_default();
        let skins = skin::list(&dir)
            .map_err(|e| keep("the Skins folder", e))
            .unwrap_or_default();

        let by_md5: HashMap<String, usize> = maps
            .iter()
            .enumerate()
            .map(|(ix, m)| (m.md5.clone(), ix))
            .collect();
        let is_missing = |md5: &&String| !by_md5.contains_key(*md5);
        let missing = collections
            .iter()
            .map(|c| c.beatmap_md5s.iter().filter(is_missing).count())
            .collect();
        let missing_total = collections
            .iter()
            .flat_map(|c| &c.beatmap_md5s)
            .filter(is_missing)
            .collect::<HashSet<_>>()
            .len();

        Self {
            songs_dir: install::songs_dir(&dir),
            by_md5,
            missing,
            missing_total,
            set_ids: maps.iter().map(|m| m.set_id).collect(),
            map_ids: maps.iter().map(|m| m.map_id).collect(),
            osu_dir: Some(dir),
            maps,
            collections,
            skins: skins.into_iter().map(Arc::new).collect(),
            errors,
        }
    }

    /// The installed beatmaps of a collection.
    pub fn installed(&self, collection: &Collection) -> Vec<usize> {
        collection
            .beatmap_md5s
            .iter()
            .filter_map(|md5| self.by_md5.get(md5).copied())
            .collect()
    }

    /// How many beatmaps of collection `ix` are not on this PC.
    pub fn missing(&self, ix: usize) -> usize {
        self.missing[ix]
    }

    /// Beatmaps that are in a collection but not on this PC, without repeats.
    pub fn missing_total(&self) -> usize {
        self.missing_total
    }

    pub fn has(&self, link: crate::links::MapLink) -> bool {
        match link {
            crate::links::MapLink::Set(id) => self.set_ids.contains(&id),
            crate::links::MapLink::Map(id) => self.map_ids.contains(&id),
        }
    }

    pub fn map_path(&self, map: &Beatmap) -> PathBuf {
        self.songs_dir.join(map.folder.trim()).join(&map.file)
    }
}

pub enum StoreEvent {
    Loaded,
    /// Open this beatmap in the Trainer.
    Train(Box<Beatmap>),
}

pub struct Store {
    pub library: Arc<Library>,
    pub loading: bool,
}

impl EventEmitter<StoreEvent> for Store {}

impl Store {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut store = Self {
            library: Arc::default(),
            loading: false,
        };
        store.reload(cx);
        store
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let library = cx.background_spawn(async { Library::load() }).await;
            this.update(cx, |this, cx| {
                this.library = Arc::new(library);
                this.loading = false;
                cx.emit(StoreEvent::Loaded);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
