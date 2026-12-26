//! Collections: the player's lists on the left, their beatmaps on the right.

use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{count, duration, empty, header, icon, number, star_pill, thousands};
use crate::filter::Filter;
use crate::osu::osu_db::Beatmap;
use crate::store::{Store, StoreEvent};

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
            Column::Title => "Beatmap",
            Column::Bpm => "BPM",
            Column::Ar => "AR",
            Column::Od => "OD",
            Column::Cs => "CS",
            Column::Length => "Length",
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

pub struct CollectionsView {
    store: Entity<Store>,
    /// `None` shows every installed beatmap.
    selected: Option<usize>,
    search: Entity<InputState>,
    sort: (Column, bool),
    /// Indices of the visible beatmaps, already filtered and sorted.
    rows: Vec<usize>,
    list_scroll: UniformListScrollHandle,
    map_scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl CollectionsView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search: artist, mapper, stars>6 ar>=9")
        });
        let subscriptions = vec![
            cx.subscribe(&store, |this: &mut Self, _, event, cx| {
                if let StoreEvent::Loaded = event {
                    let total = this.store.read(cx).library.collections.len();
                    this.selected = this.selected.filter(|ix| *ix < total);
                    this.refresh(cx);
                }
            }),
            cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.refresh(cx);
                }
            }),
        ];
        Self {
            store,
            selected: None,
            search,
            sort: (Column::Stars, true),
            rows: Vec::new(),
            list_scroll: UniformListScrollHandle::new(),
            map_scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let filter = Filter::parse(&self.search.read(cx).value());
        let mut rows = match self.selected.and_then(|ix| library.collections.get(ix)) {
            Some(collection) => library.installed(collection),
            None => (0..library.maps.len()).collect(),
        };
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
        self.rows = rows;
        self.map_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn select(&mut self, selected: Option<usize>, cx: &mut Context<Self>) {
        self.selected = selected;
        self.refresh(cx);
    }

    fn sort_by(&mut self, column: Column, cx: &mut Context<Self>) {
        // Numbers start from the highest; names go from A to Z.
        self.sort = match self.sort {
            (current, descending) if current == column => (column, !descending),
            _ => (column, column != Column::Title),
        };
        self.refresh(cx);
    }

    /// Row 0 is "All beatmaps"; the others are the collections.
    fn render_collection(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let library = self.store.read(cx).library.clone();
        let target = row.checked_sub(1);
        let (name, total, missing) = match target {
            None => ("All beatmaps".to_owned(), library.maps.len(), 0),
            Some(ix) => {
                let c = &library.collections[ix];
                (c.name.clone(), c.beatmap_md5s.len(), library.missing(ix))
            }
        };
        let active = self.selected == target;
        let theme = cx.theme();
        div()
            .w_full()
            .px_2()
            .pb(px(2.))
            .child(
                h_flex()
                    .id(row)
                    .h(px(46.))
                    .px_3()
                    .gap_3()
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .when(active, |el| el.bg(theme.list_active))
                    .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .when(active, |el| el.font_weight(FontWeight::MEDIUM))
                                    .child(name),
                            )
                            .when(missing > 0, |el| {
                                el.child(div().text_xs().text_color(theme.warning).child(count(
                                    missing,
                                    "beatmap missing",
                                    "beatmaps missing",
                                )))
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(thousands(total)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select(target, cx))),
            )
            .into_any_element()
    }

    fn render_column_header(&self, column: Column, cx: &mut Context<Self>) -> Stateful<Div> {
        let (current, descending) = self.sort;
        let theme = cx.theme();
        h_flex()
            .id(column.label())
            .h_full()
            .gap_1()
            .cursor_pointer()
            .hover(|s| s.text_color(theme.foreground))
            .child(column.label())
            .when(current == column, |el| {
                el.text_color(theme.foreground).child(
                    icon(if descending {
                        "chevron-down"
                    } else {
                        "chevron-up"
                    })
                    .size_3(),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
    }

    fn render_map(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let library = self.store.read(cx).library.clone();
        let map = &library.maps[self.rows[row]];
        let store = self.store.clone();
        let chosen = map.clone();
        let theme = cx.theme();
        h_flex()
            .id(row)
            .w_full()
            .h(px(50.))
            .px_5()
            .gap_3()
            .hover(|s| s.bg(theme.list_hover))
            .child(div().w(px(70.)).child(star_pill(map.stars)))
            .child(map_name(map, cx))
            .children(Column::NUMBERS.map(|column| {
                let value = match column {
                    Column::Bpm => format!("{:.0}", map.bpm),
                    Column::Ar => number(map.ar),
                    Column::Od => number(map.od),
                    Column::Cs => number(map.cs),
                    _ => duration(map.length_secs),
                };
                div().w(px(48.)).flex_shrink_0().child(value)
            }))
            .child(
                Button::new("train")
                    .ghost()
                    .small()
                    .icon(icon("gauge"))
                    .accessibility_label("Open in Trainer")
                    .tooltip("Open in Trainer")
                    .on_click(move |_, _, cx| {
                        store.update(cx, |_, cx| {
                            cx.emit(StoreEvent::Train(Box::new(chosen.clone())))
                        });
                    }),
            )
            .into_any_element()
    }

    fn render_maps(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.rows.is_empty() {
            return if self.store.read(cx).loading {
                empty("refresh-cw", "Reading your beatmaps…", "", cx)
            } else if self.search.read(cx).value().is_empty() {
                empty(
                    "library",
                    "No beatmaps installed here",
                    "The beatmaps in this collection are not on your PC. See the Downloads section.",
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
            .into_any_element();
        }
        let headers: Vec<_> = Column::NUMBERS
            .into_iter()
            .map(|c| self.render_column_header(c, cx).w(px(48.)).flex_shrink_0())
            .collect();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h(px(34.))
                    .px_5()
                    .gap_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.render_column_header(Column::Stars, cx).w(px(70.)))
                    .child(self.render_column_header(Column::Title, cx).flex_1())
                    .children(headers)
                    .child(div().w(px(24.))),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "maps",
                            self.rows.len(),
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                range.map(|row| this.render_map(row, cx)).collect()
                            }),
                        )
                        .track_scroll(&self.map_scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.map_scroll),
            )
            .into_any_element()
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
                .child(format!("{} - {}", map.artist, map.title)),
        )
        .child(
            div()
                .truncate()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format!("{} · {}", map.difficulty, map.creator)),
        )
}

impl Render for CollectionsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let library = self.store.read(cx).library.clone();
        let title = self
            .selected
            .and_then(|ix| library.collections.get(ix))
            .map_or_else(|| "All beatmaps".to_owned(), |c| c.name.clone());
        let summary = count(self.rows.len(), "beatmap", "beatmaps");
        let maps = self.render_maps(cx);
        let search = Input::new(&self.search)
            .w(px(340.))
            .prefix(
                icon("search")
                    .size_4()
                    .text_color(cx.theme().muted_foreground),
            )
            .cleanable(true);

        v_flex()
            .size_full()
            .child(header(title, summary, search.into_any_element(), cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(
                        div()
                            .relative()
                            .w(px(256.))
                            .flex_shrink_0()
                            .h_full()
                            .pt_2()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(
                                uniform_list(
                                    "collections",
                                    library.collections.len() + 1,
                                    cx.processor(|this, range: Range<usize>, _, cx| {
                                        range.map(|row| this.render_collection(row, cx)).collect()
                                    }),
                                )
                                .track_scroll(&self.list_scroll)
                                .size_full(),
                            )
                            .vertical_scrollbar(&self.list_scroll),
                    )
                    .child(div().flex_1().min_w_0().h_full().child(maps)),
            )
    }
}
