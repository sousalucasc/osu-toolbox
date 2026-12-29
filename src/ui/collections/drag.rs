//! Merging collections by dragging one onto another: what is being carried,
//! how the rows look meanwhile and the copy under the pointer.

use std::time::Duration;

use gpui_kit::component::{h_flex, ActiveTheme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::CollectionsView;
use crate::osu::collection_db::merge_into;
use crate::ui::count;
use crate::ui::motion::{self, Tween};

/// How far the pointer goes before a press stops being a click.
const DRAGS_AFTER: f64 = 4.;
const ROW_HEIGHT: f32 = 34.;
/// Between a row and the sides of the list around it.
const ROW_INSET: f32 = 12.;

const LIFT: Duration = Duration::from_millis(150);
const DROP: Duration = Duration::from_millis(200);
const PUT_BACK: Duration = Duration::from_millis(150);
/// Every fade when the system asks for no animations.
const REDUCED_FADE: Duration = Duration::from_millis(100);

const LIFTED_SCALE: f32 = 1.03;
const INSIDE_SCALE: f32 = 0.9;
const INSIDE_OPACITY: f32 = 0.8;
const GONE_SCALE: f32 = 0.6;
/// How much of a row's opacity is taken away while it is carried.
const LIFTED_ROW_FADE: f32 = 0.6;
const CARD_SHADOW_OPACITY: f32 = 0.45;
/// The size of the total on the copy, next to the name.
const CARD_TOTAL_TEXT_SCALE: f32 = 0.85;

/// The drag of collections; the view knows which ones.
struct DraggedCollections;

/// Where a drag of collections stands.
pub(super) struct Drag {
    /// The collection the button went down on, and where.
    pressed: Option<(usize, Point<Pixels>)>,
    /// The collection pressed, once the pointer has gone far enough.
    ready_to_drag: Option<usize>,
    carried: Option<Carried>,
    /// The collection a drop would merge into.
    over: Option<usize>,
    /// The rows that look lifted off, also while they come back.
    lifted: Vec<usize>,
    dim: Tween,
    /// The copy on its way out, after it was let go.
    leaving: Option<Leaving>,
}

impl Default for Drag {
    fn default() -> Self {
        Self {
            pressed: None,
            ready_to_drag: None,
            carried: None,
            over: None,
            lifted: Vec::new(),
            dim: Tween::at(0.0),
            leaving: None,
        }
    }
}

struct Carried {
    grabbed_row: usize,
    /// The collections that go wherever it goes.
    sources: Vec<usize>,
    card: Card,
    /// Where in the row the pointer holds it.
    held_at: Point<Pixels>,
}

/// What the copy under the pointer shows.
#[derive(Clone)]
struct Card {
    name: SharedString,
    total: SharedString,
    width: Pixels,
}

struct Leaving {
    card: Card,
    origin: Point<Pixels>,
    ending: Ending,
    progress: Tween,
}

#[derive(Clone, Copy)]
enum Ending {
    Dropped,
    PutBack,
}

impl CollectionsView {
    /// Adds what a collection row needs to be dragged and dropped on.
    pub(super) fn draggable_collection(
        &self,
        row: Stateful<Div>,
        ix: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let (accent, muted, radius) = (theme.primary, theme.muted_foreground, theme.radius);
        let view = cx.entity();
        let drag = &self.drag;
        let dim = if drag.lifted.contains(&ix) {
            drag.dim.animate(window)
        } else {
            0.0
        };
        let is_target = drag.over == Some(ix);
        row.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, _| {
                this.drag.pressed = Some((ix, event.position));
            }),
        )
        // GPUI starts a drag after 2px, so it only hears of one past ours.
        .when(drag.ready_to_drag == Some(ix), |row| {
            row.on_drag(DraggedCollections, move |_, held_at, _, cx| {
                view.update(cx, |this, cx| this.start_carrying(ix, held_at, cx))
            })
        })
        .on_drag_move(cx.listener(
            move |this, event: &DragMoveEvent<DraggedCollections>, _, cx| {
                this.update_drop_target(
                    ix,
                    is_over_middle_of_row(event.bounds, event.event.position),
                    cx,
                )
            },
        ))
        .on_drop(
            cx.listener(move |this, _: &DraggedCollections, window, cx| {
                this.drop_on(ix, window, cx)
            }),
        )
        // GPUI has no grayscale for text, so the muted color stands in.
        .when(dim > 0.0, |row| {
            row.opacity(1.0 - LIFTED_ROW_FADE * dim).text_color(muted)
        })
        // Only an outline: a row that grew would push the others.
        .when(is_target, |row| {
            row.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .border_2()
                    .border_color(accent),
            )
        })
    }

    pub(super) fn forget_press(&mut self, cx: &mut Context<Self>) {
        self.drag.pressed = None;
        if self.drag.ready_to_drag.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn allow_drag_after_threshold(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((ix, at)) = self.drag.pressed else {
            return;
        };
        let held = event.pressed_button == Some(MouseButton::Left);
        if !held || self.drag.ready_to_drag == Some(ix) {
            return;
        }
        if (event.position - at).magnitude() >= DRAGS_AFTER {
            self.drag.ready_to_drag = Some(ix);
            cx.notify();
        }
    }

    /// Picks up the collection at `ix`, or every chosen one if it is one of
    /// them, and returns the copy that follows the pointer.
    fn start_carrying(
        &mut self,
        ix: usize,
        held_at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Entity<CollectionCopy> {
        let sources = if self.chosen.contains(&ix) {
            self.chosen.clone()
        } else {
            vec![ix]
        };
        let (name, total) = self.row_text(Some(ix), cx);
        let list_width = self.list_scroll.0.borrow().base_handle.bounds().size.width;
        let card = Card {
            name: name.into(),
            total: total.into(),
            width: list_width - px(ROW_INSET),
        };
        self.drag.pressed = None;
        self.drag.ready_to_drag = None;
        self.drag.leaving = None;
        self.drag.lifted = sources.clone();
        self.drag.dim = Tween::between(0.0, 1.0, motion::FAST);
        self.drag.carried = Some(Carried {
            grabbed_row: ix,
            sources,
            card: card.clone(),
            held_at,
        });
        cx.notify();
        let view = cx.entity();
        let lift = if motion::reduced() {
            REDUCED_FADE
        } else {
            LIFT
        };
        cx.new(|_| CollectionCopy {
            view,
            card,
            lift: Tween::fade(lift),
            inside: Tween::at(0.0),
        })
    }

    /// Lights the row at `ix` up, or lets it go, as the pointer moves.
    fn update_drop_target(&mut self, ix: usize, onto: bool, cx: &mut Context<Self>) {
        let Some(carried) = &self.drag.carried else {
            return;
        };
        if onto && ix != carried.grabbed_row {
            if self.drag.over != Some(ix) {
                self.drag.over = Some(ix);
                cx.notify();
            }
        } else if self.drag.over == Some(ix) {
            self.drag.over = None;
            cx.notify();
        }
    }

    fn drop_on(&mut self, target: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.over != Some(target) {
            return;
        }
        let Some(mut sources) = self.end_drag(Ending::Dropped, window) else {
            return;
        };
        sources.retain(|ix| *ix != target);
        self.merge_dragged(sources, target, cx);
    }

    /// GPUI says nothing when a drag ends without a drop, so each frame looks.
    pub(super) fn put_back_if_drag_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.carried.is_some() && !cx.has_active_drag() {
            self.end_drag(Ending::PutBack, window);
        }
    }

    /// Ends the drag and returns the collections that were carried.
    fn end_drag(&mut self, ending: Ending, window: &mut Window) -> Option<Vec<usize>> {
        let carried = self.drag.carried.take()?;
        self.drag.over = None;
        match ending {
            // The rows are about to change places.
            Ending::Dropped => self.drag.lifted.clear(),
            Ending::PutBack => self.drag.dim.go(0.0, motion::FAST),
        }
        let duration = match ending {
            _ if motion::reduced() => REDUCED_FADE,
            Ending::Dropped => DROP,
            Ending::PutBack => PUT_BACK,
        };
        self.drag.leaving = Some(Leaving {
            card: carried.card,
            origin: window.mouse_position() - carried.held_at,
            ending,
            progress: Tween::fade(duration),
        });
        Some(carried.sources)
    }

    /// The rows are no longer the ones that were picked up.
    pub(super) fn forget_drag(&mut self) {
        self.drag.pressed = None;
        self.drag.ready_to_drag = None;
        self.drag.carried = None;
        self.drag.over = None;
        self.drag.lifted.clear();
    }

    fn merge_dragged(&mut self, sources: Vec<usize>, target: usize, cx: &mut Context<Self>) {
        let mut merged_at = target;
        let saved = self.store.update(cx, |store, cx| {
            let collections = store.library.collections();
            let what = match sources[..] {
                [ix] => format!("\"{}\"", collections[ix].name),
                _ => count(sources.len(), "collection", "collections"),
            };
            let done = format!("Merged {what} into \"{}\".", collections[target].name);
            store.edit_collections(done, |c| merged_at = merge_into(c, &sources, target), cx)
        });
        if saved {
            self.choose(Some(merged_at), false, cx);
            // Row 0 is "All beatmaps".
            self.list_scroll
                .scroll_to_item(merged_at + 1, ScrollStrategy::Nearest);
        }
    }

    pub(super) fn render_leaving_copy(&mut self, window: &Window, cx: &App) -> Option<AnyElement> {
        let leaving = self.drag.leaving.as_ref()?;
        if !leaving.progress.is_moving() {
            self.drag.leaving = None;
            return None;
        }
        let done = leaving.progress.animate(window);
        let (scale, opacity) = match leaving.ending {
            _ if motion::reduced() => (1.0, 1.0 - done),
            Ending::Dropped => (
                lerp(INSIDE_SCALE, GONE_SCALE, done),
                lerp(INSIDE_OPACITY, 0.0, done),
            ),
            Ending::PutBack => (LIFTED_SCALE, 1.0 - done),
        };
        let copy = card_element(&leaving.card, scale, opacity, cx);
        Some(deferred(anchored().position(leaving.origin).child(copy)).into_any_element())
    }
}

