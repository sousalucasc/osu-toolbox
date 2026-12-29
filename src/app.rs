//! The window: a bar with one tab per tool, over the open tool's screen.

use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::platform;
use crate::settings;
use crate::store::{Notice, NoticeAction, NoticeKind, Store, StoreEvent};
use crate::ui::art::{Art, Size};
use crate::ui::cleaner::CleanerView;
use crate::ui::collections::cancel_drag_on_escape;
use crate::ui::collections::CollectionsView;
use crate::ui::confirm::Confirm;
use crate::ui::details::Cover;
use crate::ui::downloads::DownloadsView;
use crate::ui::map_list::MapList;
use crate::ui::motion::{self, Tween};
use crate::ui::skins::SkinsView;
use crate::ui::split;
use crate::ui::trainer::TrainerView;
use crate::ui::{self, focus_home_after_pointer, icon, slant, tab_stop, thousands};
use crate::update::{self, SharedReleases};

const TAB_WIDTH: f32 = 150.0;
/// A tab that only has its icon.
const ICON_TAB_WIDTH: f32 = 48.0;
/// Narrower windows drop the name of the app and the number of beatmaps.
const ROOM_FOR_NAME: f32 = 1000.0;
/// Narrower windows drop the names of the tabs.
const ROOM_FOR_TAB_NAMES: f32 = 820.0;

/// What the top bar shows in a window of one width.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BarFit {
    name_and_count: bool,
    tab_names: bool,
}

impl BarFit {
    fn of(window_width: f32) -> Self {
        Self {
            name_and_count: window_width >= ROOM_FOR_NAME,
            tab_names: window_width >= ROOM_FOR_TAB_NAMES,
        }
    }

    fn tab_width(self) -> f32 {
        if self.tab_names {
            TAB_WIDTH
        } else {
            ICON_TAB_WIDTH
        }
    }
}
/// How long good news stays on screen.
const NOTICE_TIME: Duration = Duration::from_secs(7);

actions!(
    toolbox,
    [
        ShowCollections,
        ShowDownloads,
        ShowTrainer,
        ShowSkins,
        ShowCleaner,
        Reload,
        Search,
        SelectAll
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-1", ShowCollections, None),
        KeyBinding::new("ctrl-2", ShowDownloads, None),
        KeyBinding::new("ctrl-3", ShowTrainer, None),
        KeyBinding::new("ctrl-4", ShowSkins, None),
        KeyBinding::new("ctrl-5", ShowCleaner, None),
        KeyBinding::new("f5", Reload, None),
        KeyBinding::new("ctrl-f", Search, None),
        KeyBinding::new("ctrl-a", SelectAll, Some("Toolbox && !Input")),
    ]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Collections,
    Downloads,
    Trainer,
    Skins,
    Cleaner,
}

impl Section {
    const ALL: [Section; 5] = [
        Section::Collections,
        Section::Downloads,
        Section::Trainer,
        Section::Skins,
        Section::Cleaner,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::Collections => "Collections",
            Section::Downloads => "Downloads",
            Section::Trainer => "Trainer",
            Section::Skins => "Skins",
            Section::Cleaner => "Cleaner",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Collections => "library",
            Section::Downloads => "download",
            Section::Trainer => "gauge",
            Section::Skins => "palette",
            Section::Cleaner => "brush-cleaning",
        }
    }

    /// Each tool has a color of its own.
    fn hue(self) -> f32 {
        match self {
            Section::Collections => 333.0,
            Section::Downloads => 203.0,
            Section::Trainer => 42.0,
            Section::Skins => 262.0,
            Section::Cleaner => 155.0,
        }
    }
}

