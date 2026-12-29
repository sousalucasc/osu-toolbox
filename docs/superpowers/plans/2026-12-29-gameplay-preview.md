# Skin preview: real gameplay — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Use superpowers:test-driven-development and rust-best-practices.

**Goal:** The Skins tab's preview stage plays a real osu! map (the one osu! has selected) with a human-looking autoplay, drawn with the skin being made, with sound, a timeline, scenes and Before/After.

**Architecture:** A pure `.osu` parser in `src/osu/beatmap/` gives a `Beatmap`. `src/preview/map.rs` turns it into a `PlayMap` (absolute times, stacked positions, combo numbers, slider paths and events, rules from the difficulty). The rules engine (`game.rs`) produces `Event`s; the bot's whole play is recorded once at load time (`replay.rs`), so any moment is rebuilt by replaying the recorded events up to that time (seek = play). `scene/` turns a moment into `Draw`s, culling by time; slider bodies become `Draw::Body`, drawn on the GPU by rasterizing capsules into an offscreen depth texture (CPU fallback builds a depth map once per slider, no snaking). Audio: the song streams through rodio and drives the clock; hitsounds fire as the clock passes their events.

**Tech Stack:** Rust 2024, GPUI (`gpui-kit` with `gpui-fast` on Linux), wgpu 31 through `gpui_renderer_wgpu`, rodio + symphonia, rayon.

**Spec:** `docs/superpowers/specs/2026-12-29-gameplay-preview-design.md`

## Global Constraints

- Only touch `src/preview/**`, `src/ui/skin_preview.rs`, `src/ui/skin_preview/**`, new `src/osu/beatmap/**`, plus: one added line in `src/ui/skins.rs` that hands the store to the preview, and a "last map seen" accessor in `src/osu/live.rs`. Never restructure `src/ui/skins.rs` or `src/ui/skins/**`.
- Tests never read `~/Games/osu!`: no `install::find()`, no `Store::reload()`. Fixtures live in `src/osu/beatmap/fixtures/*.osu` and temp dirs.
- Run tests in the dev profile: `cargo test` (the release profile has 27 failures that already exist).
- Code readable at a glance: names say what things do, plain `if`s, small functions, comments in the codebase's own plain style (see existing `src/preview/*.rs`). No clever chains.
- Standard mode only (`Mode: 0`); other modes are refused by the parser's caller and fall back.
- The skin's combo colours are used; the map's are ignored.
- Times are `f64` milliseconds from the start of the song; positions are osu! pixels (`Point = (f32, f32)`, playfield 512x384).
- Performance: 60 fps at about 4% of a core on the GPU path (today: 4.0%, 0.23 ms CPU per picture, 103 MB). Cull objects outside their visible window. Build slider bodies once per slider, not per frame.
- No Co-Authored-By lines in commits. Never push.
- Primary sources over memory: osu! wiki skinning pages (stable), ppy/osu (`osu.Game/Rulesets/Objects/SliderPath.cs`, `osu.Framework/Utils/PathApproximator.cs`, `osu.Game.Rulesets.Osu/Skinning/Legacy/LegacySliderBody.cs`, `OsuBeatmapProcessor.cs` stacking, `SliderEventGenerator.cs`, `LegacyBeatmapDecoder.cs`), danser-go (`app/dance/movers/`). Cite the file a number comes from in a short comment when it isn't obvious.

## Review Focus

1. A slider whose `length` is shorter or longer than its control points (lazer trims or extends the last segment) — ball position at the end must match. Test in Task 2.
2. A perfect-circle slider with collinear points or more than 3 points — must fall back to bezier, never NaN. Test in Task 2.
3. A map with no audio file, a missing background, or an audio file that can't be decoded — plays silently on the wall clock, no panic. Test in Task 9.
4. Seeking backwards across a spinner or a break, and to exactly 0 or past the end — the state matches playing there; no stuck slide sound. Test in Task 5 and Task 10.
5. A huge map (2000+ objects, long sliders with many repeats) — load stays under 300 ms and a picture under 1 ms of CPU; only visible objects drawn. Test in Task 6 (culling) and the measurement.

---

## Phase 1 — Parser (`src/osu/beatmap/`)

### Task 1: Sections, timing points, hit objects

