# Skin preview: real gameplay

The skin preview plays a real osu! map with a human-looking autoplay, instead of the fixed demo loop. It should look like real gameplay with the skin being made.

## Why

The stage is big now (layout B), and the demo loop only shows three circles and a slider. Nyash wants to see the whole skin in game: spinners, judgements, score, health, countdown, pass/fail. The scene should follow the part being edited, and the map should be one they know.

## Which map

- **When it's picked:** when the Skins tab is opened (a click on the tab or Ctrl+4), read the map osu! has selected. Use `osu::live::Watcher` / `Picked`, as the Trainer does. Keep that map until the tab is opened again; don't follow osu! while staying on the tab, which is also cheaper.
- **Fallbacks:** if osu! is closed or not on song select, use the last map the Trainer saw. If there's none, use a built-in demo map (today's loop turned into a tiny `.osu`). A small "Pick another map" link on the stage lets you choose from the library.
- **Standard mode only.** Taiko, catch and mania maps fall back the same way.
- **Load in the background:** parse the file, load the audio and the background, and build slider paths off the UI thread. Switching tabs never freezes.
- **Label:** the stage shows "Artist – Title [Difficulty]" small in a corner.

## What it plays

- **The `.osu` file:**
  - difficulty (CS, AR, OD, HP, slider multiplier, tick rate)
  - timing points (uninherited and inherited, slider velocity, sample set, volume, kiai)
  - hit objects: circles, sliders with bezier, linear, perfect circle and catmull curves, repeats, ticks, and spinners
  - breaks, countdown, stack leniency, and stacking as stable does it
  - new combos and combo colour offsets
- **Colors:** the skin's combo colours. Ignore the map's colours, since the point is to see the skin.
- **Drawing:** follow the osu! wiki skinning docs (osu! stable): positions, scales, origins, animations and fades for hit circles and overlays, approach circles, numbers, sliders and their parts, the reverse arrow, ticks, follow points, the spinner (old and new styles), judgements (including the 300g/100k variants), hit lighting, the cursor and its trail, combo bursts if the skin has them, and the countdown, section pass/fail, pass and fail.
- **Sliders:** draw them as accurately as osu!lazer's legacy slider body (`LegacySliderBody`). That covers border and track colours, the track gradient, and snaking in and out as stable does it. danser-go is a second reference. Draw them on the existing GPU painter (`src/preview/raster/gpu*`); the CPU fallback stays working, even if it's simpler.
- **HUD:** always shown, like real gameplay:
  - score, combo and accuracy in the skin's fonts
  - the health bar (scorebar-bg, colour, ki/marker), draining and filling by HP
  - the combo break sound and the combo burst
  - the key overlay, only while Input overlay is the selected part
- **Background:** the map's background, dimmed 80%. No storyboard or video.

## Autoplay

- **Cursor:** a smooth, human-looking cursor in the style of danser, not instant snaps. It eases between objects with a natural curve, follows the slider ball, and circles during spinners.
- **Mistakes:** it mostly hits 300s, but mixes in a few 100s and 50s and a rare miss. Seed them from the map so every run is the same. That way judgements, combo breaks and the health bar actually show. Use roughly 90% 300s, 7% 100s, 2% 50s and 1% misses, spread out, never two misses close together.
- **Rules:** it goes through the same game rules the preview uses today (`src/preview/game.rs`). The difficulty comes from the map instead of the constants, and "Play it yourself" keeps working on the real map.

## Sound

- **What plays:** the song plus the skin's hitsounds, in sync. Use one game clock, driven by the audio position while the song plays.
- **Hitsounds:** sample sets and volume come from the timing points and the hit objects, the same way stable picks them.
- **Default:** muted, as today, with the existing sound toggle.

## Scenes and the timeline

- **Picking a part:** `SkinPreview::focus(part: Option<Group>)` jumps to where that part shows:
  - Spinner → the map's next spinner. Countdown → the start, with the countdown. Pass/fail → the end.
  - Score, Health, Judgements, Cursor, Hit circles, Sliders → wherever playback is now.
  - Menus and song select → a song select mock. Ranking → a ranking screen mock with the grade, using the skin's images.
  - A map without a spinner or a countdown shows the demo spinner or demo countdown instead.
- **Scene switcher:** a small segmented control at the top-left of the stage: Auto · Gameplay · Song select · Results. Auto follows `focus`.
- **Timeline:** a thin bar across the bottom of the stage.
  - Controls: play/pause, the current and total time, and markers for spinners, breaks and kiai.
  - Clicking or dragging seeks. Seeking rebuilds the game state at that time without replaying from the start, using a precomputed autoplay that can be looked up by time.
  - The audio follows the seek. Arrow keys skip 5 s while the timeline has focus.
- **Before/After:** a toggle on the stage. "Before" plays the same moment with the base skin.
- **Scene changes:** crossfade over about 150 ms; nothing slides.

## Not in this branch

- The Skins tab layout (layout B is its own branch). Only `src/preview/**`, `src/ui/skin_preview.rs` and `src/ui/skin_preview/**`, plus a new `src/osu/beatmap/` parser module if needed, are this branch's. Don't edit `src/ui/skins.rs` or `src/ui/skins/**`, except for one call that opens the tab with a freshly read map.
- Mods, rate changes and Trainer edits.

## Tests

- **Parser:** known maps (write small `.osu` fixtures), every curve type, inherited timing, stacking, and a broken file that fails cleanly.
- **Positions:** slider paths and ball positions at given times against known values (for example from lazer's or danser's math). Ticks and repeat times.
- **Autoplay:** the seeded mistakes come out the same on every run, the share of each judgement, and no two misses close together.
- **Seek:** the state at time T is the same whether you seek there or play there.
- **Fallbacks:** osu! closed → the Trainer's map → the demo map. A non-standard map falls back.
- **Never** read `~/Games/osu!` in tests. Use fixtures and a fake osu! folder.

## Performance

It has to stay at 60 fps with about the same CPU as now: the preview on the GPU uses about 4% of a core. Measure and report, before and after:

- CPU while playing a dense map
- the frame time
- memory with the map loaded
- the map load time
- the seek time

Cull objects outside their visible window. Build slider bodies once per slider, not per frame.
