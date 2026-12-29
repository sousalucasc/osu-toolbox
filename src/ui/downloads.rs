//! Downloads: finds what is missing from the collections and downloads it,
//! along with any pasted links.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::confirm::{self, Question, Request};
use super::split::{self, Part, SidePanel};
use super::{clipped, count, empty, icon, panel, panel_header, thousands};
use crate::download::finder::{self, Finder};
use crate::download::queue::{self, Job, Queue, State};
use crate::download::server::Server;
use crate::links::{self, MapLink};
use crate::osu::collection_db::{free_name, remove_beatmaps, Collection};
use crate::platform;
use crate::store::{Library, Store, StoreEvent};

/// Where the beatmaps of pasted links go besides the Songs folder.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Destination {
    None,
    New,
    Existing(String),
}

/// How the missing beatmaps of a collection stand.
#[derive(Default)]
struct Availability {
    /// The sets that can be downloaded, and how many beatmaps they add.
    sets: HashSet<i32>,
    online: usize,
    /// The set is installed, with a different version of the beatmap. Like
    /// BBD, it is not downloaded again.
    other_version: usize,
    /// Not on the server, such as custom difficulties.
    offline: usize,
}

/// The row that holds the screen.
const SPLIT: split::RowSpec = split::RowSpec {
    id: "downloads",
    left: Some((SidePanel::MissingBeatmaps, "Missing")),
    main: split::MainPart {
        name: "Queue",
        min_width: 440.0,
    },
    right: None,
};

/// A collection with missing beatmaps.
struct MissingRow {
    collection: usize,
    missing: usize,
    state: Availability,
}

/// What the last search says about what is missing. Worked out when the search
/// or the collections change, not on every frame.
#[derive(Default)]
struct Found {
    searching: bool,
    searched: bool,
    error: Option<String>,
    /// The sets missing from the collections that can be downloaded.
    missing_sets: HashSet<i32>,
    /// The missing beatmaps that the search found on no server.
    missing_on_no_server: HashSet<String>,
    rows: Vec<MissingRow>,
}

impl Found {
    fn new(progress: finder::Progress, library: &Library) -> Self {
        let missing = library.all_missing();
        let missing_sets = missing
            .iter()
            .filter_map(|md5| progress.sets.get(*md5).copied())
            .filter(|set| !library.has(MapLink::Set(*set)))
            .collect();
        let mut missing_on_no_server = HashSet::new();
        if progress.done && !progress.running {
            let nowhere = missing
                .iter()
                .filter(|md5| progress.not_in_index.contains(**md5));
            missing_on_no_server = nowhere.map(|md5| (*md5).clone()).collect();
        }
        Self {
            searching: progress.running,
            searched: progress.done,
            missing_sets,
            missing_on_no_server,
            rows: missing_rows(&progress.sets, library),
            error: progress.error,
        }
    }
}

/// The ones with the most to download first.
fn missing_rows(sets: &HashMap<String, i32>, library: &Library) -> Vec<MissingRow> {
    let collections = library.collections().iter().enumerate();
    let mut rows: Vec<_> = collections
        .filter(|(ix, _)| library.missing(*ix) > 0)
        .map(|(ix, c)| {
            let mut state = Availability::default();
            for md5 in library.missing_md5s(c) {
                match sets.get(md5) {
                    None => state.offline += 1,
                    Some(set) if library.has(MapLink::Set(*set)) => state.other_version += 1,
                    Some(set) => {
                        state.online += 1;
                        state.sets.insert(*set);
                    }
                }
            }
            MissingRow {
                collection: ix,
                missing: library.missing(ix),
                state,
            }
        })
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse((row.state.online, row.missing)));
    rows
}

pub struct DownloadsView {
    store: Entity<Store>,
    finder: Finder,
    found: Found,
    queue: Queue,
    destination: Destination,
    /// Pasted links whose beatmaps still have to go to the destination.
    to_collect: Vec<MapLink>,
    waiting_for_import: usize,
    message: Option<SharedString>,
    watching: Option<Task<()>>,
    _subscription: Subscription,
}

