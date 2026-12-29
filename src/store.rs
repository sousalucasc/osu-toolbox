//! The osu! data shared by every screen, loaded once.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::*;

use crate::links::MapLink;
use crate::osu::cleaner::gone;
use crate::osu::collection_db::{self, Collection, Database, SaveError};
use crate::osu::install;
use crate::osu::made_difficulty::{self, Recipe};
use crate::osu::osu_db::{self, Beatmap};
use crate::osu::scores_db;
use crate::osu::skin::change::{self, Backup};
use crate::osu::skin::{self, Mix, Skin};
use crate::platform;
use crate::settings::{self, Settings};
use crate::update::Release;

#[derive(Default, Clone)]
pub struct Library {
    pub osu_dir: Option<PathBuf>,
    pub songs_dir: PathBuf,
    /// Where the app keeps its own files.
    pub data_dir: PathBuf,
    pub maps: Arc<Vec<Beatmap>>,
    pub skins: Vec<Arc<Skin>>,
    pub errors: Vec<String>,
    by_md5: Arc<HashMap<String, usize>>,
    set_ids: Arc<HashSet<i32>>,
    map_ids: Arc<HashSet<i32>>,
    db: Database,
    /// The file as it was read. `None` if it could not be understood, and
    /// then it must not be written either.
    db_bytes: Option<Vec<u8>>,
    missing: Vec<usize>,
    /// How many local scores each difficulty has, by MD5.
    scores: Arc<HashMap<String, u32>>,
    /// `scores.db` is there but could not be understood.
    scores_damaged: bool,
}

impl Library {
    /// Loads `dir`, or the osu! folder found on this system.
    fn load(dir: Option<PathBuf>, data_dir: PathBuf) -> Self {
        match dir.or_else(install::find) {
            Some(dir) => Self::load_from(dir, data_dir),
            None => Self::default(),
        }
    }

    pub fn load_from(dir: PathBuf, data_dir: PathBuf) -> Self {
        let mut errors = Vec::new();
        let mut keep = |file: &str, error: std::io::Error| {
            errors.push(format!("Could not read {file}: {error}"));
        };
        let (maps, scores) = rayon::join(
            || osu_db::read(&dir.join("osu!.db")),
            || scores_db::read(&dir.join("scores.db")),
        );
        // Not in `errors`: only the Cleaner needs them, and it says so itself.
        let scores_damaged = scores.is_err();
        let scores = scores.unwrap_or_default();
        let maps = maps.map_err(|e| keep("osu!.db", e)).unwrap_or_default();
        let (db, db_bytes) = collection_db::read_bytes(&dir.join("collection.db"))
            .and_then(|bytes| Ok((Database::parse(&bytes)?, Some(bytes))))
            .map_err(|e| keep("collection.db", e))
            .unwrap_or_default();
        let skins = skin::list(&dir)
            .map_err(|e| keep("the Skins folder", e))
            .unwrap_or_default();

        let songs_dir = install::songs_dir(&dir);
        let maps = without_deleted(maps, &songs_dir, &deleted_maps_file(&data_dir));
        let by_md5 = maps.iter().enumerate();
        let mut library = Self {
            songs_dir,
            data_dir,
            by_md5: Arc::new(by_md5.map(|(ix, m)| (m.md5.clone(), ix)).collect()),
            set_ids: Arc::new(maps.iter().map(|m| m.set_id).collect()),
            map_ids: Arc::new(maps.iter().map(|m| m.map_id).collect()),
            osu_dir: Some(dir),
            maps: Arc::new(maps),
            skins: skins.into_iter().map(Arc::new).collect(),
            errors,
            db_bytes,
            db: Database::default(),
            missing: Vec::new(),
            scores: Arc::new(scores),
            scores_damaged,
        };
        library.set_db(db);
        library
    }

