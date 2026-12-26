//! The beatmap servers, in the order they are tried.

use std::io::Read;
use std::time::{Duration, Instant};

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Server {
    /// The one Batch Beatmap Downloader uses.
    Bbd,
    Catboy,
    OsuDirect,
}

impl Server {
    pub const ALL: [Server; 3] = [Server::Bbd, Server::Catboy, Server::OsuDirect];

    pub fn name(self) -> &'static str {
        match self {
            Server::Bbd => "BBD",
            Server::Catboy => "catboy.best",
            Server::OsuDirect => "osu.direct",
        }
    }

    pub fn download_url(self, set_id: i32) -> String {
        match self {
            Server::Bbd => format!("https://direct.nzbasic.com/{set_id}.osz"),
            Server::Catboy => format!("https://catboy.best/d/{set_id}"),
            Server::OsuDirect => format!("https://osu.direct/api/d/{set_id}"),
        }
    }

    /// Where to look up a difficulty. BBD can't do that.
    fn map_url(self, map_id: i32) -> Option<String> {
        match self {
            Server::Bbd => None,
            Server::Catboy => Some(format!("https://catboy.best/api/v2/b/{map_id}")),
            Server::OsuDirect => Some(format!("https://osu.direct/api/v2/b/{map_id}")),
        }
    }
}

pub const BBD_INDEX_URL: &str = "https://v2.nzbasic.com/v2/hashMap";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The server answered that it does not have it.
    NotFound,
    /// Asked to slow down, or down for now. Wait this long to ask again.
    Unavailable(Duration),
    Other(String),
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(concat!("osu-toolbox/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .build()
        .into()
}

type Response = ureq::http::Response<ureq::Body>;

pub fn get(agent: &ureq::Agent, url: &str) -> Result<Response, Failure> {
    let response = agent.get(url).call().map_err(|e| match e {
        // Offline, DNS and timeouts: worth another try soon.
        ureq::Error::Io(_)
        | ureq::Error::Timeout(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed => Failure::Unavailable(Duration::from_secs(20)),
        e => Failure::Other(e.to_string()),
    })?;
    match response.status().as_u16() {
        200..=299 => Ok(response),
        404 | 410 => Err(Failure::NotFound),
        429 | 500..=599 => {
            let seconds = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.trim().parse().ok())
                .unwrap_or(30u64);
            Err(Failure::Unavailable(Duration::from_secs(
                seconds.clamp(5, 3600),
            )))
        }
        code => Err(Failure::Other(format!("the server answered {code}"))),
    }
}

fn get_json(agent: &ureq::Agent, url: &str) -> Result<Value, Failure> {
    let mut text = String::new();
    get(agent, url)?
        .body_mut()
        .as_reader()
        .take(4 << 20)
        .read_to_string(&mut text)
        .map_err(|e| Failure::Other(e.to_string()))?;
    serde_json::from_str(&text).map_err(|e| Failure::Other(e.to_string()))
}

fn set_id(beatmap: &Value) -> Option<i32> {
    let id = beatmap.get("beatmapset_id")?.as_i64()?;
    i32::try_from(id).ok().filter(|id| *id > 0)
}

/// Remembers which servers asked for a break.
#[derive(Debug, Default)]
pub struct Breaks(Vec<(Server, Instant)>);

impl Breaks {
    pub fn remaining(&self, server: Server) -> Option<Duration> {
        let (_, until) = self.0.iter().find(|(s, _)| *s == server)?;
        until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
    }

    pub fn add(&mut self, server: Server, time: Duration) {
        self.0.retain(|(s, _)| *s != server);
        self.0.push((server, Instant::now() + time));
    }
}

/// Asks each server in order for the set of a difficulty. `Ok(None)` means that
/// every server answered and none has it.
pub fn find_set(
    agent: &ureq::Agent,
    map_id: i32,
    breaks: &mut Breaks,
) -> Result<Option<i32>, Failure> {
    let mut skipped = None;
    for server in Server::ALL {
        let Some(url) = server.map_url(map_id) else {
            continue;
        };
        if let Some(time) = breaks.remaining(server) {
            skipped = Some(Failure::Unavailable(time));
            continue;
        }
        match get_json(agent, &url) {
            Ok(beatmap) => {
                if let Some(id) = set_id(&beatmap) {
                    return Ok(Some(id));
                }
            }
            Err(Failure::NotFound) => {}
            Err(failure) => {
                if let Failure::Unavailable(time) = &failure {
                    breaks.add(server, *time);
                }
                skipped = Some(failure);
            }
        }
    }
    skipped.map_or(Ok(None), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaks_expire_and_are_per_server() {
        let mut breaks = Breaks::default();
        breaks.add(Server::Bbd, Duration::from_secs(60));
        breaks.add(Server::Catboy, Duration::ZERO);
        assert!(breaks.remaining(Server::Bbd).is_some());
        assert!(breaks.remaining(Server::Catboy).is_none());
        assert!(breaks.remaining(Server::OsuDirect).is_none());
    }

    #[test]
    #[ignore = "uses the network"]
    fn finds_a_known_beatmap_on_the_real_servers() {
        let (agent, mut breaks) = (agent(), Breaks::default());
        assert_eq!(find_set(&agent, 129891, &mut breaks), Ok(Some(39804)));
        assert_eq!(find_set(&agent, 2_000_000_000, &mut breaks), Ok(None));
    }
}
