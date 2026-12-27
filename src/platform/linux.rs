//! Where things are on Linux, with osu! stable running under Wine.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use super::staged_path;

const PROC: &str = "/proc";

/// Places osu! may be installed, best guess first: the folder of the osu!
/// that is open, osu-winello's default, then the default Wine prefix.
///
/// `running_osu` is the process id of the osu! that is open, if any.
pub fn osu_dir_candidates(running_osu: Option<u32>) -> Vec<PathBuf> {
    let from_running_osu = running_osu.and_then(|pid| cwd_of(Path::new(PROC), pid));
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
    let modified = |path: &Path| -> Option<SystemTime> { path.metadata().ok()?.modified().ok() };
    std::fs::read_dir(osu_dir)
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

/// Hands the `.osz` to the osu! that is open as process `pid`, which imports
/// it. A new osu! would not do: it has to start inside the same Wine as the
/// open one.
pub fn send_to_osu(pid: u32, osu_dir: &Path, osz: &Path) -> io::Result<()> {
    wine_command(Path::new(PROC), pid, &osu_dir.join("osu!.exe"), osz)?.spawn()?;
    Ok(())
}

/// The command that starts `osu_exe osz` in the Wine that runs process `pid`:
/// its environment (so the same prefix) and its Wine.
fn wine_command(proc_root: &Path, pid: u32, osu_exe: &Path, osz: &Path) -> io::Result<Command> {
    let process = proc_root.join(pid.to_string());
    let environment = parse_environment(&std::fs::read(process.join("environ"))?)
        .into_iter()
        .filter(|(name, _)| !is_private_to_the_process(name))
        .collect::<Vec<_>>();
    let wine = wine_program(&environment, &process.join("exe"));
    let mut command = Command::new(wine);
    command
        .env_clear()
        .envs(environment)
        .arg(windows_path(osu_exe))
        .arg(windows_path(osz));
    Ok(command)
}

/// Wine hands each process an open connection to its server through
/// `WINESERVERSOCKET`. The number only means something inside that process, so
/// a new Wine given it fails with "Bad server socket" instead of connecting.
fn is_private_to_the_process(name: &OsStr) -> bool {
    name == "WINESERVERSOCKET"
}

/// Splits what `/proc/<pid>/environ` holds: `NAME=value` entries ending in NUL.
fn parse_environment(raw: &[u8]) -> Vec<(OsString, OsString)> {
    raw.split(|byte| *byte == 0)
        .filter_map(|entry| {
            let at = entry
                .iter()
                .position(|byte| *byte == b'=')
                .filter(|at| *at > 0)?;
            let (name, value) = entry.split_at(at);
            Some((
                OsStr::from_bytes(name).to_owned(),
                OsStr::from_bytes(&value[1..]).to_owned(),
            ))
        })
        .collect()
}

/// The Wine to run: the one the process names, the one beside its loader, or
/// the one on the PATH.
fn wine_program(environment: &[(OsString, OsString)], exe_link: &Path) -> PathBuf {
    let named = environment
        .iter()
        .find(|(name, _)| name == "WINELOADER")
        .map(|(_, value)| PathBuf::from(value));
    let beside_loader = std::fs::read_link(exe_link)
        .ok()
        .and_then(|loader| Some(loader.parent()?.join("wine")))
        .filter(|wine| wine.is_file());
    named
        .or(beside_loader)
        .unwrap_or_else(|| PathBuf::from("wine"))
}

/// How Wine sees a path: the whole file system is drive Z.
fn windows_path(path: &Path) -> String {
    format!("Z:{}", path.to_string_lossy().replace('/', "\\"))
}

/// The file of a release that is this app, as a Linux AppImage.
pub const UPDATE_ASSET: &str = "osu-toolbox-x86_64.AppImage";

/// The file an update replaces: the AppImage that runs, or nothing when the
/// app was started some other way.
pub fn update_target() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// Puts `bytes` in place of the app at `target`, ready to run. The new file is
/// written beside it first, so a failure leaves the old app as it was.
pub fn replace_file(target: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let staged = staged_path(target);
    let result = write_to_disk(&staged, bytes)
        .and_then(|()| std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)))
        .and_then(|()| std::fs::rename(&staged, target));
    if result.is_err() {
        std::fs::remove_file(&staged).ok();
    }
    result
}

