# UI polish design

Approved on 2026-12-28: everything the audit found, with the "soft fill" delete button.

## Why

The app works, but parts of it are hard to read, hard to reach without a mouse, or misleading:

1. Pressing Enter on Cancel in the delete question starts the deletion, and Tab leaves the question.
2. Side panels have fixed widths. At the smallest window, titles in the list show about 10 characters.
3. Cut-off text has no way to be read in full (the Cleaner's Hitsounds description is the clearest case).
4. The hold-to-delete button fills with a harsh, bold red.
5. Tabs, collections, sort headers, skin slots and skins can't be reached from the keyboard.
6. A message with Undo disappears after 7 seconds, and screen readers never hear messages.
7. Kept rows in the Cleaner (2.7:1) and input edges (1.8:1) are too faint.
8. Some words mislead: the Trainer says "deletes" but moves to the trash.

## Goals

Fix all eight. No new dependency. Everything keeps working at the smallest window, 1080×620.

Not goals: new features, new colours, a light theme, changing what gets deleted, renaming tabs.

## Approaches

**Resizing**

- *gpui-component's `resizable` group.* Ready-made drag and handle, but the handle can't take the keyboard focus or a double-click, and side panels that keep their width never give way when the window shrinks, so the list could still be crushed.
- *A small splitter of our own on GPUI's drag events* (**chosen**). About one file. It covers the keyboard, the reset, the saved widths and the rule that the list always keeps its minimum.

**Delete button**

- *A, soft fill* (**chosen by Nyash**). Neutral button, muted dark red fill, bright thin edge.
- *B, thin bar* and *C, filling ring* were sketched and not picked.

## The delete question

- The title is a question in normal case and normal text colour: "Delete 37,699 files forever?". Only the triangle and the trash icon are red.
- Hold button: neutral track (`secondary`) with an `input` edge. The fill is `danger` at 34% over `popover`, solid. A 2px `danger` line leads the fill while it is above zero. The label stays `foreground`.
- Holding lasts 1.5 s and fills at constant speed. Letting go drains in 140 ms with the app's ease-out. Reduced motion is honoured as it is today.
- The hold button has the focus when the question opens. Enter and Space hold only while that button has the focus. On Cancel they cancel. Losing the focus lets go.
- Tab and Shift+Tab stay inside the question. Escape cancels.

| Question | Title | Button |
|---|---|---|
| Cleaner, files | Delete 37,699 files forever? | Hold to delete 12.3 GB |
| Cleaner, beatmaps | Delete 12 difficulties forever? | Hold to delete 214 MB |
| One collection | Delete this collection? | Hold to delete |
| Several collections | Delete 3 collections? | Hold to delete 3 collections |
| Trainer | Move 4 songs to the trash? | Hold to move 38 MB to the trash |

## Side panels

| Panel | Side | Default | Min | Max | The rest keeps |
|---|---|---|---|---|---|
| Collections | left | 248 | 200 | 420 | 480 |
| Beatmap details | right | 304 | 260 | 480 | 480 |
| Trainer beatmaps | left | 420 | 320 | 640 | 520 |
| Skin mix | left | 256 | 200 | 400 | 360 |
| Skin result | right | 44% | 360 | 900 | 360 |
| Cleaner choices | left | 320 | 300 | 480 | 480 |
| Missing beatmaps (Downloads) | left | 50% | 360 | 1200 | 440 |

- The 8px gap between panels is the handle. It shows a short grip at rest, the accent colour on hover, drag and keyboard focus, and the resize cursor. It follows the pointer exactly, with no animation.
- Dragging one panel never moves the other. It stops where the rest would go under its minimum.
- When the window is too small for the saved widths, side panels give up width in proportion to what they have above their minimum. The saved widths stay and come back when the window grows.
- Double-click, or Enter on the handle, brings the default back. Left and Right move the handle by 16px, Home and End go to the ends.
- Widths are remembered in `settings.json`. An old file, an unknown panel or a nonsense number never loses the osu! folder or breaks the layout.

## The beatmap list

When the title would get less than 200px, number columns hide in this order: CS, OD, AR, BPM. Length always stays, and so does the column the list is sorted by.

## Cut-off text

- The Hitsounds description becomes "Your skin's sounds play".
- Any text cut off with "…" shows in full in a tooltip on hover. Text that fits shows no tooltip.

## Keyboard and screen readers

- Tabs, sort headers, the "in collections" chips, skin slots and the panel handles are Tab stops with a visible ring in the accent colour. Enter and Space work on them.
- The collections list and the skins list are one Tab stop each. Up and Down move through them.
- Opening a tab from the keyboard leaves the focus on the tab.
- Sort headers and slots say their state.
- Messages at the bottom are announced, errors at once and the others politely.

## Messages

A message with Undo stays until it is closed or replaced.

## The Cleaner

- Kinds with 0 files are dimmed, unchecked and can't be selected. While the app is still looking, nothing is dimmed.
- Kept beatmaps keep full opacity. They lose their filled background and their name turns `muted_foreground`.
- "What goes" becomes "What gets deleted".

## Colours

`input` goes from lightness 0.28 to 0.46, 3.17:1 or better on panels and popovers. Tab counts lose their 75% opacity.

## Trainer: locks

Today AR and OD follow the speed until they are changed by hand, and nothing shows it. Each of AR, OD, CS and HP gets a lock with three states:

| State | How it gets there | Changing the speed | Choosing another beatmap | Lock |
|---|---|---|---|---|
| Automatic | The start, or unlocking | AR and OD follow it; CS and HP are the original's | Automatic | `lock-open`, muted |
| Held | Moving the slider, or a preset that changes it | Stays | Back to automatic | `lock`, foreground color |
| Locked | Clicking the lock | Stays | Stays, on every beatmap | `lock`, accent color on the accent at 10% |

- Clicking the lock: automatic or held becomes locked at the value shown; locked becomes automatic, and the value goes back to what the speed gives.
- Held also shows a `rotate-ccw` button that makes it automatic in one click.
- Moving a locked slider keeps it locked, at the new value. So does a preset. "Original" makes all four automatic.
- A locked value a mode does not allow (AR 10.6 in mania) shows limited there, and comes back whole on the next beatmap.
- Locks last until the app closes.
- The row is: name, slider, value, reset, lock. The two buttons have fixed 24px slots, in the Speed row too, so nothing moves when one appears.
- Tooltips, which are also the accessible names after the setting's name:
  - automatic: "Follows the speed. Click to lock it for every beatmap" (CS and HP: "Same as the original. Click to lock it for every beatmap")
  - held: "Kept for this beatmap. Click to lock it for every beatmap"
  - locked: "Locked for every beatmap. Click to unlock"
  - reset: "Follow the speed again" (CS and HP: "Back to the original")

## Trainer: difficulties the toolbox made

Opening one, from osu! or the list, opens the difficulty it was made from, with the sliders, pitch and mirror as they were made. New ones are then always made from the original.

- It is recognized by the `osu-toolbox` tag and the changes at the end of its name, such as `(0.9x AR9.7 OD9.6)`. This works for the ones that already exist.
- The original is the beatmap in the same folder whose difficulty is the name without those changes.
- The banner, the old values, the stars and the new name come from the original. The list still highlights the one that was picked.
- AR, OD, CS and HP named in the changes are held if they differ from what the speed gives, and automatic if not. Locked settings keep their locked value.
- "Create difficulty" is off while the result would be the same difficulty that was picked, and the footer says "This is the difficulty you opened. Change a value to create another one."
- Without its original, it opens as any other beatmap, and the footer says "The original of this difficulty is gone, so changes start from this one."
