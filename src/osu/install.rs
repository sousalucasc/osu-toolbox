//! Finds where osu! stable is installed.

use std::path::{Path, PathBuf};

use crate::platform;
use crate::settings::Settings;

/// Looks, in order, at the `OSU_PATH` variable, the folder the player picked
/// and the places this system usually has osu!. Only accepts folders that
/// have `osu!.exe`.
pub fn find() -> Option<PathBuf> {
    let from_env = std::env::var_os("OSU_PATH").map(PathBuf::from);
    let saved = Settings::load().osu_dir;
    first_osu_dir(
        from_env
            .into_iter()
            .chain(saved)
            .chain(platform::osu_dir_candidates()),
    )
}

/// The first folder that holds osu!.
pub fn first_osu_dir(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|dir| is_osu_dir(dir))
}

pub fn is_osu_dir(dir: &Path) -> bool {
    dir.join("osu!.exe").is_file()
}

/// Whether this osu! is open. It keeps the collections in memory and writes
/// them on exit, which would undo any change made meanwhile.
pub fn is_running(osu_dir: &Path) -> bool {
    process(osu_dir).is_some()
}

/// The id of this osu!'s process, if it is open.
pub fn process(osu_dir: &Path) -> Option<u32> {
    first_of_this_install(osu_memory::osu_processes(), |pid| {
        platform::is_this_install(pid, osu_dir)
    })
}

/// The first process that belongs to this install: another install, or a
/// helper that is also called `osu!.exe`, may be bigger and come first.
fn first_of_this_install(pids: Vec<u32>, is_this: impl Fn(u32) -> bool) -> Option<u32> {
    pids.into_iter().find(|pid| is_this(*pid))
}

/// Where the app keeps its own files, such as backups.
pub fn data_dir() -> PathBuf {
    platform::data_dir()
}

/// The beatmap folder. Players can change it, and the choice is stored in
/// `osu!.<user>.cfg`.
pub fn songs_dir(osu_dir: &Path) -> PathBuf {
    osu_dir.join(
        option(osu_dir, "BeatmapDirectory")
            .as_deref()
            .unwrap_or("Songs"),
    )
}

/// One of the player's options in osu!.
pub fn option(osu_dir: &Path, key: &str) -> Option<String> {
    let cfg = std::fs::read_to_string(platform::user_cfg(osu_dir)?).ok()?;
    config_value(&cfg, key)
}

fn config_value(cfg: &str, key: &str) -> Option<String> {
    cfg.lines()
        .filter_map(|line| line.split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}
#[cfg(test)]
mod tests {
    use super::*;

    fn osu_folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("osu!.exe"), "").unwrap();
        dir
    }

    #[test]
    fn first_osu_dir_skips_folders_without_osu_exe() {
        let empty = tempfile::tempdir().unwrap();
        let osu = osu_folder();
        let missing = empty.path().join("gone");
        let found = first_osu_dir([
            missing,
            empty.path().to_path_buf(),
            osu.path().to_path_buf(),
        ]);
        assert_eq!(found.as_deref(), Some(osu.path()));
        assert_eq!(first_osu_dir([empty.path().to_path_buf()]), None);
    }

    #[test]
    fn first_osu_dir_keeps_order() {
        let (from_env, saved, candidate) = (osu_folder(), osu_folder(), osu_folder());
        let found = first_osu_dir([
            from_env.path().to_path_buf(),
            saved.path().to_path_buf(),
            candidate.path().to_path_buf(),
        ]);
        assert_eq!(found.as_deref(), Some(from_env.path()));
    }

    #[test]
    fn first_of_this_install_skips_other_installs() {
        assert_eq!(
            first_of_this_install(vec![10, 20], |pid| pid == 20),
            Some(20)
        );
        assert_eq!(first_of_this_install(vec![10, 20], |_| false), None);
    }

    #[test]
    fn reads_a_value_from_the_config() {
        let cfg = "Skin = Cool\nBeatmapDirectory = D:\\Songs\nEmpty =\n";
        assert_eq!(config_value(cfg, "Skin").as_deref(), Some("Cool"));
        assert_eq!(
            config_value(cfg, "BeatmapDirectory").as_deref(),
            Some(r"D:\Songs")
        );
        assert_eq!(config_value(cfg, "Empty"), None);
        assert_eq!(config_value(cfg, "Missing"), None);
    }

    /// Any program that stays open for a while does the job.
    #[cfg(windows)]
    #[test]
    fn notices_when_this_osu_is_open() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(r"C:\Windows\System32\PING.EXE", dir.join("osu!.exe")).unwrap();
        assert!(!is_running(&dir));
        let mut child = std::process::Command::new(dir.join("osu!.exe"))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let open = is_running(&dir);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(open);
        assert!(!is_running(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
