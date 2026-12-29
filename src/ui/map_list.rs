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
use super::{
    clipped, count, duration, empty, focus_home_after_pointer, icon, number, panel, star_pill,
    tab_stop, watch_width, RING_WIDTH,
};
use crate::filter::Filter;
use crate::osu::collection_db::{combine, Combine};
use crate::osu::osu_db::Beatmap;
use crate::store::{Library, Store, StoreEvent};

const ROW_HEIGHT: f32 = 54.0;
/// Space between the panel and a row.
const ROW_MARGIN: f32 = 8.0;
const ROW_PADDING_LEFT: f32 = 12.0;
const ROW_PADDING_RIGHT: f32 = 16.0;
/// Space between two columns.
const COLUMN_GAP: f32 = 12.0;
const STARS_WIDTH: f32 = 62.0;
/// Number columns hide before the title gets less than this.
const TITLE_MIN_WIDTH: f32 = 200.0;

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

/// Which number columns a list this wide shows. The one it is sorted by is
/// never hidden, and neither is the length.
fn columns_that_fit(list_width: f32, sorted: Column) -> Vec<Column> {
    let mut columns = Column::NUMBERS.to_vec();
    for hidden in [Column::Cs, Column::Od, Column::Ar, Column::Bpm] {
        if title_width(list_width, &columns) >= TITLE_MIN_WIDTH {
            break;
        }
        if hidden != sorted {
            columns.retain(|column| *column != hidden);
        }
    }
    columns
}

/// What is left for the title in a row with these number columns.
fn title_width(list_width: f32, columns: &[Column]) -> f32 {
    let around = 2.0 * ROW_MARGIN + ROW_PADDING_LEFT + ROW_PADDING_RIGHT;
    let stars = STARS_WIDTH + COLUMN_GAP;
    let numbers: f32 = columns
        .iter()
        .map(|column| f32::from(column.width()) + COLUMN_GAP)
        .sum();
    list_width - around - stars - numbers
}

/// What screen readers call a sort header: its name, and the order if the
/// list is sorted by it.
fn header_label(column: Column, sort: (Column, bool)) -> String {
    let (sorted, descending) = sort;
    if column != sorted {
        return column.label().to_owned();
    }
    let order = match (column, descending) {
        (Column::Title, false) => "A to Z",
        (Column::Title, true) => "Z to A",
        (_, true) => "high to low",
        (_, false) => "low to high",
    };
    format!("{}, sorted from {order}", column.label())
}

/// Which beatmaps the list may show, before the search.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scope {
    /// osu!, taiko, catch and mania. None of them means all.
    pub modes: [bool; 4],
    /// Leaves out the beatmaps that are in a collection.
    pub skip_collected: bool,
    /// Leaves out the beatmaps played at least this many times.
    pub skip_played: Option<u32>,
}

impl Scope {
    fn retain(self, rows: &mut Vec<usize>, library: &Library) {
        if self.modes.contains(&true) {
            let is_on = |mode: u8| self.modes.get(usize::from(mode)) == Some(&true);
            rows.retain(|ix| is_on(library.maps[*ix].mode));
        }
        if self.skip_collected {
            without_folders(rows, &library.collected_folders(), library);
        }
        // Without the scores there is no telling, so none is left out.
        if let Some(plays) = self.skip_played.filter(|_| library.knows_scores()) {
            without_folders(rows, &library.played_folders(plays), library);
        }
    }

    /// Whether beatmaps are left out for being collected or played.
    fn hides_beatmaps(self) -> bool {
        self.skip_collected || self.skip_played.is_some()
    }
}

/// Takes out every difficulty of the beatmaps in these folders.
fn without_folders(rows: &mut Vec<usize>, folders: &HashSet<&str>, library: &Library) {
    rows.retain(|ix| !folders.contains(library.maps[*ix].folder.trim()));
}

/// What a row shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum RowItem {
    /// A position in `Library::maps`.
    Installed(usize),
    /// The hash of a beatmap that is in a collection but not on this PC.
    Unknown(Rc<str>),
}

impl RowItem {
    fn installed_ix(&self) -> Option<usize> {
        match self {
            RowItem::Installed(ix) => Some(*ix),
            RowItem::Unknown(_) => None,
        }
    }
}

