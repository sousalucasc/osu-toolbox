//! Where things are on Windows.

use std::path::{Path, PathBuf};

use winreg::enums::HKEY_CLASSES_ROOT;
use winreg::RegKey;

use super::staged_path;

/// Keys that osu! stable registers when it associates with .osz/.osk files.
/// lazer uses other names, so the two can't be confused.
const REGISTRY_KEYS: [&str; 2] = [
    r"osustable.File.osz\shell\open\command",
    r"osustable.File.osk\shell\open\command",
];

/// Places osu! may be installed, best guess first: the Windows registry,
/// then the default `%LOCALAPPDATA%\osu!`.
pub fn osu_dir_candidates(_running_osu: Option<u32>) -> Vec<PathBuf> {
    let from_registry = REGISTRY_KEYS.iter().filter_map(|key| registry_dir(key));
    let default = std::env::var_os("LOCALAPPDATA").map(|dir| Path::new(&dir).join("osu!"));
    from_registry.chain(default).collect()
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

/// Starts `osu!.exe` with the `.osz`. The osu! that is open receives the file
/// from this one, which closes. Any osu! does, so the process is not needed.
pub fn send_to_osu(_pid: u32, osu_dir: &Path, osz: &Path) -> std::io::Result<()> {
    std::process::Command::new(osu_dir.join("osu!.exe"))
        .arg(osz)
        .spawn()?;
    Ok(())
}

/// The player's options file, `osu!.<user>.cfg`.
pub fn user_cfg(osu_dir: &Path) -> Option<PathBuf> {
    let user = std::env::var("USERNAME").ok()?;
    Some(osu_dir.join(format!("osu!.{user}.cfg")))
}

/// Whether the process with this id runs the `osu!.exe` of this folder.
pub fn is_this_install(pid: u32, osu_dir: &Path) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let Ok(mut system) = System::new() else {
        return false;
    };
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );
    let exe = osu_dir.join("osu!.exe");
    system
        .process(pid)
        .and_then(|process| process.exe())
        .is_some_and(|path| {
            path.to_string_lossy()
                .eq_ignore_ascii_case(&exe.to_string_lossy())
        })
}

/// The file of a release that is this app, as a Windows program.
pub const UPDATE_ASSET: &str = "osu-toolbox.exe";

/// The file an update replaces: the program that runs.
pub fn update_target() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// Puts `bytes` in place of the running program at `target`. Windows won't
/// overwrite a program that runs, so `self_replace` swaps it.
pub fn replace_file(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let staged = staged_path(target);
    let result = std::fs::write(&staged, bytes).and_then(|()| self_replace::self_replace(&staged));
    std::fs::remove_file(&staged).ok();
    result
}

/// Hides the system's pointer while it lives, as the skin's cursor takes its
/// place. Windows only applies this over this app's window.
pub struct HiddenPointer;

#[link(name = "user32")]
unsafe extern "system" {
    /// Adds to or takes from a counter; the pointer shows if it is not below 0.
    fn ShowCursor(show: i32) -> i32;
}

impl HiddenPointer {
    pub fn new() -> Self {
        // SAFETY: it takes a plain number and has no other requirements.
        unsafe { ShowCursor(0) };
        Self
    }
}

impl Drop for HiddenPointer {
    fn drop(&mut self) {
        // SAFETY: as above. It undoes what `new` did.
        unsafe { ShowCursor(1) };
    }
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
}