/// The lifted copy of a row that follows the pointer.
struct CollectionCopy {
    view: Entity<CollectionsView>,
    card: Card,
    lift: Tween,
    /// From 0 to 1 as it gets ready to go inside another.
    inside: Tween,
}

impl Render for CollectionCopy {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let over_a_target = self.view.read(cx).drag.over.is_some();
        self.inside.go(if over_a_target { 1.0 } else { 0.0 }, LIFT);
        let (lift, inside) = (self.lift.animate(window), self.inside.animate(window));
        let (scale, opacity) = if motion::reduced() {
            (1.0, lift * lerp(1.0, INSIDE_OPACITY, inside))
        } else {
            let lifted = lerp(1.0, LIFTED_SCALE, lift);
            (
                lerp(lifted, INSIDE_SCALE, inside),
                lerp(1.0, INSIDE_OPACITY, inside),
            )
        };
        card_element(&self.card, scale, opacity, cx)
    }
}

/// A row on its own, scaled around its middle. GPUI can neither scale nor
/// rotate a box: the sizes are multiplied, and there is no tilt.
fn card_element(card: &Card, scale: f32, opacity: f32, cx: &App) -> Div {
    let theme = cx.theme();
    let width = card.width * scale;
    let height = px(ROW_HEIGHT * scale);
    let text = theme.font_size * scale;
    let shadow = BoxShadow {
        color: black().opacity(CARD_SHADOW_OPACITY),
        offset: point(px(0.), px(12.)),
        blur_radius: px(28.),
        spread_radius: px(0.),
        inset: false,
    };
    div().child(
        h_flex()
            .relative()
            .left((card.width - width) / 2.0)
            .top((px(ROW_HEIGHT) - height) / 2.0)
            .w(width)
            .h(height)
            .px_3()
            .gap_2()
            .rounded(theme.radius)
            .bg(theme.list_active)
            .shadow(vec![shadow])
            .opacity(opacity)
            .font_family(theme.font_family.clone())
            .text_color(theme.foreground)
            .text_size(text)
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().flex_1().min_w_0().truncate().child(card.name.clone()))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(text * CARD_TOTAL_TEXT_SCALE)
                    .font_weight(FontWeight::NORMAL)
                    .text_color(theme.muted_foreground)
                    .child(card.total.clone()),
            ),
    )
}

