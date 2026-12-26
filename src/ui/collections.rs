//! Collections: the player's lists on the left, their beatmaps on the right.

use std::collections::HashSet;
use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{count, duration, empty, header, icon, number, star_pill, thousands};
use crate::filter::Filter;
use crate::osu::collection_db::{combine, free_name, Collection, Combine};
use crate::osu::osu_db::Beatmap;
use crate::store::{Library, Store, StoreEvent};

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

type MenuAction = Box<dyn Fn(&mut CollectionsView, &mut Window, &mut Context<CollectionsView>)>;

/// What the name being typed is for.
#[derive(Debug, Clone)]
enum Naming {
    Rename(usize),
    /// A new collection with these beatmaps.
    New(Vec<String>),
}

pub struct CollectionsView {
    store: Entity<Store>,
    /// Chosen collections. None means every installed beatmap.
    chosen: Vec<usize>,
    naming: Option<Naming>,
    name: Entity<InputState>,
    search: Entity<InputState>,
    sort: (Column, bool),
    /// Indices of the visible beatmaps, already filtered and sorted.
    rows: Vec<usize>,
    marked: HashSet<usize>,
    /// Row where a Shift+click range starts.
    anchor: usize,
    list_scroll: UniformListScrollHandle,
    map_scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl CollectionsView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search: artist, mapper, stars>6 ar>=9")
        });
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Collection name"));
        let subscriptions = vec![
            cx.subscribe(&store, |this: &mut Self, _, event, cx| match event {
                StoreEvent::Loaded => {
                    this.marked.clear();
                    this.collections_changed(cx);
                }
                StoreEvent::CollectionsChanged => this.collections_changed(cx),
                StoreEvent::Train(_) => {}
            }),
            cx.subscribe(&search, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.refresh(cx);
                    this.map_scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
            }),
            cx.subscribe(&name, |this: &mut Self, _, event, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.confirm_name(cx);
                }
                cx.notify();
            }),
        ];
        Self {
            store,
            chosen: Vec::new(),
            naming: None,
            name,
            search,
            sort: (Column::Stars, true),
            rows: Vec::new(),
            marked: HashSet::new(),
            anchor: 0,
            list_scroll: UniformListScrollHandle::new(),
            map_scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn collections_changed(&mut self, cx: &mut Context<Self>) {
        let total = self.store.read(cx).library.collections().len();
        self.chosen.retain(|ix| *ix < total);
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let filter = Filter::parse(&self.search.read(cx).value());
        let mut rows: Vec<usize> = if self.chosen.is_empty() {
            (0..library.maps.len()).collect()
        } else {
            combine(Combine::Merge, &pick(&library, &self.chosen))
                .iter()
                .filter_map(|md5| library.map(md5))
                .collect()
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
        // Marks on beatmaps that can't be seen would be a surprise later.
        let visible: HashSet<usize> = rows.iter().copied().collect();
        self.marked.retain(|ix| visible.contains(ix));
        self.rows = rows;
        cx.notify();
    }

    fn choose(&mut self, target: Option<usize>, add: bool, cx: &mut Context<Self>) {
        match target {
            None => self.chosen.clear(),
            Some(ix) if add => {
                if self.chosen.contains(&ix) {
                    self.chosen.retain(|c| *c != ix);
                } else {
                    self.chosen.push(ix);
                    self.chosen.sort_unstable();
                }
            }
            Some(ix) => self.chosen = vec![ix],
        }
        self.marked.clear();
        self.refresh(cx);
        self.map_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn sort_by(&mut self, column: Column, cx: &mut Context<Self>) {
        // Numbers start from the highest; names go from A to Z.
        self.sort = match self.sort {
            (current, descending) if current == column => (column, !descending),
            _ => (column, column != Column::Title),
        };
        self.refresh(cx);
    }

    /// Click marks one beatmap, Ctrl adds or removes it, Shift marks a range.
    fn mark(&mut self, row: usize, modifiers: Modifiers, cx: &mut Context<Self>) {
        let map = self.rows[row];
        if modifiers.shift {
            let (from, to) = (self.anchor.min(row), self.anchor.max(row));
            let range = self.rows.iter().skip(from).take(to - from + 1);
            self.marked.extend(range);
        } else {
            let only_one = self.marked.len() == 1 && self.marked.contains(&map);
            if !modifiers.control && !only_one {
                self.marked.clear();
            }
            if !self.marked.remove(&map) {
                self.marked.insert(map);
            }
            self.anchor = row;
        }
        cx.notify();
    }

    fn marked_md5s(&self, cx: &App) -> Vec<String> {
        let library = &self.store.read(cx).library;
        let marked = self.rows.iter().filter(|ix| self.marked.contains(ix));
        marked.map(|ix| library.maps[*ix].md5.clone()).collect()
    }

    fn start_naming(
        &mut self,
        naming: Naming,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.naming = Some(naming);
        self.name.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Why the typed name can't be used, if it can't.
    fn name_problem(&self, cx: &App) -> Option<&'static str> {
        let name = self.name.read(cx).value();
        let name = name.trim();
        if name.is_empty() {
            return Some("Type a name");
        }
        let own = match self.naming {
            Some(Naming::Rename(ix)) => Some(ix),
            _ => None,
        };
        let collections = self.store.read(cx).library.collections();
        let taken = |(ix, c): (usize, &Collection)| c.name == name && Some(ix) != own;
        collections
            .iter()
            .enumerate()
            .any(taken)
            .then_some("That name is taken")
    }

    fn confirm_name(&mut self, cx: &mut Context<Self>) {
        if self.name_problem(cx).is_some() {
            return;
        }
        let Some(naming) = self.naming.clone() else {
            return;
        };
        let name = self.name.read(cx).value().trim().to_owned();
        let saved = self.store.update(cx, |store, cx| match naming {
            Naming::Rename(ix) => {
                store.edit_collections(format!("Renamed to {name}"), |c| c[ix].name = name, cx)
            }
            Naming::New(beatmap_md5s) => store.edit_collections(
                format!(
                    "Created {name} with {}",
                    count(beatmap_md5s.len(), "beatmap", "beatmaps")
                ),
                |c| c.push(Collection { name, beatmap_md5s }),
                cx,
            ),
        });
        if saved {
            self.naming = None;
        }
        cx.notify();
    }

    fn duplicate(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            let mut copy = store.library.collections()[ix].clone();
            copy.name = free_name(&copy.name, store.library.collections());
            store.edit_collections(
                format!("Created {}", copy.name),
                |c| c.insert(ix + 1, copy),
                cx,
            );
        });
    }

    fn delete(&mut self, targets: &[usize], cx: &mut Context<Self>) {
        let done = match targets {
            [ix] => format!(
                "Deleted {}",
                self.store.read(cx).library.collections()[*ix].name
            ),
            _ => format!("Deleted {} collections", targets.len()),
        };
        let saved = self.store.update(cx, |store, cx| {
            let change = |c: &mut Vec<Collection>| {
                let mut ix = 0;
                c.retain(|_| {
                    ix += 1;
                    !targets.contains(&(ix - 1))
                });
            };
            store.edit_collections(done, change, cx)
        });
        if saved {
            self.choose(None, false, cx);
        }
    }

    fn remove_missing(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            let library = store.library.clone();
            store.edit_collections(
                format!(
                    "Removed {} from {}",
                    count(library.missing(ix), "missing beatmap", "missing beatmaps"),
                    library.collections()[ix].name
                ),
                |c| c[ix].beatmap_md5s.retain(|md5| library.map(md5).is_some()),
                cx,
            );
        });
    }

    fn add_marked_to(&mut self, ix: usize, cx: &mut Context<Self>) {
        let md5s = self.marked_md5s(cx);
        self.store.update(cx, |store, cx| {
            let target = &store.library.collections()[ix];
            let new: Vec<_> = md5s
                .into_iter()
                .filter(|md5| !target.beatmap_md5s.contains(md5))
                .collect();
            store.edit_collections(
                format!(
                    "Added {} to {}",
                    count(new.len(), "beatmap", "beatmaps"),
                    target.name
                ),
                |c| c[ix].beatmap_md5s.extend(new),
                cx,
            );
        });
    }

    fn remove_marked(&mut self, cx: &mut Context<Self>) {
        let md5s: HashSet<String> = self.marked_md5s(cx).into_iter().collect();
        let chosen = self.chosen.clone();
        self.store.update(cx, |store, cx| {
            store.edit_collections(
                format!("Removed {}", count(md5s.len(), "beatmap", "beatmaps")),
                |c| {
                    for ix in chosen {
                        c[ix].beatmap_md5s.retain(|md5| !md5s.contains(md5));
                    }
                },
                cx,
            );
        });
    }

    /// The actions for `targets`, for the menu button and the right click.
    fn collection_menu(
        menu: PopupMenu,
        view: &Entity<Self>,
        targets: Vec<usize>,
        cx: &App,
    ) -> PopupMenu {
        let library = view.read(cx).store.read(cx).library.clone();
        let action = |label: String, icon_name: &str, run: MenuAction| {
            let view = view.clone();
            PopupMenuItem::new(label)
                .icon(icon(icon_name))
                .on_click(move |_, window, cx| view.update(cx, |this, cx| run(this, window, cx)))
        };
        let create = |label: &str, icon_name: &str, suffix: &str, md5s: Vec<String>| {
            let first = &library.collections()[targets[0]].name;
            let name = free_name(&format!("{first} ({suffix})"), library.collections());
            let label = format!("{label} ({})", thousands(md5s.len()));
            let is_empty = md5s.is_empty();
            action(
                label,
                icon_name,
                Box::new(move |this, window, cx| {
                    this.start_naming(Naming::New(md5s.clone()), name.clone(), window, cx)
                }),
            )
            .disabled(is_empty)
        };

        let sources = pick(&library, &targets);
        let used: HashSet<&String> = sources.iter().flat_map(|c| &c.beatmap_md5s).collect();
        let others: Vec<String> = library
            .maps
            .iter()
            .map(|m| &m.md5)
            .filter(|md5| !used.contains(md5))
            .cloned()
            .collect();

        let menu = if let [ix] = targets[..] {
            let name = library.collections()[ix].name.clone();
            let missing = library.missing(ix);
            menu.item(action(
                "Rename".into(),
                "pencil",
                Box::new(move |this, window, cx| {
                    this.start_naming(Naming::Rename(ix), name.clone(), window, cx)
                }),
            ))
            .item(action(
                "Duplicate".into(),
                "copy",
                Box::new(move |this, _, cx| this.duplicate(ix, cx)),
            ))
            .item(
                action(
                    format!("Remove missing beatmaps ({})", thousands(missing)),
                    "eraser",
                    Box::new(move |this, _, cx| this.remove_missing(ix, cx)),
                )
                .disabled(missing == 0),
            )
        } else {
            let combined = |how| combine(how, &sources);
            menu.item(create("Merge", "merge", "merged", combined(Combine::Merge)))
                .item(create(
                    "Only beatmaps in all of them",
                    "squares-intersect",
                    "common",
                    combined(Combine::Common),
                ))
                .item(create(
                    "Only beatmaps in one of them",
                    "squares-exclude",
                    "unique",
                    combined(Combine::Unique),
                ))
        };
        let delete = match targets.len() {
            1 => "Delete".to_owned(),
            n => format!("Delete {n} collections"),
        };
        menu.item(create(
            "Everything not in here",
            "contrast",
            "inverse",
            others,
        ))
        .separator()
        .item(action(
            delete,
            "trash",
            Box::new(move |this, _, cx| this.delete(&targets, cx)),
        ))
    }

    /// Row 0 is "All beatmaps"; the others are the collections.
    fn render_collection(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let library = self.store.read(cx).library.clone();
        let target = row.checked_sub(1);
        let (name, total, missing) = match target {
            None => ("All beatmaps".to_owned(), library.maps.len(), 0),
            Some(ix) => {
                let c = &library.collections()[ix];
                (c.name.clone(), c.beatmap_md5s.len(), library.missing(ix))
            }
        };
        let active = match target {
            None => self.chosen.is_empty(),
            Some(ix) => self.chosen.contains(&ix),
        };
        let view = cx.entity();
        let theme = cx.theme();
        let item = h_flex()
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
                        el.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("{} missing", thousands(missing))),
                        )
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(thousands(total)),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.choose(target, event.modifiers().control, cx)
            }));
        let item = match target {
            None => item.into_any_element(),
            Some(ix) => {
                // A right click outside the choice acts on that row alone.
                let targets = if active {
                    self.chosen.clone()
                } else {
                    vec![ix]
                };
                item.context_menu(move |menu, _, cx| {
                    Self::collection_menu(menu, &view, targets.clone(), cx)
                })
                .into_any_element()
            }
        };
        div()
            .w_full()
            .px_2()
            .pb(px(2.))
            .child(item)
            .into_any_element()
    }

    fn render_list_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let targets = self.chosen.clone();
        let theme = cx.theme();
        h_flex()
            .flex_shrink_0()
            .h(px(42.))
            .pl_5()
            .pr_3()
            .gap_1()
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(match self.chosen.len() {
                        0 | 1 => "Ctrl+click to choose several".to_owned(),
                        n => format!("{n} chosen"),
                    }),
            )
            .child(
                Button::new("new-collection")
                    .ghost()
                    .small()
                    .icon(icon("plus"))
                    .accessibility_label("New collection")
                    .tooltip("New collection")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let collections = this.store.read(cx).library.collections();
                        let name = free_name("New collection", collections);
                        this.start_naming(Naming::New(Vec::new()), name, window, cx)
                    })),
            )
            .child(
                Button::new("collection-actions")
                    .ghost()
                    .small()
                    .icon(icon("ellipsis"))
                    .accessibility_label("Actions for the chosen collections")
                    .disabled(self.chosen.is_empty())
                    .dropdown_menu(move |menu, _, cx| {
                        Self::collection_menu(menu, &view, targets.clone(), cx)
                    }),
            )
    }

    fn render_naming(&self, naming: &Naming, cx: &mut Context<Self>) -> impl IntoElement {
        let problem = self.name_problem(cx);
        let (label, confirm) = match naming {
            Naming::Rename(_) => ("Rename collection".to_owned(), "Rename"),
            Naming::New(md5s) if md5s.is_empty() => ("New empty collection".to_owned(), "Create"),
            Naming::New(md5s) => (
                format!(
                    "New collection with {}",
                    count(md5s.len(), "beatmap", "beatmaps")
                ),
                "Create",
            ),
        };
        let theme = cx.theme();
        v_flex()
            .flex_shrink_0()
            .mx_2()
            .mb_2()
            .p_3()
            .gap_2()
            .rounded(theme.radius)
            .bg(theme.secondary)
            .child(div().text_xs().child(label))
            .child(Input::new(&self.name).small())
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(theme.warning)
                            .children(problem),
                    )
                    .child(
                        Button::new("cancel-name")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.naming = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-name")
                            .primary()
                            .small()
                            .label(confirm)
                            .disabled(problem.is_some())
                            .on_click(cx.listener(|this, _, _, cx| this.confirm_name(cx))),
                    ),
            )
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
        let ix = self.rows[row];
        let map = &library.maps[ix];
        let marked = self.marked.contains(&ix);
        let store = self.store.clone();
        let chosen = map.clone();
        let theme = cx.theme();
        h_flex()
            .id(row)
            .w_full()
            .h(px(50.))
            .px_5()
            .gap_3()
            .when(marked, |el| el.bg(theme.primary.opacity(0.14)))
            .when(!marked, |el| el.hover(|s| s.bg(theme.list_hover)))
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
                        cx.stop_propagation();
                        store.update(cx, |_, cx| {
                            cx.emit(StoreEvent::Train(Box::new(chosen.clone())))
                        });
                    }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.mark(row, event.modifiers(), cx)
            }))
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
                    "This collection is empty, or its beatmaps are not on your PC. See the \
                     Downloads section.",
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
                    .h(px(42.))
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

    /// Actions for the marked beatmaps.
    fn render_mark_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let all = self.marked.len() == self.rows.len();
        let theme = cx.theme();
        h_flex()
            .flex_shrink_0()
            .px_5()
            .py_3()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .child(div().flex_1().child(format!(
                "{} selected",
                count(self.marked.len(), "beatmap", "beatmaps")
            )))
            .child(
                Button::new("mark-all")
                    .ghost()
                    .small()
                    .label(if all { "Clear" } else { "Select all" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.marked = if all {
                            HashSet::new()
                        } else {
                            this.rows.iter().copied().collect()
                        };
                        cx.notify();
                    })),
            )
            .when(!self.chosen.is_empty(), |el| {
                el.child(
                    Button::new("remove-marked")
                        .outline()
                        .small()
                        .label("Remove from collection")
                        .on_click(cx.listener(|this, _, _, cx| this.remove_marked(cx))),
                )
            })
            .child(
                Button::new("add-marked")
                    .primary()
                    .small()
                    .label("Add to collection")
                    .dropdown_caret(true)
                    .dropdown_menu(move |menu, _, cx| {
                        let library = view.read(cx).store.read(cx).library.clone();
                        let new = view.clone();
                        let menu = menu
                            .scrollable(true)
                            .max_h(px(360.))
                            .item(
                                PopupMenuItem::new("New collection")
                                    .icon(icon("plus"))
                                    .on_click(move |_, window, cx| {
                                        new.update(cx, |this, cx| {
                                            let collections =
                                                this.store.read(cx).library.collections();
                                            let name = free_name("New collection", collections);
                                            let md5s = this.marked_md5s(cx);
                                            this.start_naming(Naming::New(md5s), name, window, cx)
                                        })
                                    }),
                            )
                            .separator();
                        let targets = library.collections().iter().enumerate();
                        targets.fold(menu, |menu, (ix, c)| {
                            let view = view.clone();
                            menu.item(PopupMenuItem::new(c.name.clone()).on_click(
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| this.add_marked_to(ix, cx))
                                },
                            ))
                        })
                    }),
            )
    }
}