pub struct Toolbox {
    section: Section,
    store: Entity<Store>,
    art: Entity<Art>,
    collections: Entity<CollectionsView>,
    downloads: Entity<DownloadsView>,
    trainer: Entity<TrainerView>,
    skins: Entity<SkinsView>,
    cleaner: Entity<CleanerView>,
    /// The question before something is deleted, over everything else.
    confirm: Entity<Confirm>,
    /// Has the keyboard when no text is being typed.
    home: FocusHandle,
    backdrop: Cover,
    /// Position of the tab highlight.
    highlight: Tween,
    /// From 0 to 1 as a screen comes in.
    enter: Tween,
    notice: Tween,
    hide_notice: Option<Task<()>>,
    /// Where new releases come from, for checking and for installing.
    releases: SharedReleases,
    _subscriptions: Vec<Subscription>,
}

impl Toolbox {
    pub fn new(releases: SharedReleases, window: &mut Window, cx: &mut Context<Self>) -> Self {
        motion::init(cx);
        split::init(settings::settings_file(), cx);
        let store = cx.new(Store::new);
        let art = cx.new(|_| Art::default());
        let home = cx.focus_handle();
        home.focus(window, cx);
        let section = Section::Collections;
        ui::apply_theme(section.hue(), cx);
        let mut toolbox = Self {
            section,
            collections: cx.new(|cx| {
                CollectionsView::new(store.clone(), art.clone(), home.clone(), window, cx)
            }),
            downloads: cx.new(|cx| DownloadsView::new(store.clone(), cx)),
            trainer: cx
                .new(|cx| TrainerView::new(store.clone(), art.clone(), home.clone(), window, cx)),
            skins: cx.new(|cx| SkinsView::new(store.clone(), window, cx)),
            cleaner: cx
                .new(|cx| CleanerView::new(store.clone(), art.clone(), home.clone(), window, cx)),
            confirm: Confirm::shared(store.clone(), window, cx),
            _subscriptions: vec![
                focus_home_when_lost(&home, window, cx),
                cx.observe(&store, |this, _, cx| this.store_changed(cx)),
                cx.observe(&art, |_, _, cx| cx.notify()),
                cx.subscribe(&store, |this, _, event, cx| {
                    if let StoreEvent::Train(_) = event {
                        this.show(Section::Trainer, cx);
                    }
                }),
            ],
            store,
            art,
            home,
            backdrop: Cover::new(Size::Backdrop),
            highlight: Tween::at(0.0),
            enter: Tween::between(0.0, 1.0, motion::SMOOTH),
            notice: Tween::at(0.0),
            hide_notice: None,
            releases,
        };
        // Development builds are never behind a release.
        if !cfg!(debug_assertions) {
            toolbox.check_for_update(cx);
        }
        toolbox
    }

    fn show(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section == section || self.confirm.read(cx).is_open() {
            return;
        }
        self.section = section;
        self.skins.update(cx, |skins, cx| skins.leave(cx));
        self.trainer.update(cx, |trainer, _| {
            trainer.set_visible(section == Section::Trainer)
        });
        self.cleaner.update(cx, |cleaner, cx| {
            cleaner.set_visible(section == Section::Cleaner, cx)
        });
        ui::apply_theme(section.hue(), cx);
        self.highlight.go(section as u8 as f32, motion::SMOOTH);
        self.enter = Tween::between(0.0, 1.0, motion::SMOOTH);
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        // The question is about what is loaded now.
        if self.confirm.read(cx).is_open() {
            return;
        }
        self.store.update(cx, |store, cx| store.reload(cx));
    }