fn lerp(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

/// Whether the pointer is in the middle half of a row. The top and bottom
/// quarters are dead, so a row brushed on the way doesn't light up.
fn is_over_middle_of_row(row: Bounds<Pixels>, pointer: Point<Pixels>) -> bool {
    let quarter = row.size.height / 4.0;
    let across = pointer.x >= row.left() && pointer.x <= row.right();
    let in_the_middle = pointer.y >= row.top() + quarter && pointer.y <= row.bottom() - quarter;
    across && in_the_middle
}

/// Esc puts back what is being dragged. Returns whether something was.
pub fn cancel_on_escape(key: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
    key.key == "escape" && cx.stop_active_drag(window)
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::sync::Arc;

    use gpui_kit::base::Root;
    use gpui_kit::{
        point, px, size, AppContext, Bounds, Entity, Keystroke, Modifiers, MouseButton, Pixels,
        Point, TestAppContext, VisualTestContext,
    };

    use super::super::tests::Screen;
    use super::super::CollectionsView;
    use super::{cancel_on_escape, is_over_middle_of_row};
    use crate::osu::collection_db::Collection;
    use crate::osu::osu_db::Beatmap;
    use crate::store::tests::FakeOsu;
    use crate::store::{Library, Store};
    use crate::ui::art::Art;
    use crate::ui::split;

    /// The view with "aa" and "bb" installed and the collections "A", "B" and
    /// "C", which come in rows 1 to 3. Row 0 is "All beatmaps".
    fn view_with_three<'a>(
        osu: &FakeOsu,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<CollectionsView>,
        Entity<Store>,
        &'a mut VisualTestContext,
    ) {
        cx.update(gpui_kit::init);
        cx.update(|cx| split::init(osu.0.join("settings.json"), cx));
        let mut store = osu.store();
        let maps = ["aa", "bb"].map(|md5| Beatmap {
            md5: md5.into(),
            ..Default::default()
        });
        Arc::make_mut(&mut store.library).add_maps(maps.into());
        let store = cx.new(|_| store);
        store.update(cx, |store, cx| {
            let change = |c: &mut Vec<Collection>| {
                *c = vec![
                    collection("A", &["aa", "bb"]),
                    collection("B", &["bb", "cc"]),
                    collection("C", &["dd"]),
                ];
            };
            assert!(store.edit_collections("Added", change, cx));
        });
        let art = cx.new(|_| Art::default());
        let mut shown = None;
        let view_store = store.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let home = cx.focus_handle();
            let view = cx.new(|cx| CollectionsView::new(view_store, art, home, window, cx));
            shown = Some(view.clone());
            let screen = cx.new(|_| Screen(view));
            Root::new(screen, window, cx)
        });
        cx.update(|window, _| window.activate_window());
        cx.simulate_resize(size(px(1280.), px(700.)));
        let view = shown.unwrap();
        // The list reads the library when the choice changes.
        view.update(cx, |view, cx| view.choose(None, false, cx));
        cx.run_until_parked();
        (view, store, cx)
    }

    fn collection(name: &str, md5s: &[&str]) -> Collection {
        Collection {
            name: name.into(),
            beatmap_md5s: md5s.iter().map(|md5| (*md5).into()).collect(),
        }
    }

    fn center(part: &'static str, cx: &mut VisualTestContext) -> Point<Pixels> {
        cx.debug_bounds(part).unwrap().center()
    }

    /// Presses on `from` and carries it to `to`, without letting go.
    fn carry(from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
        let none = Modifiers::default();
        cx.simulate_mouse_down(from, MouseButton::Left, none);
        // Past what a click allows, then the move that starts the drag.
        for down in [6., 8.] {
            let nudged = point(from.x, from.y + px(down));
            cx.simulate_mouse_move(nudged, MouseButton::Left, none);
            cx.run_until_parked();
        }
        cx.simulate_mouse_move(to, MouseButton::Left, none);
        cx.run_until_parked();
    }

    fn let_go(at: Point<Pixels>, cx: &mut VisualTestContext) {
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
    }

    fn drag(from: &'static str, onto: &'static str, cx: &mut VisualTestContext) {
        let (from, onto) = (center(from, cx), center(onto, cx));
        carry(from, onto, cx);
        let_go(onto, cx);
    }

    fn click(part: &'static str, modifiers: Modifiers, cx: &mut VisualTestContext) {
        let at = center(part, cx);
        cx.simulate_click(at, modifiers);
        cx.run_until_parked();
    }

    fn chosen(view: &Entity<CollectionsView>, cx: &mut VisualTestContext) -> Vec<usize> {
        view.read_with(cx, |view, _| view.chosen.clone())
    }

    fn notice(store: &Entity<Store>, cx: &mut VisualTestContext) -> String {
        store.read_with(cx, |store, _| store.notice.as_ref().unwrap().text.clone())
    }

    fn saved_collections(osu: &FakeOsu) -> Vec<Collection> {
        let saved = osu.saved().into_iter();
        saved
            .map(|(name, beatmap_md5s)| Collection { name, beatmap_md5s })
            .collect()
    }

    #[test]
    fn only_the_middle_half_of_a_row_is_onto_it() {
        let row = Bounds::new(point(px(10.), px(100.)), size(px(200.), px(40.)));
        let at = |x: f32, y: f32| is_over_middle_of_row(row, point(px(x), px(y)));
        assert!(at(50., 110.));
        assert!(at(50., 120.));
        assert!(at(50., 130.));
        assert!(!at(50., 109.));
        assert!(!at(50., 131.));
        assert!(!at(5., 120.));
        assert!(!at(215., 120.));
    }

    #[gpui_kit::test]
    fn dropping_a_collection_on_another_merges_them(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("drag-merge");
        let (view, store, cx) = view_with_three(&osu, cx);
        let before = osu.saved();

        drag("collection-1", "collection-2", cx);

        let expected = [
            collection("B", &["bb", "cc", "aa"]),
            collection("C", &["dd"]),
        ];
        assert_eq!(saved_collections(&osu), expected);
        assert_eq!(notice(&store, cx), "Merged \"A\" into \"B\".");
        assert_eq!(chosen(&view, cx), [0]);

        store.update(cx, |store, cx| store.undo(cx));
        assert_eq!(osu.saved(), before);
    }

    #[gpui_kit::test]
    fn the_chosen_collections_are_merged_together(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("drag-merge-chosen");
        let (view, store, cx) = view_with_three(&osu, cx);
        for row in ["collection-1", "collection-2", "collection-3"] {
            click(row, Modifiers::control(), cx);
        }

        drag("collection-1", "collection-3", cx);

        let expected = [collection("C", &["dd", "aa", "bb", "cc"])];
        assert_eq!(saved_collections(&osu), expected);
        assert_eq!(notice(&store, cx), "Merged 2 collections into \"C\".");
        assert_eq!(chosen(&view, cx), [0]);
    }

    #[gpui_kit::test]
    fn all_beatmaps_is_neither_dragged_nor_a_target(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("drag-all-beatmaps");
        let (_, _, cx) = view_with_three(&osu, cx);
        let before = osu.saved();

        drag("collection-0", "collection-2", cx);
        drag("collection-1", "collection-0", cx);

        assert_eq!(osu.saved(), before);
    }

    #[gpui_kit::test]
    fn a_drop_near_the_edge_of_a_row_does_nothing(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("drag-edge");
        let (_, _, cx) = view_with_three(&osu, cx);
        let before = osu.saved();
        let from = center("collection-1", cx);
        let row = cx.debug_bounds("collection-3").unwrap();
        let edge = point(row.center().x, row.bottom() - px(3.));

        carry(from, edge, cx);
        let_go(edge, cx);

        assert_eq!(osu.saved(), before);
        assert!(!cx.update(|_, cx| cx.has_active_drag()));
    }

    #[gpui_kit::test]
    fn a_pointer_that_barely_moves_still_clicks(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("drag-barely");
        let (view, _, cx) = view_with_three(&osu, cx);
        click("collection-1", Modifiers::default(), cx);
        let from = center("collection-2", cx);
        let to = point(from.x + px(3.), from.y);
        let control = Modifiers::control();

        cx.simulate_mouse_down(from, MouseButton::Left, control);
        cx.simulate_mouse_move(to, MouseButton::Left, control);
        cx.simulate_mouse_move(to, MouseButton::Left, control);
        assert!(!cx.update(|_, cx| cx.has_active_drag()));
        cx.simulate_mouse_up(to, MouseButton::Left, control);
        cx.run_until_parked();

        assert_eq!(chosen(&view, cx), [0, 1]);
    }

    #[gpui_kit::test]
    fn escape_puts_the_collection_back(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("drag-escape");
        let (_, _, cx) = view_with_three(&osu, cx);
        let before = osu.saved();
        let (from, to) = (center("collection-1", cx), center("collection-2", cx));
        carry(from, to, cx);
        assert!(cx.update(|_, cx| cx.has_active_drag()));

        let escape = Keystroke::parse("escape").unwrap();
        assert!(cx.update(|window, cx| cancel_on_escape(&escape, window, cx)));
        cx.run_until_parked();
        let_go(to, cx);

        assert_eq!(osu.saved(), before);
        assert!(!cx.update(|window, cx| cancel_on_escape(&escape, window, cx)));
    }

    #[gpui_kit::test]
    fn a_drop_after_the_collections_changed_does_nothing(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("drag-changed");
        let (_, store, cx) = view_with_three(&osu, cx);
        let (from, to) = (center("collection-1", cx), center("collection-2", cx));
        carry(from, to, cx);

        store.update(cx, |store, cx| {
            let change = |c: &mut Vec<Collection>| c.push(collection("D", &[]));
            assert!(store.edit_collections("Added", change, cx));
        });
        cx.run_until_parked();
        let after_the_change = osu.saved();
        let_go(to, cx);

        assert_eq!(osu.saved(), after_the_change);
    }

    #[gpui_kit::test]
    fn a_row_keeps_its_place_and_size_while_it_is_the_target(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("drag-target-bounds");
        let (view, _, cx) = view_with_three(&osu, cx);
        let rows = ["collection-1", "collection-2", "collection-3"];
        let bounds = |cx: &mut VisualTestContext| rows.map(|row| cx.debug_bounds(row).unwrap());
        let before = bounds(cx);
        let target = center("collection-2", cx);

        carry(center("collection-1", cx), target, cx);
        // Long enough for any animation of the row to be over.
        std::thread::sleep(std::time::Duration::from_millis(300));
        cx.simulate_mouse_move(target, MouseButton::Left, Modifiers::default());
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        assert_eq!(view.read_with(cx, |view, _| view.drag.over), Some(1));
        assert_eq!(bounds(cx), before);
    }

    #[gpui_kit::test]
    fn beatmaps_dragged_onto_a_collection_are_still_added(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("drag-beatmaps");
        let (_, store, cx) = view_with_three(&osu, cx);
        let library: Arc<Library> = store.read_with(cx, |store, _| store.library.clone());

        drag("map-aa", "collection-3", cx);

        assert_eq!(library.collections().len(), 3);
        let expected = [
            collection("A", &["aa", "bb"]),
            collection("B", &["bb", "cc"]),
            collection("C", &["dd", "aa"]),
        ];
        assert_eq!(saved_collections(&osu), expected);
    }
}
