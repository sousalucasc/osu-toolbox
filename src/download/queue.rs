//! Downloads beatmap sets, a few at a time, trying each server in order.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::archive;
use super::server::{self, Breaks, Failure, Server};
use crate::links::MapLink;

/// The same as BBD's default, and within every server's limit.
const WORKERS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Waiting,
    /// Bytes so far and, if the server said it, the total.
    Downloading(Server, u64, Option<u64>),
    /// Saved in the Songs folder; osu! imports it next time it looks there.
    /// `None` if it was already there from an earlier download.
    Done(Option<Server>),
    NotFound,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Job {
    pub link: MapLink,
    pub state: State,
    /// The MD5 of each beatmap in the set, once downloaded.
    pub md5s: Vec<String>,
}

impl Job {
    pub fn is_finished(&self) -> bool {
        !matches!(self.state, State::Waiting | State::Downloading(..))
    }
}

#[derive(Default)]
struct Shared {
    jobs: Vec<Job>,
    paused: bool,
    workers: usize,
    breaks: Breaks,
}

#[derive(Clone, Default)]
pub struct Queue(Arc<Mutex<Shared>>);

impl Queue {
    fn edit<R>(&self, f: impl FnOnce(&mut Shared) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.edit(|s| s.jobs.clone())
    }

    pub fn is_running(&self) -> bool {
        self.edit(|s| s.workers > 0)
    }

    pub fn is_paused(&self) -> bool {
        self.edit(|s| s.paused)
    }

    /// Adds the links that are not in the queue yet and returns how many.
    pub fn add(&self, links: &[MapLink]) -> usize {
        self.edit(|s| {
            let before = s.jobs.len();
            for link in links {
                if !s.jobs.iter().any(|j| j.link == *link) {
                    s.jobs.push(Job {
                        link: *link,
                        state: State::Waiting,
                        md5s: Vec::new(),
                    });
                }
            }
            s.jobs.len() - before
        })
    }

    /// Removes a job; if it is being downloaded, the download stops.
    pub fn remove(&self, link: MapLink) {
        self.edit(|s| s.jobs.retain(|j| j.link != link));
    }

    pub fn clear_finished(&self) {
        self.edit(|s| s.jobs.retain(|j| !j.is_finished()));
    }

    /// Current downloads end; the next ones wait.
    pub fn pause(&self) {
        self.edit(|s| s.paused = true);
    }

    pub fn start(&self, songs_dir: &Path) {
        let missing = self.edit(|s| {
            s.paused = false;
            for job in &mut s.jobs {
                if let State::Failed(_) = job.state {
                    job.state = State::Waiting;
                }
            }
            let waiting = s.jobs.iter().filter(|j| j.state == State::Waiting).count();
            let missing = WORKERS.min(waiting).saturating_sub(s.workers);
            s.workers += missing;
            missing
        });
        for _ in 0..missing {
            let (queue, songs_dir) = (self.clone(), songs_dir.to_owned());
            std::thread::spawn(move || {
                let agent = server::agent();
                while let Some(link) = queue.next() {
                    let (state, md5s) = queue.download(&agent, link, &songs_dir);
                    queue.edit(|s| {
                        if let Some(job) = s.jobs.iter_mut().find(|j| j.link == link) {
                            job.state = state;
                            job.md5s = md5s;
                        }
                    });
                }
            });
        }
    }

    #[cfg(test)]
    pub fn finish_for_test(&self, link: MapLink, server: Server, md5s: &[&str]) {
        self.edit(|s| {
            for job in s.jobs.iter_mut().filter(|j| j.link == link) {
                job.state = State::Done(Some(server));
                job.md5s = md5s.iter().map(|m| (*m).into()).collect();
            }
        });
    }

    /// Takes the next job, or ends this worker if there is none.
    fn next(&self) -> Option<MapLink> {
        self.edit(|s| {
            let job = s
                .jobs
                .iter_mut()
                .find(|j| j.state == State::Waiting)
                .filter(|_| !s.paused);
            match job {
                Some(job) => {
                    job.state = State::Downloading(Server::ALL[0], 0, None);
                    Some(job.link)
                }
                None => {
                    s.workers -= 1;
                    None
                }
            }
        })
    }

    /// Updates a running job. False if it was removed from the queue.
    fn report(&self, link: MapLink, state: State) -> bool {
        self.edit(|s| {
            let job = s.jobs.iter_mut().find(|j| j.link == link);
            job.map(|j| j.state = state).is_some()
        })
    }

    fn download(
        &self,
        agent: &ureq::Agent,
        link: MapLink,
        songs_dir: &Path,
    ) -> (State, Vec<String>) {
        let set_id = match link {
            MapLink::Set(id) => id,
            MapLink::Map(id) => {
                let mut breaks = Breaks::default();
                match server::find_set(agent, id, &mut breaks) {
                    Ok(Some(set)) => set,
                    Ok(None) => return (State::NotFound, Vec::new()),
                    Err(failure) => return (State::Failed(describe(&failure)), Vec::new()),
                }
            }
        };

        // Downloaded before, and osu! has not imported it yet.
        if let Ok(md5s) = archive::beatmap_md5s(&songs_dir.join(format!("{set_id}.osz"))) {
            return (State::Done(None), md5s);
        }

        let mut problem = None;
        for server in Server::ALL {
            if let Some(time) = self.edit(|s| s.breaks.remaining(server)) {
                problem = Some(Failure::Unavailable(time));
                continue;
            }
            match self.download_from(agent, server, link, set_id, songs_dir) {
                Ok(md5s) => return (State::Done(Some(server)), md5s),
                Err(Failure::NotFound) => {}
                Err(failure) => {
                    if let Failure::Unavailable(time) = &failure {
                        self.edit(|s| s.breaks.add(server, *time));
                    }
                    problem = Some(failure);
                }
            }
        }
        match problem {
            Some(failure) => (State::Failed(describe(&failure)), Vec::new()),
            None => (State::NotFound, Vec::new()),
        }
    }