    /// Asks for the osu! folder with the system's folder picker.
    fn choose_osu_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let paths = match picked.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(_)) => {
                    this.update(cx, |this, cx| {
                        this.store.update(cx, |store, cx| {
                            store.show_error("The folder picker didn't open.", None, cx)
                        });
                    })
                    .ok();
                    return;
                }
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                this.store
                    .update(cx, |store, cx| store.use_osu_dir(dir, cx));
            })
            .ok();
        })
        .detach();
    }

    /// Looks for a newer release without holding up the window. Errors are
    /// silent: being offline is no reason to bother anyone.
    fn check_for_update(&mut self, cx: &mut Context<Self>) {
        if platform::update_target().is_none() {
            return;
        }
        let releases = self.releases.clone();
        cx.spawn(async move |this, cx| {
            let release = cx
                .background_spawn(async move { update::newer_release(releases.as_ref()) })
                .await;
            let Some(release) = release else {
                return;
            };
            this.update(cx, |this, cx| {
                this.store
                    .update(cx, |store, cx| store.offer_update(release, cx));
            })
            .ok();
        })
        .detach();
    }

    /// Downloads and installs the release that was offered, then opens the
    /// new app and closes this one.
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(target) = platform::update_target() else {
            return;
        };
        let Some(release) = self
            .store
            .update(cx, |store, _| store.take_pending_update())
        else {
            return;
        };
        self.store
            .update(cx, |store, cx| store.show_progress("Updating...", cx));
        let releases = self.releases.clone();
        cx.spawn(async move |this, cx| {
            let release_for_retry = release.clone();
            let result = cx
                .background_spawn(async move {
                    update::install(releases.as_ref(), &release, &target)?;
                    update::restart(&target)
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(()) => cx.quit(),
                Err(error) => this.store.update(cx, |store, cx| {
                    store.show_update_failed(error.to_string(), release_for_retry, cx)
                }),
            })
            .ok();
        })
        .detach();
    }

    fn store_changed(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        self.backdrop.set(store.in_view.clone());
        let notice = store
            .notice
            .as_ref()
            .map(|notice| (notice.id, notice.stays_until_read()));
        match notice {
            Some((id, stays_until_read)) => {
                self.notice.go(1.0, motion::SMOOTH);
                self.hide_notice = (!stays_until_read).then(|| {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(NOTICE_TIME).await;
                        this.update(cx, |this, cx| {
                            this.store
                                .update(cx, |store, cx| store.dismiss_notice(Some(id), cx))
                        })
                        .ok();
                    })
                });
            }
            None => self.notice = Tween::at(0.0),
        }
        cx.notify();
    }

    /// The list of beatmaps of the open screen, if it has one.
    fn map_list(&self, cx: &App) -> Option<Entity<MapList>> {
        match self.section {
            Section::Collections => Some(self.collections.read(cx).list.clone()),
            Section::Trainer => Some(self.trainer.read(cx).list.clone()),
            Section::Cleaner => {
                let cleaner = self.cleaner.read(cx);
                cleaner.shows_beatmaps().then(|| cleaner.list.clone())
            }
            _ => None,
        }
    }

    /// Brings the list of beatmaps into view, in a window that shows one part
    /// at a time.
    fn show_map_list(&self, cx: &mut Context<Self>) {
        match self.section {
            Section::Collections => CollectionsView::show_list(cx),
            Section::Trainer => TrainerView::show_list(cx),
            Section::Cleaner => CleanerView::show_list(cx),
            Section::Downloads | Section::Skins => {}
        }
    }

    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.map_list(cx) {
            self.show_map_list(cx);
            let search = list.read(cx).search.clone();
            search.update(cx, |search, cx| {
                search.focus(window, cx);
                search.select_all(window, cx);
            });
        }
    }

    /// Typing anywhere searches and the arrows move through the list, so the
    /// mouse is rarely needed.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm.read(cx).is_open() {
            return;
        }
        let key = &event.keystroke;
        if cancel_drag_on_escape(key, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.section == Section::Collections && self.collections.read(cx).is_naming() {
            let used = self
                .collections
                .update(cx, |view, cx| view.key(key, window, cx));
            if used {
                cx.stop_propagation();
            }
            return;
        }
        let Some(list) = self.map_list(cx) else {
            return;
        };
        let search = list.read(cx).search.clone();
        let focused = window.focused(cx);
        let at_home = focused.is_none() || focused.as_ref() == Some(&self.home);
        let searching = focused.as_ref() == Some(&search.focus_handle(cx));
        if !at_home && !searching {
            // A menu or another field has the keyboard.
            return;
        }

        let used = self.list_key_down(key, &list, searching, window, cx)
            || !searching && self.type_into_search(key, &list, window, cx);
        if used {
            cx.stop_propagation();
        }
    }

    /// The keys that act on the list and on what is chosen in it. Returns
    /// whether the key was used.
    fn list_key_down(
        &mut self,
        key: &Keystroke,
        list: &Entity<MapList>,
        searching: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let step = match key.key.as_str() {
            "up" => Some(-1),
            "down" => Some(1),
            "pageup" => Some(-10),
            "pagedown" => Some(10),
            _ => None,
        };
        if let Some(step) = step {
            let extend = key.modifiers.shift;
            list.update(cx, |list, cx| list.move_cursor(step, extend, cx));
            return true;
        }
        let search = list.read(cx).search.clone();
        if key.key == "escape" {
            if search.read(cx).value().is_empty() {
                list.update(cx, |list, cx| list.clear_selection(cx));
            } else {
                search.update(cx, |search, cx| search.set_value("", window, cx));
                list.update(cx, |list, cx| list.refresh(cx));
            }
            self.home.focus(window, cx);
            return true;
        }
        if searching {
            let leaves_the_search = key.key == "enter";
            if leaves_the_search {
                self.home.focus(window, cx);
            }
            return leaves_the_search;
        }
        match self.section {
            Section::Collections => self
                .collections
                .update(cx, |view, cx| view.key(key, window, cx)),
            Section::Cleaner => self
                .cleaner
                .update(cx, |view, cx| view.key(key, window, cx)),
            _ => false,
        }
    }

    /// Starts a search with what was typed. Returns whether it was text.
    fn type_into_search(
        &mut self,
        key: &Keystroke,
        list: &Entity<MapList>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = key.modifiers;
        let typed = key.key_char.as_ref().filter(|text| {
            !modifiers.control
                && !modifiers.alt
                && !modifiers.platform
                && !text.trim().is_empty()
                && !text.chars().any(char::is_control)
        });
        let Some(text) = typed.cloned() else {
            return false;
        };
        self.show_map_list(cx);
        let search = list.read(cx).search.clone();
        search.update(cx, |search, cx| {
            search.focus(window, cx);
            search.select_all(window, cx);
            search.insert(text, window, cx);
        });
        true
    }

    fn render_tab(
        &self,
        section: Section,
        fit: BarFit,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let library = &self.store.read(cx).library;
        let badge = match section {
            Section::Collections => library.collections().len(),
            Section::Downloads => self.downloads.read(cx).badge(),
            Section::Trainer => 0,
            Section::Skins => library.skins.len(),
            Section::Cleaner => 0,
        };
        let active = self.section == section;
        let theme = cx.theme();
        let own_color = hsla(section.hue() / 360.0, 1.0, 0.75, 1.0);
        // The ring has the color of the highlight behind the open tab.
        let ring_on_highlight = theme.primary_foreground;
        tab_stop(h_flex().id(section.label()), cx)
            .role(Role::Tab)
            .aria_label(section.label())
            .aria_selected(active)
            .w(px(fit.tab_width()))
            .h_full()
            .gap_2()
            .justify_center()
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if active {
                theme.primary_foreground
            } else {
                theme.muted_foreground
            })
            .when(!active, |el| el.hover(|s| s.text_color(own_color)))
            .when(active, |el| {
                el.focus_visible(move |s| s.border_color(ring_on_highlight))
            })
            .child(icon(section.icon()).size_4())
            .map(|el| {
                if fit.tab_names {
                    el.child(section.label()).when(badge > 0, |el| {
                        el.child(div().text_xs().child(thousands(badge)))
                    })
                } else {
                    el.tooltip(move |window, cx| Tooltip::new(section.label()).build(window, cx))
                }
            })
            .on_click(cx.listener(move |this, click, window, cx| {
                focus_home_after_pointer(click, &this.home, window, cx);
                this.show(section, cx)
            }))
    }

    fn render_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let loading = store.loading;
        let fit = BarFit::of(f32::from(window.viewport_size().width));
        let status = match loading {
            true => Some("Reading osu!…".to_owned()),
            false => fit
                .name_and_count
                .then(|| format!("{} beatmaps", thousands(store.library.maps.len()))),
        };
        let position = self.highlight.animate(window);
        let tabs: Vec<_> = Section::ALL
            .into_iter()
            .map(|section| self.render_tab(section, fit, cx).into_any_element())
            .collect();
        let theme = cx.theme();
        h_flex()
            .flex_shrink_0()
            .h(px(52.))
            .px_4()
            .bg(theme.background.opacity(0.75))
            .when(fit.name_and_count, |bar| {
                bar.child(
                    div()
                        .w(px(140.))
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child("osu-toolbox"),
                )
            })
            .child(
                h_flex()
                    .id("tabs")
                    .role(Role::TabList)
                    .relative()
                    .h(px(36.))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(position * fit.tab_width()))
                            .w(px(fit.tab_width()))
                            .child(slant(theme.primary, 10.0)),
                    )
                    .children(tabs),
            )
            .child(div().flex_1())
            .children(status.map(|status| {
                div()
                    .mr_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(status)
            }))
            .child(
                Button::new("reload")
                    .ghost()
                    .small()
                    .icon(icon("refresh-cw"))
                    .accessibility_label("Reload")
                    .tooltip("Reload (F5)")
                    .disabled(loading)
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            )
    }

    /// The result of the last change, floating at the bottom.
    fn render_notice(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.store.read(cx).notice.clone()?;
        let shown = self.notice.animate(window);
        let theme = cx.theme();
        let (icon_name, color) = if notice.kind == NoticeKind::Error {
            ("triangle-alert", theme.danger)
        } else {
            ("check", theme.primary)
        };
        let id = notice.id;
        let card = h_flex()
            .max_w(px(640.))
            .pl_4()
            .pr_2()
            .py_2()
            .gap_3()
            .rounded(px(10.))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .occlude()
            .child(icon(icon_name).size_4().flex_shrink_0().text_color(color))
            .child(div().min_w_0().child(notice.text))
            .when(notice.action == Some(NoticeAction::ChooseOsuFolder), |el| {
                el.child(
                    Button::new("choose-osu-folder")
                        .primary()
                        .small()
                        .label("Choose folder")
                        .accessibility_label("Choose the osu! folder")
                        .on_click(cx.listener(|this, _, _, cx| this.choose_osu_folder(cx))),
                )
            })
            .when(notice.action == Some(NoticeAction::InstallUpdate), |el| {
                el.child(
                    Button::new("install-update")
                        .primary()
                        .small()
                        .label("Update")
                        .accessibility_label("Update osu-toolbox")
                        .on_click(cx.listener(|this, _, _, cx| this.install_update(cx))),
                )
            })
            .when(notice.undo.is_some(), |el| {
                el.child(
                    Button::new("undo")
                        .primary()
                        .small()
                        .label("Undo")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.undo(cx));
                        })),
                )
            })
            .child(
                Button::new("dismiss")
                    .ghost()
                    .small()
                    .icon(icon("x"))
                    .accessibility_label("Dismiss")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store
                            .update(cx, |store, cx| store.dismiss_notice(Some(id), cx));
                    })),
            );
        let place = h_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(20.0 - 24.0 * (1.0 - shown)))
            .justify_center()
            .opacity(shown)
            .child(card);
        Some(place.into_any_element())
    }
}

