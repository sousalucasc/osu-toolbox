//! The list of beatmaps, with search, sorting and selection. Used wherever
//! the player picks beatmaps.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::art::{Art, Size};
use super::motion::{self, Tween};
use super::{count, duration, empty, icon, number, panel, star_pill};
use crate::filter::Filter;
use crate::osu::collection_db::{combine, Combine};
use crate::osu::osu_db::Beatmap;
use crate::store::{Library, Store, StoreEvent};

const ROW_HEIGHT: f32 = 54.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Stars,
    Title,
    Bpm,
    Ar,
    Od,
    Cs,
    Length,
}

impl Column {
    const NUMBERS: [Column; 5] = [
        Column::Bpm,
        Column::Ar,
        Column::Od,
        Column::Cs,
        Column::Length,
    ];

    fn label(self) -> &'static str {
        match self {
            Column::Stars => "Stars",
            Column::Title => "Title",
            Column::Bpm => "BPM",
            Column::Ar => "AR",
            Column::Od => "OD",
            Column::Cs => "CS",
            Column::Length => "Length",
        }
    }

    fn width(self) -> Pixels {
        match self {
            Column::Length => px(52.),
            _ => px(40.),
        }
    }

    fn compare(self, a: &Beatmap, b: &Beatmap) -> std::cmp::Ordering {
        match self {
            Column::Stars => a.stars.total_cmp(&b.stars),
            Column::Title => a.search.cmp(&b.search),
            Column::Bpm => a.bpm.total_cmp(&b.bpm),
            Column::Ar => a.ar.total_cmp(&b.ar),
            Column::Od => a.od.total_cmp(&b.od),
            Column::Cs => a.cs.total_cmp(&b.cs),
            Column::Length => a.length_secs.cmp(&b.length_secs),
        }
    }
}

/// Which beatmaps the list may show, before the search.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scope {
    /// osu!, taiko, catch and mania. None of them means all.
    pub modes: [bool; 4],
    /// Leaves out the beatmaps that are in a collection.
    pub skip_collected: bool,
}

impl Scope {
    fn retain(self, rows: &mut Vec<usize>, library: &Library) {
        if self.modes.contains(&true) {
            let is_on = |mode: u8| self.modes.get(usize::from(mode)) == Some(&true);
            rows.retain(|ix| is_on(library.maps[*ix].mode));
        }
        if self.skip_collected {
            let collected = library.collected();
            rows.retain(|ix| !collected.contains(&library.maps[*ix].md5));
        }
    }
}

pub enum MapListEvent {
    /// Another beatmap, or another group of them, is selected.
    Selected,
    /// Double click or Enter.
    Opened,
}

/// The beatmaps being dragged; the list knows which ones.
pub struct DraggedMaps;

struct DragLabel {
    text: String,
    /// Where the row was grabbed; GPUI draws the label from the row's corner.
    grabbed: Point<Pixels>,
}

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let label = div()
            .px_3()
            .py_1()
            .rounded_full()
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.text.clone());
        // Beside the pointer, not under it.
        div()
            .pl(self.grabbed.x + px(14.))
            .pt(self.grabbed.y + px(6.))
            .child(label)
    }
}

type MenuItems = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

