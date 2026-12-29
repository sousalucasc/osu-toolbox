# Every tab adapts to the window size

Roadmap items 3 and 8. The window can't be smaller than 1080x620 today. It should work down to 640x480, with different layouts by width, the way a website does. The Trainer comes first because it's the most used; the other tabs reuse the same mechanism. Height matters less than width.

## Rule, in `split::row` (shared by every tab)

A row has a main part and up to two side panels. The row picks one of three layouts from the room it has, every frame, with no animation between them:

1. **Side by side** (today): everything fits at the panels' minimum widths plus the main part's minimum. Nothing changes from today, including remembered widths.
2. **Details on a switch**: everything doesn't fit, but the main part and the left panel do. The right panel (always the details) stops being a column. The main part gets a two-option switch at its top ("Beatmaps" / "Details", names per tab) and shows one of them. Rows with no right panel skip this layout.
3. **One at a time**: not even main + left fits. A switch at the top of the row lists every part (for example "Collections", "Beatmaps", "Details") and shows one, full width.

- The switch is the app's existing segmented control style (`ButtonGroup` with `Selectable`, as the Trainer presets use), small size, left-aligned, 8 px above the content. Keyboard: it's a tab stop, Left and Right move between options.
- Each row remembers which part is shown while the app runs (not saved to disk). When the window grows back to side by side, all parts show again.
- Resize handles only show between parts that are side by side.
- The part names come from the caller: `split::row("trainer").left_named("Beatmaps", ...)` or similar; pick the cleanest API.
- Moving between parts automatically: when the user does the thing that means "now look at the next part", the row switches there. Trainer: choosing a beatmap shows the editor. Collections: choosing a collection shows its beatmaps; selecting a beatmap doesn't jump to details. Skins, Cleaner, Downloads: no automatic jumps unless one is obvious in the code (note it in the commit).

## Top bar

- Under 1000 px wide: hide the "osu-toolbox" name and the beatmap count.
- Under 820 px: tabs show only their icon (pick fitting lucide icons from the app's icon set, the Trainer already uses `gauge`), 48 px wide each, with the label as tooltip and accessibility label. The sliding highlight follows the new width.

## Trainer details (item 3)

- Editor main part minimum drops from 520 to 440.
- When the editor is narrower than 520: slider label column goes from 168 to 112 px and the long description under each label hides (the short name stays; put the long one in a tooltip on the name).
- The summary and presets wrap instead of overflowing. Nothing may be cut off without an ellipsis plus the hover that shows the full text (the app already has `clipped`).
- Height under 620: the editor already scrolls; the footer with the create button stays visible at the bottom.

## Other tabs (item 8)

- Collections, Downloads, Skins, Cleaner use the same three layouts. Check each at 1080, 900, 760 and 640 px wide, and at 480 px tall, and fix anything that overflows, overlaps or gets cut without the hover. Skins: the preview keeps its aspect ratio and shrinks; it must not force the window wider.
- The minimum window size becomes 640x480 (`src/main.rs`).

## Performance

- The layout choice is arithmetic on widths the row already computes. It must add no allocation per frame beyond what exists. Report the time `split::row`'s render takes before and after (a quick timing in a test or with `Instant` locally, removed before committing).
- Startup time must not change.