**Files:** Create `src/osu/beatmap/mod.rs`, `src/osu/beatmap/parse.rs`, `src/osu/beatmap/timing.rs`, fixtures `src/osu/beatmap/fixtures/{all_kinds.osu,inherited.osu,broken.osu,taiko.osu}`. Modify `src/osu/mod.rs` (`pub mod beatmap;`).

**Interfaces — Produces:**
- `pub fn parse(text: &str) -> Result<Beatmap, ParseError>`; `ParseError` (`thiserror`-style enum or struct with line number + message; implements `Display`, `Error`).
- `pub struct Beatmap { pub version: u32, pub general: General, pub metadata: Metadata, pub difficulty: Difficulty, pub background: Option<String>, pub breaks: Vec<Break>, pub timing: Timing, pub objects: Vec<HitObject> }`
- `General { audio_file: String, audio_lead_in: f64, preview_time: f64, countdown: Countdown, sample_set: SampleSet, stack_leniency: f32, mode: u8 }`; `enum Countdown { None, Normal, Half, Double }`; `enum SampleSet { Normal, Soft, Drum }` (+ `Auto` only inside hit samples).
- `Metadata { artist, title, version, creator }` (unicode versions ignored).
- `Difficulty { hp, cs, od, ar, slider_multiplier: f64, slider_tick_rate: f64 }` — AR defaults to OD when missing (version < 8 files).
- `Break { start: f64, end: f64 }`.
- `TimingPoint { time: f64, beat_length: f64, meter: u32, sample_set: SampleSet, sample_index: u32, volume: u8, uninherited: bool, kiai: bool }`; `Timing { points: Vec<TimingPoint> }` with `beat_length_at(t) -> f64`, `velocity_at(t) -> f64` (inherited: `-100 / beat_length`, clamped to 0.1..=10 like lazer), `sample_at(t) -> (SampleSet, u32 /*index*/, u8 /*volume*/)`, `is_kiai(t) -> bool`, `kiai_sections() -> Vec<(f64, f64)>`. Lookup by binary search; points at equal times: uninherited applies first, then inherited.
- `HitObject { pos: Point, time: f64, new_combo: bool, combo_skip: u8, sounds: Sounds, samples: HitSample, kind: Kind }`; `enum Kind { Circle, Slider { curve: CurveKind, points: Vec<Point>, repeats: u32 /* slides */, length: f64, edge_sounds: Vec<Sounds>, edge_samples: Vec<(SampleSet, SampleSet)> }, Spinner { end: f64 } }`; `Sounds` bitflags-like struct `{ whistle, finish, clap: bool }`; `HitSample { normal: SampleSet|Auto, addition: SampleSet|Auto, index: u32, volume: u8 }`.

- [ ] Write tests: `parses_every_section_of_a_known_map` (all_kinds.osu: exact title/artist/version, difficulty numbers, 1 break, countdown, 4 timing points, one of each kind with exact fields), `inherited_points_change_velocity_not_beat_length`, `a_broken_file_fails_with_its_line` (broken.osu: a hit object line with a non-number → `Err` naming the line), `missing_ar_takes_od`, `kiai_sections_join_neighbours`.
- [ ] Run `cargo test beatmap` → fail. Implement. Run → pass.
- [ ] Commit: "Read .osu files fully: sections, timing points and hit objects".

### Task 2: Curves and slider paths

**Files:** Create `src/osu/beatmap/curve.rs`, `src/osu/beatmap/path.rs`.

**Interfaces — Produces:**
- `pub enum CurveKind { Bezier, Linear, PerfectCircle, Catmull }`.
- `pub struct SliderPath { points: Vec<Point>, lengths: Vec<f64> /* cumulative */ }` with `SliderPath::new(kind: CurveKind, control: &[Point], expected_length: f64) -> Self`, `length() -> f64`, `position_at(progress: f64) -> Point` (0..=1 of the length), `points_between(from: f64, to: f64) -> impl Iterator<Item = Point>` (progress range, with interpolated end points, for snaking), `angle_at(progress) -> f32`.
- Port of lazer `PathApproximator`: bezier subdivision with tolerance 0.25 (segments split at repeated control points = red anchors), catmull (50 details per segment), perfect circle (3 points, fallback to bezier if collinear or not 3 points; tolerance 0.1), linear. Then lazer `SliderPath.calculateLength`: trim to `expected_length`, or extend the last segment in its direction if shorter.

