# Merge collections by dragging

Roadmap item 4. Merging exists (Ctrl+click two collections, right-click, Merge) but Nyash didn't find it. Dropping one collection onto another should merge them.

## Behavior

- In the collections list (left panel), a collection row can be dragged. "All beatmaps" can't be dragged and isn't a target.
- Dragging starts only after the pointer moves 4 px with the button held, so clicks and Ctrl+clicks stay exactly as today.
- Collections aren't reordered (osu! sorts them itself), so the only drop is **onto** another collection. Only the middle half of a row counts as onto (the top and bottom quarters are dead), so a row brushed on the way doesn't light up.
- Dropping A onto B: A's beatmaps are added to B (no duplicates, B's order first, then A's new ones, the same as the existing `Combine::Merge`), and A is removed. One undoable edit. Notice: "Merged "A" into "B"." with the existing Undo.
- When several collections are chosen and one of them is dragged, all chosen ones are merged into the target (target excluded if it's among them). Notice: "Merged 3 collections into "B"."
- Beatmaps dragged from the middle list onto a collection keep working as today (add to it). The two drags must not be confused: they're different drag payload types.
- After a drop, B becomes the chosen collection so the result is on screen.
- Esc while dragging cancels.
- The right-click menu keeps Merge, renamed to "Merge into one…" if it isn't already clear. Keep its behavior.
- The hint at the bottom of the panel becomes: "Drag beatmaps here to add them. Drop a collection on another to merge them."

## Look (copied from BR Skins Hub's sortable, `packages/ui/src/components/sortable/`)

- The original row, while dragged: 40% opacity and grayscale (or the muted foreground color if GPUI can't do grayscale), with a fast transition.
- The dragged copy: the row's name and count, lifted: scale 1.03, rotated -1.5° if GPUI can rotate a div (it may not: then no tilt, note it in the commit), shadow `0 12px 28px rgb(0 0 0 / 0.45)`, animating in over 150 ms with `cubic-bezier(0.165, 0.84, 0.44, 1)`.
- Over a valid target: the target row gets a 2 px accent outline inside its edge and scales to 1.02; the copy scales to 0.9 at 80% opacity ("it goes inside").
- Drop: the copy shrinks to 0.6 and fades out over 200 ms. Cancel: the copy fades over 150 ms. With reduced motion (if the app reads that setting): only fades, 100 ms.
- Use the app's motion helpers (`src/ui/motion.rs`, `Tween`) for the animated values.

## Performance

- No allocation per mouse move beyond the drag preview GPUI already makes. The onto test is arithmetic on the row's bounds.
