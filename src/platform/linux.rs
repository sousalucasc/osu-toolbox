//! Where things are on Linux, with osu! stable running under Wine.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

const PROC: &str = "/proc";

/// Places osu! may be installed, best guess first: the folder of the osu!
/// that is open, osu-winello's default, then the default Wine prefix.
pub fn osu_dir_candidates() -> Vec<PathBuf> {
    let from_running_osu = osu_memory::find_osu().and_then(|pid| cwd_of(Path::new(PROC), pid));
    let from_winello = dirs::data_local_dir().map(|dir| dir.join("osu-wine/osu!"));
    from_running_osu
        .into_iter()
        .chain(from_winello)
        .chain(wine_prefix_osu_dir())
        .collect()
}

/// `${WINEPREFIX:-~/.wine}/drive_c/users/$USER/AppData/Local/osu!`
fn wine_prefix_osu_dir() -> Option<PathBuf> {
    let prefix = match std::env::var_os("WINEPREFIX") {
        Some(prefix) => PathBuf::from(prefix),
        None => dirs::home_dir()?.join(".wine"),
    };
    let user = std::env::var("USER").ok()?;
    Some(
        prefix
            .join("drive_c/users")
            .join(user)
            .join("AppData/Local/osu!"),
    )
}

/// The folder a process runs in. osu! runs inside its own folder.
fn cwd_of(proc_root: &Path, pid: u32) -> Option<PathBuf> {
    std::fs::read_link(proc_root.join(pid.to_string()).join("cwd")).ok()
}

/// The player's options file: the newest `osu!.<user>.cfg`. Wine does not
/// always tell us the user name, so the file itself says who played last.
pub fn user_cfg(osu_dir: &Path) -> Option<PathBuf> {
    newest_user_cfg(osu_dir)
}

fn newest_user_cfg(dir: &Path) -> Option<PathBuf> {
    let modified = |path: &Path| -> Option<SystemTime> { path.metadata().ok()?.modified().ok() };
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_user_cfg(path))
        .max_by_key(|path| modified(path))
}

/// `osu!.<user>.cfg`, but not the `osu!.cfg` that holds no player's options.
fn is_user_cfg(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name != "osu!.cfg" && name.starts_with("osu!.") && name.ends_with(".cfg")
}

/// Whether the process with this id runs inside this osu! folder.
pub fn is_this_install(pid: u32, osu_dir: &Path) -> bool {
    let Some(cwd) = cwd_of(Path::new(PROC), pid) else {
        return false;
    };
    match (cwd.canonicalize(), osu_dir.canonicalize()) {
        (Ok(cwd), Ok(osu_dir)) => cwd == osu_dir,
        _ => false,
    }
}

/// Hides the system's pointer while it lives. On Linux the window system
/// leaves the pointer alone, so this does nothing.
pub struct HiddenPointer;

impl HiddenPointer {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{File, FileTimes};
    use std::process::{Child, Command};
    use std::time::Duration;

    use super::*;

    fn touch(dir: &Path, name: &str, age: Duration) {
        let file = File::create(dir.join(name)).unwrap();
        let modified = SystemTime::now() - age;
        file.set_times(FileTimes::new().set_modified(modified))
            .unwrap();
    }

    #[test]
    fn newest_user_cfg_ignores_plain_osu_cfg() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "osu!.cfg", Duration::ZERO);
        touch(dir.path(), "osu!.a.cfg", Duration::from_secs(100));
        touch(dir.path(), "osu!.b.cfg", Duration::from_secs(10));
        assert_eq!(
            newest_user_cfg(dir.path()),
            Some(dir.path().join("osu!.b.cfg"))
        );
    }

    #[test]
    fn newest_user_cfg_is_none_without_a_user_file() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "osu!.cfg", Duration::ZERO);
        assert_eq!(newest_user_cfg(dir.path()), None);
    }

    /// A copy of `sleep` named `osu!.exe`, running inside `cwd`.
    fn spawn_fake_osu(copy_to: &Path, cwd: &Path) -> Child {
        let fake_osu = copy_to.join("osu!.exe");
        std::fs::copy("/bin/sleep", &fake_osu).unwrap();
        Command::new(&fake_osu)
            .arg("30")
            .current_dir(cwd)
            .spawn()
            .unwrap()
    }

    #[test]
    fn is_this_install_rejects_other_folder() {
        let (a, b, bin) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let mut child = spawn_fake_osu(bin.path(), a.path());
        let in_a = is_this_install(child.id(), a.path());
        let in_b = is_this_install(child.id(), b.path());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(in_a);
        assert!(!in_b);
    }

    #[test]
    fn cwd_of_follows_the_link_under_the_given_root() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("42")).unwrap();
        std::os::unix::fs::symlink("/some/osu!", root.path().join("42/cwd")).unwrap();
        assert_eq!(cwd_of(root.path(), 42), Some(PathBuf::from("/some/osu!")));
        assert_eq!(cwd_of(root.path(), 43), None);
    }
}
