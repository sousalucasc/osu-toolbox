# Skins tab: layout B

Rebuild the Skins tab's layout as variant B from the layout lab. Nyash picked it on 2026-12-29 after trying both variants.

## Why

The current three panels (Mix list, Choose list, preview) don't match what you actually do. You start from a base skin, swap parts in from other skins, and want to see each part while you pick it. Also:

- New skin / Change a skin sit on top as tabs, but they're really a choice about where to save.
- The Colors group is stuck at the bottom of a long scroll.
- The swatches are tiny.

## The reference

The lab is a Svelte copy of the app at `~/Projects/osu-toolbox-lab`. Run it with `bun run dev --port 5199` and open `?layout=b`. Variant B lives in `src/lib/variants/` (`Workbench.svelte`, `PartsRail.svelte`, `PartRow.svelte`, `Stage.svelte`, `Options.svelte`, `Tile.svelte`, `SaveBar.svelte`, `ColorStudio.svelte`, `PartSelect.svelte`). Copy its arrangement, sizes, spacing and behaviour. The app's own theme tokens and components win over the lab's CSS where they differ.

```
┌ top bar ──────────────────────────────────────────────────────┐
│ Parts rail │ Stage (the preview, fills)                        │
│ Base skin  │                                                   │
│  Mint Glass│                                                   │
│ Cursor     │                                                   │
│  dashlaps  │                                                   │
│ …          ├───────────────────────────────────────────────────┤
│ Colors     │ [search]  ◀ tile tile tile tile tile ▶  (strip)    │
├────────────┴───────────────────────────────────────────────────┤
│ [name]  ⤨ Random   Start over            [Save as new skin ▾]  │
└────────────────────────────────────────────────────────────────┘
```

## What appears where

- **Parts rail** (left, about 240 px, resizable like today's split):
  - The first row is "Base skin", then every group in `Group::ALL` order, then Colors.
  - Each row has its icon, its name, and on the second line where it comes from: "Mint Glass (base)" muted, or the swapped skin's name in the accent color.
  - Groups still open into single elements, as today. The selected row is highlighted. A changed row keeps today's way back to base.
- **Stage:** the existing `SkinPreview` entity fills the space. Layout B doesn't change what the preview draws; the gameplay preview is a separate branch.
  - Leave room for an overlay at the top-left of the stage (the scene switcher) and at the bottom (a timeline). The other branch adds them inside `SkinPreview`.
- **Options strip** (under the stage, about 140 px tall), for the selected part:
  - The tiles go in one horizontal row that scrolls sideways. The next tile peeks 24 px past the edge, there are arrow buttons at both ends, and a search field sits at the leading edge.
  - Each tile draws that part from one skin: the cursor image for Cursor, hitcircle + overlay + number for Hit circles, the spinner for Spinner, the 300 for Judgements, the number row for Score, a mini health bar for Health, a speaker icon plus the name for Sounds. The skin's name goes under it.
  - The chosen tile gets an accent ring. Hovering a tile previews it in the stage; clicking chooses it.
  - For Base skin, the tiles are whole skins.
  - For Sounds, the hitsound grid from today's result panel goes in the strip next to the tiles.
  - For Colors, the strip holds the combo colors big, plus the color picker inline (it's already free of popover chrome), instead of tiles. The single colors go in a scrolling list.
- **Save bar** (bottom, full width, always visible):
  - The name field (only when saving as a new skin), a Random icon button that picks a random skin for every part, and a quiet "Start over".
  - The primary split button "Save as new skin ▾". Its menu also has "Change <base name>", which replaces today's New skin / Change a skin tabs. The saving logic stays as it is (`Target`, `Store::save_skin`, Undo).
  - The hint lines from today's result panel sit next to it.
- **Group with space:** gaps between groups are at least 2× the gaps within a group. Use the app's existing tokens.

## Small windows

Keep the structure until it breaks:

- **Under about 760 px wide:** the parts rail becomes a dropdown above the stage (see the lab's `PartSelect.svelte`).
- **At 640x480:** everything stays usable, and the save bar is always visible. The stage shrinks before the strip does.
- Follow the existing `split::RowSpec` approach from the responsive work.

## Not in this branch

- Scenes, the timeline and real gameplay: that's the gameplay preview branch. It adds `SkinPreview::focus(part)`. Once both are merged, the Skins view calls it when the selected row changes; that's a one-line wiring.
- **Don't edit** `src/preview/**`, `src/ui/skin_preview.rs` or `src/ui/skin_preview/**`.

## Tests and checks

- Keep every existing behaviour test passing; update the selectors that moved.
- **New tests:**
  - choosing a tile swaps the part
  - the split button's two targets save to the right place
  - Random fills every part
  - the rail dropdown at narrow widths
- **Visual check:** run it in headless sway with a made-up osu! folder (`OSU_PATH`, scratch `XDG_*`), never `~/Games/osu!`. Check 1280x800, 1920x1080 and 640x480, and compare with the lab's `?layout=b`.
- **Performance:** report the Skins tab's draw time and its first-open time, before and after. Tile pictures are loaded once per skin and cached, never per frame.
