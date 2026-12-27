//! Finding the osu! process. Works the same on Linux (Wine) and Windows:
//! in both cases the process is the Windows binary `osu!.exe`.
//! (On Linux the kernel cuts process names at 15 characters; this one fits.)

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

const OSU_EXE: &str = "osu!.exe";

/// The pid of the running osu! stable, if any.
///
/// Under Wine a few helper processes can also be called `osu!.exe` (e.g. the
/// launcher), so the one using the most memory is the game itself.
pub fn find_osu() -> Option<u32> {
    find_process_named(OSU_EXE)
}

fn find_process_named(name: &str) -> Option<u32> {
    let mut system = System::new().ok()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system
        .processes()
        .values()
        // On Linux sysinfo also lists threads, and osu!'s threads share its
        // name; keep only real processes.
        .filter(|process| process.thread_kind().is_none())
        .filter(|process| process.name().eq_ignore_ascii_case(name))
        .max_by_key(|process| process.memory())
        .map(|process| process.pid().as_u32())
}

/// Whether the process with this pid still exists.
pub fn is_alive(pid: u32) -> bool {
    let Ok(mut system) = System::new() else {
        return false;
    };
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing(),
    );
    system.process(pid).is_some()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::{
        path::Path,
        process::{Child, Command},
    };

    use super::*;

    /// A copy of `sleep` under another name, running for 30 seconds.
    fn spawn_renamed_sleep(directory: &Path, name: &str) -> Child {
        let renamed = directory.join(name);
        std::fs::copy("/bin/sleep", &renamed).unwrap();
        Command::new(&renamed).arg("30").spawn().unwrap()
    }

    fn stop(mut child: Child) {
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn find_process_named_matches_the_name_ignoring_case() {
        let directory = tempfile::tempdir().unwrap();
        let child = spawn_renamed_sleep(directory.path(), "osutest-7.exe");
        let pid = child.id();

        assert_eq!(find_process_named("OSUTEST-7.EXE"), Some(pid));
        assert_eq!(find_process_named("osutest-8.exe"), None);
        assert!(is_alive(pid));

        stop(child);
        assert_eq!(find_process_named("osutest-7.exe"), None);
        assert!(!is_alive(pid));
    }

    #[test]
    fn find_osu_finds_renamed_process() {
        if find_osu().is_some() {
            eprintln!("skipped: a real osu! is running and would be found instead");
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let child = spawn_renamed_sleep(directory.path(), OSU_EXE);
        let pid = child.id();

        assert_eq!(find_osu(), Some(pid));

        stop(child);
        assert_eq!(find_osu(), None);
    }
}
