//! Downloads: what is missing from the collections, and a queue of links.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{count, empty, header, icon, thousands};
use crate::links::{self, MapLink};
use crate::store::Store;

pub struct DownloadsView {
    store: Entity<Store>,
    queue: Vec<MapLink>,
    message: Option<SharedString>,
    _subscription: Subscription,
}

impl DownloadsView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        Self {
            _subscription: cx.observe(&store, |_, _, cx| cx.notify()),
            store,
            queue: Vec::new(),
            message: None,
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        let found = links::parse(&text);
        let before = self.queue.len();
        for link in &found {
            if !self.queue.contains(link) {
                self.queue.push(*link);
            }
        }
        let added = self.queue.len() - before;
        self.message = Some(
            match (found.len(), added) {
                (0, _) => "No beatmap links in what you copied.".to_owned(),
                (_, 0) => "Those beatmaps are already in the queue.".to_owned(),
                (_, n) => count(n, "beatmap added.", "beatmaps added."),
            }
            .into(),
        );
        cx.notify();
    }

    fn render_missing(&self, cx: &App) -> AnyElement {
        let library = &self.store.read(cx).library;
        let theme = cx.theme();
        let mut rows: Vec<_> = library
            .collections
            .iter()
            .enumerate()
            .map(|(ix, c)| (&c.name, c.beatmap_md5s.len(), library.missing(ix)))
            .filter(|(_, _, missing)| *missing > 0)
            .collect();
        rows.sort_by_key(|(_, _, missing)| std::cmp::Reverse(*missing));
        if rows.is_empty() {
            return empty(
                "check",
                "Nothing missing",
                "Every beatmap in your collections is installed.",
                cx,
            )
            .into_any_element();
        }
        v_flex()
            .id("missing")
            .size_full()
            .p_5()
            .gap_5()
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(ix, (name, total, missing))| {
                        let have = total - missing;
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_3()
                                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.warning)
                                            .child(format!("{} missing", thousands(missing))),
                                    ),
                            )
                            .child(
                                Progress::new(ix)
                                    .h(px(4.))
                                    .value(have as f32 / total as f32 * 100.0)
                                    .accessibility_label(format!("{name}: installed")),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                format!("{} of {} on this PC", thousands(have), thousands(total)),
                            ))
                    }),
            )
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn render_queue(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.queue.is_empty() {
            return empty(
                "link",
                "Your queue is empty",
                "Copy osu! links from anywhere, such as a chat or a spreadsheet, then click \
                 Paste links. The app marks the beatmaps you already have.",
                cx,
            )
            .into_any_element();
        }
        let library = self.store.read(cx).library.clone();
        let theme = cx.theme();
        v_flex()
            .id("queue")
            .size_full()
            .p_3()
            .children(self.queue.iter().enumerate().map(|(ix, link)| {
                let link = *link;
                let have = library.has(link);
                let (id, kind) = match link {
                    MapLink::Set(id) => (id, "Beatmap set"),
                    MapLink::Map(id) => (id, "Difficulty"),
                };
                h_flex()
                    .id(ix)
                    .h(px(44.))
                    .px_3()
                    .gap_3()
                    .rounded(theme.radius)
                    .hover(|s| s.bg(theme.list_hover))
                    .child(if have {
                        icon("check").size_4().text_color(theme.primary)
                    } else {
                        icon("download").size_4().text_color(theme.warning)
                    })
                    .child(div().flex_1().child(format!("{kind} {id}")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(if have { "Installed" } else { "Not installed" }),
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
                                this.queue.retain(|l| *l != link);
                                this.message = None;
                                cx.notify();
                            })),
                    )
            }))
            .overflow_y_scrollbar()
            .into_any_element()
    }
}

impl Render for DownloadsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = self.store.read(cx).library.missing_total();
        let summary = if missing == 0 {
            "Your collections are complete".to_owned()
        } else {
            format!(
                "{} from your collections",
                count(missing, "beatmap missing", "beatmaps missing")
            )
        };
        let paste = Button::new("paste")
            .primary()
            .icon(icon("clipboard-paste"))
            .label("Paste links")
            .on_click(cx.listener(|this, _, _, cx| this.paste(cx)));
        let queue = self.render_queue(cx);
        let theme = cx.theme();
        let column_title = |title: &str| {
            h_flex()
                .flex_shrink_0()
                .h(px(42.))
                .px_5()
                .gap_3()
                .font_weight(FontWeight::MEDIUM)
                .child(title.to_owned())
        };

        v_flex()
            .size_full()
            .child(header("Downloads", summary, paste.into_any_element(), cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(
                        v_flex()
                            .w(px(360.))
                            .flex_shrink_0()
                            .h_full()
                            .border_r_1()
                            .border_color(theme.border)
                            .child(column_title("Missing from collections"))
                            .child(div().flex_1().min_h_0().child(self.render_missing(cx))),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(column_title("Queue").when_some(
                                self.message.clone(),
                                |el, message| {
                                    el.child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(theme.muted_foreground)
                                            .child(message),
                                    )
                                },
                            ))
                            .child(div().flex_1().min_h_0().child(queue)),
                    ),
            )
    }
}