    fn download_from(
        &self,
        agent: &ureq::Agent,
        server: Server,
        link: MapLink,
        set_id: i32,
        songs_dir: &Path,
    ) -> Result<Vec<String>, Failure> {
        self.report(link, State::Downloading(server, 0, None));
        let mut response = server::get(agent, &server.download_url(set_id))?;
        let total = response.body().content_length();

        // osu! only looks at .osz files, so it never sees a half-done one.
        let partial = songs_dir.join(format!("{set_id}.osz.osu-toolbox"));
        archive::save(response.body_mut().as_reader(), &partial, |bytes| {
            self.report(link, State::Downloading(server, bytes, total))
        })
        .and_then(|()| archive::beatmap_md5s(&partial))
        .and_then(|md5s| {
            std::fs::rename(&partial, songs_dir.join(format!("{set_id}.osz")))?;
            Ok(md5s)
        })
        .map_err(|e| {
            let _ = std::fs::remove_file(&partial);
            Failure::Other(e.to_string())
        })
    }
}

fn describe(failure: &Failure) -> String {
    match failure {
        Failure::NotFound => "No server has it".into(),
        Failure::Unavailable(time) if *time > Duration::from_secs(90) => {
            format!("Servers busy, try again in {} min", time.as_secs() / 60 + 1)
        }
        Failure::Unavailable(_) => "Servers busy, try again in a minute".into(),
        Failure::Other(error) => error.clone(),
    }
}

/// `.osz` files waiting for osu! to import them.
pub fn waiting_for_import(songs_dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(songs_dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("osz")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_ignores_repeats_and_stops_workers() {
        let queue = Queue::default();
        let links = [MapLink::Set(1), MapLink::Set(2), MapLink::Set(1)];
        assert_eq!(queue.add(&links), 2);
        assert_eq!(queue.add(&links), 0);
        queue.edit(|s| s.workers = 1);
        assert_eq!(queue.next(), Some(MapLink::Set(1)));
        queue.remove(MapLink::Set(1));
        assert!(!queue.report(MapLink::Set(1), State::Waiting));
        queue.pause();
        assert_eq!(queue.next(), None);
        assert!(!queue.is_running());
    }

    #[test]
    #[ignore = "uses the network"]
    fn downloads_a_real_set() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let queue = Queue::default();
        // A set, one of its difficulties by id, and one that can't exist.
        queue.add(&[
            MapLink::Set(39804),
            MapLink::Map(75),
            MapLink::Set(999_999_999),
        ]);
        queue.start(&dir);
        while queue.is_running() {
            std::thread::sleep(Duration::from_millis(100));
        }
        for job in queue.jobs() {
            println!("{:?} {:?} {} beatmaps", job.link, job.state, job.md5s.len());
        }
        let jobs = queue.jobs();
        assert!(matches!(jobs[0].state, State::Done(_)));
        assert!(jobs[0]
            .md5s
            .iter()
            .any(|m| m == "da8aae79c8f3306b5d65ec951874a7fb"));
        assert!(matches!(jobs[1].state, State::Done(_)));
        assert_eq!(jobs[2].state, State::NotFound);
        assert_eq!(waiting_for_import(&dir).len(), 2);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            2,
            "leftover files"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "uses the network"]
    fn falls_back_to_the_next_server() {
        let dir = std::env::temp_dir().join(format!("osu-toolbox-fb-{}", std::process::id()));
        let link = MapLink::Set(1);
        let run = |down: &[Server]| {
            std::fs::create_dir_all(&dir).unwrap();
            let queue = Queue::default();
            queue.add(&[link]);
            for server in down {
                queue.edit(|s| s.breaks.add(*server, Duration::from_secs(300)));
            }
            queue.start(&dir);
            while queue.is_running() {
                std::thread::sleep(Duration::from_millis(50));
            }
            // Same folder again: nothing is downloaded twice.
            let again = Queue::default();
            again.add(&[link]);
            for server in Server::ALL {
                again.edit(|s| s.breaks.add(server, Duration::from_secs(300)));
            }
            again.start(&dir);
            while again.is_running() {
                std::thread::sleep(Duration::from_millis(50));
            }
            std::fs::remove_dir_all(&dir).unwrap();
            (queue.jobs()[0].state.clone(), again.jobs()[0].state.clone())
        };
        use Server::{Bbd, Catboy, OsuDirect};
        assert_eq!(run(&[]), (State::Done(Some(Bbd)), State::Done(None)));
        assert_eq!(run(&[Bbd]).0, State::Done(Some(Catboy)));
        assert_eq!(run(&[Bbd, Catboy]).0, State::Done(Some(OsuDirect)));
        assert!(matches!(run(&Server::ALL).0, State::Failed(_)));
    }
}
