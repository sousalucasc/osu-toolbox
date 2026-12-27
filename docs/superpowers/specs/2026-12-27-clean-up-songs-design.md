# Clean up leftover songs

## Why

A difficulty made at a new speed gets its own song, like `audio.ogg (1.25x for DT).ogg`, shared by every difficulty at that speed. Deleting those difficulties in osu! leaves the song behind. The player wants to see those leftovers and move them to the trash from the trainer.

## Goals

- The toolbox records every song it makes, and only recorded songs can count as leftovers.
- A recorded song is a leftover when no `.osu` file in its beatmap folder names it in `AudioFilename`.
- A "Clean up songs" button on the right of the trainer's top bar (beside "Follow osu!") finds them, lists them, and moves the chosen ones to the trash.

## Non-goals

- No guessing by file name: songs made before this change are not picked up (there were none in use; the three test leftovers were trashed by hand).
- No permanent deletion and no emptying the trash.
- No changes to osu!'s database.

## Decisions

- **Record:** `made-songs.json` in `platform::data_dir()`, beside `settings.json`, as a list of absolute song paths (the song's final place in the beatmap folder). Written after the difficulty is sent to osu!. Hundreds of entries at most, so JSON, not SQLite.
- **Check:** on click, read each `.osu` in the song's folder and compare `AudioFilename` (trimmed, case-insensitive, since Windows names are case-insensitive). Always current, even if osu! hasn't refreshed.
- **Gone songs:** a recorded song that no longer exists is dropped from the record silently.
- **Trash:** the `trash` crate (Recycle Bin on Windows, freedesktop trash on Linux), behind a small `Trash` trait so it can be swapped and tested.
- **Failures:** a song that can't be moved (osu! has it open on Windows) is skipped and named; the rest are moved and dropped from the record.

## Layout and copy

```
Top bar: [● Follow osu!]  <status note, truncates first>   [🗑 Clean up songs]

Dialog "Clean up songs":
  "3 songs no difficulty uses anymore."
  rows: beatmap title (primary) + file name (muted) ... size (trailing)
  list scrolls when long
  "They go to the trash, so you can get them back."
  [Cancel] [Move 3 songs to trash · 13 MB]   Cancel focused; Esc closes

Searching: button shows a spinner and "Searching…", disabled.
None: "No leftover songs" / "Every song the toolbox made is still used by a difficulty." [OK]
After: notice "Moved 3 songs to the trash (13 MB)"; with failures
  "Moved 2 songs. 1 couldn't be moved: <file name>".
```

## Approaches

One sensible way: record at creation and check `.osu` files on demand. Scanning the whole Songs folder by name pattern was rejected (the player asked for a record, and the pattern could match files the toolbox didn't make). Watching the folder for deletions was rejected (complex, and the on-demand check is fast: it only reads folders that have recorded songs).

## Left to the builder

Module boundaries, the exact element structure, and how the search runs off the UI thread.
