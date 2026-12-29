//! Collections: the player's lists on the left, their beatmaps in the middle
//! and the details of the selection on the right.

use std::collections::HashSet;
use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

mod drag;

pub use drag::cancel_on_escape as cancel_drag_on_escape;

use super::art::Art;
use super::confirm::{self, Question, Request};
use super::details::Details;
use super::map_list::{menu_item, DraggedMaps, MapList, MapListEvent};
use super::motion::{self, Tween};
use super::split::{self, Part, SidePanel};
use super::{clipped, count, empty, icon, panel, panel_header, tab_stop, thousands, RING_WIDTH};
use crate::links::MapLink;
use crate::osu::collection_db::{combine, free_name, remove_beatmaps, Collection, Combine};
use crate::store::{Library, Store, StoreEvent};

type MenuAction = Box<dyn Fn(&mut CollectionsView, &mut Window, &mut Context<CollectionsView>)>;

/// What the name being typed is for.
#[derive(Debug, Clone)]
enum Naming {
    Rename(usize),
    /// A new collection with these beatmaps.
    New(Vec<String>),
}

/// The narrowest the list of beatmaps gets beside the panels.
const LIST_MIN: f32 = 480.0;

/// The row that holds the screen.
const SPLIT: split::RowSpec = split::RowSpec {
    id: "collections",
    left: Some((SidePanel::Collections, "Collections")),
    main: split::MainPart {
        name: "Beatmaps",
        min_width: LIST_MIN,
    },
    right: Some((SidePanel::BeatmapDetails, "Details")),
};

