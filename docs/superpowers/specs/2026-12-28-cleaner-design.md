# Cleaner redesign

## Why

The Cleaner works, but its words and its grouping mislead:

1. "Hitsounds: Your skin's sounds play" reads as if it deletes the player's own skin sounds. It deletes the ones inside beatmap folders.
2. The Files and Beatmaps tabs don't say what they do. The player looked for beatmap skins under Beatmaps, and found only game modes.
3. Backgrounds go with one click and the same question as junk files.
4. "Select all in the list" takes maps the player plays.
5. "Close osu! first, then delete." doesn't say why.

## Goals

Fix all five. Everything keeps working at the smallest window, 1080×620, and at the narrowest side panel, 300.

Not goals: changing how files are recognised, moving the other kinds to the trash, new colours, new dependencies, a layout for smaller windows.

## Approaches

**Grouping**

- *A, two tabs named after what happens to the beatmap* (**chosen by Nyash**). Taking files out and deleting whole beatmaps are different jobs, and the names now say so.
- *B, one list with "Delete whole beatmaps" at the end.* Fewer clicks, but it mixes checkboxes with an entry that opens something else.

**What counts as played**

- *osu!'s own "unplayed" mark.* Not enough alone. On a real install, 628 difficulties with a score are marked unplayed.
- *Local scores from `scores.db`.* Not enough alone. 371 difficulties are marked played and have no score.
- *Both together* (**chosen**). 3,147 of 10,690 difficulties, in 2,371 of 2,670 beatmaps.

**When to read `scores.db`**

- *When the Cleaner opens.* Startup stays the same, but the list would change under the pointer when the scores arrive.
- *With the rest of the library, in the background, at the same time as `osu!.db`* (**chosen**). The file is 1.5 MB next to a much larger `osu!.db`, so it should add nothing that can be noticed. This is measured before and after.

## The tabs

`Clean beatmaps` and `Delete beatmaps`, in that order, in the same button group as today.

### Clean beatmaps

```
[ Clean beatmaps | Delete beatmaps ]

Your skin takes over
 ☑ Beatmap skins            3 MB
   Not your own skin   9 files
 ☑ Beatmap hitsounds      4.8 GB
   Not your skin's sounds

Extras
 ☑ Storyboards
   Moving pictures and effects
 ☑ Videos
   Videos behind the playfield
 ☑ Junk files
   Files osu! never uses

Careful
 ☐ Backgrounds
   Also covers in this app

Your own skins, songs and difficulties are never touched.
[ Delete 4.8 GB ]
```

- The hints are short enough to be read whole next to the file counts. Longer ones were cut off.
- Group headings use the small muted style of "Show only these modes". The space between groups is at least twice the space inside one.
- The gap, padding, row look, sizes, file counts and disabled state of each kind stay as they are.
- The rows on the right name the kinds the same way: "1 beatmap skin file", "33 beatmap hitsounds".
- Backgrounds start unchecked, as today.

### Delete beatmaps

```
Show only these modes
 ☐ osu!  ☐ Taiko  ☐ Catch  ☐ Mania

Hide
 (on) Beatmaps in collections
 (on) Beatmaps you play
      At least [ 1 ] plays

Click, Ctrl+click and Shift+click select. ...
[ Select all 966 in the list ]
[ Select beatmaps to delete ]
```

- Both switches start on and hide the **whole beatmap**: if one difficulty is in a collection, or is played, every difficulty in its folder is hidden. A pack is one folder, so it hides as one.
- At 1, a beatmap is played if any of its difficulties has a local score or is marked played by osu!.
- Above 1, only local scores count, added up over all the difficulties of the beatmap. osu!'s mark is a yes or no, so it can't be counted.
- The number goes from 1 to 99, by typing, dragging, the arrow keys or its buttons. It is disabled while the switch is off. Like the other choices here, it goes back to 1 when the app restarts.
- The button counts what the list shows now, after the search: "Select all 966 in the list". With an empty list it is disabled.
- When the switches hide everything, the empty list says so and names the switches.

**Scores that can't be read.** No `scores.db` means no scores, which is normal on a new install. A damaged one is different: the switch is disabled with "Your scores can't be read, so played beatmaps can't be hidden", and selecting everything is off, from the button and from Ctrl+A. Selecting by hand still works. It is never treated as "nothing played".

## The guard on backgrounds

- With Backgrounds chosen, the delete question has a tick under the list of what goes: "Also delete 2,310 backgrounds (1.2 GB)". It starts off every time the question opens.
- Off: everything else goes and the backgrounds stay. The title, the message, the list and the button leave them out.
- On: all four include them, right away.
- If backgrounds are the only thing chosen, the hold button is disabled until the tick is on. The tick then says "Delete 2,310 backgrounds (1.2 GB)".
- Changing the tick while the button is held lets go of it.
- The tick is a real checkbox in the Tab order, between the list and Cancel. The hold button still has the focus first.
- The question stays general: any screen can add such a tick, and the ones without it look and work as they do now.

## Words

| Where | Text |
|---|---|
| osu! is open | Close osu! first. The toolbox deletes the files itself, and osu! wouldn't notice they're gone. |
| Files question, message | 54,113 files inside your beatmaps will be deleted from your PC. They don't go to the Recycle Bin and can't be brought back. Your own skins, songs and difficulties stay. |

The rest of the questions keep their text.

## Safety

- `scores.db`, `osu!.db` and `collection.db` are only read here.
- What gets deleted is decided by the same code as today. Only which rows are listed and which kinds are passed on changes.
- Hiding never leaves something selected: what the list doesn't show is not selected, as today.
- Nothing is tested on a real osu! folder.

## Tests and checks

- Reading scores: a made-up file with several beatmaps, the extra number that Target Practice scores have, an empty file and a cut-off one.
- `osu_db.rs` reads the unplayed mark.
- Hiding: whole beatmap for both switches, a mark without a score, a score without a mark, 2 or more plays added up over difficulties.
- "Select all" with damaged scores takes nothing.
- Backgrounds: stay without the tick, go with it, and the button is disabled when they are alone.
- In the running app, on a made-up folder in headless sway: both tabs, both questions, keyboard, 1080×620, long names, zero files.
- Before and after, with 10,000+ beatmaps: library load time, memory, and how long the list takes to update when a switch changes. That update has to fit in one frame (16 ms).

The README's Cleaner section and `docs/cleaner.png` get the new names.

## Left to the builder

Where the score reader lives, how plays are kept in the library, the number control (one from the component library, if it covers the above), and the exact elements.
