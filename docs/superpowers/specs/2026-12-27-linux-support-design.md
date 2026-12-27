# Linux support for osu-toolbox

Date: 2026-12-27. Status: approved; Nyash asked Claude to carry on to the plan and build while away.

## Intent

osu-toolbox only runs on Windows today. Nyash plays osu! stable on Linux through Wine
(osu-winello) and wants the toolbox to work there too, shipped by the same release pipeline. Along the
way the Windows-only parts get restructured so the rest of the app doesn't care which OS it runs on, and
the memory reader becomes its own crate that Nyash's other osu! apps can share later.

Nyash co-maintains the repo with sousalucasc and has permission to change it freely. Everything lands in
**one PR**.

## Goals

- The app builds and runs on Linux (x86_64) with osu! stable under Wine, and keeps working on Windows.
- Each OS has its own way of finding the osu! folder. When nothing is found, the user picks the folder
  in the OS's native folder picker, and the choice is remembered.
- Memory reading lives in a workspace crate, `crates/osu-memory`, that the app reaches only through an
  adapter. Swapping the reader later means changing the adapter or the crate, and nothing else.
- Sending a new difficulty to osu! (the Trainer) works on Linux.
- The app updates itself on both OSes. On Linux it also carries standard AppImage update data.
- CI: a fast check on every PR (both OSes), and a release on `v*` tags that publishes the Windows `.exe`
  and the Linux AppImage.

## Non-goals

- osu!lazer, macOS, ARM, and osu! running natively on Linux (it can't).
- A plain Linux binary in the release. The AppImage replaces it.
- A script that installs system libraries (maybe later).
- A "change osu! folder" setting. The picker only shows when no folder is found or the saved one is gone.
- Readers in `osu-memory` that no app needs yet (gameplay, hit errors, replay flag stay in
  offset-suggester for now).

## Anti-goals

- Tests that can't fail. Every test must break when the behaviour it covers breaks. No tests that only
  check that code runs, that a constant is a constant, or that a mock returns what it was given.
- `#[cfg(windows)]` scattered through business logic. OS differences live in one place.
- Writing to osu!'s memory or injecting anything. The reader only reads.
- Slow CI: no step that isn't needed, caches on every job, jobs that can run in parallel do.

## Constraints

- Rust 2021 edition, `gpui-kit` 1 for the UI. Keep the existing crate choices and code style (short
  doc comments, plain names, small functions).
- Existing tests that need a real osu! install are `#[ignore]`d and stay that way.
- Linux blocks reading other processes' memory by default (`kernel.yama.ptrace_scope = 1`), but Wine sets
  `PR_SET_PTRACER_ANY` for its processes, so reading osu! works without root, the way tosu and
  offset-suggester do it.
- The repo has no LICENSE file. `crates/osu-memory` gets MIT (Nyash wrote offset-suggester's reader, so
  it can be relicensed). `scripts/licenses.py` must still produce `THIRD-PARTY-LICENSES.txt` that
  covers the workspace.

## Approaches

**OS selection.**
- A. Picked: choose the OS when building. The app has `src/platform/` with `windows.rs` and `linux.rs`,
  one is compiled in with `#[cfg(target_os = ...)]`, and both expose the same items. Any other OS fails
  with `compile_error!`. A Linux binary can't run on Windows, so a runtime check adds nothing.
- B. Rejected: a runtime OS-detection crate (`os_info` or similar). It would choose at runtime between
  code paths that only compile on one OS anyway.
- C. Rejected: `#[cfg]` scattered inline in `install.rs`, `live.rs` and `import.rs`. Hard to read and to
  extend.

**Memory reading.**
- A. Picked: one implementation for both OSes, using `read-process-memory` and `proc-maps` (what
  offset-suggester uses; both support Windows and Linux). The toolbox's song-select beatmap logic moves
  into the crate on top of offset-suggester's base layer (process finding, `MemSource`, pattern scan,
  typed reads). Where the two readers do the same job, keep whichever is more robust and say which in the
  PR. The toolbox's `windows-sys` reader goes away if the crates cover it.
- B. Rejected: keep `windows-sys` on Windows and write raw `process_vm_readv` and `/proc/<pid>/maps` code
  for Linux. That's two implementations to maintain, when the crates already wrap both.

**Auto-update (Nyash: "why not both?").**
- Picked: both. The in-app updater works for everyone. The AppImage update data (`.zsync` and embedded
  update info) works with Gear Lever, AppImageLauncher and AppImageUpdate.

## Design

### Workspace

```
Cargo.toml                 # [workspace] members = [".", "crates/osu-memory"]
crates/osu-memory/         # MIT, no dependency on the app
src/platform/{mod,windows,linux}.rs
src/osu/install.rs         # folder search, uses platform
src/osu/live.rs            # Watcher + adapter over osu-memory
src/osu/import.rs          # uses platform to send .osz to osu!
src/update.rs              # updater behind a small trait
packaging/linux/           # .desktop file, AppImage recipe
```