/// Gives the keyboard back to the screen when what had it goes out of sight,
/// such as a list on a tab that was left. Otherwise no shortcut would work.
fn focus_home_when_lost<V: 'static>(
    home: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Subscription {
    let home = home.clone();
    cx.on_focus_lost(window, move |_, window, cx| home.focus(window, cx))
}

/// What screen readers are told about a notice: what to say at once, for
/// errors, and what can wait its turn. One of the two is empty.
fn announcements(notice: Option<&Notice>) -> (SharedString, SharedString) {
    let nothing = SharedString::default();
    let Some(notice) = notice else {
        return (nothing.clone(), nothing);
    };
    let text = SharedString::from(notice.text.clone());
    if notice.kind == NoticeKind::Error {
        (text, nothing)
    } else {
        (nothing, text)
    }
}

/// A region that only screen readers get.
fn unseen(region: LiveRegion) -> LiveRegion {
    region.absolute().size_0().overflow_hidden()
}

impl Render for Toolbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyView = match self.section {
            Section::Collections => self.collections.clone().into(),
            Section::Downloads => self.downloads.clone().into(),
            Section::Trainer => self.trainer.clone().into(),
            Section::Skins => self.skins.clone().into(),
            Section::Cleaner => self.cleaner.clone().into(),
        };
        let errors = self.store.read(cx).library.errors.clone();
        let art = self.art.clone();
        let backdrop = self.backdrop.render(&art, window, cx).opacity(0.30);
        let bar = self.render_bar(window, cx).into_any_element();
        let notice = self.render_notice(window, cx);
        let (error_said, rest_said) = announcements(self.store.read(cx).notice.as_ref());
        let enter = self.enter.animate(window);
        let theme = cx.theme();

        div()
            .key_context("Toolbox")
            .track_focus(&self.home)
            .capture_key_down(cx.listener(Self::key_down))
            .on_action(
                cx.listener(|this, _: &ShowCollections, _, cx| this.show(Section::Collections, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowDownloads, _, cx| this.show(Section::Downloads, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowTrainer, _, cx| this.show(Section::Trainer, cx)))
            .on_action(cx.listener(|this, _: &ShowSkins, _, cx| this.show(Section::Skins, cx)))
            .on_action(cx.listener(|this, _: &ShowCleaner, _, cx| this.show(Section::Cleaner, cx)))
            .on_action(cx.listener(|this, _: &Reload, _, cx| this.reload(cx)))
            .on_action(cx.listener(|this, _: &Search, window, cx| this.focus_search(window, cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                if let Some(list) = this.map_list(cx) {
                    list.update(cx, |list, cx| list.select_all(cx));
                }
            }))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_sm()
            .child(backdrop)
            .child(
                v_flex()
                    .relative()
                    .size_full()
                    .child(bar)
                    .children(errors.into_iter().map(|error| {
                        h_flex()
                            .px_5()
                            .py_2()
                            .gap_2()
                            .bg(theme.danger.opacity(0.2))
                            .child(icon("triangle-alert").size_4().text_color(theme.danger))
                            .child(div().flex_1().min_w_0().child(error))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .px(px(split::SCREEN_PADDING))
                            .pb_2()
                            .pt(px(8.0 + 10.0 * (1.0 - enter)))
                            .opacity(enter)
                            .child(content),
                    ),
            )
            // Deferred, to be over the skin preview, which can have a layer of
            // the window of its own.
            .children(notice.map(deferred))
            .child(unseen(
                LiveRegion::new("announce-error", error_said).assertive(),
            ))
            .child(unseen(LiveRegion::new("announce", rest_said)))
            .child(deferred(self.confirm.clone()))
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use gpui_kit::base::Root;
    use gpui_kit::{
        div, AppContext, Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
        KeyUpEvent, Keystroke, ParentElement, Render, StatefulInteractiveElement, Styled,
        Subscription, TestAppContext, VisualTestContext, Window,
    };

    use super::{announcements, focus_home_when_lost, BarFit, ICON_TAB_WIDTH, TAB_WIDTH};
    use crate::store::{Notice, NoticeKind};
    use crate::ui::{focus_home_after_pointer, tab_stop};

    /// One tab over a screen. A whole `Toolbox` would read the real osu! folder.
    struct Bar {
        home: FocusHandle,
        opened: u32,
    }

    impl Render for Bar {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let tab = tab_stop(div().id("tab"), cx)
                .debug_selector(|| "tab".into())
                .w_20()
                .h_10()
                .on_click(cx.listener(|this, click, window, cx| {
                    focus_home_after_pointer(click, &this.home, window, cx);
                    this.opened += 1;
                }));
            div().track_focus(&self.home).size_full().child(tab)
        }
    }

    fn shown(cx: &mut TestAppContext) -> (gpui_kit::Entity<Bar>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let mut bar = None;
        // Under a Root, as in the app: it is what moves the focus on Tab.
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Bar {
                home: cx.focus_handle(),
                opened: 0,
            });
            view.read(cx).home.clone().focus(window, cx);
            bar = Some(view.clone());
            Root::new(view, window, cx)
        });
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        (bar.unwrap(), cx)
    }

    fn at_home(bar: &gpui_kit::Entity<Bar>, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| bar.read(cx).home.is_focused(window))
    }

    /// Down and up: the click comes when the key is let go.
    fn press(key: &'static str, cx: &mut VisualTestContext) {
        let keystroke = Keystroke::parse(key).unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
    }

    #[gpui_kit::test]
    fn a_tab_opened_from_the_keyboard_keeps_the_focus(cx: &mut TestAppContext) {
        let (bar, cx) = shown(cx);
        cx.simulate_keystrokes("tab");
        press("enter", cx);
        assert_eq!(bar.read_with(cx, |bar, _| bar.opened), 1);
        assert!(!at_home(&bar, cx));
        press("space", cx);
        assert_eq!(bar.read_with(cx, |bar, _| bar.opened), 2);
    }

    #[gpui_kit::test]
    fn a_clicked_tab_leaves_the_keyboard_to_the_screen(cx: &mut TestAppContext) {
        let (bar, cx) = shown(cx);
        let tab = cx.debug_bounds("tab").unwrap().center();
        cx.simulate_click(tab, Default::default());
        assert_eq!(bar.read_with(cx, |bar, _| bar.opened), 1);
        assert!(at_home(&bar, cx));
    }

    /// A screen with a list that goes away, as when another tab is opened.
    struct Screens {
        home: FocusHandle,
        list: FocusHandle,
        list_shown: bool,
        _focus_lost: Subscription,
    }

    impl Render for Screens {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let list = self
                .list_shown
                .then(|| div().track_focus(&self.list).size_10());
            div().track_focus(&self.home).size_full().children(list)
        }
    }

    #[gpui_kit::test]
    fn the_keyboard_comes_home_when_its_element_goes_away(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                let home = cx.focus_handle();
                Screens {
                    _focus_lost: focus_home_when_lost(&home, window, cx),
                    home,
                    list: cx.focus_handle(),
                    list_shown: true,
                }
            });
            shown = Some(view.clone());
            Root::new(view, window, cx)
        });
        let screens = shown.unwrap();
        cx.update(|window, _| window.activate_window());
        cx.update(|window, cx| screens.read(cx).list.clone().focus(window, cx));
        cx.run_until_parked();

        screens.update(cx, |screens, cx| {
            screens.list_shown = false;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| screens.read(cx).home.is_focused(window)));
    }

    #[test]
    fn the_bar_drops_words_as_the_window_narrows() {
        let shown = |width| {
            let fit = BarFit::of(width);
            (fit.name_and_count, fit.tab_names, fit.tab_width())
        };
        assert_eq!(shown(1080.0), (true, true, TAB_WIDTH));
        assert_eq!(shown(1000.0), (true, true, TAB_WIDTH));
        assert_eq!(shown(999.0), (false, true, TAB_WIDTH));
        assert_eq!(shown(820.0), (false, true, TAB_WIDTH));
        assert_eq!(shown(819.0), (false, false, ICON_TAB_WIDTH));
        assert_eq!(shown(640.0), (false, false, ICON_TAB_WIDTH));
    }

    #[test]
    fn errors_are_announced_apart_from_the_rest() {
        let notice = |kind| Notice {
            id: 0,
            text: "Saved".into(),
            kind,
            undo: None,
            action: None,
        };
        let said = |notice: Option<&Notice>| {
            let (errors, rest) = announcements(notice);
            (errors.to_string(), rest.to_string())
        };
        assert_eq!(said(None), ("".into(), "".into()));
        assert_eq!(
            said(Some(&notice(NoticeKind::Error))),
            ("Saved".into(), "".into())
        );
        assert_eq!(
            said(Some(&notice(NoticeKind::Info))),
            ("".into(), "Saved".into())
        );
        assert_eq!(
            said(Some(&notice(NoticeKind::Progress))),
            ("".into(), "Saved".into())
        );
    }
}
