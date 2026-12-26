//! The window: a sidebar with one section per tool.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::store::{Store, StoreEvent};
use crate::ui::collections::CollectionsView;
use crate::ui::downloads::DownloadsView;
use crate::ui::skins::SkinsView;
use crate::ui::trainer::TrainerView;
use crate::ui::{icon, thousands};

actions!(
    toolbox,
    [
        ShowCollections,
        ShowDownloads,
        ShowTrainer,
        ShowSkins,
        Reload
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-1", ShowCollections, None),
        KeyBinding::new("ctrl-2", ShowDownloads, None),
        KeyBinding::new("ctrl-3", ShowTrainer, None),
        KeyBinding::new("ctrl-4", ShowSkins, None),
        KeyBinding::new("f5", Reload, None),
    ]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Collections,
    Downloads,
    Trainer,
    Skins,
}

impl Section {
    const ALL: [Section; 4] = [
        Section::Collections,
        Section::Downloads,
        Section::Trainer,
        Section::Skins,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::Collections => "Collections",
            Section::Downloads => "Downloads",
            Section::Trainer => "Trainer",
            Section::Skins => "Skins",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Collections => "library",
            Section::Downloads => "download",
            Section::Trainer => "gauge",
            Section::Skins => "palette",
        }
    }
}

pub struct Toolbox {
    section: Section,
    store: Entity<Store>,
    collections: Entity<CollectionsView>,
    downloads: Entity<DownloadsView>,
    trainer: Entity<TrainerView>,
    skins: Entity<SkinsView>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Toolbox {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = cx.new(Store::new);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            section: Section::Collections,
            collections: cx.new(|cx| CollectionsView::new(store.clone(), window, cx)),
            downloads: cx.new(|cx| DownloadsView::new(store.clone(), cx)),
            trainer: cx.new(|cx| TrainerView::new(store.clone(), window, cx)),
            skins: cx.new(|cx| SkinsView::new(store.clone(), window, cx)),
            _subscriptions: vec![
                cx.observe(&store, |_, _, cx| cx.notify()),
                cx.subscribe(&store, |this, _, event, cx| {
                    if let StoreEvent::Train(_) = event {
                        this.show(Section::Trainer, cx);
                    }
                }),
            ],
            store,
            focus,
        }
    }

    fn show(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.reload(cx));
    }

    fn render_nav_item(&self, section: Section, cx: &mut Context<Self>) -> impl IntoElement {
        let library = &self.store.read(cx).library;
        let badge = match section {
            Section::Collections => library.collections().len(),
            Section::Downloads => self.downloads.read(cx).badge(cx),
            Section::Trainer => 0,
            Section::Skins => library.skins.len(),
        };
        let active = self.section == section;
        let theme = cx.theme();
        h_flex()
            .id(section.label())
            .role(Role::Tab)
            .aria_label(section.label())
            .aria_selected(active)
            .h(px(38.))
            .px_3()
            .gap_3()
            .rounded(theme.radius)
            .cursor_pointer()
            .text_color(theme.muted_foreground)
            .when(active, |el| {
                el.bg(theme.sidebar_accent)
                    .text_color(theme.foreground)
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |el| {
                el.hover(|s| {
                    s.bg(theme.sidebar_accent.opacity(0.5))
                        .text_color(theme.foreground)
                })
            })
            .child(
                icon(section.icon())
                    .size_4()
                    .when(active, |el| el.text_color(theme.primary)),
            )
            .child(div().flex_1().child(section.label()))
            .when(badge > 0, |el| {
                el.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(theme.muted_foreground)
                        .child(thousands(badge)),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.show(section, cx)))
    }

    /// The result of the last change to the collections.
    fn render_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.store.read(cx).notice.clone()?;
        let theme = cx.theme();
        let (icon_name, color) = if notice.is_error {
            ("triangle-alert", theme.danger)
        } else {
            ("check", theme.primary)
        };
        let bar = h_flex()
            .flex_shrink_0()
            .px_5()
            .py_2()
            .gap_3()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .child(icon(icon_name).size_4().flex_shrink_0().text_color(color))
            .child(div().flex_1().min_w_0().child(notice.text))
            .when(notice.can_undo, |el| {
                el.child(
                    Button::new("undo")
                        .outline()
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.store.update(cx, |store, cx| store.dismiss_notice(cx));
                    })),
            );
        Some(bar.into_any_element())
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let loading = store.loading;
        let maps = store.library.maps.len();
        let dir = store
            .library
            .osu_dir
            .as_ref()
            .map(|dir| SharedString::from(dir.display().to_string()));
        let nav: Vec<_> = Section::ALL
            .into_iter()
            .map(|section| self.render_nav_item(section, cx).into_any_element())
            .collect();
        let theme = cx.theme();

        v_flex()
            .w(px(212.))
            .flex_shrink_0()
            .h_full()
            .p_3()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                div()
                    .px_3()
                    .pt_2()
                    .pb_5()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("osu-toolbox"),
            )
            .child(
                v_flex()
                    .id("sections")
                    .gap_1()
                    .role(Role::TabList)
                    .children(nav),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .pl_3()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(match (loading, maps) {
                                (true, _) => "Reading osu!…".to_owned(),
                                (false, n) => format!("{} beatmaps", thousands(n)),
                            })
                            .children(dir.map(|dir| div().truncate().child(dir))),
                    )
                    .child(
                        Button::new("reload")
                            .ghost()
                            .small()
                            .icon(icon("refresh-cw"))
                            .accessibility_label("Reload")
                            .tooltip("Reload (F5)")
                            .disabled(loading)
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    ),
            )
    }
}

impl Render for Toolbox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyView = match self.section {
            Section::Collections => self.collections.clone().into(),
            Section::Downloads => self.downloads.clone().into(),
            Section::Trainer => self.trainer.clone().into(),
            Section::Skins => self.skins.clone().into(),
        };
        let errors = self.store.read(cx).library.errors.clone();
        let notice = self.render_notice(cx);
        let sidebar = self.render_sidebar(cx).into_any_element();
        let theme = cx.theme();

        h_flex()
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &ShowCollections, _, cx| this.show(Section::Collections, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowDownloads, _, cx| this.show(Section::Downloads, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowTrainer, _, cx| this.show(Section::Trainer, cx)))
            .on_action(cx.listener(|this, _: &ShowSkins, _, cx| this.show(Section::Skins, cx)))
            .on_action(cx.listener(|this, _: &Reload, _, cx| this.reload(cx)))
            .size_full()
            .items_start()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_sm()
            .child(sidebar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .children(errors.into_iter().map(|error| {
                        h_flex()
                            .px_5()
                            .py_2()
                            .gap_2()
                            .bg(theme.danger.opacity(0.15))
                            .child(icon("triangle-alert").size_4().text_color(theme.danger))
                            .child(div().flex_1().min_w_0().child(error))
                    }))
                    .child(div().flex_1().min_h_0().child(content))
                    .children(notice),
            )
    }
}