`windows-sys` and `winreg` move under `[target.'cfg(windows)'.dependencies]`. Linux-only crates go
under `cfg(target_os = "linux")`.

### `osu-memory` crate

Public surface (names can change if better ones fit):

- `find_osu() -> Option<Pid>`: the `osu!.exe` process. Match by **process name**, not exe path, because
  under Wine the exe is the Wine loader. Skip threads (`thread_kind().is_none()`) and take the process
  using the most memory (Wine helpers also carry the name), as offset-suggester does.
- `trait MemSource { read(addr, buf); regions() }` with `ProcessMemory` (real) and a fake for tests.
- Pattern scan and little-endian typed reads (osu! stable is 32-bit: pointers are 4 bytes).
- Readers: everything the toolbox's `live.rs` Watcher uses today (the beatmap open in song select, plus
  whatever status it needs), the beatmap's **local offset**, and the **global offset**, ported from
  offset-suggester.

The crate never touches the filesystem layout of osu! or the UI. It doesn't know about Wine beyond the
process-name rule.

### Adapter in the app

The app defines its own trait for what it needs from the game, e.g.
`trait GameMemory { fn picked_beatmap(&mut self) -> Option<Picked>; }`. `live.rs`'s `Watcher` depends
on the trait. One adapter type implements it with `osu-memory`. Nothing outside the adapter imports
`osu-memory`. A future reader (Nyash's own crate in its own repo) replaces the adapter only.

### Platform module

Each of `windows.rs` and `linux.rs` provides:

- `osu_dir_candidates() -> Vec<PathBuf>`, in search order:
  - Windows: the registry keys used today, then `%LOCALAPPDATA%\osu!`.
  - Linux:
    1. the running osu!'s working directory (`/proc/<pid>/cwd`, as tosu does)
    2. `~/.local/share/osu-wine/osu!` (osu-winello)
    3. `$WINEPREFIX` (or `~/.wine`) `/drive_c/users/$USER/AppData/Local/osu!`
- `data_dir()`: use the `dirs` crate's `data_local_dir()` joined with `osu-toolbox`. That gives
  `%LOCALAPPDATA%\osu-toolbox` on Windows, so existing backups stay put, and `~/.local/share/osu-toolbox`
  on Linux.
- `user_cfg(osu_dir)`: Windows `osu!.<USERNAME>.cfg` as today. Linux: the most recently modified
  `osu!.*.cfg` that isn't `osu!.cfg`. (Under Wine the Windows username is usually `$USER`, but not
  always.)
- `send_to_osu(osu_dir, osz)`: see Import below.
- `is_running(osu_dir)`: osu! is running **and** is this install. Windows compares the exe path as today.
  Linux compares the process's cwd to `osu_dir`. It must never report a different install.

### Finding the osu! folder

`install::find()` tries, in order:
1. `OSU_PATH`
2. the saved choice (`data_dir()/settings.json`; `serde_json` is already a dependency)
3. the platform candidates

It accepts the first folder that contains `osu!.exe`.

When nothing is found, the current notice ("Set the OSU_PATH environment variable") is replaced with a
notice that has a **Choose folder** button:

```
osu! stable wasn't found.  Choose the folder that has osu!.exe.   [Choose folder]
```

The button opens gpui's native folder picker (`cx.prompt_for_paths`, directories only, single pick). That
picker uses the xdg desktop portal on Linux and the system dialog on Windows, so no new dependency is
needed. If the folder has no `osu!.exe`, the notice says so and the button opens the picker again. On
success the choice is saved and the store loads as it does at startup today. Use the app's existing
notice and button components. Follow Nyash's UI workflow (CLAUDE.md) at the size this needs: copy
(`better-writing`), keyboard and screen reader (`better-accessibility`), long paths (`break-ui`).

### Import (sending a new difficulty)

- Windows: unchanged (`osu!.exe <file.osz>`; the open osu! receives it).
- Linux: the open osu! is required. Run osu!.exe through the **same Wine** the running osu! uses:
  - the `wine` binary sits next to `/proc/<pid>/exe` (the Wine loader)
  - the environment comes from `/proc/<pid>/environ`, which carries `WINEPREFIX`, fsync and audio
    variables
  - the `.osz` path becomes a Windows path, `Z:` plus backslashes.

  If osu! isn't open, show "Open osu! first" instead of guessing a Wine setup. The functions that work
  out the command take the `/proc` root as a parameter, so tests can use a fake directory.

### Auto-update

- Behind a small trait (check latest release, download, install, restart) so the source can change.
  Implement it with `self_update` (GitHub backend, rustls). If that drags in a second HTTP stack next
  to `ureq`, use `ureq` and `self-replace` instead.
- Checks **once at launch**, in the background, silently. No network or a GitHub error means nothing is
  shown. Never in debug builds. On Linux only when running as an AppImage (`$APPIMAGE` is set).
