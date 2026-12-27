//! Updating the app from the latest GitHub release.

use std::fmt;
use std::io::{self, Read};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::platform;

const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/sousalucasc/osu-toolbox/releases/latest";
const CHECKSUMS_NAME: &str = "SHA256SUMS";
const MAX_RELEASE_JSON_BYTES: u64 = 4 << 20;
const MAX_DOWNLOAD_BYTES: u64 = 512 << 20;
/// A stalled connection must not hang an update forever.
const RELEASE_JSON_TIMEOUT: Duration = Duration::from_secs(60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
}

impl Release {
    fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

/// Where releases come from. The app talks to GitHub; tests talk to a fake.
pub trait Releases {
    fn latest(&self) -> io::Result<Release>;
    fn download(&self, url: &str) -> io::Result<Vec<u8>>;
}

/// The one source the app shares between checking and installing.
pub type SharedReleases = Arc<dyn Releases + Send + Sync>;

pub struct GitHubReleases {
    /// For the small JSON about a release: gives up soon.
    json_agent: ureq::Agent,
    /// For the files, which take longer.
    download_agent: ureq::Agent,
}

impl GitHubReleases {
    pub fn new() -> Self {
        Self {
            json_agent: agent_giving_up_after(RELEASE_JSON_TIMEOUT),
            download_agent: agent_giving_up_after(DOWNLOAD_TIMEOUT),
        }
    }
}

fn agent_giving_up_after(whole_request: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent("osu-toolbox")
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(Some(whole_request))
        .build()
        .into()
}

fn get(agent: &ureq::Agent, url: &str) -> io::Result<ureq::Body> {
    let response = agent.get(url).call().map_err(io::Error::other)?;
    Ok(response.into_body())
}

#[derive(Deserialize)]
struct ReleaseJson {
    tag_name: String,
    assets: Vec<AssetJson>,
}

#[derive(Deserialize)]
struct AssetJson {
    name: String,
    browser_download_url: String,
}

fn parse_release(json: &str) -> io::Result<Release> {
    let release: ReleaseJson = serde_json::from_str(json).map_err(io::Error::other)?;
    Ok(Release {
        version: release.tag_name,
        assets: release
            .assets
            .into_iter()
            .map(|asset| Asset {
                name: asset.name,
                url: asset.browser_download_url,
            })
            .collect(),
    })
}

impl Releases for GitHubReleases {
    fn latest(&self) -> io::Result<Release> {
        let mut json = String::new();
        get(&self.json_agent, LATEST_RELEASE_URL)?
            .into_reader()
            .take(MAX_RELEASE_JSON_BYTES)
            .read_to_string(&mut json)?;
        parse_release(&json)
    }

    fn download(&self, url: &str) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        get(&self.download_agent, url)?
            .into_reader()
            .take(MAX_DOWNLOAD_BYTES)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

#[derive(Debug)]
pub enum UpdateError {
    /// The release has no file for this system, or no checksums.
    MissingAsset(String),
    /// The download doesn't match what the release published.
    HashMismatch,
    /// The new app is in place but did not start.
    RestartFailed,
    Io(io::Error),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingAsset(name) => write!(f, "The release has no {name}."),
            Self::HashMismatch => write!(f, "The download is damaged, so nothing was changed."),
            Self::RestartFailed => {
                write!(f, "Updated, but couldn't restart. Open osu-toolbox again.")
            }
            Self::Io(error) => write!(f, "The update failed: {error}"),
        }
    }
}

impl From<io::Error> for UpdateError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Whether `latest` is a newer `major.minor.patch` than `current`. A leading
/// `v` is ignored, and a prerelease is never newer.
pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse_version(current), parse_version(latest)) {
        (Some(current), Some(latest)) => latest > current,
        _ => false,
    }
}

fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.strip_prefix('v').unwrap_or(text);
    if text.contains('-') {
        return None;
    }
    let mut parts = text.split('.').map(|part| part.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The latest release, if it is newer than this app.
pub fn newer_release(releases: &dyn Releases) -> Option<Release> {
    let release = releases.latest().ok()?;
    is_newer(env!("CARGO_PKG_VERSION"), &release.version).then_some(release)
}

/// Downloads this system's file of `release`, checks it against the release's
/// `SHA256SUMS` and puts it in place of `target`. Nothing changes unless the
/// check passes.
pub fn install(
    releases: &dyn Releases,
    release: &Release,
    target: &Path,
) -> Result<(), UpdateError> {
    let name = platform::UPDATE_ASSET;
    let asset = release
        .asset(name)
        .ok_or_else(|| UpdateError::MissingAsset(name.into()))?;
    let checksums = release
        .asset(CHECKSUMS_NAME)
        .ok_or_else(|| UpdateError::MissingAsset(CHECKSUMS_NAME.into()))?;

    let bytes = releases.download(&asset.url)?;
    let checksums = String::from_utf8_lossy(&releases.download(&checksums.url)?).into_owned();
    let expected = checksum_of(&checksums, name)
        .ok_or_else(|| UpdateError::MissingAsset(format!("{name} in {CHECKSUMS_NAME}")))?;
    if !expected.eq_ignore_ascii_case(&sha256_hex(&bytes)) {
        return Err(UpdateError::HashMismatch);
    }
    platform::replace_file(target, &bytes)?;
    Ok(())
}

/// Starts the updated app.
pub fn restart(target: &Path) -> Result<(), UpdateError> {
    Command::new(target)
        .spawn()
        .map(drop)
        .map_err(|_| UpdateError::RestartFailed)
}

/// The hash of `file` in `sha256sum` output: `<hex>  <file>` on each line.
fn checksum_of<'a>(checksums: &'a str, file: &str) -> Option<&'a str> {
    checksums.lines().find_map(|line| {
        let (hash, name) = line.split_once(' ')?;
        let name = name.trim_start_matches([' ', '*']);
        (name == file).then_some(hash)
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// Serves files from memory, by url, and a latest release if it has one.
    struct FakeReleases {
        latest: Option<Release>,
        files: Vec<(String, Vec<u8>)>,
    }

    impl Releases for FakeReleases {
        fn latest(&self) -> io::Result<Release> {
            self.latest
                .clone()
                .ok_or_else(|| io::Error::other("no release published"))
        }

        fn download(&self, url: &str) -> io::Result<Vec<u8>> {
            self.files
                .iter()
                .find(|(file_url, _)| file_url == url)
                .map(|(_, bytes)| bytes.clone())
                .ok_or_else(|| io::Error::other("404"))
        }
    }

    const NEW_APP: &[u8] = b"the new app";

    /// A release with the app and its checksums, where the checksums say
    /// `published_hash_of` was what got published.
    fn release_publishing(published_hash_of: &[u8]) -> (FakeReleases, Release) {
        let name = platform::UPDATE_ASSET;
        let sums = format!("{}  {name}\n", sha256_hex(published_hash_of));
        let releases = FakeReleases {
            latest: None,
            files: vec![
                ("app-url".into(), NEW_APP.to_vec()),
                ("sums-url".into(), sums.into_bytes()),
            ],
        };
        let release = Release {
            version: "v9.9.9".into(),
            assets: vec![
                Asset {
                    name: name.into(),
                    url: "app-url".into(),
                },
                Asset {
                    name: CHECKSUMS_NAME.into(),
                    url: "sums-url".into(),
                },
            ],
        };
        (releases, release)
    }

    fn installed_app(dir: &Path) -> PathBuf {
        let target = dir.join("osu-toolbox-installed");
        std::fs::write(&target, b"the old app").unwrap();
        target
    }

    #[test]
    fn is_newer_compares_numbers_not_text() {
        assert!(is_newer("0.1.0", "0.1.1"));
        assert!(is_newer("0.1.9", "0.2.0"));
        assert!(is_newer("0.9.0", "0.10.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.2.0", "0.1.9"));
    }

    #[test]
    fn is_newer_ignores_leading_v_and_prereleases() {
        assert!(is_newer("0.1.0", "v0.2.0"));
        assert!(!is_newer("0.2.0", "0.3.0-beta"));
        assert!(!is_newer("0.1.0", "not a version"));
    }

    fn release_with_version(version: &str) -> Release {
        Release {
            version: version.into(),
            assets: Vec::new(),
        }
    }

    fn releases_with_latest(latest: Option<Release>) -> FakeReleases {
        FakeReleases {
            latest,
            files: Vec::new(),
        }
    }

    #[test]
    fn a_newer_release_is_offered() {
        let releases = releases_with_latest(Some(release_with_version("v9999.0.0")));
        let offered = newer_release(&releases);
        assert_eq!(
            offered.map(|release| release.version).as_deref(),
            Some("v9999.0.0")
        );
    }

    #[test]
    fn the_same_version_is_not_offered() {
        let current = format!("v{}", env!("CARGO_PKG_VERSION"));
        let releases = releases_with_latest(Some(release_with_version(&current)));
        assert_eq!(newer_release(&releases), None);
    }

    #[test]
    fn no_answer_from_the_source_offers_nothing() {
        assert_eq!(newer_release(&releases_with_latest(None)), None);
    }

    #[test]
    fn install_refuses_on_hash_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let target = installed_app(dir.path());
        let (releases, release) = release_publishing(b"something else");
        let result = install(&releases, &release, &target);
        assert!(matches!(result, Err(UpdateError::HashMismatch)));
        assert_eq!(std::fs::read(&target).unwrap(), b"the old app");
    }

    #[test]
    fn install_refuses_when_the_release_has_no_file_for_this_system() {
        let dir = tempfile::tempdir().unwrap();
        let target = installed_app(dir.path());
        let (releases, mut release) = release_publishing(NEW_APP);
        release
            .assets
            .retain(|asset| asset.name != platform::UPDATE_ASSET);
        let result = install(&releases, &release, &target);
        assert!(matches!(result, Err(UpdateError::MissingAsset(_))));
        assert_eq!(std::fs::read(&target).unwrap(), b"the old app");
    }

    #[test]
    fn install_refuses_when_checksums_have_no_line_for_the_asset() {
        let dir = tempfile::tempdir().unwrap();
        let target = installed_app(dir.path());
        let (mut releases, release) = release_publishing(NEW_APP);
        releases.files[1].1 = format!("{}  some-other-file\n", sha256_hex(NEW_APP)).into_bytes();
        let result = install(&releases, &release, &target);
        assert!(matches!(result, Err(UpdateError::MissingAsset(_))));
        assert_eq!(std::fs::read(&target).unwrap(), b"the old app");
    }

    #[test]
    fn install_refuses_when_the_release_has_no_checksums() {
        let dir = tempfile::tempdir().unwrap();
        let target = installed_app(dir.path());
        let (releases, mut release) = release_publishing(NEW_APP);
        release.assets.retain(|asset| asset.name != CHECKSUMS_NAME);
        let result = install(&releases, &release, &target);
        assert!(matches!(result, Err(UpdateError::MissingAsset(_))));
        assert_eq!(std::fs::read(&target).unwrap(), b"the old app");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn install_replaces_target_when_hash_matches() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = installed_app(dir.path());
        let (releases, release) = release_publishing(NEW_APP);
        install(&releases, &release, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), NEW_APP);
        let mode = target.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "the new app can run");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn parse_release_reads_github_json() {
        let json = r#"{"tag_name":"v1.2.3","name":"x","assets":[
            {"name":"a.exe","browser_download_url":"https://example.test/a.exe","size":1}]}"#;
        let release = parse_release(json).unwrap();
        assert_eq!(release.version, "v1.2.3");
        assert_eq!(
            release.assets,
            vec![Asset {
                name: "a.exe".into(),
                url: "https://example.test/a.exe".into()
            }]
        );
    }

    #[test]
    fn checksum_of_finds_the_file_among_many() {
        let sums = "aaa  osu-toolbox.exe\nbbb *other\nccc  osu-toolbox-x86_64.AppImage\n";
        assert_eq!(
            checksum_of(sums, "osu-toolbox-x86_64.AppImage"),
            Some("ccc")
        );
        assert_eq!(checksum_of(sums, "other"), Some("bbb"));
        assert_eq!(checksum_of(sums, "missing"), None);
    }
}
