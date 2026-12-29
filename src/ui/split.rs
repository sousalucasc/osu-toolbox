//! Side panels around a main part, with handles in the gaps to resize them.
//! The widths are remembered between launches. In a window too small for them
//! side by side, a switch at the top chooses which part to show.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::settings::Settings;

/// Space between a screen and the sides of the window.
pub const SCREEN_PADDING: f32 = 8.0;
/// Space between a panel and the main part, which is the handle.
const GAP: f32 = 8.0;
/// How far an arrow key moves a handle.
const KEY_STEP: f32 = 16.0;
/// How long after the last change the widths are written down.
const SAVE_DELAY: Duration = Duration::from_millis(300);

/// Every panel that can be resized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidePanel {
    Collections,
    BeatmapDetails,
    TrainerBeatmaps,
    SkinMix,
    SkinResult,
    CleanerChoices,
    MissingBeatmaps,
}

#[derive(Debug, Clone, Copy)]
struct Limits {
    default: f32,
    min: f32,
    max: f32,
}

impl Limits {
    fn new(default: f32, min: f32, max: f32) -> Self {
        Self {
            default: default.clamp(min, max),
            min,
            max,
        }
    }
}

impl SidePanel {
    /// What it is called in the settings file.
    fn key(self) -> &'static str {
        match self {
            SidePanel::Collections => "collections",
            SidePanel::BeatmapDetails => "beatmap-details",
            SidePanel::TrainerBeatmaps => "trainer-beatmaps",
            SidePanel::SkinMix => "skin-mix",
            SidePanel::SkinResult => "skin-result",
            SidePanel::CleanerChoices => "cleaner-choices",
            SidePanel::MissingBeatmaps => "missing-beatmaps",
        }
    }

    fn label(self) -> &'static str {
        match self {
            SidePanel::Collections => "Collections",
            SidePanel::BeatmapDetails => "Beatmap details",
            SidePanel::TrainerBeatmaps => "Trainer beatmaps",
            SidePanel::SkinMix => "Skin mix",
            SidePanel::SkinResult => "Skin result",
            SidePanel::CleanerChoices => "Cleaner choices",
            SidePanel::MissingBeatmaps => "Missing beatmaps",
        }
    }

    /// The narrowest it gets, whatever the room.
    fn min_width(self) -> f32 {
        self.limits(0.0).min
    }

    /// `available` is the width of the screen without the gaps.
    fn limits(self, available: f32) -> Limits {
        match self {
            SidePanel::Collections => Limits::new(248.0, 200.0, 420.0),
            SidePanel::BeatmapDetails => Limits::new(304.0, 260.0, 480.0),
            SidePanel::TrainerBeatmaps => Limits::new(420.0, 320.0, 640.0),
            SidePanel::SkinMix => Limits::new(256.0, 200.0, 400.0),
            SidePanel::SkinResult => Limits::new(available * 0.44, 360.0, 900.0),
            SidePanel::CleanerChoices => Limits::new(320.0, 300.0, 480.0),
            SidePanel::MissingBeatmaps => Limits::new(available * 0.5, 360.0, 1200.0),
        }
    }
}

/// The widths the player chose, so that every screen finds them.
#[derive(Default)]
struct Shared {
    widths: BTreeMap<String, f32>,
    /// Nothing is saved without it.
    settings_file: Option<PathBuf>,
    /// Replaced on every change, so only the last one is written.
    save: Option<Task<()>>,
    /// What each row shows when its parts don't fit side by side. Kept only
    /// while the app runs.
    shown_parts: HashMap<ElementId, Part>,
}

impl Global for Shared {}

/// Loads the widths, and saves later changes to the same file.
pub fn init(settings_file: PathBuf, cx: &mut App) {
    cx.set_global(Shared {
        widths: Settings::load_from(&settings_file).panel_widths,
        settings_file: Some(settings_file),
        save: None,
        shown_parts: HashMap::new(),
    });
}

/// The width the player chose, or the default.
fn wanted_width(panel: SidePanel, limits: Limits, cx: &mut App) -> f32 {
    let chosen = cx.default_global::<Shared>().widths.get(panel.key());
    chosen.copied().unwrap_or(limits.default)
}

