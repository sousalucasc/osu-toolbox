# Skins: change an existing skin, single elements, colors

Roadmap items 5, 6 and 7. The Skins tab looks good but is confusing and incomplete: it always makes a new skin without saying so, it only swaps whole groups, and it can't touch colors. Reference: osu! skin mixers, which have groups that open into single elements.

## 5. New skin or change a skin

- At the top of the Mix panel, a two-option switch (the app's `ButtonGroup` + `Selectable` style, small): **New skin** / **Change a skin**. Default: New skin, as today.
- **New skin**: exactly today's flow (base, swaps, name, "Create skin"). The result panel's hint says it plainly: "Makes a new skin. Your skins aren't changed."
- **Change a skin**: the base slot is renamed "Skin to change". There's no name box. The button is "Save changes", disabled until something differs from the skin as it is on disk. Hint: "Changes are saved into <skin>. A backup is kept first, and Undo puts it back."
- Before writing, the files that will be replaced or removed, plus `skin.ini`, are copied into the app's data folder: `skin-backups/<folder name>/<YYYY-MM-DD HH-MM-SS>/`, keeping relative paths. Only the last 5 backups per skin are kept; older ones are deleted.
- After saving, the app's notice says "Saved changes to <skin>." with an **Undo** button (same notice style as collection edits). Undo copies the backup back and removes files the change added. Undo is offered until the next skin change or app restart; the backups stay on disk either way.
- Writing is all or nothing as far as practical: write into a temporary folder next to the skin, then move files in. If anything fails, restore from the backup and show the error.
- If osu! is running and that skin is the one in use, say after saving: "osu! shows the change after you pick the skin again or restart it." (Don't try to detect which skin osu! uses if the code can't already.)

## 6. Groups open into single elements

Groups (the slots in the Mix panel) change to:

| Group | Elements (file stems; `@2x` and frames `-0`, `-1`… belong to their element) |
|---|---|
| Cursor | cursor, cursormiddle, cursortrail, cursor-smoke |
| Hit circles | hitcircle, hitcircleoverlay, approachcircle, followpoint, hit circle numbers (the `HitCirclePrefix` font) |
| Slider ends | sliderstartcircle, sliderstartcircleoverlay, sliderendcircle, sliderendcircleoverlay, reversearrow |
| Sliders | sliderb (ball, all frames), sliderb-nd, sliderb-spec, sliderfollowcircle, sliderscorepoint |
| Spinner | spinner-* |
| Judgements (300, 100) | hit0, hit50, hit100, hit100k, hit300, hit300g, hit300k (with frames), particle50/100/300, lighting |
| Score | score font (`ScorePrefix`), combo font (`ComboPrefix`), ranking-* grades shown in play (ranking-xh-small etc.) |
| Health | scorebar-bg, scorebar-colour, scorebar-ki, scorebar-kidanger, scorebar-kidanger2, scorebar-marker |
| Countdown and pass/fail | ready, count1, count2, count3, go, section-pass, section-fail |
| Input overlay | inputoverlay-* |
| Menus and song select | menu-*, button-*, selection-*, mode-*, options-*, welcome_text, play-skip, pause-*, fail-background, star, star2 |
| Ranking screen | ranking-* not used in play |
| Sounds | every sound file, grouped by stem prefix: hitsounds (normal-/soft-/drum-), combobreak, menu sounds, the rest |

- "Sliders" no longer changes the slider's start and end circles; those are "Slider ends". "Score and health" is split into "Score" and "Health".
- A file no group claims stays with the base, as today.
- Each group row gets a chevron. Opened, it lists its elements as indented rows under it (36 px tall, the same row style), each with its own "Same as base" or chosen skin, and its own "Back to base" button. Choosing a group still swaps the whole group; choosing an element swaps only that element, and an element choice wins over its group's.
- With an element active, the skins list shows that element's thumbnail per skin (the existing `thumbnails` idea, one picture), and "Uses the osu! default" where the skin lacks it.
- The ini keys that go with an element move with it (cursor keys with the cursor, `HitCirclePrefix`/`HitCircleOverlap` with the numbers, `SliderBall*` with the ball, `ScorePrefix`/`ScoreOverlap` with the score font, etc.).
- The preview reflects element choices.

## 7. Colors

- A new last group, **Colors**, with a palette icon. Opened, it lists: Combo colors (Combo1–Combo8), Slider border, Slider track, Slider ball, Spinner background, Song select active text, Song select inactive text, Menu glow, Input overlay text, Star break additive.
- Each row shows the current color as a swatch (the base's, or osu!'s default when the base has none, shown muted with "osu! default"). Clicking opens gpui-component's color picker in a popover, with a hex field. A changed color shows in the primary color with "Back to base".
- Combo colors: a row of up to 8 swatches; a "+" adds one (up to 8), right-click a swatch to remove it (at least 1 stays).
- "Copy colors from…": choosing a skin in the list while the Colors group itself is active takes all its colors at once.
- Colors are written in `[Colours]` as `R,G,B`. The preview uses them (combo colors on circles, slider border and track).

## Not in scope

- Editing images (drawing, resizing).
- Mania skin elements.

## Performance

- `Skin::load` already indexes files once. Element lookups must use that index, never scan files per frame.
- Measure skins tab open time and memory with ~100 skins (a test that makes 100 small fake skins) before and after; report numbers. Saving a 200 MB skin: report the time of the backup step.
