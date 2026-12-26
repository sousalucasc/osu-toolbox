//! Finds where osu! stable is installed.

use std::path::{Path, PathBuf};

use winreg::enums::HKEY_CLASSES_ROOT;
use winreg::RegKey;

/// Keys that osu! stable registers when it associates with .osz/.osk files.
/// lazer uses other names, so the two can't be confused.
const REGISTRY_KEYS: [&str; 2] = [
    r"osustable.File.osz\shell\open\command",
    r"osustable.File.osk\shell\open\command",
];

/// Looks, in order, at the `OSU_PATH` variable, the Windows registry and the
/// default `%LOCALAPPDATA%\osu!`. Only accepts folders that have `osu!.exe`.
pub fn find() -> Option<PathBuf> {
    let from_env = std::env::var_os("OSU_PATH").map(PathBuf::from);
    let from_registry = REGISTRY_KEYS.iter().filter_map(|key| registry_dir(key));
    let default = std::env::var_os("LOCALAPPDATA").map(|dir| Path::new(&dir).join("osu!"));

    from_env
        .into_iter()
        .chain(from_registry)
        .chain(default)
        .find(|dir| dir.join("osu!.exe").is_file())
}

fn registry_dir(key: &str) -> Option<PathBuf> {
    let command: String = RegKey::predef(HKEY_CLASSES_ROOT)
        .open_subkey(key)
        .ok()?
        .get_value("")
        .ok()?;
    dir_from_command(&command)
}

/// Extracts the folder from a command such as `"G:\osu\osu!.exe" "%1"`.
fn dir_from_command(command: &str) -> Option<PathBuf> {
    let exe = command.strip_prefix('"')?.split('"').next()?;
    Path::new(exe).parent().map(Path::to_path_buf)
}

/// Whether this osu! is open. It keeps the collections in memory and writes
/// them on exit, which would undo any change made meanwhile.
pub fn is_running(osu_dir: &Path) -> bool {
    process(osu_dir).is_some()
}

/// The id of this osu!'s process, if it is open.
pub fn process(osu_dir: &Path) -> Option<u32> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut system = System::new().ok()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );
    let exe = osu_dir.join("osu!.exe");
    let same = |path: &Path| {
        path.to_string_lossy()
            .eq_ignore_ascii_case(&exe.to_string_lossy())
    };
    system
        .processes()
        .values()
        .find(|p| p.exe().is_some_and(same))
        .map(|p| p.pid().as_u32())
}

/// Where the app keeps its own files, such as backups.
pub fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("osu-toolbox")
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
    let user = std::env::var("USERNAME").ok()?;
    let cfg = std::fs::read_to_string(osu_dir.join(format!("osu!.{user}.cfg"))).ok()?;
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

    #[test]
    fn extracts_dir_from_registry_command() {
        assert_eq!(
            dir_from_command(r#""D:\My Games\osu!\osu!.exe" "%1""#),
            Some(PathBuf::from(r"D:\My Games\osu!"))
        );
    }

    #[test]
    fn ignores_unquoted_command() {
        assert_eq!(dir_from_command(r"C:\osu\osu!.exe %1"), None);
    }

    #[test]
    fn notices_when_this_osu_is_open() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Any program that stays open for a while does the job.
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