    #[cfg(test)]
    pub fn with_maps(maps: Vec<Beatmap>) -> Self {
        Self {
            by_md5: Arc::new(
                maps.iter()
                    .enumerate()
                    .map(|(ix, m)| (m.md5.clone(), ix))
                    .collect(),
            ),
            maps: Arc::new(maps),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub fn add_maps(&mut self, maps: Vec<Beatmap>) {
        let installed = Library::with_maps(maps);
        self.maps = installed.maps;
        self.by_md5 = installed.by_md5;
        self.set_db(self.db.clone());
    }

    #[cfg(test)]
    pub fn set_collections(&mut self, collections: Vec<Collection>) {
        let mut db = self.db.clone();
        db.collections = collections;
        self.set_db(db);
    }

    fn set_db(&mut self, db: Database) {
        self.missing = db
            .collections
            .iter()
            .map(|c| self.missing_md5s(c).count())
            .collect();
        self.db = db;
    }

    pub fn collections(&self) -> &[Collection] {
        &self.db.collections
    }

    pub fn map(&self, md5: &str) -> Option<usize> {
        self.by_md5.get(md5).copied()
    }

    /// The difficulty that `map` was made from by this app, and how.
    pub fn original_of(&self, map: &Beatmap) -> Option<(&Beatmap, Recipe)> {
        // Asked first: few are, and looking for the original takes longer.
        if !map.made_here {
            return None;
        }
        let recipe = made_difficulty::recipe(&map.difficulty)?;
        let is_original = |other: &&Beatmap| {
            other.difficulty == recipe.original
                && other.folder.trim() == map.folder.trim()
                // A pack can have the same difficulty name for many songs.
                && other.title == map.title
                && other.creator == map.creator
        };
        let original = self.maps.iter().find(is_original)?;
        Some((original, recipe))
    }

    /// The beatmaps of a collection that are not on this PC.
    pub fn missing_md5s<'a>(&'a self, c: &'a Collection) -> impl Iterator<Item = &'a String> {
        c.beatmap_md5s
            .iter()
            .filter(|md5| !self.by_md5.contains_key(*md5))
    }

    /// How many beatmaps of collection `ix` are not on this PC.
    pub fn missing(&self, ix: usize) -> usize {
        self.missing[ix]
    }

    /// Beatmaps that are in a collection but not on this PC, without repeats.
    pub fn all_missing(&self) -> HashSet<&String> {
        self.collections()
            .iter()
            .flat_map(|c| self.missing_md5s(c))
            .collect()
    }

    pub fn has(&self, link: MapLink) -> bool {
        match link {
            MapLink::Set(id) => self.set_ids.contains(&id),
            MapLink::Map(id) => self.map_ids.contains(&id),
        }
    }

    pub fn map_path(&self, map: &Beatmap) -> PathBuf {
        map_path(&self.songs_dir, map)
    }

    /// Every beatmap that is in a collection.
    pub fn collected(&self) -> HashSet<&String> {
        let collections = self.collections().iter();
        collections.flat_map(|c| &c.beatmap_md5s).collect()
    }

    /// False if `scores.db` could not be read, so nothing says what was played.
    pub fn knows_scores(&self) -> bool {
        !self.scores_damaged
    }

    /// The folders of the beatmaps played at least this many times. At 1,
    /// what osu! marked as played counts too.
    pub fn played_folders(&self, at_least: u32) -> HashSet<&str> {
        let mut plays: HashMap<&str, u32> = HashMap::new();
        let mut marked = HashSet::new();
        for map in self.maps.iter() {
            let folder = map.folder.trim();
            let scores = self.scores.get(&map.md5).copied().unwrap_or(0);
            let total = plays.entry(folder).or_default();
            *total = total.saturating_add(scores);
            if map.marked_played {
                marked.insert(folder);
            }
        }
        let enough = plays.into_iter().filter(|(_, total)| *total >= at_least);
        let mut played: HashSet<&str> = enough.map(|(folder, _)| folder).collect();
        // osu!'s mark is a yes or no, so it only counts as one play.
        if at_least <= 1 {
            played.extend(marked);
        }
        played
    }

    /// The folders of the beatmaps that have a difficulty in a collection.
    pub fn collected_folders(&self) -> HashSet<&str> {
        let collected = self.collected();
        let maps = self.maps.iter();
        let collected_maps = maps.filter(|map| collected.contains(&map.md5));
        collected_maps.map(|map| map.folder.trim()).collect()
    }

    /// Remembers the difficulties this app deleted.
    pub fn deleted_maps_file(&self) -> PathBuf {
        deleted_maps_file(&self.data_dir)
    }
}

fn map_path(songs_dir: &Path, map: &Beatmap) -> PathBuf {
    songs_dir.join(map.folder.trim()).join(&map.file)
}

fn deleted_maps_file(data_dir: &Path) -> PathBuf {
    data_dir.join("deleted-maps.json")
}

/// osu! lists what was deleted here until the next time it is open.
fn without_deleted(mut maps: Vec<Beatmap>, songs_dir: &Path, record: &Path) -> Vec<Beatmap> {
    let deleted = gone::load(record);
    if !deleted.is_empty() && !maps.is_empty() {
        let listed = maps.iter().map(|map| map_path(songs_dir, map)).collect();
        gone::keep_only(record, &listed);
        maps.retain(|map| !deleted.contains(&map_path(songs_dir, map)));
    }
    maps
}

pub enum StoreEvent {
    Loaded,
    CollectionsChanged,
    /// Open this beatmap in the Trainer.
    Train(Box<Beatmap>),
    /// A save into a skin ended, with the reason if it failed.
    SkinSaved(Result<(), String>),
}

/// The result of the last action, shown at the bottom of the window.
#[derive(Debug, Clone)]
pub struct Notice {
    /// Different for each notice.
    pub id: usize,
    pub text: String,
    pub kind: NoticeKind,
    /// What the Undo button takes back, if it has one.
    pub undo: Option<Undo>,
    /// A button next to the text.
    pub action: Option<NoticeAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// Something that worked, or news.
    Info,
    /// Something that takes a while.
    Progress,
    Error,
}

impl Notice {
    /// Whether it stays until read or replaced, instead of hiding by itself.
    /// Problems and progress do, and so does anything with a button to press,
    /// Undo included.
    pub fn stays_until_read(&self) -> bool {
        match self.kind {
            NoticeKind::Info => self.action.is_some() || self.undo.is_some(),
            NoticeKind::Progress | NoticeKind::Error => true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Undo {
    /// The last change to the collections.
    Collections,
    /// The last change saved into a skin.
    SkinChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeAction {
    ChooseOsuFolder,
    InstallUpdate,
}

/// Which folder to load the library from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LoadFrom {
    /// The folder found on this system.
    Found,
    /// The one already loaded.
    SameFolder,
    Chosen(PathBuf),
}

pub struct Store {
    pub library: Arc<Library>,
    pub loading: bool,
    pub notice: Option<Notice>,
    /// A newer release, shown as soon as no notice is in the way.
    pub pending_update: Option<Release>,
    /// The `.osu` file of the beatmap being looked at.
    pub in_view: Option<PathBuf>,
    /// Earlier versions of `collection.db` from this session.
    undo: Vec<Vec<u8>>,
    /// A skin is being saved or put back.
    writing_skin: bool,
    /// Takes back the last change saved into a skin, until the next one.
    skin_undo: Option<Arc<Backup>>,
    /// A load asked for while another was running.
    load_next: Option<LoadFrom>,
    notices: usize,
    /// Where the chosen osu! folder is remembered.
    settings_file: PathBuf,
}

impl EventEmitter<StoreEvent> for Store {}

impl Store {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut store = Self {
            library: Arc::default(),
            loading: false,
            notice: None,
            pending_update: None,
            in_view: None,
            undo: Vec::new(),
            writing_skin: false,
            skin_undo: None,
            load_next: None,
            notices: 0,
            settings_file: settings::settings_file(),
        };
        store.reload(cx);
        store
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.load_library(LoadFrom::Found, cx);
    }

    /// Reads the same osu! folder again, after the app changed something in it.
    pub fn reload_same_folder(&mut self, cx: &mut Context<Self>) {
        self.load_library(LoadFrom::SameFolder, cx);
    }

    /// Loads the library. While one load is running, the next is kept for when
    /// it ends, as the files may have changed since it started.
    fn load_library(&mut self, from: LoadFrom, cx: &mut Context<Self>) {
        if self.loading {
            // Reading the same folder again must not undo a choice of folder.
            let chooses_a_folder = matches!(self.load_next, Some(LoadFrom::Chosen(_)));
            if !(chooses_a_folder && from == LoadFrom::SameFolder) {
                self.load_next = Some(from);
            }
            return;
        }
        let dir = match from {
            LoadFrom::Found => None,
            LoadFrom::SameFolder => self.library.osu_dir.clone(),
            LoadFrom::Chosen(dir) => Some(dir),
        };
        self.loading = true;
        cx.notify();
        let mut data_dir = self.library.data_dir.clone();
        if data_dir.as_os_str().is_empty() {
            // Nothing has been loaded yet.
            data_dir = platform::data_dir();
        }
        cx.spawn(async move |this, cx| {
            let library = cx
                .background_spawn(async { Library::load(dir, data_dir) })
                .await;
            this.update(cx, |this, cx| {
                if library.db_bytes != this.library.db_bytes {
                    // Going back would throw away what changed outside.
                    this.undo.clear();
                }
                this.library = Arc::new(library);
                this.loading = false;
                if this.library.osu_dir.is_none() {
                    this.show_error(
                        "osu! stable wasn't found. Choose the folder that has osu!.exe.",
                        Some(NoticeAction::ChooseOsuFolder),
                        cx,
                    );
                }
                cx.emit(StoreEvent::Loaded);
                if let Some(next) = this.load_next.take() {
                    this.load_library(next, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn look_at(&mut self, map: PathBuf, cx: &mut Context<Self>) {
        self.in_view = Some(map);
        cx.notify();
    }

    /// Hides the notice, or only that one if there is an `id`. A release that
    /// is waiting is offered next, unless the notice hidden was that offer.
    pub fn dismiss_notice(&mut self, id: Option<usize>, cx: &mut Context<Self>) {
        let Some(notice) = &self.notice else {
            return;
        };
        if id.is_some_and(|id| id != notice.id) {
            return;
        }
        if notice.action == Some(NoticeAction::InstallUpdate) {
            self.pending_update = None;
        }
        self.notice = None;
        self.offer_pending_update(cx);
        cx.notify();
    }

    /// Remembers a newer release and offers it when nothing else is showing.
    pub fn offer_update(&mut self, release: Release, cx: &mut Context<Self>) {
        self.pending_update = Some(release);
        self.offer_pending_update(cx);
    }

    fn offer_pending_update(&mut self, cx: &mut Context<Self>) {
        if self.notice.is_some() {
            return;
        }
        let Some(release) = &self.pending_update else {
            return;
        };
        let text = format!("osu-toolbox {} is out.", release.version);
        self.show_info(text, Some(NoticeAction::InstallUpdate), cx);
    }

    /// The release the player chose to install. It is not offered again.
    pub fn take_pending_update(&mut self) -> Option<Release> {
        self.pending_update.take()
    }

    /// Remembers the osu! folder the player chose and loads it. A folder
    /// without `osu!.exe` is refused and nothing is saved.
    pub fn use_osu_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if !install::is_osu_dir(&dir) {
            self.show_error(
                "That folder has no osu!.exe. Choose the osu! folder.",
                Some(NoticeAction::ChooseOsuFolder),
                cx,
            );
            return;
        }
        let mut settings = Settings::load_from(&self.settings_file);
        settings.osu_dir = Some(dir.clone());
        if let Err(e) = settings.save_to(&self.settings_file) {
            self.show_error(format!("Could not remember the folder: {e}"), None, cx);
            return;
        }
        self.dismiss_notice(None, cx);
        self.load_library(LoadFrom::Chosen(dir), cx);
    }

    /// A message that is not a problem, with a button if it has an `action`.
    pub fn show_info(
        &mut self,
        text: impl Into<String>,
        action: Option<NoticeAction>,
        cx: &mut Context<Self>,
    ) {
        self.push_notice(NoticeKind::Info, text.into(), action, cx);
    }

    /// A message for something that takes a while. It stays until replaced.
    pub fn show_progress(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.push_notice(NoticeKind::Progress, text.into(), None, cx);
    }

    pub fn show_error(
        &mut self,
        text: impl Into<String>,
        action: Option<NoticeAction>,
        cx: &mut Context<Self>,
    ) {
        self.push_notice(NoticeKind::Error, text.into(), action, cx);
    }

    /// Shows what went wrong with installing `release`, and keeps the release
    /// to be offered again once the error is read.
    pub fn show_update_failed(
        &mut self,
        text: impl Into<String>,
        release: Release,
        cx: &mut Context<Self>,
    ) {
        self.show_error(text, None, cx);
        self.offer_update(release, cx);
    }

    /// Replaces the notice. Every notice gets its own id.
    fn push_notice(
        &mut self,
        kind: NoticeKind,
        text: String,
        action: Option<NoticeAction>,
        cx: &mut Context<Self>,
    ) {
        let id = self.notices;
        self.notices += 1;
        self.notice = Some(Notice {
            id,
            text,
            kind,
            undo: None,
            action,
        });
        cx.notify();
    }

    /// Changes the collections and saves them right away. `done` is the
    /// message if it works. Returns whether it did.
    pub fn edit_collections(
        &mut self,
        done: impl Into<String>,
        change: impl FnOnce(&mut Vec<Collection>),
        cx: &mut Context<Self>,
    ) -> bool {
        let mut db = self.library.db.clone();
        change(&mut db.collections);
        let previous = self.library.db_bytes.clone();
        let result = self.save(db.encode(), cx);
        if let (Ok(true), Some(previous)) = (&result, previous) {
            self.undo.push(previous);
        }
        self.finish(result, done.into(), true, cx)
    }

    /// Takes back what the notice offers to.
    pub fn undo(&mut self, cx: &mut Context<Self>) {
        let offered = self.notice.as_ref().and_then(|notice| notice.undo.clone());
        match offered {
            Some(Undo::SkinChange) => self.undo_skin_change(cx),
            Some(Undo::Collections) | None => self.undo_collections(cx),
        }
    }

    fn undo_collections(&mut self, cx: &mut Context<Self>) {
        let Some(previous) = self.undo.last().cloned() else {
            return;
        };
        let result = self.save(previous, cx);
        if result.is_ok() {
            self.undo.pop();
        }
        self.finish(result, "Change undone".into(), false, cx);
    }

    fn finish(
        &mut self,
        result: Result<bool, String>,
        done: String,
        can_undo: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let ok = result.is_ok();
        match result {
            Ok(changed) => {
                let text = if changed {
                    done
                } else {
                    "Nothing to change".into()
                };
                self.push_notice(NoticeKind::Info, text, None, cx);
                if changed && can_undo {
                    self.allow_undo_of_notice(Undo::Collections);
                }
            }
            Err(text) => self.push_notice(NoticeKind::Error, text, None, cx),
        }
        ok
    }

    fn allow_undo_of_notice(&mut self, undo: Undo) {
        if let Some(notice) = &mut self.notice {
            notice.undo = Some(undo);
        }
    }

    pub fn is_writing_skin(&self) -> bool {
        self.writing_skin
    }

    /// Writes what the mix takes from other skins into its base, keeping a
    /// backup to undo it with. Ends with [`StoreEvent::SkinSaved`].
    pub fn save_skin(&mut self, mix: Mix, cx: &mut Context<Self>) {
        let (Some(dir), Some(base)) = (self.library.osu_dir.clone(), mix.base()) else {
            return;
        };
        if self.writing_skin {
            return;
        }
        let name = base.name.clone();
        let backups = self.library.data_dir.join("skin-backups");
        self.writing_skin = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let backup = change::save_changes(&mix, &backups)?;
                    Ok::<_, std::io::Error>((backup, install::is_running(&dir)))
                })
                .await;
            this.update(cx, |this, cx| {
                this.writing_skin = false;
                match result {
                    Ok((backup, osu_is_open)) => {
                        let mut done = format!("Saved changes to {name}.");
                        // osu! only says which skin is in use when it closes,
                        // so this is said whenever it is open.
                        if osu_is_open {
                            done.push_str(
                                " To see the change, pick the skin again or restart osu!.",
                            );
                        }
                        this.skin_changed(done, backup, cx);
                        cx.emit(StoreEvent::SkinSaved(Ok(())));
                    }
                    Err(e) => {
                        this.reload_same_folder(cx);
                        let reason = format!("Could not save the changes: {e}");
                        cx.emit(StoreEvent::SkinSaved(Err(reason)));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Shows a skin as it is now, with `done` and a way back.
    fn skin_changed(&mut self, done: impl Into<String>, backup: Backup, cx: &mut Context<Self>) {
        self.reload_skin_files(&backup, cx);
        self.show_info(done, None, cx);
        self.skin_undo = Some(Arc::new(backup));
        self.allow_undo_of_notice(Undo::SkinChange);
    }

    fn undo_skin_change(&mut self, cx: &mut Context<Self>) {
        let Some(backup) = self.skin_undo.clone() else {
            return;
        };
        if self.writing_skin {
            return;
        }
        self.writing_skin = true;
        // Replaces the notice, so Undo can't be pressed twice.
        self.show_progress("Undoing the change…", cx);
        cx.spawn(async move |this, cx| {
            let restoring = backup.clone();
            let result = cx
                .background_spawn(async move { change::restore(&restoring) })
                .await;
            this.update(cx, |this, cx| {
                this.writing_skin = false;
                this.reload_skin_files(&backup, cx);
                match result {
                    Ok(()) => {
                        this.skin_undo = None;
                        this.show_info("Change undone", None, cx);
                    }
                    Err(e) => {
                        let folder = backup.folder.display();
                        let text =
                            format!("Could not undo the change: {e}. The backup is in {folder}");
                        this.show_error(text, None, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The pictures are kept by path, so the old ones have to be forgotten.
    fn reload_skin_files(&mut self, backup: &Backup, cx: &mut Context<Self>) {
        for file in backup.changed_files() {
            ImageSource::from(file).remove_asset(cx);
        }
        self.reload_same_folder(cx);
    }

    /// Writes `collection.db`. `Ok(false)` means it already was like that.
    fn save(&mut self, new: Vec<u8>, cx: &mut Context<Self>) -> Result<bool, String> {
        let (Some(dir), Some(current)) = (&self.library.osu_dir, &self.library.db_bytes) else {
            return Err("collection.db could not be read, so it can't be changed.".into());
        };
        if new == *current {
            return Ok(false);
        }
        let db = Database::parse(&new).map_err(|e| e.to_string())?;
        if install::is_running(dir) {
            return Err(
                "Close osu! first. While it is open, it overwrites changes to collections.".into(),
            );
        }
        match collection_db::save(
            &dir.join("collection.db"),
            current,
            &new,
            &self.library.data_dir.join("collection-backups"),
        ) {
            Ok(()) => {
                let library = Arc::make_mut(&mut self.library);
                library.set_db(db);
                library.db_bytes = Some(new);
                cx.emit(StoreEvent::CollectionsChanged);
                Ok(true)
            }
            Err(SaveError::ChangedOnDisk) => {
                self.reload(cx);
                Err(
                    "Your collections had changed outside this app. They were reloaded; try again."
                        .into(),
                )
            }
            Err(SaveError::Io(e)) => Err(format!("Could not save the collections: {e}")),
        }
    }
}

#[cfg(test)]
pub mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::cell::Cell;
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::Arc;

    use gpui_kit::{AppContext, TestAppContext};

    use super::{
        Beatmap, Collection, Database, Library, NoticeAction, NoticeKind, Settings, Store,
        StoreEvent, Undo,
    };
    use crate::osu::skin::change::{save_changes, Backup};
    use crate::osu::skin::element::Group;
    use crate::osu::skin::{self, Mix, Target};
    use crate::update::Release;

    /// A folder with only a `collection.db`, removed at the end of the test.
    pub struct FakeOsu(pub PathBuf);

    impl FakeOsu {
        pub fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("osu-toolbox-{name}-{}", std::process::id()));
            std::fs::create_dir_all(dir.join("Songs")).unwrap();
            std::fs::create_dir_all(dir.join("Skins")).unwrap();
            let mut db = Database::default();
            db.collections.push(Collection {
                name: "Farm".into(),
                beatmap_md5s: vec!["aa".into()],
            });
            std::fs::write(dir.join("collection.db"), db.encode()).unwrap();
            Self(dir)
        }

        pub fn store(&self) -> Store {
            Store {
                library: Arc::new(Library::load_from(self.0.clone(), self.0.join("data"))),
                loading: false,
                notice: None,
                pending_update: None,
                in_view: None,
                undo: Vec::new(),
                writing_skin: false,
                skin_undo: None,
                load_next: None,
                notices: 0,
                settings_file: self.0.join("settings.json"),
            }
        }

        /// The collections as they are on disk: name and beatmaps.
        pub fn saved(&self) -> Vec<(String, Vec<String>)> {
            let bytes = std::fs::read(self.0.join("collection.db")).unwrap();
            let db = Database::parse(&bytes).unwrap();
            db.collections
                .into_iter()
                .map(|c| (c.name, c.beatmap_md5s))
                .collect()
        }
    }

    impl Drop for FakeOsu {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_original_is_of_the_same_song_in_a_pack() {
        let map = |title: &str, difficulty: &str| Beatmap {
            title: title.into(),
            difficulty: difficulty.into(),
            folder: "1 Pack".into(),
            made_here: difficulty.contains('('),
            ..Default::default()
        };
        let osu = FakeOsu::new("pack");
        let mut library = Library::load_from(osu.0.clone(), osu.0.join("data"));
        library.maps = Arc::new(vec![map("One", "Hard"), map("Two", "Hard")]);
        let original = |made: Beatmap| library.original_of(&made).map(|(m, _)| m.title.clone());
        assert_eq!(original(map("Two", "Hard (0.9x)")), Some("Two".into()));
        assert_eq!(original(map("Three", "Hard (0.9x)")), None);
    }

    #[gpui_kit::test]
    fn edits_are_saved_and_undone(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("edit");
        let original = osu.saved();
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            assert!(store.edit_collections("done", |c| c[0].name = "Jumps".into(), cx));
            assert_eq!(osu.saved()[0].0, "Jumps");
            assert_eq!(store.library.collections()[0].name, "Jumps");
            assert!(store.notice.as_ref().unwrap().undo.is_some());

            store.undo(cx);
            assert_eq!(osu.saved(), original);
            assert_eq!(store.library.collections()[0].name, "Farm");
        });
    }

    /// Changes the cursor of a skin, and returns the file that was changed.
    fn change_a_cursor(osu: &FakeOsu) -> (PathBuf, Backup) {
        for name in ["mine", "other"] {
            let folder = osu.0.join("Skins").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("cursor.png"), name).unwrap();
        }
        let skins = skin::list(&osu.0).unwrap();
        let swaps = [(Target::Group(Group::Cursor), &skins[1])];
        let mix = Mix::of_swaps(&skins[0], &swaps);
        let backup = save_changes(&mix, &osu.0.join("data")).unwrap();
        (skins[0].dir.join("cursor.png"), backup)
    }

    #[gpui_kit::test]
    fn a_skin_change_can_be_undone_from_the_notice(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-undo");
        let (cursor, backup) = change_a_cursor(&osu);
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            store.skin_changed("Saved changes to mine.", backup, cx);
            let notice = store.notice.as_ref().unwrap();
            assert_eq!(notice.text, "Saved changes to mine.");
            assert!(notice.undo.is_some());
            assert!(notice.stays_until_read());
            store.undo(cx);
        });
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(cursor).unwrap(), "mine");
        store.read_with(cx, |store, _| {
            let notice = store.notice.as_ref().unwrap();
            assert_eq!(notice.text, "Change undone");
            assert!(notice.undo.is_none());
            assert!(!store.is_writing_skin());
        });
    }

    #[gpui_kit::test]
    fn a_skin_change_can_still_be_undone_after_other_notices(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-undo-later");
        let (cursor, backup) = change_a_cursor(&osu);
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            store.skin_changed("Saved changes to mine.", backup, cx);
            store.show_info("Something else", None, cx);
            assert!(store.skin_undo.is_some());
        });
        assert_eq!(std::fs::read_to_string(cursor).unwrap(), "other");
    }

    #[gpui_kit::test]
    fn undo_waits_while_a_skin_is_being_saved(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("skin-busy");
        let (cursor, backup) = change_a_cursor(&osu);
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            store.skin_changed("Saved changes to mine.", backup, cx);
            let base = Arc::new(skin::list(&osu.0).unwrap().remove(0));
            store.save_skin(Mix::new(Some(base)), cx);
            assert!(store.is_writing_skin());
            store.undo_skin_change(cx);
            assert!(store.skin_undo.is_some(), "not taken back while saving");
        });
        assert_eq!(std::fs::read_to_string(cursor).unwrap(), "other");
        cx.run_until_parked();
        store.read_with(cx, |store, _| assert!(!store.is_writing_skin()));
    }

    #[gpui_kit::test]
    fn a_damaged_file_is_never_written(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("damaged");
        std::fs::write(osu.0.join("collection.db"), b"garbage").unwrap();
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            assert!(!store.library.errors.is_empty());
            assert!(!store.edit_collections("done", |c| c.clear(), cx));
            assert_eq!(store.notice.as_ref().unwrap().kind, NoticeKind::Error);
        });
        assert_eq!(
            std::fs::read(osu.0.join("collection.db")).unwrap(),
            b"garbage"
        );
    }

    #[gpui_kit::test]
    fn choosing_a_folder_without_osu_exe_keeps_the_error(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("no-exe");
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            store.use_osu_dir(osu.0.clone(), cx);
            let notice = store.notice.as_ref().unwrap();
            assert_eq!(notice.kind, NoticeKind::Error);
            assert_eq!(notice.action, Some(NoticeAction::ChooseOsuFolder));
        });
        assert!(!osu.0.join("settings.json").exists());
    }

    fn newer_release() -> Release {
        Release {
            version: "v9.9.9".into(),
            assets: Vec::new(),
        }
    }

    #[gpui_kit::test]
    fn an_update_offer_waits_for_the_error_in_the_way(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("offer");
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            store.show_error(
                "osu! stable wasn't found.",
                Some(NoticeAction::ChooseOsuFolder),
                cx,
            );
            let error_id = store.notice.as_ref().unwrap().id;

            store.offer_update(newer_release(), cx);
            let notice = store.notice.as_ref().unwrap();
            assert_eq!(notice.id, error_id);
            assert_eq!(notice.action, Some(NoticeAction::ChooseOsuFolder));

            store.dismiss_notice(Some(error_id), cx);
            let notice = store.notice.as_ref().unwrap();
            assert_eq!(notice.action, Some(NoticeAction::InstallUpdate));
            assert_eq!(notice.text, "osu-toolbox v9.9.9 is out.");
        });
    }

    #[gpui_kit::test]
    fn a_dismissed_update_offer_does_not_come_back(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("offer-dismissed");
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            store.offer_update(newer_release(), cx);
            store.dismiss_notice(None, cx);
            assert!(store.notice.is_none());
            assert!(store.pending_update.is_none());
        });
    }

    #[gpui_kit::test]
    fn a_failed_install_offers_the_update_again_after_the_error(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("offer-retry");
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            store.offer_update(newer_release(), cx);
            let release = store.take_pending_update().unwrap();
            store.show_progress("Updating...", cx);

            store.show_update_failed("The update failed.", release, cx);
            let error = store.notice.as_ref().unwrap();
            assert_eq!(error.kind, NoticeKind::Error);

            let error_id = error.id;
            store.dismiss_notice(Some(error_id), cx);
            let notice = store.notice.as_ref().unwrap();
            assert_eq!(notice.action, Some(NoticeAction::InstallUpdate));
        });
    }

    #[gpui_kit::test]
    fn only_problems_progress_and_buttons_stay_until_read(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("stays");
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            store.show_info("Done", None, cx);
            assert!(!store.notice.as_ref().unwrap().stays_until_read());
            store.show_info("Out now", Some(NoticeAction::InstallUpdate), cx);
            assert!(store.notice.as_ref().unwrap().stays_until_read());
            store.show_progress("Working", cx);
            assert!(store.notice.as_ref().unwrap().stays_until_read());
            store.show_error("Broke", None, cx);
            assert!(store.notice.as_ref().unwrap().stays_until_read());
            store.show_info("Saved", None, cx);
            store.allow_undo_of_notice(Undo::Collections);
            assert!(store.notice.as_ref().unwrap().stays_until_read());
        });
    }

    #[gpui_kit::test]
    fn a_reload_asked_for_while_loading_runs_afterwards(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("reload-again");
        let store = cx.new(|_| osu.store());
        let loads = Rc::new(Cell::new(0));
        let counted = loads.clone();
        cx.update(|cx| {
            cx.subscribe(&store, move |_, event, _| {
                if let StoreEvent::Loaded = event {
                    counted.set(counted.get() + 1);
                }
            })
            .detach();
        });

        store.update(cx, |store, cx| {
            store.reload_same_folder(cx);
            // Such as after saving a skin.
            store.reload_same_folder(cx);
            store.reload_same_folder(cx);
        });
        cx.run_until_parked();

        assert_eq!(loads.get(), 2, "one more, however many were asked for");
        store.read_with(cx, |store, _| assert!(!store.loading));
    }

    #[gpui_kit::test]
    fn choosing_a_valid_folder_saves_and_loads(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("with-exe");
        std::fs::write(osu.0.join("osu!.exe"), b"").unwrap();
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            store.notice = None;
            store.use_osu_dir(osu.0.clone(), cx);
            assert!(store.notice.is_none());
        });
        cx.run_until_parked();
        store.read_with(cx, |store, _| {
            assert!(!store.loading);
            assert_eq!(store.library.osu_dir, Some(osu.0.clone()));
        });
        let saved = Settings::load_from(&osu.0.join("settings.json"));
        assert_eq!(saved.osu_dir, Some(osu.0.clone()));
    }

    fn map_in(folder: &str, md5: &str, marked_played: bool) -> Beatmap {
        Beatmap {
            folder: folder.into(),
            md5: md5.into(),
            marked_played,
            ..Default::default()
        }
    }

    /// Folder "one" has a difficulty with `first` scores and another with
    /// `second`, "two" is only marked as played and "three" is neither.
    fn played_library(first: u32, second: u32) -> Library {
        let mut library = Library::with_maps(vec![
            map_in("one", "a", false),
            map_in("one", "b", false),
            map_in("two ", "c", true),
            map_in("three", "d", false),
        ]);
        let scores = [("a", first), ("b", second)];
        let scores = scores.into_iter().filter(|(_, plays)| *plays > 0);
        library.scores = Arc::new(scores.map(|(md5, n)| (md5.to_owned(), n)).collect());
        library
    }

    #[test]
    fn a_beatmap_is_played_if_any_difficulty_is() {
        let library = played_library(1, 0);
        assert_eq!(library.played_folders(1), HashSet::from(["one", "two"]));
    }

    #[test]
    fn more_plays_are_added_up_over_the_difficulties() {
        let library = played_library(1, 2);
        assert_eq!(library.played_folders(3), HashSet::from(["one"]));
        assert!(library.played_folders(4).is_empty());
    }

    #[test]
    fn damaged_scores_are_not_no_scores() {
        let osu = FakeOsu::new("damaged-scores");
        let load = || Library::load_from(osu.0.clone(), osu.0.join("data"));
        assert!(load().knows_scores());
        std::fs::write(osu.0.join("scores.db"), [1, 2, 3]).unwrap();
        assert!(!load().knows_scores());
    }

    #[test]
    fn deleted_beatmaps_are_not_listed_until_they_are_back() {
        let osu = FakeOsu::new("deleted-maps");
        let map = |file: &str| Beatmap {
            folder: "1 A - B".into(),
            file: file.into(),
            ..Default::default()
        };
        let songs = osu.0.join("Songs");
        let record = osu.0.join("data/deleted-maps.json");
        let path = super::map_path(&songs, &map("a.osu"));
        crate::osu::cleaner::gone::add(&record, std::slice::from_ref(&path)).unwrap();
        let listed = || {
            let maps = vec![map("a.osu"), map("b.osu")];
            let left = super::without_deleted(maps, &songs, &record);
            left.into_iter().map(|m| m.file).collect::<Vec<_>>()
        };
        assert_eq!(listed(), ["b.osu"]);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        assert_eq!(listed(), ["a.osu", "b.osu"]);
    }
}