impl DownloadsView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            _subscription: cx.subscribe(&store, |this: &mut Self, _, event, cx| {
                if let StoreEvent::Loaded = event {
                    this.count_waiting(cx);
                    if this.finder.has_recent_index() {
                        this.find(cx);
                    }
                }
                if let StoreEvent::Loaded | StoreEvent::CollectionsChanged = event {
                    this.refresh_found(cx);
                }
                cx.notify();
            }),
            store,
            finder: Finder::new(&platform::data_dir()),
            found: Found::default(),
            queue: Queue::default(),
            destination: Destination::None,
            to_collect: Vec::new(),
            waiting_for_import: 0,
            message: None,
            watching: None,
        };
        view.refresh_found(cx);
        view
    }

    fn refresh_found(&mut self, cx: &App) {
        let library = &self.store.read(cx).library;
        self.found = Found::new(self.finder.progress(), library);
    }

    fn ask_to_remove_missing_on_no_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let md5s = self.found.missing_on_no_server.clone();
        if md5s.is_empty() {
            return;
        }
        let subject = if md5s.len() == 1 { "It is" } else { "They are" };
        let view = cx.entity();
        let request = Request {
            question: Question {
                title: format!(
                    "Remove {} from every collection?",
                    count(md5s.len(), "beatmap", "beatmaps")
                ),
                message: format!("{subject} not on any server. You can undo this."),
                rows: Vec::new(),
                action: "remove".to_owned(),
            },
            extra: None,
            run: Box::new(move |_, _, cx| {
                view.update(cx, |this, cx| this.remove_from_every_collection(&md5s, cx));
            }),
        };
        confirm::ask(request, window, cx);
    }

    fn remove_from_every_collection(&mut self, md5s: &HashSet<String>, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            let done = format!(
                "Removed {} from every collection",
                count(md5s.len(), "missing beatmap", "missing beatmaps")
            );
            let change = |collections: &mut Vec<Collection>| remove_beatmaps(collections, md5s);
            store.edit_collections(done, change, cx);
        });
    }

    /// For the sidebar.
    pub fn badge(&self) -> usize {
        self.found.missing_sets.len()
    }

    fn count_waiting(&mut self, cx: &mut Context<Self>) {
        let songs = self.store.read(cx).library.songs_dir.clone();
        self.waiting_for_import = queue::waiting_for_import(&songs).len();
    }

    /// Keeps the screen up to date while something runs in the background.
    fn watch(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.watching.is_some() {
            return;
        }
        self.watching = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let more = this.update(cx, |this, cx| {
                cx.notify();
                let running = this.queue.is_running() || this.finder.is_running();
                if !running {
                    this.watching = None;
                    this.refresh_found(cx);
                    this.count_waiting(cx);
                    this.collect(cx);
                }
                running
            });
            if !more.unwrap_or(false) {
                break;
            }
        }));
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        let missing = self.store.read(cx).library.all_missing();
        let missing = missing.into_iter().cloned().collect();
        self.finder.start(missing);
        self.refresh_found(cx);
        self.watch(cx);
    }

    fn enqueue(&mut self, links: &[MapLink], cx: &mut Context<Self>) -> usize {
        let added = self.queue.add(links);
        if added > 0 && !self.queue.is_paused() {
            self.start(cx);
        }
        cx.notify();
        added
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        if library.osu_dir.is_some() {
            self.queue.start(&library.songs_dir);
            self.watch(cx);
        }
    }

    fn download_sets(&mut self, sets: &HashSet<i32>, cx: &mut Context<Self>) {
        let mut ids: Vec<i32> = sets.iter().copied().collect();
        ids.sort_unstable();
        let links: Vec<_> = ids.into_iter().map(MapLink::Set).collect();
        self.message = None;
        self.enqueue(&links, cx);
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        let found = links::parse(&text);
        let library = self.store.read(cx).library.clone();
        let new: Vec<_> = found.iter().copied().filter(|l| !library.has(*l)).collect();
        let installed = found.len() - new.len();
        let added = self.enqueue(&new, cx);
        for link in new {
            if !self.to_collect.contains(&link) {
                self.to_collect.push(link);
            }
        }
        let mut parts = Vec::new();
        if added > 0 {
            parts.push(format!("{added} added"));
        }
        if installed > 0 {
            parts.push(format!("{installed} already installed"));
        }
        self.message = Some(
            match (found.is_empty(), parts.is_empty()) {
                (true, _) => "No beatmap links in what you copied".to_owned(),
                (_, true) => "Already in the queue".to_owned(),
                _ => parts.join(" · "),
            }
            .into(),
        );
        cx.notify();
    }

    /// The pasted jobs that are ready to go to the destination.
    fn collectable(&self) -> Vec<Job> {
        if self.destination == Destination::None {
            return Vec::new();
        }
        let ready = |job: &Job| self.to_collect.contains(&job.link) && !job.md5s.is_empty();
        self.queue.jobs().into_iter().filter(ready).collect()
    }

    /// Adds what was downloaded from links to the chosen collection.
    fn collect(&mut self, cx: &mut Context<Self>) {
        let jobs = self.collectable();
        if jobs.is_empty() {
            return;
        }
        let md5s: Vec<String> = jobs.iter().flat_map(|j| j.md5s.clone()).collect();
        let destination = self.destination.clone();
        let name = self.store.update(cx, |store, cx| {
            let collections = store.library.collections();
            let name = match destination {
                Destination::Existing(name) => name,
                _ => free_name("Downloaded", collections),
            };
            let done = format!(
                "Added {} to {name}",
                count(md5s.len(), "beatmap", "beatmaps")
            );
            let change = |collections: &mut Vec<Collection>| {
                if !collections.iter().any(|c| c.name == name) {
                    collections.push(Collection {
                        name: name.clone(),
                        beatmap_md5s: Vec::new(),
                    });
                }
                if let Some(target) = collections.iter_mut().find(|c| c.name == name) {
                    for md5 in md5s {
                        if !target.beatmap_md5s.contains(&md5) {
                            target.beatmap_md5s.push(md5);
                        }
                    }
                }
            };
            store.edit_collections(done, change, cx).then_some(name)
        });
        if let Some(name) = name {
            self.to_collect
                .retain(|link| !jobs.iter().any(|j| j.link == *link));
            // The next ones join the collection that was just created.
            self.destination = Destination::Existing(name);
        }
    }

    fn render_missing(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.found.rows.is_empty() {
            return empty(
                "check",
                "Nothing missing",
                "Every beatmap in your collections is installed.",
                cx,
            )
            .into_any_element();
        }
        let library = self.store.read(cx).library.clone();
        let jobs = self.queue.jobs();
        let rows: Vec<_> = self
            .found
            .rows
            .iter()
            .enumerate()
            .filter_map(|(ix, row)| {
                let collection = library.collections().get(row.collection)?;
                Some(self.render_missing_row(ix, row, collection, &jobs, cx))
            })
            .collect();
        v_flex()
            .id("missing")
            .size_full()
            .px_5()
            .pb_5()
            .gap_5()
            .children(rows)
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn render_missing_row(
        &self,
        ix: usize,
        row: &MissingRow,
        collection: &Collection,
        jobs: &[Job],
        cx: &mut Context<Self>,
    ) -> Div {
        let MissingRow { missing, state, .. } = row;
        let total = collection.beatmap_md5s.len();
        let mut details = vec![format!(
            "{} of {} installed",
            thousands(total - missing),
            thousands(total)
        )];
        if !self.found.searched {
            details.push(format!("{} missing", thousands(*missing)));
        } else {
            for (n, what) in [
                (state.other_version, "in another version"),
                (state.offline, "not online"),
            ] {
                if n > 0 {
                    details.push(format!("{} {what}", thousands(n)));
                }
            }
        }
        let queued = state
            .sets
            .iter()
            .all(|id| jobs.iter().any(|j| j.link == MapLink::Set(*id)));
        let download = (state.online > 0).then(|| {
            let sets = state.sets.clone();
            Button::new(("download", ix))
                .outline()
                .small()
                .label(if queued {
                    "In queue".to_owned()
                } else {
                    format!("Download {}", state.online)
                })
                .disabled(queued)
                .on_click(cx.listener(move |this, click, _, cx| {
                    this.download_sets(&sets, cx);
                    show_queue_after(click, cx);
                }))
        });
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .h(px(24.))
                    .gap_3()
                    .child(clipped(("collection", ix), collection.name.clone()).flex_1())
                    .children(download),
            )
            .child(
                Progress::new(ix)
                    .h(px(4.))
                    .value((total - missing) as f32 / total as f32 * 100.0)
                    .accessibility_label(format!("{}: installed", collection.name)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(details.join(" · ")),
            )
    }

    /// Downloads what the search found, or searches.
    fn render_finder_action(&self, cx: &mut Context<Self>) -> Button {
        let jobs = self.queue.jobs();
        let mut sets = self.found.missing_sets.clone();
        sets.retain(|id| !jobs.iter().any(|j| j.link == MapLink::Set(*id)));
        if self.found.searched && !sets.is_empty() {
            return Button::new("download-all")
                .primary()
                .icon(icon("download"))
                .label("Download all")
                .on_click(cx.listener(move |this, click, _, cx| {
                    this.download_sets(&sets, cx);
                    show_queue_after(click, cx);
                }));
        }
        Button::new("find")
            .debug_selector(|| "find".into())
            .map(|b| {
                if self.found.searched {
                    b.outline()
                } else {
                    b.primary()
                }
            })
            .icon(icon("search"))
            .label("Check collections")
            .loading(self.found.searching)
            .on_click(cx.listener(|this, _, _, cx| this.find(cx)))
    }

    /// Checks the server for what is missing and downloads it.
    fn render_finder(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let note = match self.found.missing_sets.len() {
            _ if self.found.searching => "Checking…".to_owned(),
            _ if !self.found.searched => String::new(),
            0 => "Everything the server has is installed".to_owned(),
            n => format!("{} available", count(n, "set", "sets")),
        };
        let action = self.render_finder_action(cx);
        let missing_on_no_server = self.found.missing_on_no_server.len();
        let remove = (missing_on_no_server > 0).then(|| {
            Button::new("remove-missing-on-no-server")
                .debug_selector(|| "remove-missing-on-no-server".into())
                .outline()
                .small()
                .label(format!(
                    "Remove {} not on any server",
                    thousands(missing_on_no_server)
                ))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.ask_to_remove_missing_on_no_server(window, cx)
                }))
        });
        // The wrapper has its own selector, so that it does not replace the
        // button's.
        let actions = h_flex()
            .ml_auto()
            .min_w_0()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .children(remove)
            .child(
                div()
                    .debug_selector(|| "finder-action".into())
                    .child(action.small()),
            );
        // In a narrow panel the actions go under the title. The note gets its
        // own line, so the buttons never cut it short.
        let header = panel_header("Missing from collections", "", cx)
            .h_auto()
            .min_h(px(48.))
            .py_2()
            .flex_wrap()
            .child(actions);
        let theme = cx.theme();
        let (warning, muted) = (theme.warning, theme.muted_foreground);
        let note =
            (!note.is_empty()).then(|| div().px_4().pb_2().text_xs().text_color(muted).child(note));
        v_flex()
            .flex_shrink_0()
            .child(header)
            .children(note)
            .children(self.found.error.clone().map(|error| {
                div()
                    .px_4()
                    .pb_2()
                    .text_xs()
                    .text_color(warning)
                    .child(error)
            }))
    }

    fn render_job(&self, ix: usize, job: &Job, cx: &mut Context<Self>) -> AnyElement {
        let link = job.link;
        let (id, kind) = match link {
            MapLink::Set(id) => (id, "Beatmap set"),
            MapLink::Map(id) => (id, "Difficulty"),
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (icon_name, color, detail) = match &job.state {
            State::Waiting => ("clock", muted, "Waiting".to_owned()),
            State::Downloading(server, bytes, total) => (
                "download",
                theme.foreground,
                match total {
                    Some(total) => {
                        format!(
                            "{} of {} · {}",
                            megabytes(*bytes),
                            megabytes(*total),
                            server.name()
                        )
                    }
                    None => format!("{} · {}", megabytes(*bytes), server.name()),
                },
            ),
            State::Done(server) => (
                "check",
                theme.primary,
                format!(
                    "{} · {}",
                    count(job.md5s.len(), "beatmap", "beatmaps"),
                    server.map_or("already downloaded", Server::name)
                ),
            ),
            State::NotFound => ("circle-off", muted, "No server has it".to_owned()),
            State::Failed(error) => ("triangle-alert", theme.danger, error.clone()),
        };
        let percent = match job.state {
            State::Downloading(_, bytes, Some(total)) if total > 0 => {
                Some(bytes as f32 / total as f32 * 100.0)
            }
            _ => None,
        };
        h_flex()
            .id(ix)
            .h(px(52.))
            .flex_shrink_0()
            .px_3()
            .gap_3()
            .rounded(theme.radius)
            .hover(|s| s.bg(theme.list_hover))
            .child(icon(icon_name).size_4().flex_shrink_0().text_color(color))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().flex_1().child(format!("{kind} {id}")))
                            .child(div().text_xs().text_color(muted).child(detail)),
                    )
                    .children(percent.map(|p| Progress::new(("progress", ix)).h(px(3.)).value(p))),
            )
            .child(
                Button::new(("open", ix))
                    .ghost()
                    .small()
                    .icon(icon("external-link"))
                    .accessibility_label("Open beatmap page")
                    .tooltip("Open beatmap page")
                    .on_click(move |_, _, cx| cx.open_url(&link.url())),
            )
            .child(
                Button::new(("remove", ix))
                    .ghost()
                    .small()
                    .icon(icon("x"))
                    .accessibility_label("Remove from queue")
                    .tooltip("Remove from queue")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.queue.remove(link);
                        this.to_collect.retain(|l| *l != link);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_queue_header(&self, jobs: &[Job], cx: &mut Context<Self>) -> impl IntoElement {
        let finished = jobs.iter().filter(|j| j.is_finished()).count();
        let failed = jobs.iter().any(|j| matches!(j.state, State::Failed(_)));
        let waiting = jobs.iter().any(|j| j.state == State::Waiting);
        let running = self.queue.is_running() && !self.queue.is_paused();
        let note = match &self.message {
            Some(message) => message.to_string(),
            None if !jobs.is_empty() => format!("{finished} of {} finished", jobs.len()),
            None => String::new(),
        };
        panel_header("Queue", note, cx)
            .when(finished > 0, |el| {
                el.child(
                    Button::new("clear")
                        .ghost()
                        .small()
                        .label("Clear finished")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.queue.clear_finished();
                            this.message = None;
                            cx.notify();
                        })),
                )
            })
            .when(running && waiting, |el| {
                el.child(
                    Button::new("pause")
                        .outline()
                        .small()
                        .icon(icon("pause"))
                        .label("Pause")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.queue.pause();
                            cx.notify();
                        })),
                )
            })
            .when(!running && (waiting || failed), |el| {
                el.child(
                    Button::new("start")
                        .outline()
                        .small()
                        .icon(icon("play"))
                        .label(if waiting { "Continue" } else { "Try again" })
                        .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                )
            })
    }

    fn render_destination(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let label = match &self.destination {
            Destination::None => "No collection".to_owned(),
            Destination::New => "A new collection".to_owned(),
            Destination::Existing(name) => name.clone(),
        };
        let ready = !self.queue.is_running() && !self.collectable().is_empty();
        let theme = cx.theme();
        h_flex()
            .flex_shrink_0()
            .px_5()
            .py_3()
            .gap_3()
            .border_t_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child("Add pasted links to"),
            )
            // Takes the room left over, and no more: a long name is cut off.
            .child(
                h_flex().flex_1().min_w_0().child(
                    div().min_w_0().child(
                        Button::new("destination")
                            .outline()
                            .small()
                            .max_w_full()
                            .debug_selector(|| "destination".into())
                            .accessibility_label(label.clone())
                            .child(clipped("destination-name", label))
                            .dropdown_caret(true)
                            .dropdown_menu(move |menu, _, cx| {
                                let library = view.read(cx).store.read(cx).library.clone();
                                let choice = |label: String, destination: Destination| {
                                    let view = view.clone();
                                    PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                        view.update(cx, |this, cx| {
                                            this.destination = destination.clone();
                                            cx.notify();
                                        })
                                    })
                                };
                                let menu = menu
                                    .scrollable(true)
                                    .max_h(px(360.))
                                    .item(choice("No collection".into(), Destination::None))
                                    .item(choice("A new collection".into(), Destination::New))
                                    .separator();
                                library.collections().iter().fold(menu, |menu, c| {
                                    menu.item(choice(
                                        c.name.clone(),
                                        Destination::Existing(c.name.clone()),
                                    ))
                                })
                            }),
                    ),
                ),
            )
            .when(ready, |el| {
                el.child(
                    div()
                        .debug_selector(|| "add-now".into())
                        .flex_shrink_0()
                        .child(
                            Button::new("collect")
                                .primary()
                                .small()
                                .label("Add now")
                                .on_click(cx.listener(|this, _, _, cx| this.collect(cx))),
                        ),
                )
            })
    }

    fn render_queue(&self, jobs: &[Job], cx: &mut Context<Self>) -> AnyElement {
        if jobs.is_empty() {
            return empty(
                "link",
                "Your queue is empty",
                "Download what is missing from your collections, or copy osu! links from anywhere, \
                 such as a chat or a spreadsheet, and click Paste links.",
                cx,
            )
            .into_any_element();
        }
        v_flex()
            .id("queue")
            .size_full()
            .px_2()
            .children(
                jobs.iter()
                    .enumerate()
                    .map(|(ix, job)| self.render_job(ix, job, cx)),
            )
            .overflow_y_scrollbar()
            .into_any_element()
    }
}

