//! Writes swapped parts into an existing skin, keeping a backup to go back to.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use super::color::ColorChoices;
#[cfg(test)]
use super::color::Colors;
use super::{ini, Choices, Skin, Target, STAGING_PREFIX};

/// How many backups of each skin stay on disk.
const BACKUPS_KEPT: usize = 5;

/// What a change did to a skin, and where the copies to undo it are.
#[derive(Debug)]
pub struct Backup {
    /// Holds the files as they were, at the same relative paths.
    pub folder: PathBuf,
    skin_dir: PathBuf,
    saved: Vec<String>,
    added: Vec<String>,
    added_folders: Vec<PathBuf>,
}

impl Backup {
    /// Every file of the skin that the change touched.
    pub fn changed_files(&self) -> impl Iterator<Item = PathBuf> + '_ {
        let changed = self.saved.iter().chain(&self.added);
        changed.map(|file| self.skin_dir.join(file))
    }
}

/// What has to happen to a skin's folder.
struct Plan {
    writes: Vec<(String, Content)>,
    removals: Vec<String>,
}

enum Content {
    CopyOf(PathBuf),
    Bytes(Vec<u8>),
}

/// Writes the swapped groups and elements, and the chosen colors, into `skin`.
/// The files it replaces or removes are copied to `backups_dir` first, and put
/// back if anything fails.
pub fn save_changes(
    skin: &Skin,
    swaps: &[(Target, &Skin)],
    colors: &ColorChoices,
    backups_dir: &Path,
) -> io::Result<Backup> {
    // Read again: the files may have changed since the list was loaded.
    let current = Skin::load(skin.dir.clone())?;
    let plan = plan_changes(&current, swaps, colors);
    let skin_backups = backups_dir.join(&current.name);

    let staging = current
        .dir
        .with_file_name(format!("{STAGING_PREFIX}{}", current.name));
    let result = stage(&plan, &staging).and_then(|()| {
        let backup = back_up(&current, &plan, &skin_backups)?;
        if let Err(error) = apply(&plan, &staging, &current.dir) {
            return Err(restore_after_failure(error, &backup));
        }
        // Only now, or failed saves would push the real backups out.
        remove_old_backups(&skin_backups, &backup.folder);
        Ok(backup)
    });
    // Only ever holds copies, so one that stays behind does no harm.
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Puts the skin back as it was before the change.
pub fn restore(backup: &Backup) -> io::Result<()> {
    if !backup.skin_dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the skin's folder is gone",
        ));
    }
    // Nothing is touched unless everything needed to put it back is there.
    for file in &backup.saved {
        if !backup.folder.join(file).is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("the backup of {file} is gone"),
            ));
        }
    }
    for file in &backup.added {
        remove_file_if_there(&backup.skin_dir.join(file))?;
    }
    for file in &backup.saved {
        put_back(&backup.folder.join(file), &backup.skin_dir.join(file))?;
    }
    for folder in backup.added_folders.iter().rev() {
        // Stays if something else was put in it since.
        let _ = std::fs::remove_dir(folder);
    }
    Ok(())
}