pub struct CollectionsView {
    store: Entity<Store>,
    art: Entity<Art>,
    home: FocusHandle,
    pub list: Entity<MapList>,
    details: Details,
    /// Collections with the beatmap in the details.
    found_in: Vec<usize>,
    /// Chosen collections. None means every installed beatmap.
    chosen: Vec<usize>,
    naming: Option<Naming>,
    name: Entity<InputState>,
    drag: drag::Drag,
    /// How dark the screen is behind the name box.
    dim: Tween,
    list_scroll: UniformListScrollHandle,
    /// Has the keyboard when the collections are reached with Tab.
    list_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl CollectionsView {
    /// Brings the list of beatmaps into view, in a window that shows one part
    /// at a time.
    pub fn show_list(cx: &mut App) {
        split::show(&SPLIT, Part::Main, cx);
    }

    pub fn new(
        store: Entity<Store>,
        art: Entity<Art>,
        home: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let list =
            cx.new(|cx| MapList::new(store.clone(), art.clone(), home.clone(), false, window, cx));
        let view = cx.entity();
        list.update(cx, |list, _| {
            list.set_empty_collection_hint(Self::empty_collection_hint);
            list.set_menu(move |menu, window, cx| Self::map_menu(menu, &view, window, cx))
        });
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Collection name"));
        let subscriptions = vec![
            cx.subscribe(&store, |this: &mut Self, _, event, cx| {
                if let StoreEvent::Loaded | StoreEvent::CollectionsChanged = event {
                    this.forget_drag();
                    this.collections_changed(cx);
                }
            }),
            cx.subscribe(&list, |this: &mut Self, _, event, cx| match event {
                MapListEvent::Selected => this.show_selection(cx),
                MapListEvent::Opened => this.open_in_trainer(cx),
                MapListEvent::Clicked => {}
            }),
            cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.confirm_name(window, cx);
                }
                cx.notify();
            }),
        ];
        Self {
            store,
            art,
            home,
            list,
            details: Details::new(),
            found_in: Vec::new(),
            chosen: Vec::new(),
            naming: None,
            name,
            drag: drag::Drag::default(),
            dim: Tween::at(0.0),
            list_scroll: UniformListScrollHandle::new(),
            list_focus: cx.focus_handle().tab_stop(true),
            _subscriptions: subscriptions,
        }
    }

    /// Beatmaps can't be dragged from a part that is out of sight.
    fn empty_collection_hint(window: &Window) -> &'static str {
        if split::shows_one_part_at_a_time(window, &SPLIT) {
            "Use Add to collection on a beatmap to add it here."
        } else {
            "Drag beatmaps onto it on the left to add them."
        }
    }

    fn collections_changed(&mut self, cx: &mut Context<Self>) {
        let total = self.store.read(cx).library.collections().len();
        self.chosen.retain(|ix| *ix < total);
        let chosen = self.chosen.clone();
        self.list
            .update(cx, |list, cx| list.show_collections(chosen, cx));
        self.show_selection(cx);
    }

    /// Updates the details and what is behind the window.
    fn show_selection(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let selected = self.list.read(cx).selected();
        let maps: Vec<_> = selected
            .iter()
            .map(|ix| library.maps[*ix].clone())
            .collect();
        let path = maps.first().map(|map| library.map_path(map));
        if let Some(path) = path.clone() {
            self.store.update(cx, |store, cx| store.look_at(path, cx));
        }
        let unknown = self.list.read(cx).selected_unknown();
        self.details.set(maps, unknown, path);
        let single = self.details.single().map(|map| map.md5.as_str());
        self.found_in = match single.or_else(|| self.details.single_unknown()) {
            Some(md5) => collections_with(&library, md5),
            None => Vec::new(),
        };
        cx.notify();
    }

    fn open_in_trainer(&mut self, cx: &mut Context<Self>) {
        if let Some(map) = self.details.single().cloned() {
            self.store.update(cx, |_, cx| {
                cx.emit(StoreEvent::Train(Box::new(map)));
            });
        }
    }

    /// Handles a key that nothing else wanted. Returns whether it was used.
    pub fn key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.naming.is_some() {
            if key.key == "escape" {
                self.stop_naming(window, cx);
                return true;
            }
            return false;
        }
        match key.key.as_str() {
            "enter" => self.open_in_trainer(cx),
            "delete" if !self.chosen.is_empty() => self.remove_marked(cx),
            "f2" => {
                let [ix] = self.chosen[..] else { return false };
                let name = self.store.read(cx).library.collections()[ix].name.clone();
                self.start_naming(Naming::Rename(ix), name, window, cx);
            }
            _ => return false,
        }
        true
    }

    pub fn is_naming(&self) -> bool {
        self.naming.is_some()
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
        self.collections_changed(cx);
    }

    /// Up and Down choose the collection above or below.
    fn list_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let step = match event.keystroke.key.as_str() {
            "up" => -1,
            "down" => 1,
            _ => return,
        };
        cx.stop_propagation();
        self.step_choice(step, cx);
    }

    /// Chooses only the row `step` rows away, stopping at both ends.
    fn step_choice(&mut self, step: isize, cx: &mut Context<Self>) {
        // With several chosen, it steps out from the edge on that side.
        let from = if step < 0 {
            self.chosen.first()
        } else {
            self.chosen.last()
        };
        // Row 0 is "All beatmaps", so the last row is the number of them.
        let row = from.map_or(0, |ix| ix + 1);
        let last_row = self.store.read(cx).library.collections().len();
        let row = row.saturating_add_signed(step).min(last_row);
        self.choose(row.checked_sub(1), false, cx);
        self.list_scroll
            .scroll_to_item(row, ScrollStrategy::Nearest);
    }

    fn marked_md5s(&self, cx: &App) -> Vec<String> {
        self.list.read(cx).selected_md5s(cx)
    }

    fn start_naming(
        &mut self,
        naming: Naming,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.naming = Some(naming);
        self.dim.go(1.0, motion::FAST);
        self.name.update(cx, |input, cx| {
            input.set_value(name, window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    fn stop_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.naming = None;
        self.dim.go(0.0, motion::FAST);
        self.home.focus(window, cx);
        cx.notify();
    }

    fn name_marked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let md5s = self.marked_md5s(cx);
        let name = free_name("New collection", self.store.read(cx).library.collections());
        self.start_naming(Naming::New(md5s), name, window, cx);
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

    fn confirm_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            self.stop_naming(window, cx);
        }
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

    /// Asks before deleting. The beatmaps themselves stay.
    fn ask_to_delete(&mut self, targets: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let doomed: Vec<Collection> = pick(&library, targets).into_iter().cloned().collect();
        let rows = doomed
            .iter()
            .map(|c| {
                let maps = count(c.beatmap_md5s.len(), "beatmap", "beatmaps");
                (c.name.clone(), maps)
            })
            .collect();
        let (what, whose) = match doomed.len() {
            0 => return,
            1 => ("collection", "its"),
            _ => ("collections", "their"),
        };
        let (view, targets) = (cx.entity(), targets.to_vec());
        let title = match doomed.len() {
            1 => "Delete this collection?".to_owned(),
            n => format!("Delete {n} collections?"),
        };
        let request = Request {
            question: Question {
                title,
                message: format!(
                    "Only the {what} will be deleted. The files of {whose} beatmaps stay."
                ),
                rows,
                action: match doomed.len() {
                    1 => "delete".to_owned(),
                    n => format!("delete {n} collections"),
                },
            },
            extra: None,
            run: Box::new(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    // They may have changed while the question was open.
                    let library = this.store.read(cx).library.clone();
                    if pick(&library, &targets).into_iter().eq(&doomed) {
                        this.delete(&targets, cx);
                    }
                });
            }),
        };
        confirm::ask(request, window, cx);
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

    /// One hash per line, of the selected beatmaps that are not installed.
    fn copy_unknown_hashes(&mut self, cx: &mut Context<Self>) {
        let hashes = self.list.read(cx).selected_unknown().join("\n");
        cx.write_to_clipboard(ClipboardItem::new_string(hashes));
    }

    fn remove_label(&self) -> &'static str {
        if self.chosen.len() == 1 {
            "Remove from this collection"
        } else {
            "Remove from these collections"
        }
    }

    /// Takes the selected beatmaps, installed or not, out of the chosen
    /// collections.
    fn remove_marked(&mut self, cx: &mut Context<Self>) {
        let mut md5s: HashSet<String> = self.marked_md5s(cx).into_iter().collect();
        md5s.extend(self.list.read(cx).selected_unknown());
        let chosen = self.chosen.clone();
        self.store.update(cx, |store, cx| {
            store.edit_collections(
                format!("Removed {}", count(md5s.len(), "beatmap", "beatmaps")),
                |collections| {
                    let collections = collections.iter_mut().enumerate();
                    let chosen = collections.filter(|(ix, _)| chosen.contains(ix));
                    remove_beatmaps(chosen.map(|(_, c)| c), &md5s)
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
            Box::new(move |this, window, cx| this.ask_to_delete(&targets, window, cx)),
        ))
    }

    /// What a right click on the selected beatmaps offers.
    fn map_menu(
        menu: PopupMenu,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let this = view.read(cx);
        if this.details.only_unknown() {
            let remove = this.remove_label();
            let copy = if this.details.single_unknown().is_some() {
                "Copy hash"
            } else {
                "Copy hashes"
            };
            return menu
                .item(menu_item(copy, "copy", view, |this, _, cx| {
                    this.copy_unknown_hashes(cx)
                }))
                .item(menu_item(remove, "trash", view, |this, _, cx| {
                    this.remove_marked(cx)
                }));
        }
        let single = this.details.single().cloned();
        let in_collection = !this.chosen.is_empty();
        let library = this.store.read(cx).library.clone();
        let menu = match &single {
            Some(map) => {
                let folder = library.map_path(map);
                let link = match map.set_id {
                    id if id > 0 => Some(MapLink::Set(id)),
                    _ => None,
                };
                menu.item(menu_item(
                    "Open in Trainer",
                    "gauge",
                    view,
                    |this, _, cx| this.open_in_trainer(cx),
                ))
                .item(
                    menu_item(
                        "Open beatmap page",
                        "external-link",
                        view,
                        move |_, _, cx| {
                            if let Some(link) = link {
                                cx.open_url(&link.url());
                            }
                        },
                    )
                    .disabled(link.is_none()),
                )
                .item(menu_item(
                    "Show in folder",
                    "folder-open",
                    view,
                    move |_, _, cx| cx.reveal_path(&folder),
                ))
                .separator()
            }
            None => menu,
        };
        let targets = view.clone();
        let menu = menu.submenu("Add to collection", window, cx, move |menu, _, cx| {
            Self::add_menu(menu, &targets, cx)
        });
        if in_collection {
            menu.item(menu_item(
                "Remove from collection",
                "trash",
                view,
                |this, _, cx| this.remove_marked(cx),
            ))
        } else {
            menu
        }
    }

    /// Every collection, to add the selected beatmaps to one.
    fn add_menu(menu: PopupMenu, view: &Entity<Self>, cx: &App) -> PopupMenu {
        let library = view.read(cx).store.read(cx).library.clone();
        let menu = menu
            .scrollable(true)
            .max_h(px(360.))
            .item(menu_item(
                "New collection",
                "plus",
                view,
                |this, window, cx| this.name_marked(window, cx),
            ))
            .separator();
        let targets = library.collections().iter().enumerate();
        targets.fold(menu, |menu, (ix, c)| {
            menu.item(menu_item(
                c.name.clone(),
                "library",
                view,
                move |this, _, cx| this.add_marked_to(ix, cx),
            ))
        })
    }

    /// The name of a row and how many beatmaps it has.
    fn row_text(&self, target: Option<usize>, cx: &App) -> (String, String) {
        let library = &self.store.read(cx).library;
        match target {
            None => ("All beatmaps".to_owned(), thousands(library.maps.len())),
            Some(ix) => {
                let c = &library.collections()[ix];
                let total = c.beatmap_md5s.len();
                let have = total - library.missing(ix);
                let total = if have == total {
                    thousands(total)
                } else {
                    format!("{}/{}", thousands(have), thousands(total))
                };
                (c.name.clone(), total)
            }
        }
    }

    /// Row 0 is "All beatmaps"; the others are the collections.
    fn render_collection(&self, row: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let target = row.checked_sub(1);
        let (name, total) = self.row_text(target, cx);
        let active = match target {
            None => self.chosen.is_empty(),
            Some(ix) => self.chosen.contains(&ix),
        };
        let view = cx.entity();
        let theme = cx.theme();
        let accent = theme.primary;
        let item = h_flex()
            .id(row)
            .debug_selector(move || format!("collection-{row}"))
            .role(Role::ListBoxOption)
            .aria_label(format!("{name}, {total}"))
            .aria_selected(active)
            // What a screen reader follows as the arrows move.
            .when(active && self.chosen.len() <= 1, |el| {
                el.aria_active_descendant()
            })
            .relative()
            .h(px(34.))
            .px_3()
            .gap_2()
            .rounded(theme.radius)
            .overflow_hidden()
            .cursor_pointer()
            .when(active, |el| {
                el.bg(theme.list_active)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(4.))
                            .bg(accent),
                    )
            })
            .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
            .child(clipped(("name", row), name).flex_1())
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(theme.muted_foreground)
                    .child(total),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                let add = event.modifiers().control;
                this.choose(target, add, cx);
                // Ctrl+click is still choosing.
                if !add {
                    split::show(&SPLIT, Part::Main, cx);
                }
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
                self.draggable_collection(item, ix, window, cx)
                    .drag_over::<DraggedMaps>(move |style, _, _, _| style.bg(accent.opacity(0.45)))
                    .on_drop(
                        cx.listener(move |this, _: &DraggedMaps, _, cx| this.add_marked_to(ix, cx)),
                    )
                    .context_menu(move |menu, _, cx| {
                        Self::collection_menu(menu, &view, targets.clone(), cx)
                    })
                    .into_any_element()
            }
        };
        div()
            .w_full()
            .h(px(36.))
            // With the ring of the list, 8px from the side of the panel.
            .px(px(8.) - RING_WIDTH)
            .child(item)
            .into_any_element()
    }

    fn render_collections(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let targets = self.chosen.clone();
        let total = self.store.read(cx).library.collections().len();
        let note = match self.chosen.len() {
            0 | 1 => String::new(),
            n => format!("{n} chosen"),
        };
        let header = panel_header("Collections", note, cx)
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
            );
        let apart = split::shows_one_part_at_a_time(window, &SPLIT);
        // Beatmaps can't be dragged from a part that is out of sight.
        let hint = if apart {
            "Add beatmaps with Add to collection. Drop one collection on another to merge."
        } else {
            "Drag beatmaps here to add them. Drop a collection on another to merge them."
        };
        let muted = cx.theme().muted_foreground;
        panel(cx)
            .size_full()
            .child(header)
            .child(
                tab_stop(div().id("collections-list"), cx)
                    .debug_selector(|| "collections-list".into())
                    .track_focus(&self.list_focus)
                    .role(Role::ListBox)
                    .aria_label("Collections")
                    .on_key_down(cx.listener(Self::list_key_down))
                    // The pointer leaves the keyboard to the screen, where
                    // typing searches.
                    .on_mouse_move(cx.listener(Self::allow_drag_after_threshold))
                    .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                        this.forget_press(cx);
                        this.home.focus(window, cx);
                        window.prevent_default();
                    }))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "collections",
                            total + 1,
                            cx.processor(|this, range: Range<usize>, window, cx| {
                                range
                                    .map(|row| this.render_collection(row, window, cx))
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.list_scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.list_scroll),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_4()
                    .py_3()
                    .text_xs()
                    .text_color(muted)
                    .debug_selector(move || hint.into())
                    .child(hint),
            )
    }

    fn render_details(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = panel(cx).size_full();
        if self.details.is_empty() {
            return card.child(empty(
                "mouse-pointer-2",
                "Select a beatmap",
                "Its details and actions show up here.",
                cx,
            ));
        }
        let art = self.art.clone();
        let details = self.details.render(&art, window, cx);
        // What is known scrolls, so that a short window keeps the actions.
        let known = v_flex()
            .id("known")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(details)
            .child(self.render_found_in(cx));
        card.child(known).child(self.render_actions(cx))
    }

    /// The collections that have the selected beatmap.
    fn render_found_in(&self, cx: &mut Context<Self>) -> Div {
        let library = self.store.read(cx).library.clone();
        let theme = cx.theme();
        let chips: Vec<_> = self
            .found_in
            .iter()
            .filter_map(|ix| Some((*ix, library.collections().get(*ix)?.name.clone())))
            .map(|(ix, name)| {
                tab_stop(div().id(("in", ix)), cx)
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .min_w_0()
                    .max_w_full()
                    // The ring's border makes up the rest of the padding.
                    .px(px(8.) - RING_WIDTH)
                    .rounded_full()
                    .bg(theme.secondary)
                    .hover(|s| s.bg(theme.secondary_hover))
                    .cursor_pointer()
                    .text_xs()
                    .child(clipped(("chip", ix), name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // Choosing clears the selection, and the chip goes.
                        this.home.focus(window, cx);
                        this.choose(Some(ix), false, cx);
                        split::show(&SPLIT, Part::Main, cx);
                    }))
            })
            .collect();
        v_flex()
            .flex_shrink_0()
            .px_4()
            .gap_2()
            .when(!chips.is_empty(), |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("In collections"),
                )
                .child(h_flex().flex_wrap().gap_1().children(chips))
            })
    }

    /// The buttons under the details, for what is selected.
    fn render_actions(&self, cx: &mut Context<Self>) -> Div {
        let view = cx.entity();
        let single = self.details.single().is_some();
        let only_unknown = self.details.only_unknown();
        let several_unknown = only_unknown && self.details.single_unknown().is_none();
        let remove = (!self.chosen.is_empty()).then(|| {
            Button::new("remove")
                .debug_selector(|| "remove".into())
                .ghost()
                .icon(icon("trash"))
                .label(self.remove_label())
                .on_click(cx.listener(|this, _, _, cx| this.remove_marked(cx)))
        });
        v_flex()
            .flex_shrink_0()
            .p_4()
            .gap_2()
            .when(single, |el| {
                el.child(
                    Button::new("train")
                        .debug_selector(|| "train".into())
                        .primary()
                        .icon(icon("gauge"))
                        .label("Open in Trainer")
                        .on_click(cx.listener(|this, _, _, cx| this.open_in_trainer(cx))),
                )
            })
            .when(several_unknown, |el| {
                el.child(
                    Button::new("copy-hashes")
                        .debug_selector(|| "copy-hashes".into())
                        .primary()
                        .icon(icon("copy"))
                        .label("Copy hashes")
                        .on_click(cx.listener(|this, _, _, cx| this.copy_unknown_hashes(cx))),
                )
            })
            .when(!only_unknown, |el| {
                el.child(
                    Button::new("add")
                        .debug_selector(|| "add-to-collection".into())
                        .map(|b| if single { b } else { b.primary() })
                        .icon(icon("plus"))
                        .label("Add to collection")
                        .dropdown_menu(move |menu, _, cx| Self::add_menu(menu, &view, cx)),
                )
            })
            .children(remove)
    }

    /// The box for typing a name, over a dimmed screen.
    fn render_naming(&self, dim: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        if dim <= 0.0 {
            return None;
        }
        let card =
            self.naming.as_ref().map(|naming| {
                let problem = self.name_problem(cx);
                let (label, confirm) = match naming {
                    Naming::Rename(_) => ("Rename collection".to_owned(), "Rename"),
                    Naming::New(md5s) if md5s.is_empty() => ("New collection".to_owned(), "Create"),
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
                    .w(px(400.))
                    .p_5()
                    .gap_4()
                    .rounded(px(12.))
                    .bg(theme.popover)
                    .shadow_lg()
                    .mt(px(16.0 * (1.0 - dim)))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(Input::new(&self.name))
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
                            .child(Button::new("cancel-name").ghost().label("Cancel").on_click(
                                cx.listener(|this, _, window, cx| this.stop_naming(window, cx)),
                            ))
                            .child(
                                Button::new("confirm-name")
                                    .primary()
                                    .label(confirm)
                                    .disabled(problem.is_some())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_name(window, cx)
                                    })),
                            ),
                    )
            });
        let overlay = h_flex()
            .absolute()
            .inset_0()
            .justify_center()
            .bg(black().opacity(0.6 * dim))
            .when(self.naming.is_some(), |el| el.occlude())
            .children(card);
        Some(overlay.into_any_element())
    }
}