/// Remembers a width, or goes back to the default with `None`.
fn set_width(panel: SidePanel, width: Option<f32>, window: &mut Window, cx: &mut App) {
    let widths = &mut cx.default_global::<Shared>().widths;
    match width {
        Some(width) => widths.insert(panel.key().to_owned(), width),
        None => widths.remove(panel.key()),
    };
    save_later(cx);
    window.refresh();
}

fn save_later(cx: &mut App) {
    let Some(file) = cx.default_global::<Shared>().settings_file.clone() else {
        return;
    };
    let save = cx.spawn(async move |cx| {
        cx.background_executor().timer(SAVE_DELAY).await;
        cx.update(|cx| save_widths(&file, cx));
    });
    cx.default_global::<Shared>().save = Some(save);
}

/// Changes only the widths, so the other settings survive.
fn save_widths(file: &Path, cx: &mut App) {
    let mut settings = Settings::load_from(file);
    settings.panel_widths = cx.default_global::<Shared>().widths.clone();
    // If it fails, the widths just aren't remembered.
    settings.save_to(file).ok();
}

/// The widths to show. When the main part would get less than `main_min`, the
/// panels give up width in proportion to what they have above their minimum.
fn fit(wanted: &[f32], limits: &[Limits], main_min: f32, available: f32) -> Vec<f32> {
    let mut widths = Vec::new();
    let mut spare = 0.0;
    for (&width, limits) in wanted.iter().zip(limits) {
        let width = match width.is_finite() {
            true => width.clamp(limits.min, limits.max),
            false => limits.default,
        };
        spare += width - limits.min;
        widths.push(width);
    }
    let excess = widths.iter().sum::<f32>() - (available - main_min);
    if excess <= 0.0 || spare <= 0.0 {
        return widths;
    }
    let share = (excess / spare).min(1.0);
    for (width, limits) in widths.iter_mut().zip(limits) {
        *width -= (*width - limits.min) * share;
    }
    widths
}

/// How many parts a row can have.
const PART_COUNT: usize = 3;

/// One of the parts of a row, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Left,
    Main,
    Right,
}

/// Shows `part` of a row, for when the player is done with another one. It
/// changes nothing on screen while everything is side by side.
pub fn show(row: &RowSpec, part: Part, cx: &mut App) {
    show_part(row.id.into(), part, cx);
}

fn show_part(row: ElementId, part: Part, cx: &mut App) {
    let shown_parts = &mut cx.default_global::<Shared>().shown_parts;
    if shown_parts.insert(row, part) != Some(part) {
        cx.refresh_windows();
    }
}

/// How the parts of a row are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    SideBySide,
    /// The right panel takes the place of the main part, on a switch.
    DetailsSwitched,
    OneAtATime,
}

/// The layout for a row this wide, from the narrowest each part gets.
fn layout_for(
    row_width: f32,
    main_min: f32,
    left_min: Option<f32>,
    right_min: Option<f32>,
) -> Layout {
    let left = left_min.map_or(0.0, |width| width + GAP);
    let right = right_min.map_or(0.0, |width| GAP + width);
    if left + main_min + right <= row_width {
        Layout::SideBySide
    } else if right_min.is_some() && left + main_min <= row_width {
        Layout::DetailsSwitched
    } else {
        Layout::OneAtATime
    }
}

fn row_width(window: &Window) -> f32 {
    f32::from(window.viewport_size().width) - 2.0 * SCREEN_PADDING
}

/// Whether the row shows only one of its parts, for text that points at
/// another one.
pub fn shows_one_part_at_a_time(window: &Window, row: &RowSpec) -> bool {
    let layout = layout_for(
        row_width(window),
        row.main.min_width,
        row.left.map(|(panel, _)| panel.min_width()),
        row.right.map(|(panel, _)| panel.min_width()),
    );
    layout == Layout::OneAtATime
}

