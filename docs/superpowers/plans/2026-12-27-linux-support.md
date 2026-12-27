# Linux Support Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** osu-toolbox runs on Linux (osu! stable under Wine) as well as Windows, with a shared memory-reader crate, a native folder picker, an in-app updater, and CI that tests PRs and releases an `.exe` plus an AppImage.

**Architecture:** OS differences live only in `src/platform/{windows,linux}.rs`, picked at compile time. Memory reading moves into the workspace crate `crates/osu-memory`, which the app reaches only through one adapter in `src/osu/live.rs`. The updater sits behind a trait in `src/update.rs`.

**Tech Stack:** Rust 2021, gpui-kit 1, sysinfo, read-process-memory, proc-maps, ureq + serde_json, self-replace, sha2, dirs. GitHub Actions on `windows-latest` and `ubuntu-22.04`, plus AppImage tooling.

**Spec:** `docs/superpowers/specs/2026-12-27-linux-support-design.md`. Read it before any task. Its "Calls made after the builder check" section is binding.

## Global Constraints

- One branch (`linux-support`), one PR to `sousalucasc/osu-toolbox`. Commits: no `Co-Authored-By` lines.
- No `#[cfg(windows)]` / `#[cfg(target_os)]` outside `src/platform/`, `Cargo.toml`, `crates/osu-memory/src/process_memory.rs` (if needed), and test gating.
- `crates/osu-memory`: MIT license, no dependency on the app, no UI, no osu! folder knowledge. Library errors are a crate `Error` type (or `io::Error`), not `anyhow`.
- Tests must fail when the behaviour they cover breaks. No tests of constants, of "it runs", or of mocks echoing input. Tests that need a real osu! install stay `#[ignore]`.
- Readable at a glance: plain `if`s, small well-named functions, short doc comments in the existing style.
- `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` pass on Linux at the end of every task (Windows is checked by CI).
- `Cargo.lock` is committed and updated with every dependency change (`--locked` is used in CI).

## Review Focus