pub struct MapList {
    store: Entity<Store>,
    art: Entity<Art>,
    /// Gets the keyboard back when the search is done.
    home: FocusHandle,
    pub search: Entity<InputState>,
    /// Only stars and names, for narrow places.
    compact: bool,
    /// Whether more than one can be selected.
    multiple: bool,
    /// Collections to show. None means every installed beatmap.
    collections: Vec<usize>,
    scope: Scope,
    sort: (Column, bool),
    /// Indices of the visible beatmaps, already filtered and sorted.
    rows: Vec<usize>,
    marked: HashSet<usize>,
    /// Row of the last beatmap selected, and where a range starts.
    cursor: Option<usize>,
    anchor: usize,
    /// How selected each beatmap looks, from 0 to 1.
    glow: HashMap<usize, Tween>,
    appear: Tween,
    scroll: UniformListScrollHandle,
    menu: Option<MenuItems>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<MapListEvent> for MapList {}

impl MapList {
    pub fn new(
        store: Entity<Store>,
        art: Entity<Art>,
        home: FocusHandle,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Type to search, or try stars>6 ar>=9")
        });
        let subscriptions = vec![
            cx.subscribe(&store, |this: &mut Self, _, event, cx| match event {
                StoreEvent::Loaded => this.loaded(cx),
                StoreEvent::CollectionsChanged => this.refresh(cx),
                StoreEvent::Train(_) => {}
            }),
            cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.refresh(cx);
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
            }),
            cx.observe(&art, |_, _, cx| cx.notify()),
        ];
        Self {
            store,
            art,
            home,
            search,
            compact,
            multiple: !compact,
            collections: Vec::new(),
            scope: Scope::default(),
            sort: (Column::Stars, true),
            rows: Vec::new(),
            marked: HashSet::new(),
            cursor: None,
            anchor: 0,
            glow: HashMap::new(),
            appear: Tween::at(1.0),
            scroll: UniformListScrollHandle::new(),
            menu: None,
            _subscriptions: subscriptions,
        }
    }

    /// What the right click on a selected beatmap offers.
    pub fn set_menu(
        &mut self,
        menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) {
        self.menu = Some(Rc::new(menu));
    }

    fn loaded(&mut self, cx: &mut Context<Self>) {
        // Beatmaps have new positions after a reload.
        let library = self.library(cx);
        self.marked.clear();
        self.glow.clear();
        self.cursor = None;
        self.collections
            .retain(|ix| *ix < library.collections().len());
        self.refresh(cx);
        cx.emit(MapListEvent::Selected);
    }

    fn library(&self, cx: &App) -> std::sync::Arc<Library> {
        self.store.read(cx).library.clone()
    }

    pub fn show_collections(&mut self, collections: Vec<usize>, cx: &mut Context<Self>) {
        let changed = self.collections != collections;
        self.collections = collections;
        if changed {
            self.marked.clear();
            self.glow.clear();
            self.cursor = None;
            self.appear = Tween::between(0.0, 1.0, motion::FAST);
            cx.emit(MapListEvent::Selected);
        }
        self.refresh(cx);
        if changed {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.scope = scope;
        self.refresh(cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let library = self.library(cx);
        let current = self.cursor.and_then(|row| self.rows.get(row)).copied();
        let filter = Filter::parse(&self.search.read(cx).value());
        let mut rows: Vec<usize> = if self.collections.is_empty() {
            (0..library.maps.len()).collect()
        } else {
            let sources: Vec<_> = self
                .collections
                .iter()
                .filter_map(|ix| library.collections().get(*ix))
                .collect();
            combine(Combine::Merge, &sources)
                .iter()
                .filter_map(|md5| library.map(md5))
                .collect()
        };
        self.scope.retain(&mut rows, &library);
        rows.retain(|ix| filter.matches(&library.maps[*ix]));
        let (column, descending) = self.sort;
        rows.sort_by(|a, b| {
            let order = column.compare(&library.maps[*a], &library.maps[*b]);
            if descending {
                order.reverse()
            } else {
                order
            }
        });
        // What can't be seen must not be changed by mistake later.
        let visible: HashSet<usize> = rows.iter().copied().collect();
        let before = self.marked.len();
        self.marked.retain(|ix| visible.contains(ix));
        self.cursor = current.and_then(|map| rows.iter().position(|ix| *ix == map));
        self.anchor = self.cursor.unwrap_or(0);
        self.rows = rows;
        if self.marked.len() != before {
            cx.emit(MapListEvent::Selected);
        }
        cx.notify();
    }

    fn sort_by(&mut self, column: Column, cx: &mut Context<Self>) {
        // Numbers start from the highest; names go from A to Z.
        self.sort = match self.sort {
            (current, descending) if current == column => (column, !descending),
            _ => (column, column != Column::Title),
        };
        self.refresh(cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// The selected beatmaps, in the order they are shown.
    pub fn selected(&self) -> Vec<usize> {
        let marked = self.rows.iter().filter(|ix| self.marked.contains(ix));
        marked.copied().collect()
    }

    pub fn selected_md5s(&self, cx: &App) -> Vec<String> {
        let library = self.library(cx);
        let selected = self.selected().into_iter();
        selected.map(|ix| library.maps[ix].md5.clone()).collect()
    }

    fn set_marked(&mut self, marked: HashSet<usize>, cx: &mut Context<Self>) {
        if marked == self.marked {
            return;
        }
        // Animate only a few: with thousands, no one follows each one.
        self.glow.retain(|_, glow| glow.is_moving());
        for (from, to, target) in [(&self.marked, &marked, 0.0), (&marked, &self.marked, 1.0)] {
            for ix in from.difference(to).take(40) {
                let glow = self.glow.entry(*ix);
                glow.or_insert_with(|| Tween::at(1.0 - target))
                    .go(target, motion::FAST);
            }
        }
        self.marked = marked;
        cx.emit(MapListEvent::Selected);
        cx.notify();
    }

    /// Click selects one beatmap, Ctrl adds or removes it, Shift takes a range.
    fn click(&mut self, row: usize, modifiers: Modifiers, cx: &mut Context<Self>) {
        let Some(map) = self.rows.get(row).copied() else {
            return;
        };
        let mut marked = HashSet::from([map]);
        if self.multiple && modifiers.shift {
            let (from, to) = (self.anchor.min(row), self.anchor.max(row));
            marked = self.rows[from..=to].iter().copied().collect();
        } else if self.multiple && modifiers.control {
            marked = self.marked.clone();
            if !marked.remove(&map) {
                marked.insert(map);
            }
            self.anchor = row;
        } else {
            self.anchor = row;
        }
        self.cursor = Some(row);
        self.set_marked(marked, cx);
    }

    pub fn move_cursor(&mut self, by: isize, extend: bool, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let row = match self.cursor {
            Some(row) => row.saturating_add_signed(by).min(last),
            None => 0,
        };
        let modifiers = Modifiers {
            shift: extend,
            ..Default::default()
        };
        self.click(row, modifiers, cx);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if self.multiple {
            self.set_marked(self.rows.iter().copied().collect(), cx);
        }
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.set_marked(HashSet::new(), cx);
    }

    /// Selects only a beatmap chosen elsewhere, or nothing if it is not in
    /// the list.
    pub fn reveal(&mut self, md5: &str, cx: &mut Context<Self>) {
        let map = self.library(cx).map(md5);
        let row = map.and_then(|map| self.rows.iter().position(|ix| *ix == map));
        if let Some(row) = row {
            self.click(row, Modifiers::default(), cx);
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        } else {
            self.clear_selection(cx);
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (current, descending) = self.sort;
        let theme = cx.theme();
        let (muted, foreground, accent) = (theme.muted_foreground, theme.foreground, theme.primary);
        let column = |column: Column| {
            h_flex()
                .id(column.label())
                .h_full()
                .gap_1()
                .cursor_pointer()
                .hover(move |s| s.text_color(foreground))
                .child(column.label())
                .when(current == column, |el| {
                    let arrow = if descending {
                        "chevron-down"
                    } else {
                        "chevron-up"
                    };
                    el.text_color(accent).child(icon(arrow).size_3())
                })
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
        };
        h_flex()
            .flex_shrink_0()
            .h(px(30.))
            .pl_5()
            .pr_6()
            .gap_3()
            .text_xs()
            .text_color(muted)
            .child(column(Column::Stars).w(px(62.)))
            .child(column(Column::Title).flex_1())
            .when(!self.compact, |el| {
                el.children(Column::NUMBERS.map(|c| column(c).w(c.width()).flex_shrink_0()))
            })
    }

    fn render_row(&self, row: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let library = self.library(cx);
        let ix = self.rows[row];
        let map = &library.maps[ix];
        let marked = self.marked.contains(&ix);
        let glow = match self.glow.get(&ix) {
            Some(glow) => glow.animate(window),
            None => f32::from(u8::from(marked)),
        };
        let path = library.map_path(map);
        let thumbnail = self.art.update(cx, |art, cx| art.get(&path, Size::Row, cx));
        let theme = cx.theme();
        let (surface, accent) = (theme.secondary, theme.primary);
        let list = cx.entity();
        let dragged = list.clone();
        let menu = self.menu.clone();

        let content = h_flex()
            .id(row)
            .relative()
            .h(px(ROW_HEIGHT - 4.0))
            // Selected rows step forward.
            .ml(px(glow * 10.0))
            .pl_3()
            .pr_4()
            .gap_3()
            .rounded(theme.radius)
            .overflow_hidden()
            .bg(surface)
            .cursor_pointer()
            .group("row")
            .children(thumbnail.map(|image| {
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(150.))
                    .child(
                        img(image)
                            .size_full()
                            .rounded_l(theme.radius)
                            .object_fit(ObjectFit::Cover),
                    )
                    .child(div().absolute().inset_0().bg(linear_gradient(
                        90.,
                        linear_color_stop(surface.opacity(0.35), 0.),
                        linear_color_stop(surface, 1.),
                    )))
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(theme.radius)
                    .bg(accent.opacity(0.22 * glow))
                    .group_hover("row", |s| s.bg(accent.opacity(0.10 + 0.16 * glow))),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(4.0 * glow))
                    .rounded_l(theme.radius)
                    .bg(accent),
            )
            .child(div().w(px(62.)).flex_shrink_0().child(star_pill(map.stars)))
            .child(map_name(map, cx))
            .when(!self.compact, |el| {
                el.children(Column::NUMBERS.map(|column| {
                    let value = match column {
                        Column::Bpm => format!("{:.0}", map.bpm),
                        Column::Ar => number(map.ar),
                        Column::Od => number(map.od),
                        Column::Cs => number(map.cs),
                        _ => duration(map.length_secs),
                    };
                    div().w(column.width()).flex_shrink_0().child(value)
                }))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    // Like in a file manager: outside the selection, the
                    // right click selects first.
                    if !this.marked.contains(&ix) {
                        this.click(row, Modifiers::default(), cx);
                    }
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.home.focus(window, cx);
                this.click(row, event.modifiers(), cx);
                if event.click_count() == 2 {
                    cx.emit(MapListEvent::Opened);
                }
            }))
            .when(self.multiple, |el| {
                el.on_drag(DraggedMaps, move |_, grabbed, _, cx| {
                    let text = dragged.update(cx, |list, cx| {
                        if !list.marked.contains(&ix) {
                            list.click(row, Modifiers::default(), cx);
                        }
                        count(list.marked.len(), "beatmap", "beatmaps")
                    });
                    cx.new(|_| DragLabel { text, grabbed })
                })
            });
        let content = match menu {
            Some(menu) => content
                .context_menu(move |popup, window, cx| menu(popup, window, cx))
                .into_any_element(),
            None => content.into_any_element(),
        };
        div()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_2()
            .child(content)
            .into_any_element()
    }

    fn render_empty(&self, cx: &App) -> Div {
        if self.store.read(cx).loading {
            empty("refresh-cw", "Reading your beatmaps…", "", cx)
        } else if self.search.read(cx).value().is_empty() && self.scope != Scope::default() {
            empty(
                "sparkles",
                "Nothing here",
                "There are no beatmaps like this, or they are all in your collections.",
                cx,
            )
        } else if self.search.read(cx).value().is_empty() {
            empty(
                "library",
                "No beatmaps installed here",
                "This collection is empty, or its beatmaps are not on your PC. See Downloads.",
                cx,
            )
        } else {
            empty(
                "search",
                "No beatmaps found",
                "Try fewer words or a wider condition, such as stars>5.",
                cx,
            )
        }
    }
}

/// Artist and title on top, difficulty and mapper below.
pub fn map_name(map: &Beatmap, cx: &App) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(map.title.clone()),
        )
        .child(
            div()
                .truncate()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format!("{} · {}", map.difficulty, map.artist)),
        )
}