- When a newer version exists, a notice says "osu-toolbox X.Y.Z is out" with an **Update** button. The
  button downloads, replaces the file and restarts the app. On Linux the file replaced is `$APPIMAGE`,
  not `current_exe()` (that's inside the mounted image). Errors show in the notice. Nothing happens
  without a click.
- Assets it looks for: `osu-toolbox.exe` and `osu-toolbox-x86_64.AppImage`.

### Linux packaging

- AppImage built in CI on **ubuntu-22.04**, not ubuntu-latest, so the image needs an older glibc and runs
  on more distros.
- Bundle the libraries most likely to be missing (ALSA, xkbcommon). Leave the graphics driver (Vulkan
  loader and ICDs), Wayland/X11 and the glibc to the system.
- Embedded update info `gh-releases-zsync|sousalucasc|osu-toolbox|latest|osu-toolbox-x86_64.AppImage.zsync`,
  and the `.zsync` file is uploaded with the release.
- `packaging/linux/osu-toolbox.desktop`. The repo has no app icon, so add a simple placeholder PNG and
  tell Nyash it needs a real one.
- Tool choice (linuxdeploy plus appimagetool, or `cargo-appimage`) is the builder's. Pin versions.

### Tests

Only tests that fail when the behaviour breaks:

- `osu-memory`: pattern scan found / not found / at a region edge; typed reads; the song-select beatmap
  reader and both offset readers over fake memory (port the existing ones); `find_osu` finds a renamed
  copy of a harmless system binary run as `osu!.exe` and ignores other processes (Windows: the existing
  PING.EXE trick; Linux: a copy of `sleep`).
- Platform, Linux: candidate order; picking the newest `osu!.*.cfg` and ignoring `osu!.cfg`; `Z:` path
  conversion; working out the Wine command and environment from a fake `/proc/<pid>`;
  `is_running` false for a different install.
- Folder search: `OSU_PATH` beats the saved choice, which beats candidates; a folder without `osu!.exe`
  is skipped.
- Updater: version comparison (newer, same, older, prerelease) and choosing the asset for the OS.
- Existing Windows-only tests get `#[cfg(windows)]`. Tests that need real osu! stay `#[ignore]`.

### CI

`.github/workflows/ci.yml`, on `pull_request` (and `workflow_dispatch`):
- matrix `windows-latest`, `ubuntu-22.04`, `fail-fast: false`
- `concurrency` cancels older runs of the same PR
- `Swatinem/rust-cache`; on Linux, `apt-get install` only the packages gpui and rodio need to build
- `cargo clippy --workspace --all-targets --locked -- -D warnings`, then
  `cargo test --workspace --locked`
- if clippy floods on existing code, drop it to tests only and tell Nyash rather than rewriting
  unrelated code

`.github/workflows/release.yml`, on `v*` tags:
1. version check (as today)
2. parallel `build-windows` (`.exe`) and `build-linux` (AppImage plus `.zsync`), both cached and
   uploading artifacts
3. `publish` creates the release with the tag's message, the `.exe`, the AppImage, the `.zsync` and
   `THIRD-PARTY-LICENSES.txt`

The release doesn't re-run tests: the PR check already did, and Nyash only tags after merging.

### README

Add Linux to the badges and Getting started: download the AppImage, `chmod +x`, run. It works with osu!
stable under Wine (osu-winello tested). Updates come in-app or through AppImage tools. Keep the README's
current style.

## Calls made after the builder check (Nyash was away; each is Claude's call, open to change)

1. Releases and update info track the upstream repo `sousalucasc/osu-toolbox` (the `origin` remote).
   The work lands there through a PR from a branch in that repo.
2. The release also publishes `SHA256SUMS`. The updater downloads it, checks the new file's hash before
   replacing anything, and refuses on mismatch. Implement with `ureq` (already a dependency) +
   `self-replace`, parsing the GitHub "latest release" JSON with `serde_json`; skip `self_update`.
3. Windows behaviour stays the same for users. The toolbox's beatmap tests are ported to the crate
   unchanged, as a fixed contract. The `windows-sys` region walk may be replaced by `proc-maps` if it
   yields the same committed, executable, non-guard regions. Process finding switches to the
   name-based rule, but `is_running(osu_dir)` must still only match this install.
4. Local and global offset readers live in the crate only, covered by the crate's tests. The app's
   adapter trait exposes only what the app uses.
5. Linux import: the Wine binary is, in order, `WINELOADER` from the process environment, the `wine`
   next to `/proc/<pid>/exe`, then `wine` on PATH, always run with the process's environment. A failure
   shows an error notice (no copying into Songs). The plan ends with a manual check on Nyash's machine
   (osu-winello): send a Trainer difficulty and confirm osu! picks it up.
6. A set but invalid `OSU_PATH` is skipped like any other candidate, so it never blocks the search or
   the picker.

## Left to the builder

- Exact names of types and functions, and where small helpers live.
- Which of the two readers' implementations wins where they overlap (explain in the PR).
- AppImage tooling, the exact apt package list, and action versions.
- Notice copy wording within the meaning above.
