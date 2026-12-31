<div align="center">

<img src="branding/logo/osu-toolbox-animated.svg" alt="" width="128" height="128">

# osu-toolbox

**Collections, downloads, map training, skins and cleaning for osu! stable, in one app.**

[![Release](https://img.shields.io/github/v/release/sousalucasc/osu-toolbox?style=flat-square&color=ff66ab&label=release)](https://github.com/sousalucasc/osu-toolbox/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/sousalucasc/osu-toolbox/total?style=flat-square&color=66ccff)](https://github.com/sousalucasc/osu-toolbox/releases)
![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-ffcc66?style=flat-square)
![Linux](https://img.shields.io/badge/Linux-AppImage-66ff99?style=flat-square)
[![License: MIT](https://img.shields.io/badge/license-MIT-a366ff?style=flat-square)](LICENSE)

[**Download for Windows**](https://github.com/sousalucasc/osu-toolbox/releases/latest/download/osu-toolbox.exe) ·
[**Download for Linux**](https://github.com/sousalucasc/osu-toolbox/releases/latest/download/osu-toolbox-x86_64.AppImage)

[Collections](#collections) ·
[Downloads](#downloads) ·
[Trainer](#trainer) ·
[Skins](#skins) ·
[Cleaner](#cleaner)

<img src="docs/collections.png" alt="The Collections tab, with a beatmap selected" width="900">

</div>

Basically, it's five osu! tools in one app: one for collections, one for downloading the beatmaps you're missing, one for speeding maps up, one for mixing skins and one for cleaning your Songs folder. So you don't need five different programs open. It's made in Rust and it looks like osu!lazer.

It works with **osu! stable** on 64-bit Windows 10 and 11, and on Linux with osu! running under Wine ([osu-winello](https://github.com/NelloKudo/osu-winello) is what I test with). osu!lazer isn't supported.

## Getting started

**Windows:** download [`osu-toolbox.exe`](https://github.com/sousalucasc/osu-toolbox/releases/latest/download/osu-toolbox.exe) and open it. There's nothing to install, and it finds your osu! folder by itself.

> [!NOTE]
> The app isn't signed, so Windows might say it protected your PC. Just click **More info**, then **Run anyway**.

**Linux:** download [`osu-toolbox-x86_64.AppImage`](https://github.com/sousalucasc/osu-toolbox/releases/latest/download/osu-toolbox-x86_64.AppImage), make it runnable with `chmod +x osu-toolbox-x86_64.AppImage`, and open it. Start osu! from its own folder (osu-winello already does), so the app can tell which install is open.

It updates itself, and the AppImage also works with AppImage update tools.

## Collections

- Create, rename, duplicate and delete collections, and drag beatmaps into them.
- Drop one collection onto another to merge them. Or right-click to merge, or keep only what they have in common, or what's in just one of them.
- Search like in osu!: `camellia stars>6 ar>=9 bpm<200`.
- Undo anything. Your collections are also backed up every time they change.

Close osu! before changing collections, because it overwrites them while it's open. The app reminds you anyway.

## Downloads

<img src="docs/downloads.png" alt="The Downloads tab, with nine sets downloaded from a collection" width="900">

- Finds the beatmaps missing from your collections and downloads all of them at once.
- Copy osu! links from anywhere, like a chat or a spreadsheet, and paste them all together. They can go straight into a collection.
- If a server doesn't have a beatmap, it tries the next one: Batch Beatmap Downloader, then catboy.best, then osu.direct.
- Some beatmaps aren't on any server anymore. The app tells you which ones, and can take them out of your collections.

osu! imports what was downloaded the next time you open it.

## Trainer

<img src="docs/trainer.png" alt="The Trainer tab, making a beatmap 1.25x faster" width="900">

- Change the speed from 0.5x to 2x, with or without the pitch. AR and OD go along, so the map feels the same, just faster.
- Change AR, OD, CS and HP and see the new star rating right away. AR and OD go up to 11, like with DT.
- Mirror a map vertically, horizontally or both.
- It follows the map you pick in osu!'s song select, and the new difficulty shows up in osu! without pressing F5.
- Lock a value to keep it on every map, so you don't set AR 9.5 again each time.
- **Clean up songs** finds the sped-up songs that no difficulty uses anymore and moves them to the trash.

Your original map is never changed.

## Skins

<img src="docs/skins.png" alt="The Skins tab, mixing parts of different skins with the preview playing" width="900">

- Mix skins: the cursor from one, the circles from another and the hitsounds from a third. Open a group to swap single elements, like just the slider ball.
- Pick every skin color yourself, or copy them all from another skin.
- See it playing before you save it. The preview plays the map you have selected in osu!, with its song, and can show song select and the results screen too. Before / After shows your base skin next to the mix.
- Save it as a new skin, or change a skin you already have. When you change one, the app backs it up first (the last 5 per skin) and you can undo it.

<div align="center">
<img src="docs/skin-preview.webp" alt="The skin preview playing a real map with a mixed skin" width="560">
</div>

## Cleaner

<img src="docs/cleaner.png" alt="The Cleaner tab, showing how much space each kind of file takes" width="900">

- **Clean beatmaps** frees space by deleting beatmap skins, beatmap hitsounds, storyboards, videos, junk files and backgrounds. Choose the kinds, see how much each one takes, and keep any map as it is.
- **Delete beatmaps** deletes whole maps: by mode, or by anything you can search, like `stars<3`. The ones in your collections and the ones you play are hidden unless you ask for them. You choose how many plays count as "you play it".
- Backgrounds only go if you also tick them in the question.
- Your own skins, songs and difficulties are never touched when cleaning files.

> [!WARNING]
> What the Cleaner deletes doesn't go to the Recycle Bin, and it can't be brought back. That's why it always asks first and you have to hold the button to confirm.

Close osu! before deleting. If it still shows a map that's gone, press `F5` in song select.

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
| `F5` | Reload what's in osu! |

## Questions

**Does it change the game itself?**
Nope, it only works with your beatmaps, collections and skins. To know which map you picked, the Trainer reads osu!'s memory, but it never writes to it. It only does that while the Trainer is open, and you can turn it off with **Follow osu!**.

**It didn't find my osu! folder.**
Click **Choose folder** in the message at the bottom and pick the folder with `osu!.exe` in it. The app remembers it. The `OSU_PATH` environment variable works too, and wins over the folder you picked.

**Where are the backups?**
Collections: in `%LOCALAPPDATA%\osu-toolbox\collection-backups` on Windows and `~/.local/share/osu-toolbox/collection-backups` on Linux. The last 50 are kept. Skins you changed are in `skin-backups`, in that same `osu-toolbox` folder.

**Does it work in a small window?**
Yeah, down to 640x480. The side panels go behind a switch instead of getting squeezed, and you can resize them in every tab.

## Building

You need [Rust](https://rustup.rs) 1.101 or newer (`rustup update` gets it). On Windows, also the C++ build tools from Visual Studio. On Linux, the development packages for ALSA, xkbcommon, Wayland, XCB and fontconfig (on Debian and Ubuntu: `libasound2-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev libfontconfig-dev pkg-config`).

```sh
git clone https://github.com/sousalucasc/osu-toolbox
cd osu-toolbox
cargo run --release
```

`cargo test` runs the tests.

## Thanks

osu-toolbox wouldn't exist without the tools that inspired it:
[CollectionManager](https://github.com/Piotrekol/CollectionManager),
[Batch Beatmap Downloader](https://github.com/nzbasic/batch-beatmap-downloader),
[osu-trainer](https://github.com/FunOrange/osu-trainer),
[OsuSkinMixer](https://github.com/rednir/OsuSkinMixer),
[TcNo osu! Cleaner](https://github.com/TCNOco/TcNo-osu-Cleaner) and
[DeleteBeatmaps](https://github.com/xDabo/DeleteBeatmaps).
Following osu! works thanks to
[ProcessMemoryDataFinder](https://github.com/Piotrekol/ProcessMemoryDataFinder) and
[tosu](https://github.com/tosuapp/tosu), star ratings come from
[rosu-pp](https://github.com/MaxOhn/rosu-pp), and the skin preview follows how
[osu!lazer](https://github.com/ppy/osu) draws sliders.

This is a fan project, not affiliated with osu! or ppy Pty Ltd.

## License

[MIT](LICENSE)