/// Copies beside `to` and renames over it, so that a copy that fails leaves
/// what is there.
fn put_back(from: &Path, to: &Path) -> io::Result<()> {
    let Some(name) = to.file_name() else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let name = name.to_string_lossy();
    // Not an extension of a skin file, so one left behind is never listed.
    let temporary = to.with_file_name(format!("{STAGING_PREFIX}{name}.tmp"));
    create_parent(to)?;
    let result = std::fs::copy(from, &temporary).and_then(|_| {
        // Where case doesn't count, a rename would keep the other spelling.
        if is_spelled_differently(to) {
            std::fs::remove_file(to)?;
        }
        std::fs::rename(&temporary, to)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Whether `path` finds a file whose name is written in another case.
fn is_spelled_differently(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some(Ok(mut entries)) = path.parent().map(std::fs::read_dir) else {
        return false;
    };
    !entries.any(|entry| entry.is_ok_and(|e| Some(e.file_name().as_os_str()) == path.file_name()))
}

fn restore_after_failure(error: io::Error, backup: &Backup) -> io::Error {
    match restore(backup) {
        Ok(()) => {
            // The skin is as it was, so the copies are of no use.
            let _ = std::fs::remove_dir_all(&backup.folder);
            error
        }
        Err(restore_error) => io::Error::new(
            error.kind(),
            format!(
                "{error}. The skin could not be put back ({restore_error}); the backup is in {}",
                backup.folder.display()
            ),
        ),
    }
}

fn plan_changes(skin: &Skin, swaps: &[(Target, &Skin)], colors: &ColorChoices) -> Plan {
    let choices = Choices::new(skin, swaps);
    let mut taken = HashSet::new();
    let mut writes = Vec::new();
    for copy in choices.copies() {
        // Two names that differ only in case are one file to osu!.
        if taken.insert(copy.to.to_lowercase()) {
            let from = copy.skin.dir.join(copy.from);
            writes.push((copy.to, Content::CopyOf(from)));
        }
    }
    let removals = skin
        .files
        .iter()
        .filter(|file| !file.eq_ignore_ascii_case("skin.ini"))
        .filter(|file| choices.replaces(file) || taken.contains(&file.to_lowercase()))
        .cloned()
        .collect();

    let ini = if skin.by_name.contains_key("skin.ini") {
        skin.ini.clone()
    } else {
        // What osu! assumes for a skin with no skin.ini.
        "[General]\r\nVersion: latest\r\n".to_owned()
    };
    let new_ini = colors.apply(choices.settings(ini.clone()));
    if new_ini != ini {
        let bytes = ini::encode(&new_ini, skin.ini_encoding);
        writes.push((ini_name(skin), Content::Bytes(bytes)));
    }
    Plan { writes, removals }
}

/// The skin.ini as it is spelled on disk, so a second one is not made.
fn ini_name(skin: &Skin) -> String {
    let existing = skin.by_name.get("skin.ini");
    existing.map_or_else(|| "skin.ini".to_owned(), |ix| skin.files[*ix].clone())
}

fn back_up(skin: &Skin, plan: &Plan, skin_backups: &Path) -> io::Result<Backup> {
    let mut saved = plan.removals.clone();
    let mut saved_names: HashSet<String> = saved.iter().map(|f| f.to_lowercase()).collect();
    let mut added = Vec::new();
    let mut added_folders = Vec::new();
    for (file, _) in &plan.writes {
        let path = skin.dir.join(file);
        match std::fs::symlink_metadata(&path) {
            Err(_) => {
                added.push(file.clone());
                added_folders.extend(missing_folders(&skin.dir, file));
            }
            // A link is not listed as part of the skin, but would be replaced.
            Ok(found) if !found.is_dir() => {
                if saved_names.insert(file.to_lowercase()) {
                    saved.push(file.clone());
                }
            }
            Ok(_) => {}
        }
    }
    // Parents before their children.
    added_folders.sort();
    added_folders.dedup();

    let folder = new_backup_folder(skin_backups)?;
    for file in &saved {
        if let Err(e) = copy_into_place(&skin.dir.join(file), &folder.join(file)) {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(e);
        }
    }
    Ok(Backup {
        folder,
        skin_dir: skin.dir.clone(),
        saved,
        added,
        added_folders,
    })
}

/// The folders that writing `file` into `skin_dir` will create.
fn missing_folders(skin_dir: &Path, file: &str) -> Vec<PathBuf> {
    let path = skin_dir.join(file);
    path.ancestors()
        .skip(1)
        .take_while(|folder| !folder.exists())
        .map(Path::to_path_buf)
        .collect()
}

/// A folder named after the time, with a number if there is one already.
fn new_backup_folder(skin_backups: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(skin_backups)?;
    let now = jiff::Zoned::now().strftime("%Y-%m-%d %H-%M-%S").to_string();
    let last = backup_folders(skin_backups)
        .iter()
        .filter_map(|folder| folder.file_name()?.to_str()?.strip_prefix(&now))
        .map(|rest| rest.trim_start_matches('-').parse().unwrap_or(1))
        .max();
    let name = match last {
        None => now,
        Some(last) => format!("{now}-{:03}", last + 1_u32),
    };
    let folder = skin_backups.join(name);
    std::fs::create_dir(&folder)?;
    Ok(folder)
}

/// The oldest first.
fn backup_folders(skin_backups: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(skin_backups) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    folders
}

fn remove_old_backups(skin_backups: &Path, newest: &Path) {
    let mut older = backup_folders(skin_backups);
    // The clock may have gone back, so the newest is not always the last.
    older.retain(|folder| folder != newest);
    for folder in older.iter().rev().skip(BACKUPS_KEPT - 1) {
        // An old backup that stays behind does no harm.
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// Puts everything to be written beside the skin, so that a source that
/// can't be read, or a full disk, is found before the skin is touched.
fn stage(plan: &Plan, staging: &Path) -> io::Result<()> {
    if staging.exists() {
        std::fs::remove_dir_all(staging)?;
    }
    for (file, content) in &plan.writes {
        let to = staging.join(file);
        match content {
            Content::CopyOf(from) => copy_into_place(from, &to)?,
            Content::Bytes(bytes) => {
                create_parent(&to)?;
                std::fs::write(to, bytes)?;
            }
        }
    }
    Ok(())
}

fn apply(plan: &Plan, staging: &Path, skin_dir: &Path) -> io::Result<()> {
    for file in &plan.removals {
        remove_file_if_there(&skin_dir.join(file))?;
    }
    for (file, _) in &plan.writes {
        let to = skin_dir.join(file);
        create_parent(&to)?;
        std::fs::rename(staging.join(file), to)?;
    }
    Ok(())
}

fn create_parent(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(parent) => std::fs::create_dir_all(parent),
        None => Ok(()),
    }
}

fn copy_into_place(from: &Path, to: &Path) -> io::Result<()> {
    create_parent(to)?;
    std::fs::copy(from, to).map(drop)
}

/// A folder in the way is left alone: it is not one of the skin's files.
fn remove_file_if_there(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::color::Color;
    use super::super::element::{ElementId, Group};
    use super::*;

    /// A skin where every file says which skin it came from.
    fn make(root: &Path, name: &str, ini: Option<&str>, files: &[&str]) -> Skin {
        let dir = root.join("Skins").join(name);
        for file in files {
            write(&dir.join(file), &format!("{name} {file}"));
        }
        if let Some(ini) = ini {
            write(&dir.join("skin.ini"), ini);
        }
        Skin::load(dir).unwrap()
    }

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    /// Every file and folder under `dir`, with what the files hold.
    fn snapshot(dir: &Path) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        let mut open = vec![dir.to_path_buf()];
        while let Some(folder) = open.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let name = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                if path.is_dir() {
                    found.insert(format!("{name}/"), String::new());
                    open.push(path);
                } else {
                    found.insert(name, std::fs::read_to_string(&path).unwrap());
                }
            }
        }
        found
    }

    const MINE_INI: &str = "[General]\nName: mine\nCursorRotate: 1\n";
    const OTHER_INI: &str = "[General]\nName: other\n[Fonts]\nHitCirclePrefix: Fonts\\num\n";

    /// `mine` to be changed, and `other` to take the cursor and circles from.
    fn two_skins(root: &Path) -> (Skin, Skin) {
        let mine = make(
            root,
            "mine",
            Some(MINE_INI),
            &[
                "cursor.png",
                "Cursortrail.png",
                "hitcircle.png",
                "default-1.png",
                "menu-back.png",
                "notes.txt",
            ],
        );
        let other = make(
            root,
            "other",
            Some(OTHER_INI),
            &[
                "cursor@2x.png",
                "cursortrail.png",
                "hitcircle.png",
                "Fonts/num-1.png",
            ],
        );
        (mine, other)
    }

    fn change_cursor_and_circles(root: &Path, mine: &Skin, other: &Skin) -> Backup {
        let swaps = [
            (Target::Group(Group::Cursor), other),
            (Target::Group(Group::HitCircles), other),
        ];
        save_changes(
            mine,
            &swaps,
            &ColorChoices::default(),
            &root.join("backups"),
        )
        .unwrap()
    }

    #[test]
    fn a_change_writes_the_swapped_parts_into_the_skin() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        let before = snapshot(&other.dir);

        change_cursor_and_circles(root.path(), &mine, &other);

        let after = snapshot(&mine.dir);
        let names: Vec<&str> = after.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "Fonts/",
                "Fonts/num-1.png",
                "cursor@2x.png",
                "cursortrail.png",
                "hitcircle.png",
                "menu-back.png",
                "notes.txt",
                "skin.ini",
            ]
        );
        assert_eq!(after["hitcircle.png"], "other hitcircle.png");
        assert_eq!(after["menu-back.png"], "mine menu-back.png");
        let ini = &after["skin.ini"];
        assert_eq!(super::super::ini_get(ini, "Name"), Some("mine"));
        assert_eq!(super::super::ini_get(ini, "CursorRotate"), None);
        assert_eq!(
            super::super::ini_get(ini, "HitCirclePrefix"),
            Some("Fonts\\num")
        );
        assert_eq!(snapshot(&other.dir), before);
        let skins: Vec<_> = std::fs::read_dir(root.path().join("Skins"))
            .unwrap()
            .collect();
        assert_eq!(skins.len(), 2, "nothing is left beside the skins");
    }

    #[test]
    fn a_single_element_is_saved_and_undone_on_its_own() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        let before = snapshot(&mine.dir);
        let swaps = [(element("cursor"), &other)];

        let backup = save_changes(
            &mine,
            &swaps,
            &ColorChoices::default(),
            &root.path().join("backups"),
        )
        .unwrap();

        let after = snapshot(&mine.dir);
        assert_eq!(after["cursor@2x.png"], "other cursor@2x.png");
        assert!(!after.contains_key("cursor.png"));
        assert_eq!(after["Cursortrail.png"], "mine Cursortrail.png");
        assert_eq!(after["hitcircle.png"], "mine hitcircle.png");
        restore(&backup).unwrap();
        assert_eq!(snapshot(&mine.dir), before);
    }

    #[test]
    fn an_element_kept_as_it_is_is_not_touched_when_its_group_is_saved() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        let before = snapshot(&mine.dir);
        let swaps = [(cursors(), &other), (element("cursor"), &mine)];

        let backup = save_changes(
            &mine,
            &swaps,
            &ColorChoices::default(),
            &root.path().join("backups"),
        )
        .unwrap();

        let after = snapshot(&mine.dir);
        assert_eq!(after["cursor.png"], "mine cursor.png");
        assert!(!after.contains_key("cursor@2x.png"));
        assert_eq!(after["cursortrail.png"], "other cursortrail.png");
        restore(&backup).unwrap();
        assert_eq!(snapshot(&mine.dir), before);
    }

    fn cursors() -> Target {
        Target::Group(Group::Cursor)
    }

    fn element(name: &str) -> Target {
        Target::Element(ElementId::named(name).unwrap())
    }

    #[test]
    fn chosen_colors_are_saved_and_undone() {
        let root = tempfile::tempdir().unwrap();
        let ini = "[Colours]\nCombo1: 1,1,1\nCombo2: 2,2,2\nCombo3: 3,3,3\n";
        let mine = make(root.path(), "mine", Some(ini), &["cursor.png"]);
        let before = snapshot(&mine.dir);
        let mut colors = ColorChoices {
            combo: Some(vec![[9, 9, 9]]),
            ..Default::default()
        };
        colors.set(Color::MenuGlow, Some([4, 5, 6]));

        let backups = root.path().join("backups");
        let backup = save_changes(&mine, &[], &colors, &backups).unwrap();

        let after = snapshot(&mine.dir);
        let written = Colors::read(&after["skin.ini"]);
        assert_eq!(written.combo, [[9, 9, 9]]);
        assert_eq!(written.get(Color::MenuGlow), Some([4, 5, 6]));
        assert_eq!(after["cursor.png"], "mine cursor.png");
        assert_eq!(snapshot(&backup.folder)["skin.ini"], ini);
        restore(&backup).unwrap();
        assert_eq!(snapshot(&mine.dir), before);
    }

    #[test]
    fn chosen_colors_win_over_those_of_swapped_parts() {
        let root = tempfile::tempdir().unwrap();
        let mine = make(root.path(), "mine", None, &["sliderb.png"]);
        let other_ini = "[Colours]\nSliderBorder: 1,1,1\n";
        let other = make(root.path(), "other", Some(other_ini), &["sliderb.png"]);
        let swaps = [(Target::Group(Group::Sliders), &other)];
        let border = |colors: &Colors| colors.get(Color::SliderBorder);
        assert_eq!(
            border(&super::super::mixed_colors(&mine, &swaps)),
            Some([1, 1, 1])
        );
        assert_eq!(border(&mine.colors), None);

        let mut colors = ColorChoices::default();
        colors.set(Color::SliderBorder, Some([2, 2, 2]));
        let new = super::super::mix(root.path(), "new", &mine, &swaps, &colors).unwrap();

        let ini = &snapshot(&new)["skin.ini"];
        assert_eq!(border(&Colors::read(ini)), Some([2, 2, 2]));
    }

    #[test]
    fn the_backup_holds_what_is_replaced_or_removed_and_the_ini() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());

        let backup = change_cursor_and_circles(root.path(), &mine, &other);

        assert_eq!(
            backup.folder.parent().unwrap(),
            root.path().join("backups/mine")
        );
        let stamp = backup
            .folder
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(stamp.len(), "2026-12-28 10-00-00".len(), "{stamp}");
        let saved: Vec<String> = snapshot(&backup.folder).into_keys().collect();
        assert_eq!(
            saved,
            [
                "Cursortrail.png",
                "cursor.png",
                "default-1.png",
                "hitcircle.png",
                "skin.ini",
            ]
        );
        assert_eq!(snapshot(&backup.folder)["skin.ini"], MINE_INI);
    }

    #[test]
    fn restoring_puts_the_skin_back_exactly() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        let before = snapshot(&mine.dir);

        let backup = change_cursor_and_circles(root.path(), &mine, &other);
        restore(&backup).unwrap();

        assert_eq!(snapshot(&mine.dir), before);
        assert!(backup.folder.is_dir(), "the backup stays");
    }

    #[test]
    fn a_skin_without_an_ini_gets_none_back() {
        let root = tempfile::tempdir().unwrap();
        let mine = make(root.path(), "mine", None, &["cursor.png"]);
        let other = make(
            root.path(),
            "other",
            Some("[General]\nCursorRotate: 0\n"),
            &["cursor.png"],
        );
        let before = snapshot(&mine.dir);
        let swaps = [(Target::Group(Group::Cursor), &other)];
        let backup = save_changes(
            &mine,
            &swaps,
            &ColorChoices::default(),
            &root.path().join("backups"),
        )
        .unwrap();

        let ini = &snapshot(&mine.dir)["skin.ini"];
        assert_eq!(super::super::ini_get(ini, "Version"), Some("latest"));
        restore(&backup).unwrap();
        assert_eq!(snapshot(&mine.dir), before);
    }

    #[test]
    fn a_failure_in_the_middle_of_writing_restores_the_skin() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        // A folder where the last file goes, so writing it fails.
        write(&mine.dir.join("zz-last.wav/keep.txt"), "in the way");
        write(&other.dir.join("zz-last.wav"), "a sound");
        let other = Skin::load(other.dir).unwrap();
        let before = snapshot(&mine.dir);

        let swaps = [
            (Target::Group(Group::Cursor), &other),
            (Target::Group(Group::Sounds), &other),
        ];
        let result = save_changes(
            &mine,
            &swaps,
            &ColorChoices::default(),
            &root.path().join("backups"),
        );

        assert!(result.is_err());
        assert_eq!(snapshot(&mine.dir), before);
        let skins = std::fs::read_dir(root.path().join("Skins"))
            .unwrap()
            .count();
        assert_eq!(skins, 2);
    }

    #[test]
    fn a_source_that_cannot_be_read_leaves_the_skin_alone() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        let before = snapshot(&mine.dir);
        std::fs::remove_file(other.dir.join("cursortrail.png")).unwrap();

        let swaps = [(Target::Group(Group::Cursor), &other)];
        let result = save_changes(
            &mine,
            &swaps,
            &ColorChoices::default(),
            &root.path().join("backups"),
        );

        assert!(result.is_err());
        assert_eq!(snapshot(&mine.dir), before);
        let skins = std::fs::read_dir(root.path().join("Skins"))
            .unwrap()
            .count();
        assert_eq!(skins, 2);
    }

    /// Run with `TMPDIR` on the disk to be measured.
    #[test]
    #[ignore = "measurement: writes 400 MB"]
    fn times_the_backup_of_a_200_mb_skin() {
        let root = tempfile::tempdir().unwrap();
        let sound = vec![7_u8; 100 * 1024];
        for name in ["mine", "other"] {
            let folder = root.path().join("Skins").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            for ix in 0..2000 {
                std::fs::write(folder.join(format!("sound-{ix}.wav")), &sound).unwrap();
            }
        }
        let skins = super::super::list(root.path()).unwrap();
        let swaps = [(Target::Group(Group::Sounds), &skins[1])];
        let plan = plan_changes(&skins[0], &swaps, &ColorChoices::default());

        let started = std::time::Instant::now();
        back_up(&skins[0], &plan, &root.path().join("backups")).unwrap();
        println!("backup: {:?}", started.elapsed());

        let started = std::time::Instant::now();
        save_changes(
            &skins[0],
            &swaps,
            &ColorChoices::default(),
            &root.path().join("backups"),
        )
        .unwrap();
        println!("whole save: {:?}", started.elapsed());
    }

    #[test]
    fn a_folder_left_by_an_unfinished_change_is_not_listed_as_a_skin() {
        let root = tempfile::tempdir().unwrap();
        make(root.path(), "mine", None, &["cursor.png"]);
        let left_over = root.path().join("Skins/.osu-toolbox-mine/cursor.png");
        write(&left_over, "half a change");
        let skins = super::super::list(root.path()).unwrap();
        let names: Vec<&str> = skins.iter().map(|skin| skin.name.as_str()).collect();
        assert_eq!(names, ["mine"]);
    }

    #[test]
    fn only_the_last_five_backups_of_a_skin_are_kept() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        let mut made = Vec::new();
        for _ in 0..7 {
            made.push(change_cursor_and_circles(root.path(), &mine, &other).folder);
        }
        let kept: Vec<bool> = made.iter().map(|folder| folder.is_dir()).collect();
        assert_eq!(kept, [false, false, true, true, true, true, true]);
    }

    #[test]
    fn failed_saves_do_not_push_real_backups_out() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        let real: Vec<PathBuf> = (0..BACKUPS_KEPT)
            .map(|_| change_cursor_and_circles(root.path(), &mine, &other).folder)
            .collect();
        std::fs::remove_file(other.dir.join("cursortrail.png")).unwrap();

        for _ in 0..3 {
            let swaps = [(cursors(), &other)];
            let colors = ColorChoices::default();
            save_changes(&mine, &swaps, &colors, &root.path().join("backups")).unwrap_err();
        }

        assert!(real.iter().all(|folder| folder.is_dir()));
        let kept = backup_folders(&root.path().join("backups/mine"));
        assert_eq!(kept, real, "a failed save leaves no backup of its own");
    }

    #[test]
    fn a_save_that_fails_while_writing_leaves_no_backup() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        write(&mine.dir.join("zz-last.wav/keep.txt"), "in the way");
        write(&other.dir.join("zz-last.wav"), "a sound");
        let other = Skin::load(other.dir).unwrap();

        let swaps = [(Target::Group(Group::Sounds), &other)];
        let colors = ColorChoices::default();
        save_changes(&mine, &swaps, &colors, &root.path().join("backups")).unwrap_err();

        assert!(backup_folders(&root.path().join("backups/mine")).is_empty());
    }

    #[test]
    fn a_missing_backup_file_stops_the_restore_before_the_skin_is_touched() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        let backup = change_cursor_and_circles(root.path(), &mine, &other);
        let changed = snapshot(&mine.dir);
        std::fs::remove_file(backup.folder.join("hitcircle.png")).unwrap();

        restore(&backup).unwrap_err();

        assert_eq!(snapshot(&mine.dir), changed);
    }

    #[test]
    fn an_ini_the_change_left_alone_is_not_put_back() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        write(&other.dir.join("menu-back.png"), "other menu-back.png");
        let other = Skin::load(other.dir).unwrap();
        let swaps = [(Target::Group(Group::Menus), &other)];
        let colors = ColorChoices::default();
        let backup = save_changes(&mine, &swaps, &colors, &root.path().join("backups")).unwrap();
        write(&mine.dir.join("skin.ini"), "edited since");

        restore(&backup).unwrap();

        assert_eq!(snapshot(&mine.dir)["skin.ini"], "edited since");
        assert_eq!(snapshot(&mine.dir)["menu-back.png"], "mine menu-back.png");
    }

    #[test]
    fn restoring_leaves_no_temporary_files() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        let backup = change_cursor_and_circles(root.path(), &mine, &other);
        // A folder where a file has to go back.
        std::fs::remove_file(mine.dir.join("hitcircle.png")).unwrap();
        write(&mine.dir.join("hitcircle.png/keep.txt"), "in the way");

        restore(&backup).unwrap_err();

        let names: Vec<String> = snapshot(&mine.dir).into_keys().collect();
        assert!(
            !names.iter().any(|n| n.contains(STAGING_PREFIX)),
            "{names:?}"
        );
    }

    #[test]
    fn lines_of_an_ini_that_is_not_utf8_keep_their_bytes() {
        let root = tempfile::tempdir().unwrap();
        let (mine, other) = two_skins(root.path());
        // Latin-1, as old editors on Windows save it.
        let ini = b"[General]\nName: caf\xe9 \x96 \xc3\nCursorRotate: 1\n";
        std::fs::write(mine.dir.join("skin.ini"), ini).unwrap();
        let mine = Skin::load(mine.dir).unwrap();

        change_cursor_and_circles(root.path(), &mine, &other);

        let after = std::fs::read(mine.dir.join("skin.ini")).unwrap();
        let name = b"Name: caf\xe9 \x96 \xc3\r\n";
        assert!(after.windows(name.len()).any(|w| w == name), "{after:?}");
    }
}