fn pick<'a>(library: &'a Library, targets: &[usize]) -> Vec<&'a Collection> {
    targets
        .iter()
        .filter_map(|ix| library.collections().get(*ix))
        .collect()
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
        let title = match &self.chosen[..] {
            [] => "All beatmaps".to_owned(),
            [ix] => library.collections()[*ix].name.clone(),
            many => format!("{} collections", many.len()),
        };
        let summary = count(self.rows.len(), "beatmap", "beatmaps");
        let maps = self.render_maps(cx);
        let list_header = self.render_list_header(cx).into_any_element();
        let naming = self.naming.clone();
        let naming = naming.map(|n| self.render_naming(&n, cx).into_any_element());
        let mark_bar =
            (!self.marked.is_empty()).then(|| self.render_mark_bar(cx).into_any_element());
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
                        v_flex()
                            .w(px(256.))
                            .flex_shrink_0()
                            .h_full()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(list_header)
                            .children(naming)
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .child(
                                        uniform_list(
                                            "collections",
                                            library.collections().len() + 1,
                                            cx.processor(|this, range: Range<usize>, _, cx| {
                                                range
                                                    .map(|row| this.render_collection(row, cx))
                                                    .collect()
                                            }),
                                        )
                                        .track_scroll(&self.list_scroll)
                                        .size_full(),
                                    )
                                    .vertical_scrollbar(&self.list_scroll),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(div().flex_1().min_h_0().child(maps))
                            .children(mark_bar),
                    ),
            )
    }
}