- [ ] Tests (values from lazer's math, computed by hand or a short script and pasted): `a_linear_slider_is_trimmed_to_its_length`, `a_short_path_is_extended_along_its_last_segment`, `a_perfect_circle_passes_through_its_three_points` (e.g. (0,0),(50,50),(100,0) with length = half circumference → end at (100,0) within 0.5), `collinear_perfect_circle_becomes_a_line`, `red_anchors_split_bezier_segments` (corner kept), `catmull_goes_through_its_points`, `position_at_is_even_along_the_length`.
- [ ] Fail → implement → pass. Commit: "Slider paths as lazer computes them".

### Task 3: Slider events and stacking

**Files:** Create `src/osu/beatmap/slider_events.rs`, `src/osu/beatmap/stacking.rs`.

**Interfaces — Produces:**
- `pub enum SliderEventKind { Head, Tick, Repeat, LegacyLastTick, Tail }`; `pub struct SliderEvent { kind, time: f64, progress: f64 /* along the path 0..=1 */, span: u32 }`.
- `pub fn slider_events(start: f64, span_duration: f64, spans: u32, length: f64, tick_distance: f64) -> Vec<SliderEvent>` — port of lazer `SliderEventGenerator` (ticks not within 10 ms… i.e. `min_distance_from_end = velocity * 10`; legacy last tick at `max(start + total/2, end - 36)`).
- `pub fn span_duration(length, slider_multiplier, velocity, beat_length) -> f64` = `length / (slider_multiplier * 100 * velocity) * beat_length`. Tick distance = `slider_multiplier * 100 * velocity / tick_rate` (version < 8: velocity not applied to ticks).
- `pub fn stack(objects: &mut [Stackable], stack_leniency: f32, preempt: f64, version: u32)` where `Stackable { pos, time, end_time, end_pos, is_spinner, is_slider, stack: i32 }`; port both `applyStacking` (version ≥ 6) and `applyStackingOld`; stack offset per level = `-radius / 10 * stack` applied by the caller (`radius = 54.4 - 4.48 * cs`).

- [ ] Tests: `ticks_and_repeats_fall_where_lazer_puts_them` (one slider: 1 beat span, 2 slides, tick rate 2 → exact list of kinds and times), `a_tick_too_close_to_the_end_is_dropped`, `legacy_last_tick_is_36ms_before_the_end`, `notes_on_the_same_spot_stack_up_left` (three circles at the same place 100 ms apart → stacks 2,1,0), `old_maps_stack_the_old_way`.
- [ ] Fail → implement → pass. Commit: "Slider ticks, repeats and stacking as stable does them".

## Phase 2 — Timing, rules and autoplay (`src/preview/`)

### Task 4: PlayMap

**Files:** Create `src/preview/map.rs`, `src/preview/demo.osu` (today's loop as a tiny map: 3 circles, the slider with one repeat, plus a short spinner and a countdown, ~8 s, no audio). Modify `src/preview/mod.rs`.

**Interfaces — Consumes:** Task 1–3. **Produces:**
- `pub struct Rules { pub preempt: f64, pub fade_in: f64, pub radius: f32, pub window_300: f64, pub window_100: f64, pub window_50: f64, pub hp: f32, pub od: f32, pub cs: f32 }` — `preempt = AR<5 ? 1200+600*(5-AR)/5 : 1200-750*(AR-5)/5`; `fade_in = 400 * min(1, preempt/450)`; windows `80-6*OD`, `140-8*OD`, `200-10*OD`; radius `54.4 - 4.48*CS`.
- `pub struct PlayMap { pub label: String /* "Artist – Title [Version]" */, pub rules: Rules, pub objects: Vec<Object>, pub breaks: Vec<Break>, pub kiai: Vec<(f64, f64)>, pub countdown: Option<CountdownPlan>, pub audio: Option<PathBuf>, pub background: Option<PathBuf>, pub start: f64, pub end: f64, pub seed: u64, pub timing: Timing }`.
- `pub struct Object { pub start: f64, pub end: f64, pub pos: Point /* stacked */, pub end_pos: Point, pub combo: usize /* index of the combo, for its colour, after combo_skip */, pub number: usize /* 1-based in the combo */, pub last_in_combo: bool, pub sounds: Sounds, pub samples: ResolvedSamples, pub kind: ObjectKind }`; `enum ObjectKind { Circle, Slider(Slider), Spinner }`; `Slider { pub path: Arc<SliderPath>, pub spans: u32, pub span_duration: f64, pub events: Vec<SliderEvent>, pub edge_samples: Vec<ResolvedSamples>, pub stack_offset: Point }`.
- `ResolvedSamples { set: SampleSet, addition: SampleSet, volume: f32 /* 0..=1 */, sounds: Sounds }` resolved the stable way (object's set, else timing point's; addition `Auto` = normal set; volume 0 = timing point's).
- `CountdownPlan { pub first_beat: f64, pub beat: f64 }` — beat length × (Half 2, Double 0.5); counts at first object − 3, −2, −1 beats and "go"; only if there is room (`first object - 3 beats >= audio lead-in start`).
- `PlayMap::from_beatmap(map: &Beatmap, folder: &Path) -> Result<PlayMap, NotPlayable>` (`NotPlayable::Mode(u8)`, `NotPlayable::Empty`); `PlayMap::demo() -> PlayMap` (parses `include_str!("demo.osu")`); `PlayMap::visible(&self, t: f64) -> Range<usize>` — objects whose `[start - preempt, end + 800]` contains `t`, found by binary search on a precomputed `latest_end_so_far` prefix (objects are sorted by start).

- [ ] Tests: `rules_follow_the_difficulty` (AR9 → 600, OD8 → 32/76/120, CS4 → 36.48), `combo_numbers_and_colours_follow_new_combos_and_skips`, `samples_come_from_the_object_then_the_timing_point`, `a_taiko_map_is_not_playable`, `the_demo_map_loads`, `visible_objects_are_only_those_on_screen` (2000 generated circles, t in the middle → ≤ 10).
- [ ] Commit: "Turn a parsed map into something the preview can play".

### Task 5: Rules engine, score, health, events, replay and seek

**Files:** Rewrite `src/preview/game.rs` (rules only); create `src/preview/score.rs`, `src/preview/replay.rs`.

**Interfaces — Consumes:** `PlayMap`, `Rules`. **Produces:**
- `pub enum Event { Judged { object: usize, judgement: Judgement, time: f64, combo_end: Option<Judgement> /* geki/katu */ }, SliderTick { object, time, hit: bool }, SliderRepeat { object, time, hit }, FollowStart { object, time }, FollowLost { object, time }, SpinnerSpin { object, time, rotations: f32 }, SpinnerBonus { object, time }, ComboBreak { time } }` — every change to the game is an event with its time.
- `pub struct Score { pub score: u64, pub combo: u32, pub max_combo: u32, pub counts: [u32; 4] /* 300,100,50,miss */, pub hp: f32 /* 0..=1 */ }` with `accuracy() -> f32`, `apply(&mut self, event: &Event, rules)`, `drain(&mut self, from: f64, to: f64, map)` (no drain in breaks). ScoreV1: `hit_value + hit_value * combo_before * difficulty_multiplier / 25`, `difficulty_multiplier` from stable's formula; HP increases/decreases from lazer's `LegacyDrainingHealthProcessor`/osu-stable values (cite).
- `pub struct Game { pub map: Arc<PlayMap>, who: Who, pub now: f64, pub cursor: Point, pub score: Score, pub states: Vec<ObjectState>, events: Vec<Event>, ... }`; `ObjectState { outcome: Option<Outcome>, follow: Follow, ticks: Vec<Option<bool>>, spin: f32 /* rotations */ }`. Keeps today's API: `new(map, who)`, `advance(elapsed, see)`, `aim`, `press`, `release`, `cursor_size`, `take_sounds` (now `take_events() -> Vec<Event>`). Notelock: only the first unjudged object can be hit (as today).
- `pub struct Replay { events: Vec<Event>, cursor: Vec<(f64, Point)> }`; `Replay::record(map: &Arc<PlayMap>, plan: &Plan) -> Replay` runs the bot through `Game` from `map.start` to `map.end`. `Game::seek(&mut self, t: f64, replay: &Replay)` rebuilds `states` and `score` by applying the replay's events with `time <= t` (binary search for the end), sets cursor from the plan.

- [ ] Tests: port the four existing tests onto `PlayMap::demo()` (person timing/aim, leaving a slider costs ticks, perfect combo ends with geki, hidden does not skip time); `a_spinner_counts_rotations`; `health_drains_outside_breaks_and_fills_on_hits`; `score_v1_matches_hand_computed_values`; `seeking_equals_playing` (record a fixture map; for t in a few times incl. 0, mid-slider, mid-spinner, after end: play there vs seek there → same `states`, `score`); `seeking_backwards_works`.
- [ ] Commit: "Play real maps by osu!'s rules, and rebuild any moment from a recording".

### Task 6: Human autoplay

**Files:** Create `src/preview/autoplay.rs`, `src/preview/autoplay/mover.rs`.

**Interfaces — Produces:**
- `pub struct Plan { pub intents: Vec<Intent>, presses: Vec<(f64, f64)>, ... }`; `pub enum Intent { Perfect, Off(f64 /* signed ms */), Miss }`; `Plan::new(map: &PlayMap) -> Plan`; `Plan::cursor_at(&self, t: f64) -> Point`; `Plan::is_pressed(&self, t: f64) -> bool`.
- Mistakes seeded from `map.seed` (hash of the file bytes): ~90% 300, 7% 100, 2% 50, 1% miss over circles and slider heads; misses at least 20 objects and 5 s apart; never two non-300s in a row. A 100/50 is a press off by a time inside that window; a miss is the cursor stopping short and not pressing. Sliders: a few release one tick early (slider 100).
- Cursor: port danser-go's momentum mover (`app/dance/movers/momentum.go`) — a cubic bezier between objects whose handles keep the previous movement's direction; follows the slider ball; circles the spinner centre at radius 50 at ~ 400 rpm, easing in. `cursor_at` is a pure function of `t` (precomputed segments, binary search), so seek is free.

- [ ] Tests: `mistakes_are_the_same_every_run`, `the_mix_is_about_90_7_2_1` (a generated 1000-object map: 300s in 87..93%, misses 0.5..2%), `misses_are_never_close`, `the_cursor_never_jumps` (max step at 1 ms < 6 px on the fixture map), `the_cursor_is_on_each_object_at_its_time` (perfect intents → within radius/3), `a_recorded_bot_play_gets_the_planned_judgements`.
- [ ] Commit: "A human-looking autoplay with a few seeded mistakes".

## Phase 3 — Drawing

### Task 7: Slider bodies on the GPU and CPU

**Files:** Modify `src/preview/raster.rs` (new `Draw::Body`), create `src/preview/raster/body.rs` (CPU depth map, cached per body), `src/preview/raster/gpu/bodies.rs` (offscreen pass), modify `gpu.rs`, `gpu/pipelines.rs` (+ WGSL), `gpu/batch.rs`.

**Interfaces — Produces:**
- `pub struct BodyPath { pub points: Vec<Point> /* osu px, simplified to ≤ 1 px deviation */, pub lengths: Vec<f32> }` built once per slider (`Arc`, kept in `PlayMap`'s `Slider` or a `Stage` cache).
- `Draw::Body(Body)`; `pub struct Body { pub path: Arc<BodyPath>, pub from: f32, pub to: f32 /* progress 0..=1 shown (snaking) */, pub radius: f32 /* px */, pub zoom: f32, pub offset: Point /* px of osu (0,0) */, pub colors: Box<DepthColors> }`.
- GPU: per visible body an `R8Unorm` texture of its pixel box, rendered with instanced capsules (fragment depth `1 - d/r`, blend op `Max`) only when `(path, from, to, zoom)` changed; then drawn with the shape pipeline (depth read as `round(r*255)` into the colour row). Up to 32 colour rows. Textures not used in a picture are freed.
- CPU fallback: depth map of the whole body once per `(path, zoom)`, no snaking.
- Colours: keep `slider_colors` (it already matches `LegacySliderBody.ColourAt` incl. `Darken(0.1)`, `lighten(0.5)`, alpha 0.7).

- [ ] Tests: `a_body_covers_its_path_and_nothing_more` (CPU depth map of a straight path: depth 255 on the line, 0 beyond radius+1), `snaked_part_stops_at_its_progress` (CPU builder with `to = 0.5`), `batch_gives_each_body_its_own_colour_row`; GPU checked in the headless visual run (pixel compare GPU vs CPU of a full body within 2/255).
- [ ] Commit: "Draw slider bodies of any path, built once per slider".

### Task 8: The scene for a real map

**Files:** Replace `src/preview/scene.rs` with `src/preview/scene/{mod.rs, objects.rs, slider.rs, spinner.rs, judgements.rs, hud.rs, screens.rs}`; split `src/preview/assets.rs` into `src/preview/assets/{mod.rs, gameplay.rs, hud.rs, spinner.rs, screens.rs}` (new elements).

**Interfaces — Consumes:** `Game`, `PlayMap`, `Plan`, `Assets`. **Produces:**
- `pub fn draw(moment: &Moment, assets: &Assets, stage: &Stage) -> Vec<Draw>`; `pub struct Moment<'a> { pub game: &'a Game, pub trail: &'a Trail, pub scene: Scene, pub keys: Option<KeyOverlay> }`; `pub enum Scene { Gameplay, SongSelect, Results }`.
- Gameplay, back to front: background (map's, cover, dimmed 80%), follow points, slider bodies, objects (later below earlier), approach circles, spinner, judgements, hit lighting (`lighting.png`, additive, combo colour), HUD (scorebar-bg, scorebar-colour clipped by HP, scorebar-ki/kidanger/kidanger2 or marker; score top right `score-` font, accuracy under it, combo bottom left with its pop; key overlay only while asked), combo burst (`comboburst-N` at combos 30, 60, 100, then every 100 — check wiki), countdown (`ready`, `count3/2/1`, `go` and the sounds' times), section pass/fail in breaks (`section-pass`/`section-fail` after a break by HP ≥ 0.5), pass/fail at the end (`section-pass`? no: the wiki's `pause`/`fail-background`? — implementer reads the wiki and uses `ranking-*` only on Results).
- Spinner new style (`spinner-glow`, `-bottom`, `-top`, `-middle2`, `-middle`) when the skin has `spinner-background` absent and version ≥ 2, else old style (`spinner-background`, `-circle`, `-metre`, `-approachcircle`); `spinner-clear`, `spinner-spin`, `spinner-rpm`, bonus numbers.
- Judgements incl. 300g/100k (geki/katu at the combo's end); slider parts (head, tail circle, reverse arrows at each repeat, ticks, ball, follow circle) generalised from today's code to any slider; snaking in during the first third of the preempt, out during the last span as stable does it (check `SnakingSliders` stable behaviour; lazer's `SnakingSliderBody`).
- `SongSelect` and `Results` mocks: menu-back, mode-osu, selection-mode/mods/random/options buttons, star, song select panels (`menu-button-background`), and ranking-panel, ranking-graph, the grade (`ranking-X/S/A/...`), ranking-title, ranking-maxcombo, ranking-accuracy, score in the score font — placed per the wiki at 1024x768 (4:3, the stage's shape).
- Culling: `map.visible(t)` only; judgements live 1.6 s; nothing outside the stage.

- [ ] Tests: `draws_only_visible_objects` (count of draws stays flat across a dense fixture), `combo_colours_come_from_the_skin`, `a_spinner_uses_the_old_style_for_old_skins`, `the_health_bar_shows_the_hp`, `the_score_uses_the_skins_font`, `draws_the_real_skins` stays `#[ignore]` (needs osu!) and draws a fixture map.
- [ ] Commit per sub-part (objects+sliders, spinner, HUD, countdown/breaks, screens).

## Phase 4 — Sound

### Task 9: Song, clock and hitsounds

**Files:** Create `src/preview/song.rs`, `src/preview/clock.rs`; modify `src/preview/sounds.rs`.

**Interfaces — Produces:**
- `Song::open(path: &Path) -> Option<Song>` (rodio `Decoder` on a `BufReader<File>`, streamed, not decoded whole); `play_from(t: f64, speakers)`, `pause()`, `position() -> Option<f64>`.
- `Clock`: `now() -> f64`; while the song plays, the song's position (smoothed: never goes back by < 30 ms jitter, re-syncs if off by > 40 ms); otherwise wall time. `seek(t)`, `pause()`, `resume()`.
- `SoundBank::get_hit(set: SampleSet, kind: HitKind) -> Option<&SamplesBuffer>`; `fn hitsounds_of(event: &Event, map: &PlayMap) -> Vec<(Sample, f32 /* volume */)>` the stable way: normal sound in the normal set, additions (whistle/finish/clap) in the addition set; slider edges use `edge_samples`; ticks use the timing point's set; slide loop + whistle slide while following; spinner spin loop and bonus; combo break on a miss after combo ≥ 20.
- Default muted, as today (`sound: Option<bool>`).

- [ ] Tests: `hitsounds_follow_object_then_timing_point`, `additions_use_the_addition_set`, `slider_edges_have_their_own_sounds`, `a_map_without_audio_plays_on_the_wall_clock`, `an_undecodable_song_is_none`, `clock_does_not_go_back_on_jitter`.
- [ ] Commit: "Play the song and the skin's hitsounds in sync".

## Phase 5 — Stage UI

### Task 10: Picking the map, loading it, the stage controls, focus

**Files:** Create `src/ui/skin_preview/map_choice.rs`, `src/ui/skin_preview/stage_controls.rs`, `src/ui/skin_preview/timeline.rs`; modify `src/ui/skin_preview.rs`, `src/osu/live.rs` (`pub fn last_seen() -> Option<Picked>` remembered by `Watcher::poll`), one added line in `src/ui/skins.rs` after the preview is made: `preview.update(cx, |p, _| p.use_store(store.clone()))`.

**Interfaces — Produces:**
- `trait OsuReader { fn picked(&mut self, osu_dir: &Path) -> Option<Picked>; }` (live impl wraps `Watcher` polling a couple of times; tests use a fake); `fn choose_map(reader, osu_dir, songs_dir, last_seen) -> Choice` (`Choice::Live(PathBuf) | Trainer(PathBuf) | Demo`), falling back on non-standard / unreadable maps.
- Reading happens when the preview comes back on screen (the Skins tab opened by click or Ctrl+4): detected with `window.use_keyed_state` the way `on_gpu.rs` does, in the background; parse + PlayMap + Plan + Replay + background texture off the UI thread.
- `SkinPreview::focus(&mut self, part: Option<Group>, cx)`: Spinner → next spinner (or demo's); Countdown → start; Ranking → Results scene; Menus → SongSelect; pass/fail → end; others stay. `Scene` switcher top-left: Auto · Gameplay · Song select · Results (Auto follows focus). Crossfade 150 ms between scenes (draw both with alpha), nothing slides.
- Timeline across the bottom of the stage: play/pause, current/total time, markers (spinners, breaks, kiai); click/drag seeks (`Game::seek` + `Clock::seek` + song); ←/→ skip 5 s when it has focus.
- Before/After toggle: "Before" draws with `Assets` of the base skin alone (loaded next to the mix's).
- Label "Artist – Title [Difficulty]" small in a corner; "Pick another map" opens a small searchable list of the library's standard maps (from `Store`).
- "Play it yourself" plays the real map from the current time.

- [ ] Tests: `osu_closed_falls_back_to_the_trainers_map`, `no_trainer_map_falls_back_to_the_demo`, `a_mania_map_falls_back`, `focus_on_spinner_seeks_to_the_next_spinner`, `focus_on_ranking_shows_results`, `seeking_by_the_timeline_rebuilds_the_moment`, `arrow_keys_skip_five_seconds`, view test that the stage controls fit at the narrowest stage.
- [ ] UI skills, in order, for the stage controls: ui-research (quick), better-layout, emil-design-eng, better-colors, better-ui/better-typography/better-writing, break-ui/better-accessibility, interface-review; motion: animation-vocabulary, animate (the 150 ms crossfade only).
- [ ] Commit per part.

## Phase 6 — Done checks

### Task 11: Verify, measure, review

- [ ] `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `cargo build --release` all green.
- [ ] Headless sway run (rig in the session scratchpad: `OSU_PATH` = made-up folder with one dense map copied in, scratch XDG dirs), screenshots of gameplay (circles, slider, spinner, HUD), song select, results, Before/After.
- [ ] Measure with `OSU_TOOLBOX_PREVIEW_STATS=1`: CPU % of a core, fps, ms per picture, RSS, map load time, seek time — before (4.0%, 62 fps, 0.23 ms, 103 MB) vs after on a dense map.
- [ ] Three reviewer agents in parallel (correctness+performance, architecture/SOLID, readability/naming); fix findings; commit.
