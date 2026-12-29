# Skins tab layout B Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the Skins tab's three panels (Mix, Choose, Result) with layout B: a parts rail, a stage with the preview, an options strip of tiles under it, and one save bar.

**Architecture:** `SkinsView` keeps the state (mix, slot, mode, hovered skin) and splits its drawing into one file per area under `src/ui/skins/`. The row still goes through `split::row` with only a left panel; under 760 px the view draws a dropdown instead of the rail. The strip draws only the tiles in sight, and tile pictures go through GPUI's `img(path)`, which decodes each file once and caches it.

**Tech Stack:** Rust, GPUI through `gpui_kit` (gpui-component's `Button`, `DropdownButton`, `PopupMenu`, `Input`).

**Spec:** `docs/superpowers/specs/2026-12-29-skins-layout-b-design.md`. Visual reference: `~/Projects/osu-toolbox-lab`, `?layout=b`, `src/lib/variants/`.

## Global Constraints

- Touch only `src/ui/skins.rs`, `src/ui/skins/**`, `src/ui/split.rs`, `src/ui/mod.rs`. Never `src/preview/**`, `src/ui/skin_preview.rs`, `src/ui/skin_preview/**`.
- Saving stays as it is: `Target`, `Store::save_skin`, `create_skin`, Undo.
- Rail ≈ 240 px, resizable (`SidePanel::SkinMix` limits 240 / 200 / 360, like the lab).
- Strip 140 px tall (120 under 600 px tall). Colors strip: clamp(150, 42 %, 320) of the body; 55 % under 600 px tall.
- Tiles: a whole number of tiles of at least 112 px plus a 24 px peek, gap 8.
- Under 760 px wide: the rail becomes a dropdown above the stage.
- Gaps between groups ≥ 2× the gaps inside a group, from the app's spacing (`gap_2` inside, `gap_4`+ between).
- Tests never call `Store::reload()`; use `FakeOsu`. Run tests in the dev profile.
- No `Co-Authored-By` lines in commits. Never push.

## Decisions the spec leaves to the build

- **The hitsound grid stays inside `SkinPreview`.** Its `render_sounds` is private, and the preview can't be edited here. The stage shows the grid only while Sounds (or one of its elements) is selected, shrinking the picture to make room; otherwise it is clipped away under the play controls. Moving it into the strip is a one-line job once the gameplay branch exposes it.
- **The picture fits the stage.** The preview sizes its picture from the window, so the stage measures itself and gives the preview a width that fits: `W = min(stage_w, (stage_h − below) × 4/3)`, where `below` is the controls (`PREVIEW_CONTROLS_HEIGHT = 36`) or, for Sounds, what was measured under the picture last frame.
- **Colors no longer opens in the rail.** Its swatches move to the strip. "Copy all colors from…" is a dropdown there (it was a pick in the skin list).
- **The picker is inline and always shows one swatch** (Combo color 1 at first). It keeps its header with the way back to base; the close button goes.
- **Rows say "<base> (base)"** instead of "Same as base", as in the lab. The base row is always "Base skin".
- **Random** clears element swaps and picks a skin for every group, from any skin including the base.
- **No hidden-picture (1×1) detection and no combo tint on tiles** in this branch: GPUI has no mask tint and reading sizes would mean decoding on the UI thread.

## Review Focus

- Hundreds of skins: the strip must not build hundreds of tiles per frame → `the_strip_draws_only_the_tiles_in_sight`.
- A search that matches nothing → "No skin matches" message, arrows disabled → `a_search_with_no_match_says_so`.
- A removed combo color that was chosen → the chosen swatch moves to the last one → `removing_the_chosen_combo_color_chooses_the_one_before`.
- No base skin yet (empty Skins folder or no skin in use) → stage shows the hint, save disabled → covered by `the_split_buttons_two_targets_save_to_the_right_place` (disabled without base).
- 640×480: save bar and the strip stay in the window, stage shrinks → `the_save_bar_stays_in_the_smallest_window`.

---

### Task 1: Tile pictures (pure)

**Files:** Create `src/ui/skins/tile.rs`.

**Interfaces:** Produces `pub(super) enum TileArt { Stack(Vec<PathBuf>), Row(Vec<PathBuf>), Sound, Missing(&'static str) }` and `pub(super) fn tile_art(skin: &Skin, slot: Slot) -> TileArt`, plus `pub(super) fn render_tile_art(art: TileArt, cx: &App) -> AnyElement`.

- [ ] Tests: `the_hit_circle_tile_stacks_circle_overlay_and_number` (Stack of hitcircle, hitcircleoverlay, default-1), `the_score_tile_is_a_row_of_numbers` (Row of score-1..4), `judgements_fall_back_to_the_100` (only hit100 → Stack[hit100]), `sounds_show_a_speaker`, `a_part_the_skin_lacks_is_left_to_osu` (Missing).
- [ ] Map: Base → hitcircle, hitcircleoverlay, circle_number(1); Cursor → cursor; HitCircles as Base; SliderEnds → reversearrow; Sliders → sliderb0|sliderb; Spinner → spinner-circle|spinner-background; Judgements → hit300|hit300-0, else hit100|hit100-0; Score → score_number(1..=4) as Row; Health → scorebar-bg, scorebar-colour|scorebar-colour-0; Countdown → count3; InputOverlay → inputoverlay-key; Menus → menu-back; Ranking → ranking-s; Sounds → Sound; Element → `skin.picture(id)`; Colors is never a tile.
- [ ] Commit.

### Task 2: Split row and size helper

**Files:** Modify `src/ui/split.rs`, `src/ui/mod.rs`.

- [ ] `SidePanel::SkinMix` limits 240/200/360, label "Skin parts"; remove `SidePanel::SkinResult`.
- [ ] `pub fn watch_size<V>(view, known: Fn(&V) -> Size<f32>, learn: Fn(&mut V, Size<f32>, &mut Context<V>))` in `mod.rs`, the size version of `watch_width` (which becomes a call to it).
- [ ] Existing split tests stay green. Commit with Task 3.

### Task 3: Layout, rail and dropdown

**Files:** Modify `src/ui/skins.rs`; create `src/ui/skins/rail.rs`, `src/ui/skins/stage.rs`.

**Interfaces:** `SPLIT` gets `left: Some((SidePanel::SkinMix, "Parts"))`, `main: MainPart { name: "Skins", min_width: 360.0 }`, `right: None`. `const COMPACT_WIDTH: f32 = 760.0`. Rail rows keep selectors `slot-<label>`, `element-<group>-<label>`, `open-<label>`. Dropdown: `part-select`.

- [ ] Tests: `the_rail_becomes_a_dropdown_in_a_narrow_window` (at 700 wide `part-select` is there and `slot-Cursor` isn't; at 1080 the opposite), `rows_say_where_each_part_comes_from` ("a (base)" then "b" after a swap).
- [ ] Rail: Base skin, spacer 8, groups, Colors (no chevron). Row 48 tall, elements 36 with `pl(38)`.
- [ ] Stage (`stage.rs`): measures itself with `watch_size`, wraps `self.preview` at width `W`, height clipped to `W·3/4 + PREVIEW_CONTROLS_HEIGHT` unless Sounds; centred; the "Choose a base skin" hint without base.
- [ ] Body: v_flex [ split row or (dropdown + center) ], save bar. Center: stage `flex_1 min_h_0`, strip fixed height.
- [ ] Commit.

### Task 4: Options strip

**Files:** Create `src/ui/skins/strip.rs`.

**Interfaces:** Selectors `strip-search`, `strip-earlier`, `strip-later`, `tile-<ix>` (ix in the library). `fn tile_width(strip_width: f32) -> f32` (pure). State on `SkinsView`: `search: Entity<InputState>`, `shown_skins: Vec<usize>`, `strip_scroll: ScrollHandle`, `strip_width: f32`, `hovered: Option<Arc<Skin>>`.

- [ ] Tests: `tiles_fit_whole_with_a_peek` (`tile_width(600.) == 136`, `tile_width(100.) == 68` at least one tile), `choosing_a_tile_swaps_the_part`, `hovering_a_tile_previews_it_without_choosing`, `a_search_with_no_match_says_so`, `the_strip_draws_only_the_tiles_in_sight`, arrows test rewritten as `arrows_pick_skins_in_the_focused_strip` (left/right and up/down).
- [ ] The preview gets `preview_mix()`: the mix with the hovered skin applied to the slot.
- [ ] Commit.

### Task 5: Colors in the strip

**Files:** Modify `src/ui/skins/colors.rs`.

**Interfaces:** `Swatches { picker, chosen: Swatch, .. }`; `SkinsView::choose_swatch(swatch, window, cx)` replaces `open_picker`; `close_any_picker` goes. Selectors kept: `swatch-Combo<n>`, `swatch-<Key>`, `add-combo`, `back-Combo`, `picker-reset`, `color-picker`. New: `copy-colors`.

- [ ] Rework the color tests to the inline picker; add `removing_the_chosen_combo_color_chooses_the_one_before` and `copy_all_colors_from_a_skin`.
- [ ] Commit.

### Task 6: Save bar and Random

**Files:** Create `src/ui/skins/save_bar.rs`.

**Interfaces:** Selectors `save` (primary half), `save-menu` (caret), `new-skin-name`, `random`, `reset`. `fn randomize(mix: &mut Mix, skins: &[Arc<Skin>], pick: impl FnMut(usize) -> usize)`.

- [ ] Tests: `random_fills_every_part` (pure, `pick = |n| n - 1` → every group from the last skin), `the_split_buttons_two_targets_save_to_the_right_place`, `the_save_bar_stays_in_the_smallest_window` (640×412 under the bar: `save` and the strip inside, stage ≥ 0 tall). Existing save tests use `save` and `set_mode`.
- [ ] Commit.

### Task 7: Checks

- [ ] `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `cargo build --release`.
- [ ] `times_the_skins_tab` after (release), headless screenshots at 1280×800, 1920×1080, 640×480 next to the lab's.
- [ ] Three reviewers, fix, commit.