pub enum MapListEvent {
    /// Another beatmap, or another group of them, is selected.
    Selected,
    /// A beatmap was clicked, even if it was already the selected one.
    Clicked,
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

/// What an empty list of chosen collections says to do, which depends on the
/// room in the window.
type EmptyHint = Box<dyn Fn(&Window) -> &'static str>;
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
    /// How wide the list was painted last, which decides its columns.
    width: f32,
    /// The visible beatmaps, already filtered and sorted. The ones that are
    /// not installed come last.
    rows: Vec<RowItem>,
    marked: HashSet<RowItem>,
    /// Row of the last beatmap selected, and where a range starts.
    cursor: Option<usize>,
    anchor: usize,
    /// How selected each beatmap looks, from 0 to 1.
    glow: HashMap<RowItem, Tween>,
    appear: Tween,
    scroll: UniformListScrollHandle,
    menu: Option<MenuItems>,
    empty_collection_hint: Option<EmptyHint>,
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
                StoreEvent::Train(_) | StoreEvent::SkinSaved(_) => {}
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
            width: f32::INFINITY,
            rows: Vec::new(),
            marked: HashSet::new(),
            cursor: None,
            anchor: 0,
            glow: HashMap::new(),
            appear: Tween::at(1.0),
            scroll: UniformListScrollHandle::new(),
            menu: None,
            empty_collection_hint: None,
            _subscriptions: subscriptions,
        }
    }

    /// What to say when the chosen collections have no beatmaps.
    pub fn set_empty_collection_hint(&mut self, hint: impl Fn(&Window) -> &'static str + 'static) {
        self.empty_collection_hint = Some(Box::new(hint));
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
        let current = self.cursor.and_then(|row| self.rows.get(row)).cloned();
        let search = self.search.read(cx).value();
        let (mut installed, missing) = self.chosen_beatmaps(&library);
        self.scope.retain(&mut installed, &library);
        let filter = Filter::parse(&search);
        installed.retain(|ix| filter.matches(&library.maps[*ix]));
        let (column, descending) = self.sort;
        installed.sort_by(|a, b| {
            let order = column.compare(&library.maps[*a], &library.maps[*b]);
            if descending {
                order.reverse()
            } else {
                order
            }
        });
        // Only the hash is known about a missing one, so only that finds it.
        let hash_start = search.trim().to_lowercase();
        let missing = missing
            .into_iter()
            .filter(|md5| md5.starts_with(&hash_start));
        let installed = installed.into_iter().map(RowItem::Installed);
        let unknown = missing.map(|md5| RowItem::Unknown(md5.into()));
        let rows: Vec<RowItem> = installed.chain(unknown).collect();
        // What can't be seen must not be changed by mistake later.
        let visible: HashSet<&RowItem> = rows.iter().collect();
        let before = self.marked.len();
        self.marked.retain(|item| visible.contains(item));
        self.cursor = current.and_then(|item| rows.iter().position(|row| *row == item));
        self.anchor = self.cursor.unwrap_or(0);
        self.rows = rows;
        if self.marked.len() != before {
            cx.emit(MapListEvent::Selected);
        }
        cx.notify();
    }

    /// The beatmaps of the chosen collections, without repeats: the installed
    /// ones and the hashes of the missing ones.
    fn chosen_beatmaps(&self, library: &Library) -> (Vec<usize>, Vec<String>) {
        if self.collections.is_empty() {
            return ((0..library.maps.len()).collect(), Vec::new());
        }
        let sources: Vec<_> = self
            .collections
            .iter()
            .filter_map(|ix| library.collections().get(*ix))
            .collect();
        let mut installed = Vec::new();
        let mut missing = Vec::new();
        for md5 in combine(Combine::Merge, &sources) {
            match library.map(&md5) {
                Some(ix) => installed.push(ix),
                None => missing.push(md5),
            }
        }
        (installed, missing)
    }

    /// The number columns to show.
    fn columns(&self) -> Vec<Column> {
        if self.compact {
            return Vec::new();
        }
        columns_that_fit(self.width, self.sort.0)
    }

    /// Takes the width the list was painted at, and draws it again if that
    /// changes its columns.
    fn set_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let before = self.columns();
        self.width = width;
        if self.columns() != before {
            cx.notify();
        }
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

    /// The selected installed beatmaps, in the order they are shown.
    pub fn selected(&self) -> Vec<usize> {
        let marked = self.marked_rows();
        marked.filter_map(RowItem::installed_ix).collect()
    }

    /// The hashes of the selected beatmaps that are not installed.
    pub fn selected_unknown(&self) -> Vec<String> {
        let hash = |item: &RowItem| match item {
            RowItem::Installed(_) => None,
            RowItem::Unknown(md5) => Some(md5.to_string()),
        };
        self.marked_rows().filter_map(hash).collect()
    }

    fn marked_rows(&self) -> impl Iterator<Item = &RowItem> {
        self.rows.iter().filter(|item| self.marked.contains(item))
    }

    pub fn selected_md5s(&self, cx: &App) -> Vec<String> {
        let library = self.library(cx);
        let selected = self.selected().into_iter();
        selected.map(|ix| library.maps[ix].md5.clone()).collect()
    }

    fn set_marked(&mut self, marked: HashSet<RowItem>, cx: &mut Context<Self>) {
        if marked == self.marked {
            return;
        }
        // Animate only a few: with thousands, no one follows each one.
        self.glow.retain(|_, glow| glow.is_moving());
        for (from, to, target) in [(&self.marked, &marked, 0.0), (&marked, &self.marked, 1.0)] {
            for item in from.difference(to).take(40) {
                let glow = self.glow.entry(item.clone());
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
        let Some(item) = self.rows.get(row).cloned() else {
            return;
        };
        let mut marked = HashSet::from([item.clone()]);
        if self.multiple && modifiers.shift {
            let (from, to) = (self.anchor.min(row), self.anchor.max(row));
            marked = self.rows[from..=to].iter().cloned().collect();
        } else if self.multiple && modifiers.control {
            marked = self.marked.clone();
            if !marked.remove(&item) {
                marked.insert(item);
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

    /// Whether everything shown may be selected at once. Not when the played
    /// ones should be hidden but nothing says which they are.
    pub fn can_select_all(&self, cx: &App) -> bool {
        let hides_played = self.scope.skip_played.is_some();
        if hides_played && !self.store.read(cx).library.knows_scores() {
            return false;
        }
        !self.rows.is_empty()
    }

    /// How many beatmaps the list shows.
    pub fn shown(&self) -> usize {
        self.rows.len()
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if self.multiple && self.can_select_all(cx) {
            self.set_marked(self.rows.iter().cloned().collect(), cx);
        }
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.set_marked(HashSet::new(), cx);
    }

    /// Selects only a beatmap chosen elsewhere, or nothing if it is not in
    /// the list.
    pub fn reveal(&mut self, md5: &str, cx: &mut Context<Self>) {
        let map = self.library(cx).map(md5);
        let item = map.map(RowItem::Installed);
        let row = item.and_then(|item| self.rows.iter().position(|row| *row == item));
        if let Some(row) = row {
            self.click(row, Modifiers::default(), cx);
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        } else {
            self.clear_selection(cx);
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let columns: Vec<_> = self
            .columns()
            .into_iter()
            .map(|column| {
                self.render_sort_header(column, cx)
                    .w(column.width() + RING_WIDTH * 2.0)
                    .flex_shrink_0()
            })
            .collect();
        let stars = self.render_sort_header(Column::Stars, cx);
        let title = self.render_sort_header(Column::Title, cx);
        h_flex()
            .flex_shrink_0()
            .h(px(30.))
            .pl(px(ROW_MARGIN + ROW_PADDING_LEFT))
            .pr(px(ROW_MARGIN + ROW_PADDING_RIGHT))
            .gap(px(COLUMN_GAP))
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(stars.w(px(STARS_WIDTH) + RING_WIDTH * 2.0))
            .child(title.flex_1())
            .children(columns)
    }

    /// The name of a column, which sorts by it.
    fn render_sort_header(&self, column: Column, cx: &mut Context<Self>) -> Stateful<Div> {
        let (current, descending) = self.sort;
        let theme = cx.theme();
        let (foreground, accent) = (theme.foreground, theme.primary);
        tab_stop(h_flex().id(column.label()), cx)
            .debug_selector(move || format!("sort-{}", column.label()))
            .role(Role::Button)
            .aria_label(header_label(column, self.sort))
            // The room of the ring is taken back, so that the name stays in
            // line with the values below.
            .mx(-RING_WIDTH)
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
            .on_click(cx.listener(move |this, click, window, cx| {
                focus_home_after_pointer(click, &this.home, window, cx);
                this.sort_by(column, cx)
            }))
    }

    fn render_row(&self, row: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let content = match &self.rows[row] {
            RowItem::Installed(ix) => self.render_installed(row, *ix, window, cx),
            RowItem::Unknown(md5) => self.render_unknown(row, md5, window, cx),
        };
        let content = match self.menu.clone() {
            Some(menu) => content
                .context_menu(move |popup, window, cx| menu(popup, window, cx))
                .into_any_element(),
            None => content.into_any_element(),
        };
        div()
            .debug_selector(move || format!("map-row-{row}"))
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(ROW_MARGIN))
            .child(content)
            .into_any_element()
    }

    /// How selected the row looks, from 0 to 1.
    fn glow_of(&self, row: usize, window: &Window) -> f32 {
        let item = &self.rows[row];
        match self.glow.get(item) {
            Some(glow) => glow.animate(window),
            None => f32::from(u8::from(self.marked.contains(item))),
        }
    }

    /// The card of a row, which clicks select.
    fn row_card(&self, row: usize, glow: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let (surface, radius) = (theme.secondary, theme.radius);
        h_flex()
            .id(row)
            .relative()
            .h(px(ROW_HEIGHT - 4.0))
            // Selected rows step forward.
            .ml(px(glow * 10.0))
            .pl(px(ROW_PADDING_LEFT))
            .pr(px(ROW_PADDING_RIGHT))
            .gap(px(COLUMN_GAP))
            .rounded(radius)
            .overflow_hidden()
            .bg(surface)
            .cursor_pointer()
            .group("row")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    // Like in a file manager: outside the selection, the
                    // right click selects first.
                    if !this.marked.contains(&this.rows[row]) {
                        this.click(row, Modifiers::default(), cx);
                    }
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.home.focus(window, cx);
                this.click(row, event.modifiers(), cx);
                cx.emit(MapListEvent::Clicked);
                let opens = this
                    .rows
                    .get(row)
                    .is_some_and(|item| item.installed_ix().is_some());
                if event.click_count() == 2 && opens {
                    cx.emit(MapListEvent::Opened);
                }
            }))
    }

    /// The tint and the bar at the left of a selected or hovered card.
    fn row_highlight(glow: f32, cx: &App) -> [Div; 2] {
        let theme = cx.theme();
        let (accent, radius) = (theme.primary, theme.radius);
        let tint = div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .bg(accent.opacity(0.22 * glow))
            .group_hover("row", |s| s.bg(accent.opacity(0.10 + 0.16 * glow)));
        let bar = div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(4.0 * glow))
            .rounded_l(radius)
            .bg(accent);
        [tint, bar]
    }

    fn render_installed(
        &self,
        row: usize,
        ix: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let library = self.library(cx);
        let map = &library.maps[ix];
        let glow = self.glow_of(row, window);
        let path = library.map_path(map);
        let thumbnail = self.art.update(cx, |art, cx| art.get(&path, Size::Row, cx));
        let theme = cx.theme();
        let surface = theme.secondary;
        let dragged = cx.entity();

        let art = thumbnail.map(|image| {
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
        });
        self.row_card(row, glow, cx)
            .debug_selector(|| format!("map-{}", map.md5))
            .children(art)
            .children(Self::row_highlight(glow, cx))
            .child(
                div()
                    .w(px(STARS_WIDTH))
                    .flex_shrink_0()
                    .child(star_pill(map.stars)),
            )
            .child(map_name(("map", ix), map, cx))
            .children(self.columns().into_iter().map(|column| {
                let value = match column {
                    Column::Bpm => format!("{:.0}", map.bpm),
                    Column::Ar => number(map.ar),
                    Column::Od => number(map.od),
                    Column::Cs => number(map.cs),
                    _ => duration(map.length_secs),
                };
                div().w(column.width()).flex_shrink_0().child(value)
            }))
            .when(self.multiple, |el| {
                el.on_drag(DraggedMaps, move |_, grabbed, _, cx| {
                    let text = dragged.update(cx, |list, cx| {
                        if !list.marked.contains(&RowItem::Installed(ix)) {
                            list.click(row, Modifiers::default(), cx);
                        }
                        count(list.selected().len(), "beatmap", "beatmaps")
                    });
                    cx.new(|_| DragLabel { text, grabbed })
                })
            })
    }

    /// The card of a beatmap that is not installed: only its hash is known.
    fn render_unknown(
        &self,
        row: usize,
        md5: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let glow = self.glow_of(row, window);
        let theme = cx.theme();
        let (muted, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
        let id = SharedString::from(md5.to_owned());
        let name = v_flex()
            .flex_1()
            .min_w_0()
            .child(
                clipped((ElementId::from(id.clone()), "title"), "Unknown beatmap")
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(
                clipped((ElementId::from(id.clone()), "hash"), id)
                    .font_family(mono)
                    .text_xs()
                    .text_color(muted),
            );
        self.row_card(row, glow, cx)
            .debug_selector(|| format!("unknown-{md5}"))
            .children(Self::row_highlight(glow, cx))
            // Where the art and the stars go.
            .child(
                h_flex()
                    .w(px(STARS_WIDTH))
                    .flex_shrink_0()
                    .justify_center()
                    .child(icon("file-question-mark").size_5().text_color(muted)),
            )
            .child(name)
    }

    fn render_empty(&self, window: &Window, cx: &App) -> Div {
        if self.store.read(cx).loading {
            empty("refresh-cw", "Reading your beatmaps…", "", cx)
        } else if self.search.read(cx).value().is_empty() && self.scope.hides_beatmaps() {
            empty(
                "sparkles",
                "Nothing to show",
                "The rest are in your collections or are ones you play. Turn off a switch under \
                 Hide to see them.",
                cx,
            )
        } else if self.search.read(cx).value().is_empty() && self.scope != Scope::default() {
            empty(
                "sparkles",
                "No beatmaps of these modes",
                "Choose another mode.",
                cx,
            )
        } else if self.search.read(cx).value().is_empty() && self.collections.is_empty() {
            empty(
                "library",
                "No beatmaps installed here",
                "See Downloads.",
                cx,
            )
        } else if self.search.read(cx).value().is_empty() {
            // Missing beatmaps show as unknown cards, so nothing is in it.
            let hint = self.empty_collection_hint.as_ref();
            let hint = hint.map_or("", |hint| hint(window));
            empty("library", "This collection is empty", hint, cx)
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

/// Title on top, difficulty and artist below. `id` tells it apart from the
/// other names on screen.
pub fn map_name(id: impl Into<ElementId>, map: &Beatmap, cx: &App) -> Div {
    let id: ElementId = id.into();
    v_flex()
        .flex_1()
        .min_w_0()
        .child(clipped((id.clone(), "title"), map.title.clone()).font_weight(FontWeight::MEDIUM))
        .child(
            clipped(
                (id, "difficulty"),
                format!("{} · {}", map.difficulty, map.artist),
            )
            .text_xs()
            .text_color(cx.theme().muted_foreground),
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
            self.render_empty(window, cx).into_any_element()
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
            .relative()
            .size_full()
            .child(watch_width(
                cx.entity(),
                |list: &MapList| list.width,
                MapList::set_width,
            ))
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

    use gpui_kit::base::Root;
    use gpui_kit::{
        px, size, App, AppContext, Entity, Modifiers, TestAppContext, VisualTestContext,
    };

    use super::{columns_that_fit, header_label, Art, Column, MapList, RowItem, Scope};
    use crate::osu::collection_db::Collection;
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

    fn map_in(folder: &str, md5: &str, marked_played: bool) -> Beatmap {
        Beatmap {
            folder: folder.into(),
            md5: md5.into(),
            marked_played,
            ..Default::default()
        }
    }

    /// A list of what `osu` has installed, when that is `maps`.
    fn list_of(osu: &FakeOsu, maps: Vec<Beatmap>, cx: &mut TestAppContext) -> Entity<MapList> {
        let mut library = Library::load_from(osu.0.clone(), osu.0.join("data"));
        library.maps = Arc::new(maps);
        list_with(osu, library, cx)
    }

    fn list_with(osu: &FakeOsu, library: Library, cx: &mut TestAppContext) -> Entity<MapList> {
        let mut store = osu.store();
        store.library = Arc::new(library);
        cx.update(gpui_kit::init);
        let store = cx.new(|_| store);
        let art = cx.new(|_| Art::default());
        let cx = cx.add_empty_window();
        cx.update(|window, cx| {
            let home = cx.focus_handle();
            cx.new(|cx| MapList::new(store, art, home, false, window, cx))
        })
    }

    #[gpui_kit::test]
    fn hides_whole_beatmaps_that_are_collected_or_played(cx: &mut TestAppContext) {
        // "aa" is in the collection of the fake osu!.
        let osu = FakeOsu::new("list-hidden");
        let maps = vec![
            map_in("collected", "aa", false),
            map_in("collected", "bb", false),
            map_in("played", "cc", true),
            map_in("played", "dd", false),
            map_in("neither", "ee", false),
        ];
        let list = list_of(&osu, maps, cx);
        list.update(cx, |list, cx| {
            let shown = |list: &MapList| {
                let mut rows: Vec<_> = list.rows.iter().filter_map(RowItem::installed_ix).collect();
                rows.sort();
                rows
            };
            let collected = Scope {
                skip_collected: true,
                ..Default::default()
            };
            list.set_scope(collected, cx);
            assert_eq!(shown(list), [2, 3, 4]);
            let played = Scope {
                skip_played: Some(1),
                ..Default::default()
            };
            list.set_scope(played, cx);
            assert_eq!(shown(list), [0, 1, 4]);
        });
    }

    #[gpui_kit::test]
    fn selects_nothing_at_once_when_the_scores_are_unknown(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("list-unknown-scores");
        std::fs::write(osu.0.join("scores.db"), [1, 2, 3]).unwrap();
        let list = list_of(&osu, vec![map_in("one", "bb", false)], cx);
        list.update(cx, |list, cx| {
            let scope = Scope {
                skip_played: Some(1),
                ..Default::default()
            };
            list.set_scope(scope, cx);
            assert_eq!(list.shown(), 1);
            list.select_all(cx);
            assert!(list.selected().is_empty());
            list.click(0, Modifiers::default(), cx);
            assert_eq!(list.selected(), [0]);
        });
    }

    /// "aa" and "bb" are installed, "1cc" and "2dd" are only in collections.
    fn list_with_missing(osu: &FakeOsu, cx: &mut TestAppContext) -> Entity<MapList> {
        let maps = [("aa", 1.0), ("bb", 2.0)].map(|(md5, stars)| Beatmap {
            md5: md5.into(),
            search: format!("song {md5}"),
            stars,
            ..Default::default()
        });
        let mut library = Library::with_maps(maps.into());
        let collection = |name: &str, md5s: &[&str]| Collection {
            name: name.into(),
            beatmap_md5s: md5s.iter().map(|md5| md5.to_string()).collect(),
        };
        library.set_collections(vec![
            collection("One", &["1cc", "aa", "2dd"]),
            collection("Two", &["2dd", "bb"]),
        ]);
        list_with(osu, library, cx)
    }

    /// The hash of every row, with a `?` before the ones not installed.
    fn shown_hashes(list: &MapList, cx: &App) -> Vec<String> {
        let library = list.library(cx);
        let hash = |item: &RowItem| match item {
            RowItem::Installed(ix) => library.maps[*ix].md5.clone(),
            RowItem::Unknown(md5) => format!("?{md5}"),
        };
        list.rows.iter().map(hash).collect()
    }

    #[gpui_kit::test]
    fn missing_beatmaps_come_after_the_installed_ones_once_each(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("list-missing");
        let list = list_with_missing(&osu, cx);
        list.update(cx, |list, cx| {
            list.show_collections(vec![0, 1], cx);
            assert_eq!(shown_hashes(list, cx), ["bb", "aa", "?1cc", "?2dd"]);
            // Sorting only moves the installed ones.
            list.sort_by(Column::Title, cx);
            assert_eq!(shown_hashes(list, cx), ["aa", "bb", "?1cc", "?2dd"]);
            list.show_collections(Vec::new(), cx);
            assert_eq!(shown_hashes(list, cx), ["aa", "bb"]);
        });
    }

    #[gpui_kit::test]
    fn only_a_hash_search_finds_missing_beatmaps(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("list-missing-search");
        let list = list_with_missing(&osu, cx);
        let window = cx.add_empty_window();
        let search = |text: &str, window: &mut VisualTestContext| {
            window.update(|window, cx| {
                list.update(cx, |list, cx| {
                    list.search
                        .update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
                    list.refresh(cx);
                    shown_hashes(list, cx)
                })
            })
        };
        window.update(|_, cx| list.update(cx, |list, cx| list.show_collections(vec![0], cx)));
        assert_eq!(search("2D", window), ["?2dd"]);
        assert_eq!(search("song", window), ["aa"]);
        assert!(search("stars>6", window).is_empty());
    }

    #[gpui_kit::test]
    fn missing_beatmaps_are_selected_like_the_others(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("list-missing-selection");
        let list = list_with_missing(&osu, cx);
        list.update(cx, |list, cx| {
            list.show_collections(vec![0, 1], cx);
            list.click(2, Modifiers::default(), cx);
            list.click(3, Modifiers::shift(), cx);
            assert_eq!(list.selected_unknown(), ["1cc", "2dd"]);
            assert!(list.selected().is_empty());
            list.click(2, Modifiers::control(), cx);
            assert_eq!(list.selected_unknown(), ["2dd"]);
            list.click(1, Modifiers::control(), cx);
            assert_eq!(list.selected_md5s(cx), ["aa"]);
            assert_eq!(list.selected_unknown(), ["2dd"]);
        });
    }

    #[test]
    fn narrow_lists_hide_number_columns_to_keep_room_for_the_title() {
        use Column::{Ar, Bpm, Cs, Length};
        assert_eq!(columns_that_fit(1000.0, Column::Stars), Column::NUMBERS);
        // The list in the window as it first opens.
        assert_eq!(columns_that_fit(496.0, Column::Stars), [Bpm, Ar, Length]);
        assert_eq!(columns_that_fit(200.0, Column::Stars), [Length]);
        assert_eq!(columns_that_fit(200.0, Cs), [Cs, Length]);
    }

    #[test]
    fn sort_headers_say_their_order() {
        let stars = |descending| header_label(Column::Stars, (Column::Stars, descending));
        assert_eq!(stars(true), "Stars, sorted from high to low");
        assert_eq!(stars(false), "Stars, sorted from low to high");
        let title = |descending| header_label(Column::Title, (Column::Title, descending));
        assert_eq!(title(false), "Title, sorted from A to Z");
        assert_eq!(title(true), "Title, sorted from Z to A");
        assert_eq!(header_label(Column::Bpm, (Column::Stars, true)), "BPM");
    }

    #[gpui_kit::test]
    fn the_drawn_list_follows_its_width_and_keeps_the_keyboard_at_home(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("list-width");
        cx.update(gpui_kit::init);
        let store = cx.new(|_| osu.store());
        let art = cx.new(|_| Art::default());
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let home = cx.focus_handle();
            let list = cx.new(|cx| MapList::new(store, art, home.clone(), false, window, cx));
            shown = Some((list.clone(), home));
            Root::new(list, window, cx)
        });
        let (list, home) = shown.unwrap();
        cx.update(|window, _| window.activate_window());
        cx.simulate_resize(size(px(1000.), px(600.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("sort-CS").is_some());

        cx.simulate_resize(size(px(496.), px(600.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("sort-CS").is_none());
        assert!(cx.debug_bounds("sort-AR").is_some());

        let header = cx.debug_bounds("sort-AR").unwrap().center();
        cx.simulate_click(header, Modifiers::default());
        assert!(cx.update(|window, _| home.is_focused(window)));
        assert_eq!(list.read_with(cx, |list, _| list.sort), (Column::Ar, true));
    }
}