/// A menu item that does something with a view.
pub fn menu_item<V: 'static>(
    label: impl Into<SharedString>,
    icon_name: &str,
    view: &Entity<V>,
    run: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::new(label)
        .icon(icon(icon_name))
        .on_click(move |_, window, cx| view.update(cx, |view, cx| run(view, window, cx)))
}

impl Render for MapList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let appear = self.appear.animate(window);
        let header = self.render_header(cx).into_any_element();
        let total = count(self.rows.len(), "beatmap", "beatmaps");
        let list = if self.rows.is_empty() {
            self.render_empty(cx).into_any_element()
        } else {
            div()
                .relative()
                .size_full()
                .child(
                    uniform_list(
                        "maps",
                        self.rows.len(),
                        cx.processor(|this, range: Range<usize>, window, cx| {
                            range.map(|row| this.render_row(row, window, cx)).collect()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .size_full(),
                )
                .vertical_scrollbar(&self.scroll)
                .into_any_element()
        };
        let muted = cx.theme().muted_foreground;
        panel(cx)
            .size_full()
            .child(
                div().flex_shrink_0().p_2().pb_0().child(
                    Input::new(&self.search)
                        .prefix(icon("search").size_4().text_color(muted))
                        .suffix(div().text_xs().text_color(muted).child(total))
                        .cleanable(true),
                ),
            )
            .child(header)
            .child(div().flex_1().min_h_0().opacity(appear).child(list))
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::sync::Arc;

    use gpui_kit::{AppContext, Modifiers, TestAppContext};

    use super::{Art, MapList};
    use crate::osu::osu_db::Beatmap;
    use crate::store::tests::FakeOsu;
    use crate::store::Library;

    #[gpui_kit::test]
    fn selects_like_a_file_manager(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("list");
        // Sorted by stars, the list shows 5, 4, 3, 2, 1, 0.
        let maps = (0..6u8).map(|n| Beatmap {
            md5: n.to_string(),
            search: format!("song {n}"),
            stars: n.into(),
            ..Default::default()
        });
        let mut store = osu.store();
        store.library = Arc::new(Library::with_maps(maps.collect()));
        cx.update(gpui_kit::init);
        let store = cx.new(|_| store);
        let art = cx.new(|_| Art::default());
        let cx = cx.add_empty_window();
        let list = cx.update(|window, cx| {
            let home = cx.focus_handle();
            cx.new(|cx| MapList::new(store, art, home, false, window, cx))
        });
        let shift = Modifiers::shift();
        let control = Modifiers::control();
        let plain = Modifiers::default();

        list.update(cx, |list, cx| {
            list.refresh(cx);
            list.click(1, plain, cx);
            assert_eq!(list.selected(), [4]);
            list.click(3, shift, cx);
            assert_eq!(list.selected(), [4, 3, 2]);
            // The range still starts at the first click.
            list.click(0, shift, cx);
            assert_eq!(list.selected(), [5, 4]);
            list.click(5, control, cx);
            list.click(0, control, cx);
            assert_eq!(list.selected(), [4, 0]);

            list.click(2, plain, cx);
            list.move_cursor(1, false, cx);
            assert_eq!(list.selected(), [2]);
            list.move_cursor(1, true, cx);
            assert_eq!(list.selected(), [2, 1]);
            list.move_cursor(100, false, cx);
            assert_eq!(list.selected(), [0]);
            list.select_all(cx);
            assert_eq!(list.selected().len(), 6);
        });
        // What the search hides is no longer selected.
        cx.update(|window, cx| {
            let search = list.read(cx).search.clone();
            search.update(cx, |s, cx| s.set_value("stars>=4", window, cx));
            list.update(cx, |list, cx| {
                list.refresh(cx);
                assert_eq!(list.selected(), [5, 4]);
                list.clear_selection(cx);
                assert!(list.selected().is_empty());
            });
        });
    }
}