/// The collections that have this beatmap.
fn collections_with(library: &Library, md5: &str) -> Vec<usize> {
    let collections = library.collections().iter().enumerate();
    collections
        .filter(|(_, c)| c.beatmap_md5s.iter().any(|other| other == md5))
        .map(|(ix, _)| ix)
        .collect()
}

fn pick<'a>(library: &'a Library, targets: &[usize]) -> Vec<&'a Collection> {
    targets
        .iter()
        .filter_map(|ix| library.collections().get(*ix))
        .collect()
}

impl Render for CollectionsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.put_back_if_drag_ended(window, cx);
        let dim = self.dim.animate(window);
        let collections = self.render_collections(window, cx).into_any_element();
        let details = self.render_details(window, cx).into_any_element();
        let naming = self.render_naming(dim, cx);
        let leaving_copy = self.render_leaving_copy(window, cx);
        let row = split::row(&SPLIT)
            .left(collections)
            .main(self.list.clone())
            .right(details);
        div()
            .relative()
            .size_full()
            .child(row)
            .children(leaving_copy)
            .children(naming)
    }
}

#[cfg(test)]
pub(super) mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Instant;

    use gpui_kit::base::Root;
    use gpui_kit::{
        div, point, px, size, AppContext, Context, Entity, InteractiveElement, IntoElement,
        Keystroke, Modifiers, MouseButton, ParentElement, Render, Styled, TestAppContext,
        VisualTestContext, Window,
    };

    use std::sync::Arc;

    use super::{Art, CollectionsView};
    use crate::osu::collection_db::Collection;
    use crate::osu::osu_db::Beatmap;
    use crate::settings::Settings;
    use crate::store::tests::FakeOsu;
    use crate::store::{Library, StoreEvent};
    use crate::ui::split;

    /// The view, padded like a screen in the app.
    pub(super) struct Screen(pub(super) Entity<CollectionsView>);

    impl Render for Screen {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .track_focus(&self.0.read(cx).home)
                .size_full()
                .px(px(split::SCREEN_PADDING))
                .child(self.0.clone())
        }
    }

    #[gpui_kit::test]
    fn the_list_keeps_room_in_the_smallest_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("smallest-window");
        let settings_file = osu.0.join("settings.json");
        let widths = [("collections", 420.0), ("beatmap-details", 480.0)];
        let settings = Settings {
            osu_dir: None,
            panel_widths: widths
                .map(|(panel, width)| (panel.to_owned(), width))
                .into(),
        };
        settings.save_to(&settings_file).unwrap();
        cx.update(gpui_kit::init);
        cx.update(|cx| split::init(settings_file, cx));
        let store = cx.new(|_| osu.store());
        let art = cx.new(|_| Art::default());
        let (_, cx) = cx.add_window_view(|window, cx| {
            let home = cx.focus_handle();
            let view = cx.new(|cx| CollectionsView::new(store, art, home, window, cx));
            let screen = cx.new(|_| Screen(view));
            Root::new(screen, window, cx)
        });
        cx.simulate_resize(size(px(1080.), px(620.)));
        cx.run_until_parked();

        let list = cx.debug_bounds("split-main").unwrap().size.width;
        assert!(list >= px(480.), "{list:?}");
        // The stored widths were used: the panels are wider than by default.
        let collections = cx.debug_bounds("split-left").unwrap().size.width;
        assert!(collections > px(248.), "{collections:?}");
    }

    /// The view in a window of this size, with one beatmap installed.
    fn window_of<'a>(
        osu: &FakeOsu,
        width: f32,
        height: f32,
        cx: &'a mut TestAppContext,
    ) -> (Entity<CollectionsView>, &'a mut VisualTestContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| split::init(osu.0.join("settings.json"), cx));
        let map = Beatmap {
            md5: "aa".into(),
            title: "A title".into(),
            ..Default::default()
        };
        let mut store = osu.store();
        store.library = Arc::new(Library::with_maps(vec![map]));
        let store = cx.new(|_| store);
        let art = cx.new(|_| Art::default());
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let home = cx.focus_handle();
            let view = cx.new(|cx| CollectionsView::new(store, art, home, window, cx));
            view.update(cx, |view, cx| {
                view.list.update(cx, |list, cx| list.refresh(cx));
            });
            shown = Some(view.clone());
            let screen = cx.new(|_| Screen(view));
            Root::new(screen, window, cx)
        });
        cx.update(|window, _| window.activate_window());
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        (shown.unwrap(), cx)
    }

    fn click(part: &'static str, cx: &mut VisualTestContext) {
        let at = cx.debug_bounds(part).unwrap().center();
        cx.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn choosing_a_collection_shows_its_beatmaps(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("collections-jump");
        let (_, cx) = window_of(&osu, 640.0, 480.0, cx);
        assert!(cx.debug_bounds("map-row-0").is_none());
        // Row 0 is "All beatmaps".
        click("collection-0", cx);
        assert!(cx.debug_bounds("collections-list").is_none());
        // Selecting a beatmap stays on the beatmaps.
        click("map-row-0", cx);
        assert!(cx.debug_bounds("map-row-0").is_some());
        assert!(cx.debug_bounds("train").is_none());
    }

    #[gpui_kit::test]
    fn the_actions_on_a_beatmap_stay_in_a_short_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("collections-short");
        let (_, cx) = window_of(&osu, 760.0, 412.0, cx);
        click("map-row-0", cx);
        click("switch-Details", cx);
        for part in ["train", "add-to-collection"] {
            let bounds = cx.debug_bounds(part).unwrap();
            assert!(bounds.bottom() <= px(412.), "{part} {bounds:?}");
            assert!(bounds.right() <= px(760.), "{part} {bounds:?}");
        }
    }

    #[gpui_kit::test]
    fn a_short_window_makes_room_for_what_is_known(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("collections-short-header");
        let (_, cx) = window_of(&osu, 640.0, 412.0, cx);
        click("collection-0", cx);
        click("map-row-0", cx);
        click("switch-Details", cx);
        let picture = cx.debug_bounds("details-picture").unwrap();
        assert_eq!(picture.size.height, px(72.));
        let last_stat = cx.debug_bounds("stat-HP drain").unwrap();
        let actions = cx.debug_bounds("train").unwrap();
        assert!(
            last_stat.bottom() <= actions.top(),
            "{last_stat:?} {actions:?}"
        );

        cx.simulate_resize(size(px(1280.), px(700.)));
        cx.run_until_parked();
        let picture = cx.debug_bounds("details-picture").unwrap();
        assert_eq!(picture.size.height, px(168.));
    }

    #[gpui_kit::test]
    fn the_hint_only_speaks_of_dragging_while_beatmaps_are_in_sight(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("collections-hint");
        let (_, cx) = window_of(&osu, 900.0, 620.0, cx);
        assert!(cx
            .debug_bounds(
                "Drag beatmaps here to add them. Drop a collection on another to merge them."
            )
            .is_some());
        cx.simulate_resize(size(px(640.), px(480.)));
        cx.run_until_parked();
        assert!(cx
            .debug_bounds(
                "Add beatmaps with Add to collection. Drop one collection on another to merge."
            )
            .is_some());
    }

    #[gpui_kit::test]
    fn arrows_move_through_the_focused_collections(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("collection-arrows");
        cx.update(gpui_kit::init);
        cx.update(|cx| split::init(osu.0.join("settings.json"), cx));
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            let add = |c: &mut Vec<Collection>| {
                for name in ["Jumps", "Streams"] {
                    c.push(Collection {
                        name: name.into(),
                        beatmap_md5s: Vec::new(),
                    });
                }
            };
            assert!(store.edit_collections("Added", add, cx));
        });
        let art = cx.new(|_| Art::default());
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let home = cx.focus_handle();
            let view = cx.new(|cx| CollectionsView::new(store, art, home, window, cx));
            shown = Some(view.clone());
            let screen = cx.new(|_| Screen(view));
            Root::new(screen, window, cx)
        });
        let view = shown.unwrap();
        cx.update(|window, _| window.activate_window());
        cx.simulate_resize(size(px(1280.), px(700.)));
        cx.update(|window, cx| view.read(cx).home.clone().focus(window, cx));
        cx.run_until_parked();
        // Tab gets there, past the buttons of the header.
        let list_focused = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| view.read(cx).list_focus.is_focused(window))
        };
        for _ in 0..5 {
            if !list_focused(cx) {
                cx.simulate_keystrokes("tab");
            }
        }
        assert!(list_focused(cx));

        // "All beatmaps" is chosen at first.
        let steps: [(&str, &[usize]); 8] = [
            ("down", &[0]),
            ("down", &[1]),
            ("down", &[2]),
            ("down", &[2]),
            ("up", &[1]),
            ("up", &[0]),
            ("up", &[]),
            ("up", &[]),
        ];
        for (key, chosen) in steps {
            cx.simulate_keystrokes(key);
            assert_eq!(view.read_with(cx, |view, _| view.chosen.clone()), chosen);
        }

        // A click, on a row or below the last one, gives the keyboard back.
        for part in ["collection-1", "collections-list"] {
            cx.update(|window, cx| {
                let list = view.read(cx).list_focus.clone();
                list.focus(window, cx);
            });
            cx.run_until_parked();
            let bounds = cx.debug_bounds(part).unwrap();
            let low = point(bounds.center().x, bounds.bottom() - px(8.));
            cx.simulate_click(low, Modifiers::default());
            let at_home = cx.update(|window, cx| view.read(cx).home.is_focused(window));
            assert!(at_home, "{part}");
        }
    }

    /// The view with "aa" installed, and "1cc" and "2dd" missing from "Farm".
    fn view_with_missing<'a>(
        osu: &FakeOsu,
        cx: &'a mut TestAppContext,
    ) -> (Entity<CollectionsView>, &'a mut VisualTestContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| split::init(osu.0.join("settings.json"), cx));
        let mut store = osu.store();
        let map = Beatmap {
            md5: "aa".into(),
            ..Default::default()
        };
        Arc::make_mut(&mut store.library).add_maps(vec![map]);
        let store = cx.new(|_| store);
        store.update(cx, |store, cx| {
            let change = |c: &mut Vec<Collection>| {
                c[0].beatmap_md5s = ["1cc", "aa", "2dd"].map(String::from).into();
                c.push(Collection {
                    name: "Jumps".into(),
                    beatmap_md5s: vec!["1cc".into()],
                });
            };
            assert!(store.edit_collections("Added", change, cx));
        });
        let art = cx.new(|_| Art::default());
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let home = cx.focus_handle();
            let view = cx.new(|cx| CollectionsView::new(store, art, home, window, cx));
            shown = Some(view.clone());
            let screen = cx.new(|_| Screen(view));
            Root::new(screen, window, cx)
        });
        let view = shown.unwrap();
        cx.update(|window, _| window.activate_window());
        cx.simulate_resize(size(px(1280.), px(700.)));
        view.update(cx, |view, cx| view.choose(Some(0), false, cx));
        cx.run_until_parked();
        (view, cx)
    }

    fn click_on(part: &'static str, modifiers: Modifiers, cx: &mut VisualTestContext) {
        let bounds = cx.debug_bounds(part).unwrap();
        cx.simulate_click(bounds.center(), modifiers);
        cx.run_until_parked();
    }

    fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    #[gpui_kit::test]
    fn an_unknown_beatmap_has_its_own_details(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("unknown-details");
        let (view, cx) = view_with_missing(&osu, cx);
        click_on("unknown-1cc", Modifiers::default(), cx);
        view.read_with(cx, |view, _| {
            assert_eq!(view.details.single_unknown(), Some("1cc"));
            assert_eq!(view.found_in, [0, 1]);
            assert!(view.details.single().is_none());
        });
        assert!(cx.debug_bounds("unknown-hash").is_some());
        assert!(cx.debug_bounds("remove").is_some());
        assert!(cx.debug_bounds("add").is_none());

        click_on("unknown-2dd", Modifiers::shift(), cx);
        view.read_with(cx, |view, _| {
            assert_eq!(view.details.single_unknown(), None);
            assert!(view.found_in.is_empty());
        });
        click_on("copy-hashes", Modifiers::default(), cx);
        assert_eq!(clipboard(cx).as_deref(), Some("1cc\n2dd"));
    }

    #[gpui_kit::test]
    fn the_menu_of_unknown_beatmaps_copies_their_hashes(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("unknown-menu");
        let (_, cx) = view_with_missing(&osu, cx);
        let card = cx.debug_bounds("unknown-2dd").unwrap().center();
        cx.simulate_mouse_down(card, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(card, MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        cx.simulate_keystrokes("down enter");
        assert_eq!(clipboard(cx).as_deref(), Some("2dd"));
    }

    #[gpui_kit::test]
    fn unknown_beatmaps_are_removed_and_not_opened(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("unknown-remove");
        let (view, cx) = view_with_missing(&osu, cx);
        let before = osu.saved();
        click_on("unknown-1cc", Modifiers::default(), cx);
        let store = view.read_with(cx, |view, _| view.store.clone());
        let opened = Rc::new(Cell::new(false));
        let _watch = cx.update(|_, cx| {
            let opened = opened.clone();
            cx.subscribe(&store, move |_, event, _| {
                if let StoreEvent::Train(_) = event {
                    opened.set(true);
                }
            })
        });
        view.update_in(cx, |view, window, cx| {
            let enter = Keystroke::parse("enter").unwrap();
            view.key(&enter, window, cx);
        });
        cx.run_until_parked();
        assert!(!opened.get());

        click_on("remove", Modifiers::default(), cx);
        assert_eq!(osu.saved()[0].1, ["aa", "2dd"]);
        // Only from the chosen one.
        assert_eq!(osu.saved()[1].1, ["1cc"]);
        store.update(cx, |store, cx| store.undo(cx));
        assert_eq!(osu.saved(), before);
    }

    /// How long it takes to choose a collection of 5,000, half of them not
    /// installed. Run with `--release --ignored --nocapture`.
    #[gpui_kit::test]
    #[ignore = "a measurement, not a check"]
    fn time_to_choose_a_large_collection(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("choose-timing");
        for (label, installed) in [("all installed", 5000), ("half missing", 2500)] {
            let maps = (0..installed).map(|n| Beatmap {
                md5: format!("{n:032x}"),
                stars: (n % 10) as f32,
                ..Default::default()
            });
            let mut library = Library::with_maps(maps.collect());
            library.set_collections(vec![Collection {
                name: "Big".into(),
                beatmap_md5s: (0..5000).map(|n| format!("{n:032x}")).collect(),
            }]);
            let mut store = osu.store();
            store.library = Arc::new(library);
            cx.update(gpui_kit::init);
            let store = cx.new(|_| store);
            let art = cx.new(|_| Art::default());
            let window = cx.add_empty_window();
            let view = window.update(|window, cx| {
                let home = cx.focus_handle();
                cx.new(|cx| CollectionsView::new(store, art, home, window, cx))
            });
            let mut times: Vec<_> = (0..101)
                .map(|_| {
                    view.update(window, |view, cx| {
                        view.choose(None, false, cx);
                        let start = Instant::now();
                        view.choose(Some(0), false, cx);
                        start.elapsed()
                    })
                })
                .collect();
            times.sort();
            println!("choose 5,000 entries, {label}: median {:?}", times[50]);
        }
    }
}
