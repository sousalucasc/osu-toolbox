# Skin color picker

Our own color picker for the Skins tab's Colors group, in place of gpui-component's `ColorPicker`.

## Why

- gpui-component's Lightness bar always draws at full saturation (`hsla(h, 1.0, l, 1.0)` in `color_picker.rs`), so at saturation 0 it still shows red while the color is grey.
- Bars alone are hard to pick with. Nyash wants it to work like Figma's picker: a square to pick from, a hue bar, and bars as an extra.
- OKLCH is more even across hues, which is better for picking combo colors. The OKLCH tab is modelled on the BR Skins Hub theme editor's picker.

## What appears where

It opens from the same swatch, in the same popover as today, 280 px wide.

```
┌ Slider border ───────────────── ✕ ┐
│ [ HSL ]  [ OKLCH ]                 │
│                                    │
│  (tab body, below)                 │
│                                    │
│ From this skin                     │
│ ■ ■ ■ ■ ■ ■ ■ ■ ■                  │
└────────────────────────────────────┘
```

**HSL tab**

- A square, 248 × 160. Saturation runs left to right, brightness bottom to top (HSB, like Figma), at the current hue. A ring handle.
- A hue bar right under it.
- H, S and L bars, each with a number field. Every bar's track shows the colors you would really get at each point. At S 0 the L bar runs black → grey → white.
- A hex field, then R, G and B number fields.

**OKLCH tab** (layout from the BR Skins Hub editor)

- A triangle: the L × C plane at the current hue. L runs bottom to top, C left to right. The part sRGB can show is drawn in color. Everything outside it is striped, with "Striped: can't be saved in a skin" under it.
- The handle can't be dragged into the stripes. It stops at the edge, at the same L.
- L, C and H bars, each with a number field. The bars and the fields can go outside sRGB. The color saved is then the closest one a skin can store, picked the way browsers do (CSS Color 4 gamut mapping: lower C at the same L and H until it fits). A small note, "Saved as the closest color", shows while that's the case.
- An `oklch(62% 0.18 25)` text field. Typing a valid value applies it.

**From this skin**: the colors the skin being edited uses, deduplicated: its combo colors first, then the other skin.ini colors. Clicking one picks it.

There's no alpha anywhere (skin.ini colors have none), and no eyedropper.

## Behaviour

- Every control stays in sync. A change anywhere updates the others, the swatch and the preview live, while dragging.
- Number fields work like Nyash's other number fields: arrow keys nudge, Shift takes bigger steps, and dragging on the field changes the value. The steps are H 1°, S/L 1%, RGB 1, OKLCH L 1%, C 0.005, H 1°. Shift multiplies by 10.
- The square and triangle handles also move with the arrow keys when focused.
- The picker opens on the tab used last, kept for the session.
- Hue is kept when S or C reaches 0, so dragging back out returns to the same hue (rather than jumping to red).
- A color picked in OKLCH is stored as 0–255 RGB. Reopened, its OKLCH numbers can be off by a hair from rounding.
- Color edits stay part of the mix until Save, as today, so there's no undo per drag. The save's Undo is unchanged.

## Look

It follows the app's look (osu!lazer-like dark, the current theme tokens), not BR Skins Hub's colors. Tabs use the same segmented control as elsewhere in the app. The bars are 10 px tall with a 14 px round thumb, like the current ones.

## Built how

- `src/osu/skin/color_space.rs` (pure, tested): sRGB ↔ HSV/HSL, sRGB ↔ OKLab/OKLCH (Björn Ottosson's matrices), `in_srgb`, `max_chroma(l, h)`, and CSS Color 4 gamut mapping.
- `src/ui/color_picker/` with one file per piece: `mod.rs` (the popover, tabs, state), `hsl_tab.rs`, `oklch_tab.rs`, `plane.rs` (the square and the triangle as one draggable 2D control), `bar.rs` (gradient bar + thumb), `number_field.rs`.
- The picker's state is one struct holding the color as OKLCH floats plus the last hue, so moving between tabs doesn't drift. It emits `Changed(Rgb)`.
- The square is two stacked gradients (white → hue left to right, transparent → black top to bottom), so it costs nothing to redraw.
- The triangle is a small image (256 × 160) rebuilt only when the hue changes. Stripes are drawn into the image. Target: under 2 ms per rebuild in release. Measure and report.
- Bar tracks use 32-stop color strips, built only when the color changes.
- `colors.rs` drops `ColorPickerState`, `keep_hex_field` and `featured_colors`, and uses the new picker.

## Tests

- color_space: round trips (sRGB → OKLCH → sRGB within 1/255), known values (pure red is `oklch(62.8% 0.2577 29.23)`), `max_chroma` really is on the gamut edge, gamut mapping returns in-sRGB colors with the same L and H.
- The L bar at S 0 has grey stops.
- Dragging the triangle handle into the stripes keeps it on the edge.
- An L/C/H value outside sRGB saves the gamut-mapped RGB.
- A GPUI test that picking a "From this skin" swatch sets the color.

## Performance

Report before and after: the popover's first open time, frame time while dragging the handle (it has to stay at 60 fps with the GPU preview running), the triangle rebuild time, and memory with the popover open.