/// Shows the queue after a click that added to it. Not after a key press: the
/// button may go out of sight, and the keyboard would go with it.
fn show_queue_after(click: &ClickEvent, cx: &mut App) {
    if !click.is_keyboard() {
        split::show(&SPLIT, Part::Main, cx);
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

impl Render for DownloadsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let jobs = self.queue.jobs();
        let finder = self.render_finder(cx).into_any_element();
        let missing_list = self.render_missing(cx);
        let paste = Button::new("paste")
            .debug_selector(|| "paste".into())
            .primary()
            .small()
            .icon(icon("clipboard-paste"))
            .label("Paste links")
            .on_click(cx.listener(|this, _, _, cx| this.paste(cx)));
        let queue_header = self.render_queue_header(&jobs, cx);
        let queue_header = h_flex()
            .flex_shrink_0()
            .pr_2()
            .child(div().flex_1().min_w_0().child(queue_header))
            .child(paste);
        let queue = self.render_queue(&jobs, cx);
        let destination = self.render_destination(cx).into_any_element();
        let accent = cx.theme().primary;
        let import = (self.waiting_for_import > 0).then(|| {
            h_flex()
                .flex_shrink_0()
                .mx_2()
                .mb_2()
                .px_3()
                .py_2()
                .gap_3()
                .rounded(cx.theme().radius)
                .bg(accent.opacity(0.18))
                .child(icon("check").size_4().flex_shrink_0().text_color(accent))
                .child(div().flex_1().min_w_0().child(format!(
                    "{} ready. Open osu! to import, then press F5 here.",
                    count(self.waiting_for_import, "set", "sets")
                )))
        });

        let missing_panel = panel(cx)
            .size_full()
            .child(finder)
            .child(div().flex_1().min_h_0().child(missing_list));
        let queue_panel = panel(cx)
            .size_full()
            .child(queue_header)
            .children(import)
            .child(div().flex_1().min_h_0().child(queue))
            .child(destination);
        split::row(&SPLIT).left(missing_panel).main(queue_panel)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use gpui_kit::base::Root;
    use gpui_kit::{
        div, px, size, AppContext, ClipboardItem, Context, Entity, IntoElement, Modifiers,
        MouseButton, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window,
    };

    use std::time::Duration;

    use super::Server;
    use super::{Collection, Destination, DownloadsView, Finder, MapLink, Store};
    use crate::settings::Settings;
    use crate::store::tests::FakeOsu;
    use crate::ui::confirm::{Confirm, HOLD_TIME};
    use crate::ui::split;

    /// The view, padded like a screen in the app.
    struct Screen(Entity<DownloadsView>);

    impl Render for Screen {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .px(px(split::SCREEN_PADDING))
                .child(self.0.clone())
        }
    }

    #[gpui_kit::test]
    fn pasted_links_go_to_the_chosen_collection(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("paste");
        let store = cx.new(|_| osu.store());
        let view = cx.new(|cx| DownloadsView::new(store, cx));
        cx.write_to_clipboard(ClipboardItem::new_string(
            "try https://osu.ppy.sh/beatmapsets/39804#osu/129891 and https://osu.ppy.sh/b/75"
                .into(),
        ));
        view.update(cx, |view, cx| {
            // Paused, so that the test does not use the network.
            view.queue.pause();
            view.paste(cx);
            let links: Vec<_> = view.queue.jobs().iter().map(|j| j.link).collect();
            assert_eq!(links, [MapLink::Set(39804), MapLink::Map(75)]);
            assert_eq!(view.message.as_deref(), Some("2 added"));
            view.paste(cx);
            assert_eq!(view.message.as_deref(), Some("Already in the queue"));

            // Nothing is written until a collection is chosen.
            view.queue
                .finish_for_test(MapLink::Set(39804), Server::Bbd, &["bb", "cc"]);
            view.collect(cx);
            assert_eq!(osu.saved().len(), 1);

            view.destination = Destination::New;
            view.collect(cx);
            assert_eq!(osu.saved()[1].0, "Downloaded");
            assert_eq!(osu.saved()[1].1, ["bb", "cc"]);

            // Later ones join the same collection, without repeats.
            view.queue
                .finish_for_test(MapLink::Map(75), Server::Catboy, &["cc", "dd"]);
            view.collect(cx);
            assert_eq!(osu.saved().len(), 2);
            assert_eq!(osu.saved()[1].1, ["bb", "cc", "dd"]);
            assert!(view.to_collect.is_empty());
        });
    }

    #[gpui_kit::test]
    fn a_long_collection_name_leaves_add_now_in_the_panel(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("long-destination");
        cx.update(gpui_kit::init);
        let store = cx.new(|_| osu.store());
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| DownloadsView::new(store, cx));
            shown = Some(view.clone());
            let screen = cx.new(|_| Screen(view));
            Root::new(screen, window, cx)
        });
        // The narrowest the queue's panel gets beside the other one.
        cx.simulate_resize(size(px(824.), px(620.)));
        cx.write_to_clipboard(ClipboardItem::new_string(
            "https://osu.ppy.sh/beatmapsets/39804".into(),
        ));
        shown.unwrap().update(cx, |view, cx| {
            // Paused, so that the test does not use the network.
            view.queue.pause();
            view.paste(cx);
            view.queue
                .finish_for_test(MapLink::Set(39804), Server::Bbd, &["bb"]);
            let long = "A collection name far too long for the little room it gets".repeat(2);
            view.destination = Destination::Existing(long);
            cx.notify();
        });
        cx.run_until_parked();

        let panel = cx.debug_bounds("split-main").unwrap();
        assert_eq!(panel.size.width, px(440.));
        let button = cx.debug_bounds("add-now").unwrap();
        assert!(button.right() <= panel.right(), "{button:?} {panel:?}");
        let name = cx.debug_bounds("destination").unwrap();
        assert!(name.right() <= button.left(), "{name:?} {button:?}");
    }

    struct WithConfirm {
        view: Entity<DownloadsView>,
        confirm: Entity<Confirm>,
    }

    impl Render for WithConfirm {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut Context<Self>) -> impl IntoElement {
            let content = div().size_full().relative();
            content.child(self.view.clone()).child(self.confirm.clone())
        }
    }

    /// Nothing is installed. "Farm" has "aa" and "bb", "Jumps" has "bb" and
    /// "cc", and the server only has "cc".
    fn searched<'a>(
        osu: &FakeOsu,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<DownloadsView>,
        Entity<Store>,
        &'a mut VisualTestContext,
    ) {
        std::fs::create_dir_all(osu.0.join("data")).unwrap();
        std::fs::write(osu.0.join("data/bbd-index.json"), r#"{"cc":[12,1]}"#).unwrap();
        cx.update(gpui_kit::init);
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, cx| {
            let change = |c: &mut Vec<Collection>| {
                c[0].beatmap_md5s.push("bb".into());
                c.push(Collection {
                    name: "Jumps".into(),
                    beatmap_md5s: vec!["bb".into(), "cc".into()],
                });
            };
            assert!(store.edit_collections("Added", change, cx));
        });
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let confirm = Confirm::shared(store.clone(), window, cx);
            let view = cx.new(|cx| DownloadsView::new(store.clone(), cx));
            made = Some(view.clone());
            let screen = cx.new(|_| WithConfirm { view, confirm });
            Root::new(screen, window, cx)
        });
        let view = made.unwrap();
        let data = osu.0.join("data");
        view.update(cx, |view, cx| {
            view.finder = Finder::new(&data);
            view.find(cx);
        });
        // The search is on its own thread, not on the test's clock.
        while view.read_with(cx, |view, _| view.finder.progress().running) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // Lets the view see that the search ended.
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        (view, store, cx)
    }

    #[gpui_kit::test]
    fn what_no_server_has_is_removed_from_every_collection_after_asking(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("on-no-server");
        let (view, store, cx) = searched(&osu, cx);
        let before = osu.saved();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.found.missing_on_no_server,
                ["aa".into(), "bb".into()].into()
            );
        });

        let remove = cx
            .debug_bounds("remove-missing-on-no-server")
            .unwrap()
            .center();
        cx.simulate_click(remove, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(osu.saved(), before, "it asks first");

        let button = cx.debug_bounds("hold-to-delete").unwrap().center();
        cx.simulate_mouse_down(button, MouseButton::Left, Modifiers::default());
        cx.executor().advance_clock(HOLD_TIME);
        cx.run_until_parked();
        assert!(osu.saved()[0].1.is_empty());
        assert_eq!(osu.saved()[1].1, ["cc"]);
        assert!(cx.debug_bounds("remove-missing-on-no-server").is_none());

        store.update(cx, |store, cx| store.undo(cx));
        assert_eq!(osu.saved(), before);
    }

    #[gpui_kit::test]
    fn what_was_not_looked_up_is_not_said_to_be_nowhere(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("added-after-search");
        let (view, store, cx) = searched(&osu, cx);
        store.update(cx, |store, cx| {
            let change = |c: &mut Vec<Collection>| c[0].beatmap_md5s.push("dd".into());
            assert!(store.edit_collections("Added", change, cx));
        });
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.found.missing_on_no_server,
                ["aa".into(), "bb".into()].into()
            );
        });
    }

    #[gpui_kit::test]
    fn both_actions_fit_in_the_narrowest_missing_panel(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("narrow-actions");
        cx.update(|cx| {
            let settings = Settings {
                osu_dir: None,
                panel_widths: [("missing-beatmaps".to_owned(), 360.0)].into(),
            };
            let file = osu.0.join("settings.json");
            settings.save_to(&file).unwrap();
            split::init(file, cx);
        });
        let (_, _, cx) = searched(&osu, cx);
        cx.simulate_resize(size(px(1080.), px(620.)));
        cx.run_until_parked();

        let panel = cx.debug_bounds("split-left").unwrap();
        assert_eq!(panel.size.width, px(360.));
        for action in ["remove-missing-on-no-server", "finder-action"] {
            let button = cx.debug_bounds(action).unwrap();
            assert!(button.left() >= panel.left(), "{action} {button:?}");
            assert!(button.right() <= panel.right(), "{action} {button:?}");
        }
    }

    /// Run with `--release --ignored --nocapture`.
    #[gpui_kit::test]
    #[ignore = "a measurement, not a check"]
    fn time_to_draw_downloads_with_many_missing(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("downloads-timing");
        let md5 = |n: usize| format!("{n:032x}");
        std::fs::create_dir_all(osu.0.join("data")).unwrap();
        let entries: Vec<_> = (0..10_000)
            .step_by(2)
            .map(|n| format!(r#""{}":[{},1]"#, md5(n), n + 1))
            .collect();
        let index = format!("{{{}}}", entries.join(","));
        std::fs::write(osu.0.join("data/bbd-index.json"), index).unwrap();
        cx.update(gpui_kit::init);
        let store = cx.new(|_| osu.store());
        store.update(cx, |store, _| {
            let collections = (0..20).map(|c| Collection {
                name: format!("Big {c}"),
                beatmap_md5s: (c * 500..c * 500 + 500).map(md5).collect(),
            });
            let library = std::sync::Arc::make_mut(&mut store.library);
            library.set_collections(collections.collect());
        });
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| DownloadsView::new(store, cx));
            made = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = made.unwrap();
        let data = osu.0.join("data");
        view.update(cx, |view, cx| {
            view.finder = Finder::new(&data);
            view.find(cx);
        });
        while view.read_with(cx, |view, _| view.finder.progress().running) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // Lets the view see that the search ended.
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();

        let median = |mut times: Vec<Duration>| {
            times.sort();
            times[times.len() / 2]
        };
        let draws = (0..51).map(|_| {
            let start = std::time::Instant::now();
            view.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            start.elapsed()
        });
        println!("draw Downloads: median {:?}", median(draws.collect()));
        let badges = (0..51).map(|_| {
            view.read_with(cx, |view, _| {
                let start = std::time::Instant::now();
                assert_eq!(std::hint::black_box(view.badge()), 5_000);
                start.elapsed()
            })
        });
        println!("sidebar badge: median {:?}", median(badges.collect()));
    }

    #[gpui_kit::test]
    fn the_buttons_stay_in_every_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("downloads-sizes");
        cx.update(gpui_kit::init);
        let store = cx.new(|_| osu.store());
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| DownloadsView::new(store, cx));
            let screen = cx.new(|_| Screen(view));
            Root::new(screen, window, cx)
        });
        let fits = |part: &'static str, width: f32, cx: &mut gpui_kit::VisualTestContext| {
            let bounds = cx.debug_bounds(part).unwrap();
            assert!(bounds.bottom() <= px(412.), "{part} {bounds:?}");
            assert!(bounds.right() <= px(width), "{part} {bounds:?} in {width}");
        };
        for width in [1080., 900., 760., 640.] {
            // What a window 480 tall leaves under the top bar.
            cx.simulate_resize(size(px(width), px(412.)));
            cx.update(|_, cx| split::show(&super::SPLIT, split::Part::Left, cx));
            cx.run_until_parked();
            fits("find", width, cx);
            cx.update(|_, cx| split::show(&super::SPLIT, split::Part::Main, cx));
            cx.run_until_parked();
            fits("paste", width, cx);
            fits("destination", width, cx);
        }
    }
}