1. Two osu! installs, or a Wine helper process also named `osu!.exe`. `is_running(osu_dir)` must only match this install (Task 4 test: a different install isn't reported as running).
2. A saved folder that was deleted or moved. The picker shows again, with no crash and no stale load (Task 4 test: a saved folder without `osu!.exe` is skipped).
3. An osu! process found, but memory unreadable (osu! still starting, or a different version). The app shows `Searching`/`Blocked`, never panics (Task 3 test with a fake that fails reads).
4. Linux `/proc/<pid>/environ` with no `WINELOADER`, and no `wine` next to the exe. The command falls back to `wine` on PATH (Task 6 test).
5. An update download whose hash doesn't match `SHA256SUMS`, or a release without the asset for this OS. Nothing is replaced, and the notice shows an error (Task 7 tests).

---

### Task 1: Workspace and the `osu-memory` base

**Files:**
- Modify: `Cargo.toml` (add `[workspace] members = [".", "crates/osu-memory"]`, move `windows-sys`/`winreg` under `[target.'cfg(windows)'.dependencies]`, depend on `osu-memory = { path = "crates/osu-memory" }`)
- Create: `crates/osu-memory/{Cargo.toml,LICENSE,src/lib.rs,src/source.rs,src/process_memory.rs,src/scan.rs,src/process.rs}`
- Source to port: `~/Projects/offset-suggester/src/memory/{mod,live,scan}.rs` and `src/process.rs` (Nyash's code, relicensed MIT)

**Interfaces:**
- Produces:
  - `pub trait MemSource { fn read(&self, addr: u64, buf: &mut [u8]) -> io::Result<()>; fn regions(&self) -> io::Result<Vec<Region>>; }`
  - `pub struct Region { start, end, readable, executable, name }` (as in offset-suggester)
  - `pub struct ProcessMemory` with `pub fn open(pid: u32) -> io::Result<Self>` implementing `MemSource` via `read-process-memory` + `proc-maps` on both OSes
  - `pub fn read_u32 / read_i32 / read_f64 / read_string(source, addr)` (typed little-endian reads; .NET string = u32 pointer → length at +4, UTF-16 at +8; cap length at 512 like the toolbox's `LONGEST_TEXT`)
  - `pub struct Pattern` + `pub fn scan_patterns(source, &[Pattern]) -> ...` (as offset-suggester)
  - `pub fn find_osu() -> Option<u32>` and `pub fn is_alive(pid: u32) -> bool` (name `osu!.exe`, case-insensitive, skip threads, most memory)
  - `pub mod fake` behind `#[cfg(any(test, feature = "fake"))]`: `FakeMemory` built from `(address, bytes)` blocks and regions, for this crate's and the app's tests (the app enables `features = ["fake"]` in `[dev-dependencies]`)

- [ ] **Step 1:** Copy the offset-suggester modules into the crate. Replace `anyhow` with `io::Result` or a small `Error` enum. Keep their tests and make them pass with `cargo test -p osu-memory`.
- [ ] **Step 2: Failing test** `scan_finds_pattern_split_across_chunk_edge`: a fake region where the pattern starts 3 bytes before a chunk boundary of the scan. The scan must return its address. Run it, and if it already passes, keep it as a regression test.
- [ ] **Step 3: Failing test** (Linux, `#[cfg(target_os = "linux")]`) `find_osu_finds_renamed_process`: copy `/bin/sleep` to `tempdir/osu!.exe`, spawn it with arg `30`, and assert `find_osu() == Some(child.id())`. Then kill it and assert `find_osu()` is `None` or another pid. On Windows the equivalent test uses `C:\Windows\System32\PING.EXE` (already a pattern in `src/osu/install.rs`). Mark both `#[ignore]` only if a real osu! is running locally. Otherwise they run in CI.
- [ ] **Step 4:** `cargo build` the app on Linux. It still fails in `src/osu/{install,live}.rs`, and that's expected until Tasks 3–4. Commit the crate and Cargo changes: `git commit -m "Add the osu-memory crate"`.

### Task 2: Song-select and offset readers in the crate

**Files:**
- Create: `crates/osu-memory/src/song_select.rs`, `crates/osu-memory/src/offsets.rs`
- Source to port: the memory logic of `src/osu/live.rs` (patterns `BEATMAP_CODE`, `SCREEN_CODE`, offsets `MD5`/`FOLDER`/`FILE`, `SONG_SELECTS`, `LAST_SCREEN`, settle and blank rules) and its tests. Also `local_offset`/`global_offset` plus their signatures from `~/Projects/offset-suggester/src/osu/{mod,signatures}.rs`.

**Interfaces:**
- Consumes: Task 1's `MemSource`, typed reads, `scan_patterns`.
- Produces:
  - `pub struct Picked { pub md5: String, pub folder: String, pub file: String }`
  - `pub enum Screen { Elsewhere, SongSelect(Option<Picked>) }`
  - `pub struct SongSelect<M: MemSource>` with `pub fn find(memory: M) -> Option<Self>` (scans for the two code patterns over executable regions below 4 GB) and `pub fn screen(&mut self) -> Option<Screen>` (`None` = addresses no longer valid, rescan). The two reads `SETTLE` apart must agree, and the `MOST_BLANKS` rule stays.
  - `pub fn local_offset(source, ...) -> io::Result<i32>`, `pub fn global_offset(source, ...) -> io::Result<i32>`, with signatures as in offset-suggester.

- [ ] **Step 1:** Move the toolbox's existing memory tests from `src/osu/live.rs` into `song_select.rs`, unchanged in what they assert, using `fake::FakeMemory`. Run them and watch them fail (no implementation yet).
- [ ] **Step 2:** Implement `SongSelect` by porting the logic. The tests pass.
- [ ] **Step 3:** Port offset-suggester's offset tests (fake memory with the signature bytes and values). Implement `offsets.rs` and make them pass.
- [ ] **Step 4:** Commit: `git commit -m "Read song select and offsets in osu-memory"`.

### Task 3: The app's adapter over `osu-memory`

**Files:**
- Modify: `src/osu/live.rs` (keep `Live` and `Watcher`, and remove the `Memory` trait, `Process` and the Windows API code)
- Modify: `Cargo.toml` (remove `windows-sys` if nothing else uses it: `grep -rn windows_sys src`)

**Interfaces:**
- Consumes: `osu_memory::{ProcessMemory, SongSelect, Screen, Picked}`.
- Produces:
  - `pub trait GameMemory { fn attach(&mut self, pid: u32) -> Attach; fn screen(&mut self) -> Option<Screen>; }`, where `pub enum Attach { Ready, Blocked, NotFound }`
  - `pub struct OsuMemory`, the only type in the app that names `osu_memory::ProcessMemory`/`SongSelect`
  - `Watcher::new()` uses `OsuMemory`, and `Watcher::with_memory(m: impl GameMemory + 'static)` is for tests. `Watcher::poll(&mut self, osu_dir: &Path) -> Live` and `delay()` keep their current signatures and behaviour (`Live::{Closed, Blocked, Searching, Elsewhere, SongSelect}`). `Picked` is re-exported from `osu_memory` so callers don't change.

- [ ] **Step 1: Failing tests** in `live.rs` with a fake `GameMemory`:
  - `poll_reports_blocked_when_attach_is_denied`
  - `poll_keeps_searching_when_patterns_are_missing`
  - `poll_rescans_after_screen_returns_none`: after `None`, the next poll calls `attach` again.

  Each asserts the exact `Live` value.
- [ ] **Step 2:** Implement the trait and adapter, and rewire `Watcher`. Tests pass. `cargo build` still fails only in `install.rs` (Task 4).
- [ ] **Step 3:** Commit: `git commit -m "Read osu! through an adapter over osu-memory"`.

### Task 4: Platform module and finding the osu! folder

**Files:**
- Create: `src/platform/mod.rs`, `src/platform/windows.rs`, `src/platform/linux.rs`, `src/settings.rs`
- Modify: `src/osu/install.rs`, `src/main.rs` (`mod platform; mod settings;`), `Cargo.toml` (`dirs`, `winreg` stays Windows-only)

**Interfaces:**
- Produces (`platform` re-exports the active OS's items; any other OS gets `compile_error!("osu-toolbox supports Windows and Linux")`):
  - `pub fn osu_dir_candidates() -> Vec<PathBuf>`
    - Windows: the registry keys, then `%LOCALAPPDATA%\osu!`
    - Linux: `/proc/<osu pid>/cwd`, then `~/.local/share/osu-wine/osu!`, then `${WINEPREFIX:-~/.wine}/drive_c/users/$USER/AppData/Local/osu!`
  - `pub fn data_dir() -> PathBuf`: `dirs::data_local_dir()` (fallback `temp_dir()`) joined with `osu-toolbox`
  - `pub fn user_cfg(osu_dir: &Path) -> Option<PathBuf>`
    - Windows: `osu!.{USERNAME}.cfg`
    - Linux: the newest `osu!.*.cfg` that isn't `osu!.cfg`
  - `pub fn is_this_install(pid: u32, osu_dir: &Path) -> bool`
    - Windows: the exe path equals `osu_dir/osu!.exe`, ignoring case
    - Linux: the canonical `/proc/<pid>/cwd` equals the canonical `osu_dir`
  - Linux helpers take a root parameter for tests: `cwd_of(proc_root: &Path, pid: u32)`, `newest_user_cfg(dir: &Path)`.
- `src/settings.rs`: `pub struct Settings { pub osu_dir: Option<PathBuf> }` with serde load and save at `platform::data_dir()/settings.json`. A missing or broken file means the defaults.
- `install.rs`:
  - `pub fn find() -> Option<PathBuf>`: `OSU_PATH`, then `Settings.osu_dir`, then `osu_dir_candidates()`, taking the first that holds `osu!.exe`. The ordering logic lives in `pub fn first_osu_dir(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf>`.
  - `pub fn is_osu_dir(dir: &Path) -> bool`
  - `pub fn process(osu_dir: &Path) -> Option<u32>` = `osu_memory::find_osu()` filtered by `platform::is_this_install`
  - `option()` uses `platform::user_cfg`
  - `data_dir()` delegates to `platform::data_dir()`
  - The registry code moves to `platform/windows.rs`.

- [ ] **Step 1: Failing tests:**
  - `first_osu_dir_skips_folders_without_osu_exe`
  - `first_osu_dir_keeps_order` (env, then saved, then candidates, all real temp folders)
  - Linux: `newest_user_cfg_ignores_plain_osu_cfg` (files `osu!.cfg`, `osu!.a.cfg` older, `osu!.b.cfg` newer → `osu!.b.cfg`)
  - Linux: `is_this_install_rejects_other_folder` (spawn a renamed `sleep` with `current_dir(a)` and assert true for `a`, false for `b`)
  - `settings_round_trip` and `broken_settings_file_gives_defaults`
- [ ] **Step 2:** Implement. Move the Windows-only tests in `install.rs` and `live.rs` behind `#[cfg(windows)]`. `cargo build` and `cargo test --workspace` pass on Linux.
- [ ] **Step 3:** Commit: `git commit -m "Find the osu! folder per platform"`.

### Task 5: Choose the folder in the app

**Files:**
- Modify: `src/store.rs` (the not-found path), `src/app.rs` (render the notice action), and the notice rendering in `src/ui/` wherever `Notice` is drawn

**Interfaces:**
- Consumes: `install::{find, is_osu_dir}`, `settings::Settings`.
- Produces: `Notice` gains `pub action: Option<NoticeAction>`, where `pub enum NoticeAction { ChooseOsuFolder, InstallUpdate }` (Task 7 uses the second). Existing constructors set `action: None`.

- [ ] **Step 1: Failing test** (gpui test-support, in `store.rs`) `choosing_a_folder_without_osu_exe_keeps_the_error`: call the store's `use_osu_dir(path, cx)` with a temp folder that has no `osu!.exe`. The notice is an error with `ChooseOsuFolder`, and nothing is saved. A second test, `choosing_a_valid_folder_saves_and_loads`: a temp folder with an empty `osu!.exe`, and the settings are saved with that path.
- [ ] **Step 2:** Implement:
  - not found: notice "osu! stable wasn't found. Choose the folder that has osu!.exe." with `ChooseOsuFolder`
  - the button calls `cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, .. })` and then `use_osu_dir`
  - invalid folder: error "That folder has no osu!.exe. Choose the osu! folder." and the same action.

  Use the existing notice and button styling. Long paths must truncate, not overflow. The button must be reachable by keyboard with an accessible name.
- [ ] **Step 3:** Commit: `git commit -m "Let people choose the osu! folder"`.

### Task 6: Sending difficulties to osu! on Linux

**Files:**
- Modify: `src/platform/{mod,windows,linux}.rs`, `src/osu/import.rs`

**Interfaces:**
- Produces: `pub fn send_to_osu(osu_dir: &Path, osz: &Path) -> io::Result<()>`.
  - Windows: spawn `osu_dir/osu!.exe osz`, as today.
  - Linux: the `osu!` process for this install is required. If it's missing, return an error whose text the UI shows as "Open osu! first." Linux helpers:
    - `pub fn wine_command(proc_root: &Path, pid: u32, osu_exe: &Path, osz: &Path) -> io::Result<Command>`. The environment comes from `proc_root/<pid>/environ` (NUL-separated, applied with `env_clear` + `envs`). The program is, in order: `WINELOADER` from that environment, `wine` next to the target of `proc_root/<pid>/exe`, then `wine`. The args are the Windows paths of `osu_exe` and `osz`.
    - `pub fn windows_path(path: &Path) -> String`: `/home/a/b c.osz` becomes `Z:\home\a\b c.osz`.

- [ ] **Step 1: Failing tests** (Linux) over a fake proc root in a tempdir (`<pid>/environ` file, `<pid>/exe` symlink):
  - `wine_command_prefers_wineloader`
  - `wine_command_uses_wine_next_to_loader`
  - `wine_command_falls_back_to_path_wine`
  - `wine_command_passes_the_process_environment` (`WINEPREFIX` present and the parent's unrelated var absent)
  - `windows_path_maps_root_to_z`

  Inspect the `Command` with `get_program`, `get_args` and `get_envs`.
- [ ] **Step 2:** Implement, and replace the direct spawn in `import.rs` with `platform::send_to_osu`.
- [ ] **Step 3:** Commit: `git commit -m "Send new difficulties to osu! under Wine"`.

### Task 7: In-app updater

**Files:**
- Create: `src/update.rs`
- Modify: `src/main.rs` / `src/app.rs` (check at launch, notice), `src/store.rs` or wherever notices are added, `Cargo.toml` (`self-replace`, `sha2`)

**Interfaces:**
- Produces:
  - `pub trait Releases { fn latest(&self) -> io::Result<Release>; fn download(&self, url: &str) -> io::Result<Vec<u8>>; }` with `GitHubReleases` (ureq, `https://api.github.com/repos/sousalucasc/osu-toolbox/releases/latest`, a generic `User-Agent: osu-toolbox`)
  - `pub struct Release { pub version: String, pub assets: Vec<Asset> }` and `pub struct Asset { pub name: String, pub url: String }`
  - `pub fn is_newer(current: &str, latest: &str) -> bool`: numeric `major.minor.patch`, a leading `v` is ignored, and a prerelease (`-…`) is never newer
  - `pub fn asset_name() -> &'static str`: `osu-toolbox.exe` on Windows and `osu-toolbox-x86_64.AppImage` on Linux (via a `platform` constant)
  - `pub fn target_file() -> Option<PathBuf>`: Windows `current_exe()`; Linux `$APPIMAGE`, or `None` when not an AppImage
  - `pub fn install(releases: &impl Releases, release: &Release, target: &Path) -> Result<(), UpdateError>`: download the asset and `SHA256SUMS`, check the sha256, then replace via `self_replace::self_replace` (Windows) or write to `target.new`, `chmod 755` and rename over `$APPIMAGE` (Linux), then restart (spawn the new file and quit)

- [ ] **Step 1: Failing tests** with a fake `Releases`:
  - `is_newer` cases `0.1.0<0.1.1`, `0.2.0>0.1.9`, the same version, `v0.2.0`, `0.3.0-beta`
  - `install_refuses_on_hash_mismatch` (target file unchanged)
  - `install_errors_when_asset_missing`
  - `install_replaces_target_when_hash_matches` (Linux path variant on a temp file)
- [ ] **Step 2:** Implement. At launch, run the check on the background executor, only in release builds, and only when `target_file()` is `Some`. On a newer release, add the notice "osu-toolbox {version} is out." with `NoticeAction::InstallUpdate`. Errors are silent at check time and shown in the notice at install time.
- [ ] **Step 3:** Commit: `git commit -m "Update the app from GitHub releases"`.

### Task 8: Packaging, CI, release, README

**Files:**
- Create: `packaging/linux/osu-toolbox.desktop`, `packaging/linux/osu-toolbox.png` (a simple 256×256 placeholder, which Nyash replaces), `packaging/linux/build-appimage.sh`, `.github/workflows/ci.yml`
- Modify: `.github/workflows/release.yml`, `README.md`, `scripts/licenses.py` (if it doesn't cover the workspace crate or fails on Linux)

**Requirements (from the spec):**
- `build-appimage.sh`: builds `target/release/osu-toolbox` into `osu-toolbox-x86_64.AppImage` plus `.zsync` using pinned linuxdeploy and appimagetool. It bundles ALSA and xkbcommon and excludes the Vulkan loader, libwayland*, libX11*, libxcb* and glibc. The update info is `gh-releases-zsync|sousalucasc|osu-toolbox|latest|osu-toolbox-x86_64.AppImage.zsync`. It runs locally too.
- `ci.yml`:
  - on `pull_request` + `workflow_dispatch`
  - `concurrency: { group: ci-${{ github.ref }}, cancel-in-progress: true }`
  - matrix `[windows-latest, ubuntu-22.04]`, `fail-fast: false`
  - `Swatinem/rust-cache@v2`; on Ubuntu, the apt packages gpui/rodio need (`libasound2-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev libx11-xcb-dev libxcb1-dev libfontconfig-dev libssl-dev pkg-config`, trimmed to what the build needs)
  - clippy `-D warnings`, then `cargo test --workspace --locked`
- `release.yml`:
  - `check-version` job
  - parallel `build-windows` and `build-linux` (ubuntu-22.04, cached, uploading artifacts)
  - `publish` (needs both): writes `SHA256SUMS` over the `.exe` and the AppImage, then `gh release create` with the tag's message and the `.exe`, AppImage, `.zsync`, `SHA256SUMS` and `THIRD-PARTY-LICENSES.txt`
  - no tests in the release
- README: Linux badge, and Getting started for Linux: download the AppImage, `chmod +x`, run. It works with osu! stable under Wine (osu-winello tested). Updates come in-app or through AppImage tools. Keep the current README style.

- [ ] **Step 1:** Write the files. Run `bash packaging/linux/build-appimage.sh` locally. It produces both files, and `./osu-toolbox-x86_64.AppImage --appimage-updateinformation` prints the update info.
- [ ] **Step 2:** Lint the workflows with `actionlint` if available (`pacman -Qi actionlint` / `go run` not required; skip if absent, and say so).
- [ ] **Step 3:** Commit: `git commit -m "Build and release a Linux AppImage"`.

### Task 9: Manual checks on Nyash's machine (Nyash does these)

- [ ] Run the AppImage with osu! (osu-winello) open: the folder is found on its own, and the Trainer's song-select follow works.
- [ ] Rename the osu! folder temporarily: the picker opens, choosing the right folder works and is remembered.
- [ ] Trainer → send a difficulty: osu! picks it up without F5.
- [ ] Open a PR: CI is green on both OSes.
