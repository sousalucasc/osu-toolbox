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
    osu_processes().into_iter().next()
}

/// The pids of every running osu! stable, the biggest in memory first.
/// For telling several installs apart: the first one is what [`find_osu`] picks.
pub fn osu_processes() -> Vec<u32> {
    osu_pids_by_memory(running_processes())
}

/// What the choice of the osu! process needs to know about a process.
struct Candidate {
    pid: u32,
    name: String,
    is_thread: bool,
    memory: u64,
}

fn running_processes() -> Vec<Candidate> {
    let Ok(mut system) = System::new() else {
        return Vec::new();
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system
        .processes()
        .values()
        .map(|process| Candidate {
            pid: process.pid().as_u32(),
            name: process.name().to_string_lossy().into_owned(),
            is_thread: process.thread_kind().is_some(),
            memory: process.memory(),
        })
        .collect()
}

fn osu_pids_by_memory(processes: impl IntoIterator<Item = Candidate>) -> Vec<u32> {
    let mut osus: Vec<Candidate> = processes
        .into_iter()
        // On Linux sysinfo also lists threads, and osu!'s threads share its
        // name; keep only real processes.
        .filter(|process| !process.is_thread)
        .filter(|process| process.name.eq_ignore_ascii_case(OSU_EXE))
        .collect();
    osus.sort_by_key(|process| std::cmp::Reverse(process.memory));
    osus.into_iter().map(|process| process.pid).collect()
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

#[cfg(test)]
mod tests {
    use std::{
        io,
        path::Path,
        process::{Child, Command},
        time::Duration,
    };

    use super::*;

    fn candidate(pid: u32, name: &str, is_thread: bool, memory: u64) -> Candidate {
        Candidate {
            pid,
            name: name.to_string(),
            is_thread,
            memory,
        }
    }

    #[test]
    fn osu_pids_come_biggest_first_ignoring_case() {
        let processes = vec![
            candidate(1, "OSU!.EXE", false, 100),
            candidate(2, "osu!.exe", false, 900),
            candidate(3, "osu!.exe", false, 300),
            candidate(4, "firefox", false, 5000),
        ];
        assert_eq!(osu_pids_by_memory(processes), vec![2, 3, 1]);
    }

    #[test]
    fn osu_pids_skip_threads() {
        let processes = vec![
            candidate(1, "osu!.exe", true, 9000),
            candidate(2, "osu!.exe", false, 10),
        ];
        assert_eq!(osu_pids_by_memory(processes), vec![2]);
    }

    #[test]
    fn osu_pids_find_nothing_without_a_match() {
        assert!(osu_pids_by_memory(vec![candidate(1, "osu", false, 10)]).is_empty());
        assert!(osu_pids_by_memory(Vec::new()).is_empty());
    }

    #[cfg(target_os = "linux")]
    const SLEEP_EXE: &str = "/bin/sleep";
    #[cfg(target_os = "linux")]
    const SLEEP_ARGS: [&str; 1] = ["30"];
    #[cfg(windows)]
    const SLEEP_EXE: &str = r"C:\Windows\System32\PING.EXE";
    #[cfg(windows)]
    const SLEEP_ARGS: [&str; 3] = ["-n", "30", "127.0.0.1"];

    /// How often to start a program again when it is "busy": the file was
    /// just written, and another thread forking at that moment can hold a
    /// copy of the open file for a short while.
    const SPAWN_ATTEMPTS: u32 = 20;

    /// How many times to look for a program that has ended, 50 ms apart.
    const GONE_CHECKS: u32 = 100;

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

    /// A copy of a long-running program under the name `osu!.exe`.
    fn spawn_fake_osu(directory: &Path) -> Child {
        let fake_osu = directory.join(OSU_EXE);
        std::fs::copy(SLEEP_EXE, &fake_osu).unwrap();
        spawn_retrying_when_busy(Command::new(&fake_osu).args(SLEEP_ARGS))
    }

    fn kill_and_wait(child: &mut Child) {
        child.kill().unwrap();
        child.wait().unwrap();
    }

    /// Windows can still list a program for a moment after it ended.
    fn wait_until_gone(pid: u32) -> bool {
        for _ in 0..GONE_CHECKS {
            if !listed_as_osu(pid) && !is_alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn listed_as_osu(pid: u32) -> bool {
        running_processes()
            .iter()
            .any(|process| process.pid == pid && process.name == OSU_EXE && !process.is_thread)
    }

    #[test]
    fn a_renamed_program_is_listed_as_osu_while_it_runs() {
        let directory = tempfile::tempdir().unwrap();
        let mut child = spawn_fake_osu(directory.path());
        let pid = child.id();

        let listed = listed_as_osu(pid);
        let alive = is_alive(pid);
        kill_and_wait(&mut child);

        assert!(listed);
        assert!(alive);
    }

    #[test]
    fn a_killed_program_is_no_longer_listed() {
        let directory = tempfile::tempdir().unwrap();
        let mut child = spawn_fake_osu(directory.path());
        let pid = child.id();
        kill_and_wait(&mut child);

        assert!(wait_until_gone(pid));
    }
}
