//! Finding the running osu! processes. Works the same on Linux (Wine) and
//! Windows: in both cases the process is the Windows program `osu!.exe`.

use std::cmp::Reverse;

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

const OSU_EXE: &str = "osu!.exe";

/// What the choice of the osu! process needs to know about a process.
struct Candidate {
    pid: u32,
    name: String,
    memory: u64,
}

/// The ids of the running osu! processes, the biggest in memory first: under
/// Wine a few small helpers can also be called `osu!.exe`.
pub fn osu_processes() -> Vec<u32> {
    osu_pids_by_memory(running_processes())
}

fn running_processes() -> Vec<Candidate> {
    let Ok(mut system) = System::new() else {
        return Vec::new();
    };
    // Without `without_tasks`, Linux also lists every thread of every program,
    // which is slow, and osu!'s threads share its name.
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory().without_tasks(),
    );
    system
        .processes()
        .values()
        .map(|process| Candidate {
            pid: process.pid().as_u32(),
            name: process.name().to_string_lossy().into_owned(),
            memory: process.memory(),
        })
        .collect()
}

fn osu_pids_by_memory(processes: Vec<Candidate>) -> Vec<u32> {
    let mut osus: Vec<Candidate> = processes
        .into_iter()
        .filter(|process| process.name.eq_ignore_ascii_case(OSU_EXE))
        .collect();
    osus.sort_by_key(|process| Reverse(process.memory));
    osus.into_iter().map(|process| process.pid).collect()
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;
    use std::process::{Child, Command};
    use std::time::Duration;

    use super::*;

    fn candidate(pid: u32, name: &str, memory: u64) -> Candidate {
        Candidate {
            pid,
            name: name.to_string(),
            memory,
        }
    }

    #[test]
    fn osu_pids_come_biggest_first_ignoring_case() {
        let processes = vec![
            candidate(1, "OSU!.EXE", 100),
            candidate(2, "osu!.exe", 900),
            candidate(3, "osu!.exe", 300),
            candidate(4, "firefox", 5000),
        ];
        assert_eq!(osu_pids_by_memory(processes), vec![2, 3, 1]);
    }

    #[test]
    fn only_osu_itself_counts() {
        assert!(osu_pids_by_memory(vec![candidate(1, "osu", 10)]).is_empty());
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

    #[test]
    fn a_program_named_osu_is_found_while_it_runs() {
        let directory = tempfile::tempdir().unwrap();
        let mut fake_osu = spawn_fake_osu(directory.path());
        let found = osu_processes().contains(&fake_osu.id());
        fake_osu.kill().unwrap();
        fake_osu.wait().unwrap();
        assert!(found);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn running_programs_are_listed_without_their_threads() {
        let listed_pids = || -> Vec<u32> {
            let processes = running_processes();
            processes.iter().map(|process| process.pid).collect()
        };
        let own_thread_id = || -> u32 {
            let link = std::fs::read_link("/proc/thread-self").unwrap();
            link.file_name().unwrap().to_str().unwrap().parse().unwrap()
        };
        let in_a_thread = std::thread::spawn(move || (own_thread_id(), listed_pids()));
        let (thread_id, pids) = in_a_thread.join().unwrap();

        assert!(pids.contains(&std::process::id()));
        assert!(!pids.contains(&thread_id));
    }
}
