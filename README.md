<div align="center">

<img src="branding/logo/osu-toolbox-animated.svg" alt="" width="128" height="128">

# osu-toolbox

**Collections, downloads, map training, skins and cleaning for osu! stable, in a single app.**

[![Release](https://img.shields.io/github/v/release/sousalucasc/osu-toolbox?style=flat-square&color=ff66ab&label=release)](https://github.com/sousalucasc/osu-toolbox/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/sousalucasc/osu-toolbox/total?style=flat-square&color=66ccff)](https://github.com/sousalucasc/osu-toolbox/releases)
![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-ffcc66?style=flat-square)
![Linux](https://img.shields.io/badge/Linux-AppImage-66ff99?style=flat-square)
![Made with Rust](https://img.shields.io/badge/made%20with-Rust-a366ff?style=flat-square)

[**Download**](https://github.com/sousalucasc/osu-toolbox/releases/latest) ·
[Collections](#collections) ·
[Downloads](#downloads) ·
[Trainer](#trainer) ·
[Skins](#skins) ·
[Cleaner](#cleaner)

<img src="docs/collections.png" alt="The Collections tab, with a beatmap selected" width="900">

</div>

## Getting started

**Windows**

1. Download [`osu-toolbox.exe`](https://github.com/sousalucasc/osu-toolbox/releases/latest/download/osu-toolbox.exe).
2. Open it. There is nothing to install, and it finds your osu! folder on its own.

> [!NOTE]
> The app is not signed, so Windows may say it protected your PC. Click **More info**, then **Run anyway**.

**Linux**

1. Download [`osu-toolbox-x86_64.AppImage`](https://github.com/sousalucasc/osu-toolbox/releases/latest/download/osu-toolbox-x86_64.AppImage).
2. Make it runnable with `chmod +x osu-toolbox-x86_64.AppImage`, then open it.

It works with **osu! stable** on 64-bit Windows 10 and 11, and on Linux with osu! running under Wine ([osu-winello](https://github.com/NelloKudo/osu-winello) is tested). osu!lazer is not supported.

On Linux, start osu! from its own folder (osu-winello already does), so the app can tell which install is open.

The app updates itself, and the AppImage also works with AppImage update tools.

## Collections

- Create, rename, duplicate and delete collections, and drag beatmaps into them.
- Merge collections, or keep only the beatmaps they have in common or that are in just one of them.
- Search like in osu!: `camellia stars>6 ar>=9 bpm<200`.
- Undo any change. The previous version of your collections is also backed up every time.

Close osu! before changing collections, because it overwrites them while it is open. The app reminds you.

## Downloads

<img src="docs/downloads.png" alt="The Downloads tab, with nine finished downloads" width="900">

- Finds the beatmaps missing from your collections and downloads all of them at once.
- Copy osu! links from anywhere, such as a chat or a spreadsheet, and paste them all together. They can go straight into a collection.
- osu! imports what was downloaded the next time you open it.
- If a server doesn't have a beatmap, it tries the next one: Batch Beatmap Downloader, then catboy.best, then osu.direct.

## Trainer

<img src="docs/trainer.png" alt="The Trainer tab, making a beatmap 1.25x faster" width="900">

- Change the speed from 0.5x to 2x, with or without the pitch. AR and OD go along, so the beatmap feels the same.
- Adjust AR, OD, CS and HP, and see the new star rating right away. AR and OD go up to 11 with DT.
- Mirror a beatmap vertically, horizontally or both ways.
- Opens the beatmap you pick in osu!'s song select, and adds the new difficulty to osu! without pressing F5.
- **Clean up songs** finds the songs it made for other speeds that no difficulty uses anymore, and moves them to the trash.

The original beatmap is never changed.

## Skins

<img src="docs/skins.png" alt="The Skins tab, mixing parts of two skins" width="900">

- Mix skins: take the cursor from one, the circles from another and the hitsounds from a third.
- See the result moving before you create it, or play it yourself with the mouse and any letter key.
- Listen to every hitsound.

<div align="center">
<img src="docs/skin-preview.gif" alt="The skin preview: a miss, a 100, a 300 and a slider" width="524">
</div>

The result is a new skin. The ones you already have are never changed.

## Cleaner

<img src="docs/cleaner.png" alt="The Cleaner tab, showing how much space each kind of file takes" width="900">

- **Clean beatmaps** frees space by deleting beatmap skins, beatmap hitsounds, storyboards, videos, junk files and backgrounds. Choose the kinds, see how much each one takes, and keep any beatmap as it is.
- **Delete beatmaps** deletes whole beatmaps: by mode, or by anything you can search, such as `stars<3`. The ones in your collections and the ones you play are hidden unless you ask for them.
- A beatmap you play is hidden whole, every difficulty of it. You choose how many plays it takes.
- Backgrounds only go if you also tick them in the question.
- Your own skins, songs and difficulties are never touched when you clean files.

> [!WARNING]
> What the Cleaner deletes doesn't go to the Recycle Bin and can't be brought back. That is why it always asks first, and you have to hold the button to confirm.

Close osu! before deleting. The app deletes the files itself, and osu! wouldn't notice they're gone. If it still shows a beatmap that is gone, press `F5` in song select.

## Shortcuts

| Key | What it does |
| --- | --- |
| `Ctrl` + `1` to `5` | Switch between the tools |
| Any letter, or `Ctrl` + `F` | Search |
| `↑` `↓` | Move through the list |
| `Enter` | Open the beatmap in the Trainer |
| `Ctrl` + `A` | Select everything |
| `F2` | Rename the collection |
| `Delete` | Remove from the collection, or delete the selected beatmaps in the Cleaner |
| `Esc` | Clear the search or the selection |
| `F5` | Reload what is in osu! |

## Questions

**Does it change the game itself?**
No, it only works with your beatmaps, collections and skins. To know which beatmap you picked, the Trainer reads osu!'s memory, but never writes to it. It only does that while the Trainer is open, and you can turn it off with **Follow osu!**.

**It didn't find my osu! folder.**
Click **Choose folder** in the message at the bottom and pick the folder that has `osu!.exe`. The app remembers it. The `OSU_PATH` environment variable also works, and comes before the folder you picked.

**Where are the backups of my collections?**
On Windows, in `%LOCALAPPDATA%\osu-toolbox\collection-backups`. On Linux, in `~/.local/share/osu-toolbox/collection-backups`. The last 50 are kept.

## Building

You need [Rust](https://rustup.rs). On Windows, also the C++ build tools from Visual Studio. On Linux, the development packages for ALSA, xkbcommon, Wayland, XCB and fontconfig (on Debian and Ubuntu: `libasound2-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev libfontconfig-dev pkg-config`).

```sh
git clone https://github.com/sousalucasc/osu-toolbox
cd osu-toolbox
cargo run --release
```

`cargo test` runs the tests.

## Thanks

osu-toolbox exists because of the tools that inspired it:
[CollectionManager](https://github.com/Piotrekol/CollectionManager),
[Batch Beatmap Downloader](https://github.com/nzbasic/batch-beatmap-downloader),
[osu-trainer](https://github.com/FunOrange/osu-trainer),
[OsuSkinMixer](https://github.com/rednir/OsuSkinMixer),
[TcNo osu! Cleaner](https://github.com/TCNOco/TcNo-osu-Cleaner) and
[DeleteBeatmaps](https://github.com/xDabo/DeleteBeatmaps).
Following osu! is possible thanks to
[ProcessMemoryDataFinder](https://github.com/Piotrekol/ProcessMemoryDataFinder) and
[tosu](https://github.com/tosuapp/tosu), and star ratings come from
[rosu-pp](https://github.com/MaxOhn/rosu-pp).

This is a fan project, not affiliated with osu! or ppy Pty Ltd.

## License

[MIT](LICENSE)