/// Writes the file and waits until it is on the disk, so a crash right after
/// the rename can't leave an empty app.
fn write_to_disk(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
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

    const SPAWN_ATTEMPTS: u32 = 20;

    fn touch(dir: &Path, name: &str, age: Duration) {
        let file = File::create(dir.join(name)).unwrap();
        let modified = SystemTime::now() - age;
        file.set_times(FileTimes::new().set_modified(modified))
            .unwrap();
    }

    #[test]
    fn user_cfg_ignores_plain_osu_cfg() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "osu!.cfg", Duration::ZERO);
        touch(dir.path(), "osu!.a.cfg", Duration::from_secs(100));
        touch(dir.path(), "osu!.b.cfg", Duration::from_secs(10));
        assert_eq!(user_cfg(dir.path()), Some(dir.path().join("osu!.b.cfg")));
    }

    #[test]
    fn user_cfg_is_none_without_a_user_file() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "osu!.cfg", Duration::ZERO);
        assert_eq!(user_cfg(dir.path()), None);
    }

    /// A copy of `sleep` named `osu!.exe`, running inside `cwd`.
    fn spawn_fake_osu(copy_to: &Path, cwd: &Path) -> Child {
        let fake_osu = copy_to.join("osu!.exe");
        std::fs::copy("/bin/sleep", &fake_osu).unwrap();
        spawn_retrying_when_busy(Command::new(&fake_osu).arg("30").current_dir(cwd))
    }

    /// Starts the program again if it is "busy": the file was just written,
    /// and another thread forking at that moment can keep it busy for a
    /// short while.
    fn spawn_retrying_when_busy(command: &mut Command) -> Child {
        for _ in 1..SPAWN_ATTEMPTS {
            match command.spawn() {
                Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                other => return other.unwrap(),
            }
        }
        command.spawn().unwrap()
    }

    #[test]
    fn is_this_install_only_for_the_folder_it_runs_in() {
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

    fn fake_proc(environ: &[u8], loader: &Path) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("7")).unwrap();
        std::fs::write(root.path().join("7/environ"), environ).unwrap();
        std::os::unix::fs::symlink(loader, root.path().join("7/exe")).unwrap();
        root
    }

    fn command_for(root: &Path) -> Command {
        wine_command(
            root,
            7,
            Path::new("/g/osu!/osu!.exe"),
            Path::new("/t/a b.osz"),
        )
        .unwrap()
    }

    #[test]
    fn wine_command_prefers_wineloader() {
        let bin = tempfile::tempdir().unwrap();
        std::fs::write(bin.path().join("wine"), "").unwrap();
        let root = fake_proc(
            b"WINELOADER=/opt/wine/bin/wine\0A=b\0",
            &bin.path().join("wine-preloader"),
        );
        assert_eq!(command_for(root.path()).get_program(), "/opt/wine/bin/wine");
    }

    #[test]
    fn wine_command_uses_wine_next_to_loader() {
        let bin = tempfile::tempdir().unwrap();
        std::fs::write(bin.path().join("wine"), "").unwrap();
        let loader = bin.path().join("wine-preloader");
        let root = fake_proc(b"A=b\0", &loader);
        let wine = bin.path().join("wine");
        assert_eq!(command_for(root.path()).get_program(), wine.as_os_str());
    }

    #[test]
    fn wine_command_falls_back_to_path_wine() {
        let bin = tempfile::tempdir().unwrap();
        let root = fake_proc(b"A=b\0", &bin.path().join("wine-preloader"));
        assert_eq!(command_for(root.path()).get_program(), "wine");
    }

    #[test]
    fn wine_command_runs_with_only_the_process_environment() {
        use std::os::unix::fs::PermissionsExt;
        let bin = tempfile::tempdir().unwrap();
        let script = bin.path().join("fake-wine");
        std::fs::write(&script, "#!/bin/sh\nexec /usr/bin/env\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let environ = format!("WINEPREFIX=/p/x\0WINELOADER={}\0", script.display());
        let root = fake_proc(environ.as_bytes(), Path::new("/x/wine-preloader"));
        let output = command_for(root.path()).output().unwrap();
        let printed = String::from_utf8(output.stdout).unwrap();
        assert!(printed.lines().any(|line| line == "WINEPREFIX=/p/x"));
        // Cargo sets this for the tests, so the test itself has it.
        assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
        assert!(!printed.contains("CARGO_PKG_NAME="));
    }

    #[test]
    fn wine_command_leaves_out_the_server_socket_of_osu() {
        use std::os::unix::fs::PermissionsExt;
        let bin = tempfile::tempdir().unwrap();
        let script = bin.path().join("fake-wine");
        std::fs::write(&script, "#!/bin/sh\nexec /usr/bin/env\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let environ = format!(
            "WINEPREFIX=/p/x\0WINESERVERSOCKET=14\0WINELOADER={}\0",
            script.display()
        );
        let root = fake_proc(environ.as_bytes(), Path::new("/x/wine-preloader"));
        let output = command_for(root.path()).output().unwrap();
        let printed = String::from_utf8(output.stdout).unwrap();
        assert!(printed.lines().any(|line| line == "WINEPREFIX=/p/x"));
        assert!(!printed.contains("WINESERVERSOCKET="));
    }

    #[test]
    fn wine_command_passes_the_windows_paths() {
        let root = fake_proc(b"A=b\0", Path::new("/x/wine-preloader"));
        let command = command_for(root.path());
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["Z:\\g\\osu!\\osu!.exe", "Z:\\t\\a b.osz"]);
    }

    #[test]
    fn windows_path_maps_root_to_z() {
        assert_eq!(
            windows_path(Path::new("/home/a/b c.osz")),
            "Z:\\home\\a\\b c.osz"
        );
    }
}