/// A part that can be put on a switch, with its name there.
type NamedPart = (Part, &'static str, AnyElement);

/// One of `parts`, under a switch that chooses which.
fn render_switched_parts(
    row: &ElementId,
    parts: Vec<NamedPart>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let chosen = cx.default_global::<Shared>().shown_parts.get(row).copied();
    let shown_ix = parts
        .iter()
        .position(|(part, ..)| Some(*part) == chosen)
        .unwrap_or(0);
    let names: Vec<(Part, &'static str)> =
        parts.iter().map(|(part, name, _)| (*part, *name)).collect();
    let content = parts
        .into_iter()
        .nth(shown_ix)
        .map(|(_, _, content)| content);
    v_flex()
        .size_full()
        .gap_2()
        .child(render_switch(row, names, shown_ix, window, cx))
        .child(div().flex_1().min_h_0().children(content))
}

/// The switch over a part. Tab reaches the chosen option, and Left and Right
/// move from there.
fn render_switch(
    row: &ElementId,
    names: Vec<(Part, &'static str)>,
    shown_ix: usize,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let key = SharedString::from(format!("{row}-switch"));
    let focus = window.use_keyed_state(key.clone(), cx, |_, cx| {
        [(); PART_COUNT].map(|_| cx.focus_handle())
    });
    let focus = focus.read(cx).clone();
    let options = names.iter().enumerate().map(|(ix, &(_, name))| {
        Button::new(name)
            .label(name)
            .selected(ix == shown_ix)
            .tab_stop(ix == shown_ix)
            .track_focus(&focus[ix])
            .debug_selector(move || format!("switch-{name}"))
    });
    let (row_clicked, row_typed) = (row.clone(), row.clone());
    let names_typed = names.clone();
    h_flex()
        .id(key.clone())
        .debug_selector(|| "split-switch".into())
        .flex_none()
        .child(
            ButtonGroup::new(key)
                .small()
                .outline()
                .children(options)
                .on_click(move |picked: &Vec<usize>, _, cx| {
                    if let Some(&(part, _)) = picked.first().and_then(|&ix| names.get(ix)) {
                        show_part(row_clicked.clone(), part, cx);
                    }
                }),
        )
        .on_key_down(move |event, window, cx| {
            let next_ix = match event.keystroke.key.as_str() {
                "left" => shown_ix.saturating_sub(1),
                "right" => (shown_ix + 1).min(names_typed.len() - 1),
                _ => return,
            };
            focus[next_ix].focus(window, cx);
            show_part(row_typed.clone(), names_typed[next_ix].0, cx);
            cx.stop_propagation();
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// What one handle needs to know to resize its panel.
#[derive(Debug, Clone, Copy)]
struct Resize {
    panel: SidePanel,
    side: Side,
    limits: Limits,
    /// The width the player chose, which a small window may not have room for.
    wanted: f32,
    shown: f32,
    /// The most there is room for now.
    room: f32,
    /// The other side panel, if the window is too small for its width.
    squeezed_other: Option<(SidePanel, f32)>,
}

impl Resize {
    fn set_shown_width(self, width: f32, window: &mut Window, cx: &mut App) {
        let widest = self.room.min(self.limits.max).max(self.limits.min);
        let width = width.clamp(self.limits.min, widest);
        // Pushing against the end of a small window keeps the chosen width.
        if width == self.shown && self.wanted != self.shown {
            return;
        }
        // The other panel stays as it looks, instead of taking the room freed.
        if let Some((other, shown)) = self.squeezed_other {
            set_width(other, Some(shown), window, cx);
        }
        set_width(self.panel, Some(width), window, cx);
    }

    fn reset(self, window: &mut Window, cx: &mut App) {
        set_width(self.panel, None, window, cx);
    }

    /// The arrows move the handle, whichever side its panel is on.
    fn key_down(self, key: &str, window: &mut Window, cx: &mut App) {
        let wider_by = match self.side {
            Side::Left => KEY_STEP,
            Side::Right => -KEY_STEP,
        };
        match key {
            "left" => self.set_shown_width(self.shown - wider_by, window, cx),
            "right" => self.set_shown_width(self.shown + wider_by, window, cx),
            "home" => self.set_shown_width(self.limits.min, window, cx),
            "end" => self.set_shown_width(self.limits.max, window, cx),
            "enter" => self.reset(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// The handle being dragged, and in which row, so other rows ignore it.
struct DraggedHandle {
    row: ElementId,
    panel: SidePanel,
}

/// Nothing follows the pointer: the panel itself does.
pub(super) struct NoPreview;

impl Render for NoPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

struct HandleState {
    focus: FocusHandle,
    hovered: bool,
    pressed: bool,
}

/// Changes how a handle looks and draws it again.
fn change(state: &Entity<HandleState>, cx: &mut App, to: impl FnOnce(&mut HandleState)) {
    state.update(cx, |state, cx| {
        to(state);
        cx.notify();
    });
}

/// The gap next to a panel, which resizes it.
fn handle(row: &ElementId, resize: Resize, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let key = SharedString::from(format!("{row}-handle-{}", resize.panel.key()));
    let state = window.use_keyed_state(key.clone(), cx, |_, cx| HandleState {
        focus: cx.focus_handle().tab_stop(true),
        hovered: false,
        pressed: false,
    });
    let HandleState {
        ref focus,
        hovered,
        pressed,
    } = *state.read(cx);
    let focus = focus.clone();
    let keyboard_focus = focus.is_focused(window) && window.last_input_was_keyboard();
    let lit = hovered || pressed || keyboard_focus;
    let theme = cx.theme();
    let grip = div()
        .h(px(28.))
        .rounded_full()
        .w(px(if lit { 3. } else { 2. }))
        .bg(if lit { theme.ring } else { theme.input });
    let dragged = DraggedHandle {
        row: row.clone(),
        panel: resize.panel,
    };
    let selector = match resize.side {
        Side::Left => "split-handle-left",
        Side::Right => "split-handle-right",
    };
    let (on_press, on_release, on_release_outside) = (state.clone(), state.clone(), state.clone());
    h_flex()
        .id(key)
        .debug_selector(|| selector.into())
        .track_focus(&focus)
        .role(Role::Splitter)
        .aria_label(format!("Resize {}", resize.panel.label()))
        .aria_orientation(accesskit::Orientation::Vertical)
        .aria_numeric_value(f64::from(resize.shown))
        .aria_min_numeric_value(f64::from(resize.limits.min))
        .aria_max_numeric_value(f64::from(resize.limits.max))
        .flex_none()
        .w(px(GAP))
        .h_full()
        .justify_center()
        .cursor_col_resize()
        .child(grip)
        .on_hover(move |&over, _, cx| change(&state, cx, |state| state.hovered = over))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            // A click leaves the keyboard where it is, so typing still searches.
            window.prevent_default();
            change(&on_press, cx, |state| state.pressed = true);
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            change(&on_release, cx, |state| state.pressed = false)
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            change(&on_release_outside, cx, |state| state.pressed = false)
        })
        .on_drag(dragged, |_, _, _, cx| cx.new(|_| NoPreview))
        .on_click(move |event, window, cx| {
            if event.click_count() == 2 {
                resize.reset(window, cx);
            }
        })
        .on_key_down(move |event, window, cx| resize.key_down(&event.keystroke.key, window, cx))
}

/// What the parts of a screen's row are.
pub struct RowSpec {
    pub id: &'static str,
    /// The panels and their names on the switch of a small window.
    pub left: Option<(SidePanel, &'static str)>,
    pub main: MainPart,
    pub right: Option<(SidePanel, &'static str)>,
}

pub struct MainPart {
    pub name: &'static str,
    /// It never gets narrower than this for the sake of the panels.
    pub min_width: f32,
}

/// A main part with up to one panel on each side. It fills its parent, which
/// is as wide as the window less [`SCREEN_PADDING`] on both sides.
#[derive(IntoElement)]
pub struct Row {
    spec: &'static RowSpec,
    id: ElementId,
    left: Option<(SidePanel, &'static str, AnyElement)>,
    main: Option<(f32, &'static str, AnyElement)>,
    right: Option<(SidePanel, &'static str, AnyElement)>,
}

/// Lays out a row. Each part the spec has needs its content.
pub fn row(spec: &'static RowSpec) -> Row {
    Row {
        spec,
        id: spec.id.into(),
        left: None,
        main: None,
        right: None,
    }
}

impl Row {
    pub fn left(mut self, content: impl IntoElement) -> Self {
        let panel = self.spec.left;
        self.left = panel.map(|(panel, name)| (panel, name, content.into_any_element()));
        self
    }

    pub fn right(mut self, content: impl IntoElement) -> Self {
        let panel = self.spec.right;
        self.right = panel.map(|(panel, name)| (panel, name, content.into_any_element()));
        self
    }

    pub fn main(mut self, content: impl IntoElement) -> Self {
        let MainPart { name, min_width } = self.spec.main;
        self.main = Some((min_width, name, content.into_any_element()));
        self
    }

    fn main_min(&self) -> f32 {
        self.main.as_ref().map_or(0.0, |(min_width, ..)| *min_width)
    }

    /// Moves the parts that don't fit side by side under a switch, so that
    /// only real columns are left.
    fn arrange(&mut self, window: &mut Window, cx: &mut App) {
        let left_min = self.left.as_ref().map(|(panel, ..)| panel.min_width());
        let right_min = self.right.as_ref().map(|(panel, ..)| panel.min_width());
        let main_min = self.main_min();
        let layout = layout_for(row_width(window), main_min, left_min, right_min);
        if layout == Layout::SideBySide {
            return;
        }

        let mut parts = Vec::new();
        if layout == Layout::OneAtATime {
            if let Some((_, name, content)) = self.left.take() {
                parts.push((Part::Left, name, content));
            }
        }
        if let Some((_, name, content)) = self.main.take() {
            parts.push((Part::Main, name, content));
        }
        if let Some((_, name, content)) = self.right.take() {
            parts.push((Part::Right, name, content));
        }
        // The switched parts take the main column.
        let content = render_switched_parts(&self.id, parts, window, cx).into_any_element();
        self.main = Some((main_min, "", content));
    }

    /// How each panel is shown and resized, the left one first.
    fn resizes(&self, window: &Window, cx: &mut App) -> Vec<Resize> {
        let mut panels = Vec::new();
        if let Some((panel, ..)) = &self.left {
            panels.push((*panel, Side::Left));
        }
        if let Some((panel, ..)) = &self.right {
            panels.push((*panel, Side::Right));
        }
        let main_min = self.main_min();
        let gaps = GAP * panels.len() as f32;
        let available = f32::from(window.viewport_size().width) - 2.0 * SCREEN_PADDING - gaps;

        let mut wanted = Vec::new();
        let mut limits = Vec::new();
        for (panel, _) in &panels {
            let panel_limits = panel.limits(available);
            wanted.push(wanted_width(*panel, panel_limits, cx));
            limits.push(panel_limits);
        }
        let shown = fit(&wanted, &limits, main_min, available);
        let total_shown: f32 = shown.iter().sum();

        let mut resizes = Vec::new();
        for (ix, &(panel, side)) in panels.iter().enumerate() {
            let squeezed_other = (0..panels.len())
                .find(|&other| other != ix && shown[other] != wanted[other])
                .map(|other| (panels[other].0, shown[other]));
            resizes.push(Resize {
                panel,
                side,
                limits: limits[ix],
                wanted: wanted[ix],
                shown: shown[ix],
                room: available - main_min - (total_shown - shown[ix]),
                squeezed_other,
            });
        }
        resizes
    }
}

impl RenderOnce for Row {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.arrange(window, cx);
        let resizes = self.resizes(window, cx);
        let resize_of = |side| resizes.iter().copied().find(|resize| resize.side == side);
        let (left_resize, right_resize) = (resize_of(Side::Left), resize_of(Side::Right));
        let left_handle = left_resize.map(|resize| handle(&self.id, resize, window, cx));
        let right_handle = right_resize.map(|resize| handle(&self.id, resize, window, cx));
        let side_panel = |resize: Resize, content: AnyElement, selector: &'static str| {
            v_flex()
                .debug_selector(|| selector.into())
                .flex_none()
                .w(px(resize.shown))
                .h_full()
                .child(content)
        };
        let id = self.id.clone();

        h_flex()
            .id(self.id)
            .size_full()
            .when_some(
                left_resize.zip(self.left),
                |row, (resize, (_, _, content))| {
                    row.child(side_panel(resize, content, "split-left"))
                },
            )
            .children(left_handle)
            .when_some(self.main, |row, (_, _, content)| {
                row.child(
                    v_flex()
                        .debug_selector(|| "split-main".into())
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(content),
                )
            })
            .children(right_handle)
            .when_some(
                right_resize.zip(self.right),
                |row, (resize, (_, _, content))| {
                    row.child(side_panel(resize, content, "split-right"))
                },
            )
            .on_drag_move::<DraggedHandle>(move |event, window, cx| {
                let dragged = event.drag(cx);
                if dragged.row != id {
                    return;
                }
                let panel = dragged.panel;
                let Some(resize) = resizes.iter().find(|resize| resize.panel == panel) else {
                    return;
                };
                // The middle of the handle follows the pointer.
                let pointer = event.event.position.x;
                let from_edge = match resize.side {
                    Side::Left => pointer - event.bounds.left(),
                    Side::Right => event.bounds.right() - pointer,
                };
                resize.set_shown_width(f32::from(from_edge) - GAP / 2.0, window, cx);
            })
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use gpui_kit::base::Root;
    use gpui_kit::{
        div, point, px, size, AppContext, Context, InteractiveElement, IntoElement, Modifiers,
        MouseButton, MouseDownEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, Styled,
        TestAppContext, VisualTestContext, Window,
    };

    use super::{
        fit, init, layout_for, row, show, Layout, Limits, MainPart, Part, RowSpec, SidePanel,
        SCREEN_PADDING,
    };
    use crate::settings::Settings;

    const MAIN_MIN: f32 = 480.0;

    const TEST_ROW: RowSpec = RowSpec {
        id: "test",
        left: Some((SidePanel::Collections, "Collections")),
        main: MainPart {
            name: "Beatmaps",
            min_width: MAIN_MIN,
        },
        right: Some((SidePanel::BeatmapDetails, "Details")),
    };

    fn two_panels() -> [Limits; 2] {
        [SidePanel::Collections, SidePanel::BeatmapDetails].map(|panel| panel.limits(1700.0))
    }

    #[test]
    fn panels_keep_their_widths_when_there_is_room() {
        let widths = fit(&[248.0, 304.0], &two_panels(), MAIN_MIN, 1700.0);
        assert_eq!(widths, [248.0, 304.0]);
    }

    #[test]
    fn panels_shrink_in_proportion_to_what_they_have_to_spare() {
        let widths = fit(&[420.0, 480.0], &two_panels(), MAIN_MIN, 1048.0);
        let (left, right) = (widths[0], widths[1]);
        assert!((left + right - 568.0).abs() < 0.01, "{widths:?}");
        assert!(left >= 200.0 && right >= 260.0, "{widths:?}");
        let (left_share, right_share) = ((420.0 - left) / 220.0, (480.0 - right) / 220.0);
        assert!((left_share - right_share).abs() < 0.01, "{widths:?}");
    }

    #[test]
    fn nonsense_widths_come_back_inside_the_limits() {
        let fitted = |wanted: f32| fit(&[wanted], &two_panels()[..1], MAIN_MIN, 1700.0)[0];
        assert_eq!(fitted(f32::NAN), 248.0);
        assert_eq!(fitted(-5.0), 200.0);
        assert_eq!(fitted(99999.0), 420.0);
    }

    /// Both panels around a main part, padded like a screen in the app.
    struct Screen;

    impl Render for Screen {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let content =
                |name: &'static str| div().size_full().debug_selector(move || name.into());
            div().size_full().px(px(SCREEN_PADDING)).child(
                row(&TEST_ROW)
                    .left(content("in-left"))
                    .main(content("in-main"))
                    .right(content("in-right")),
            )
        }
    }

    /// The screen in a window this wide, with widths kept in `file`.
    fn shown<'a>(file: &Path, width: f32, cx: &'a mut TestAppContext) -> &'a mut VisualTestContext {
        cx.update(gpui_kit::init);
        cx.update(|cx| init(file.to_path_buf(), cx));
        // Under a Root, as in the app: it is what moves the focus on Tab.
        let (_, cx) = cx.add_window_view(|window, cx| {
            let screen = cx.new(|_| Screen);
            Root::new(screen, window, cx)
        });
        cx.update(|window, _| window.activate_window());
        resize(width, cx);
        cx
    }

    fn resize(width: f32, cx: &mut VisualTestContext) {
        cx.simulate_resize(size(px(width), px(700.)));
        cx.run_until_parked();
    }

    /// Which of the parts of the test screen are painted.
    fn painted(cx: &mut VisualTestContext) -> Vec<&'static str> {
        ["in-left", "in-main", "in-right"]
            .into_iter()
            .filter(|part| cx.debug_bounds(part).is_some())
            .collect()
    }

    fn click(part: &'static str, cx: &mut VisualTestContext) {
        let at = center_of(part, cx);
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
    }

    fn settings_with(widths: &[(&str, f32)]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let settings = Settings {
            osu_dir: Some(PathBuf::from("/games/osu!")),
            panel_widths: widths
                .iter()
                .map(|(panel, width)| (panel.to_string(), *width))
                .collect(),
        };
        settings.save_to(&file).unwrap();
        (dir, file)
    }

    fn width_of(part: &'static str, cx: &mut VisualTestContext) -> f32 {
        f32::from(cx.debug_bounds(part).unwrap().size.width)
    }

    fn center_of(part: &'static str, cx: &mut VisualTestContext) -> Point<Pixels> {
        cx.debug_bounds(part).unwrap().center()
    }

    fn drag(handle: &'static str, by: f32, cx: &mut VisualTestContext) {
        let from = center_of(handle, cx);
        let to = point(from.x + px(by), from.y);
        let none = Modifiers::default();
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        // The first move only starts the drag.
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.simulate_mouse_up(to, MouseButton::Left, none);
        cx.run_until_parked();
    }

    fn wait_for_the_save(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn dragging_resizes_and_saves(cx: &mut TestAppContext) {
        let (_dir, file) = settings_with(&[]);
        let cx = shown(&file, 1700.0, cx);
        assert_eq!(width_of("split-left", cx), 248.0);
        drag("split-handle-left", 60.0, cx);
        assert_eq!(width_of("split-left", cx), 308.0);
        wait_for_the_save(cx);
        let saved = Settings::load_from(&file);
        assert_eq!(saved.panel_widths.get("collections"), Some(&308.0));
        assert_eq!(saved.osu_dir, Some(PathBuf::from("/games/osu!")));
    }

    #[gpui_kit::test]
    fn keyboard_resizes(cx: &mut TestAppContext) {
        let (_dir, file) = settings_with(&[]);
        let cx = shown(&file, 1700.0, cx);
        cx.simulate_keystrokes("tab right");
        assert_eq!(width_of("split-left", cx), 264.0);
        cx.simulate_keystrokes("left left");
        assert_eq!(width_of("split-left", cx), 232.0);
        cx.simulate_keystrokes("home");
        assert_eq!(width_of("split-left", cx), 200.0);
        cx.simulate_keystrokes("end");
        assert_eq!(width_of("split-left", cx), 420.0);
        cx.simulate_keystrokes("enter");
        assert_eq!(width_of("split-left", cx), 248.0);
        // The arrows move the handle, so Left widens the panel on the right.
        cx.simulate_keystrokes("tab left");
        assert_eq!(width_of("split-right", cx), 320.0);
    }

    #[gpui_kit::test]
    fn double_click_brings_the_default_back(cx: &mut TestAppContext) {
        let (_dir, file) = settings_with(&[("collections", 380.0)]);
        let cx = shown(&file, 1700.0, cx);
        assert_eq!(width_of("split-left", cx), 380.0);
        let position = center_of("split-handle-left", cx);
        cx.simulate_event(MouseDownEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
        });
        cx.run_until_parked();
        assert_eq!(width_of("split-left", cx), 248.0);
        wait_for_the_save(cx);
        assert!(Settings::load_from(&file).panel_widths.is_empty());
    }

    #[gpui_kit::test]
    fn the_main_part_keeps_its_minimum(cx: &mut TestAppContext) {
        let (_dir, file) = settings_with(&[]);
        let cx = shown(&file, 1200.0, cx);
        drag("split-handle-left", 900.0, cx);
        assert_eq!(width_of("split-main", cx), MAIN_MIN);
        assert_eq!(width_of("split-right", cx), 304.0);
    }

    #[gpui_kit::test]
    fn dragging_in_a_small_window_leaves_the_other_panel_alone(cx: &mut TestAppContext) {
        let (_dir, file) = settings_with(&[("collections", 420.0), ("beatmap-details", 480.0)]);
        let cx = shown(&file, 1080.0, cx);
        assert_eq!(width_of("split-main", cx), MAIN_MIN);
        let right = width_of("split-right", cx);
        // Pushing against the limit changes nothing, so the saved width stays.
        drag("split-handle-left", 50.0, cx);
        wait_for_the_save(cx);
        assert_eq!(
            Settings::load_from(&file).panel_widths["collections"],
            420.0
        );
        drag("split-handle-left", -30.0, cx);
        assert_eq!(width_of("split-right", cx), right);
    }

    #[gpui_kit::test]
    fn the_mouse_leaves_the_keyboard_where_it_was(cx: &mut TestAppContext) {
        let (_dir, file) = settings_with(&[]);
        let cx = shown(&file, 1700.0, cx);
        drag("split-handle-left", 60.0, cx);
        cx.simulate_keystrokes("right");
        assert_eq!(width_of("split-left", cx), 308.0);
    }

    #[test]
    fn the_layout_follows_the_room() {
        let collections = |row_width| layout_for(row_width, 480.0, Some(200.0), Some(260.0));
        // 200 + 8 + 480 + 8 + 260
        assert_eq!(collections(956.0), Layout::SideBySide);
        assert_eq!(collections(955.0), Layout::DetailsSwitched);
        assert_eq!(collections(688.0), Layout::DetailsSwitched);
        assert_eq!(collections(687.0), Layout::OneAtATime);
        // Without a right panel there are no details to put on a switch.
        let trainer = |row_width| layout_for(row_width, 440.0, Some(320.0), None);
        assert_eq!(trainer(768.0), Layout::SideBySide);
        assert_eq!(trainer(767.0), Layout::OneAtATime);
    }

    #[gpui_kit::test]
    fn a_window_of_900_puts_the_details_on_a_switch(cx: &mut TestAppContext) {
        let (_dir, file) = settings_with(&[]);
        let cx = shown(&file, 900.0, cx);
        assert_eq!(painted(cx), ["in-left", "in-main"]);
        assert!(cx.debug_bounds("split-handle-left").is_some());
        assert!(cx.debug_bounds("split-handle-right").is_none());
        click("switch-Details", cx);
        assert_eq!(painted(cx), ["in-left", "in-right"]);
        // Growing back shows everything.
        resize(1080.0, cx);
        assert_eq!(painted(cx), ["in-left", "in-main", "in-right"]);
        assert!(cx.debug_bounds("switch-Details").is_none());
        // The choice is still there when the window shrinks again.
        resize(760.0, cx);
        assert_eq!(painted(cx), ["in-left", "in-right"]);
    }

    #[gpui_kit::test]
    fn a_window_of_640_shows_one_part_at_a_time(cx: &mut TestAppContext) {
        let (_dir, file) = settings_with(&[]);
        let cx = shown(&file, 640.0, cx);
        assert_eq!(painted(cx), ["in-left"]);
        assert!(cx.debug_bounds("split-handle-left").is_none());
        let full = 640.0 - 2.0 * SCREEN_PADDING;
        assert_eq!(width_of("in-left", cx), full);
        click("switch-Beatmaps", cx);
        assert_eq!(painted(cx), ["in-main"]);
        cx.update(|_, cx| show(&TEST_ROW, Part::Right, cx));
        cx.run_until_parked();
        assert_eq!(painted(cx), ["in-right"]);
        // The switch is 8px above the part, at the left.
        let switch = cx.debug_bounds("split-switch").unwrap();
        let part = cx.debug_bounds("in-right").unwrap();
        assert_eq!(part.top() - switch.bottom(), px(8.));
        assert_eq!(switch.left(), part.left());
    }

    #[gpui_kit::test]
    fn the_switch_works_with_the_keyboard(cx: &mut TestAppContext) {
        let (_dir, file) = settings_with(&[]);
        let cx = shown(&file, 640.0, cx);
        cx.simulate_keystrokes("tab right");
        assert_eq!(painted(cx), ["in-main"]);
        // The focus went along, and the ends stop.
        cx.simulate_keystrokes("right right");
        assert_eq!(painted(cx), ["in-right"]);
        cx.simulate_keystrokes("left");
        assert_eq!(painted(cx), ["in-main"]);
    }
}
