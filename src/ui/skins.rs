//! Skins: choose a base, swap parts for those of other skins and create the mix.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::skin_preview::SkinPreview;
use super::{count, empty, icon, panel, panel_header};
use crate::osu::install;
use crate::osu::skin::{self, Part, Skin};
use crate::preview::assets::{Options, Sources};
use crate::preview::sounds::effect_volume;
use crate::store::{Store, StoreEvent};

/// What is being chosen: the base (`None`) or a part.
type Slot = Option<Part>;

const SLOTS: [Slot; 7] = [
    None,
    Some(Part::Cursor),
    Some(Part::Circles),
    Some(Part::Sliders),
    Some(Part::Judgements),
    Some(Part::Hud),
    Some(Part::Sounds),
];

fn slot_label(slot: Slot) -> (&'static str, &'static str) {
    match slot {
        None => ("Base skin", "layers"),
        Some(Part::Cursor) => ("Cursor", "mouse-pointer-2"),
        Some(Part::Circles) => ("Circles and numbers", "circle-dot"),
        Some(Part::Sliders) => ("Sliders", "spline"),
        Some(Part::Judgements) => ("Judgements (300, 100)", "sparkles"),
        Some(Part::Hud) => ("Score and health", "layout-panel-left"),
        Some(Part::Sounds) => ("Sounds", "volume-2"),
    }
}

pub struct SkinsView {
    store: Entity<Store>,
    name: Entity<InputState>,
    preview: Entity<SkinPreview>,
    options: Option<Options>,
    /// How loud osu! plays effects.
    volume: f32,
    base: Option<Arc<Skin>>,
    swaps: Vec<(Part, Arc<Skin>)>,
    slot: Slot,
    creating: bool,
    status: Option<Result<String, String>>,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl SkinsView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("New skin name"));
        let subscriptions = vec![
            cx.subscribe(&store, |this: &mut Self, _, event, cx| {
                if let StoreEvent::Loaded = event {
                    this.keep_existing(cx);
                }
            }),
            cx.subscribe(&name, |this: &mut Self, _, event, cx| {
                if let InputEvent::Change = event {
                    this.status = None;
                    cx.notify();
                }
            }),
        ];
        Self {
            store,
            name,
            preview: cx.new(SkinPreview::new),
            volume: 1.0,
            options: None,
            base: None,
            swaps: Vec::new(),
            slot: None,
            creating: false,
            status: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// After a reload, switches to the new versions of the skins and forgets the
    /// ones that were deleted.
    fn keep_existing(&mut self, cx: &mut Context<Self>) {
        let skins = &self.store.read(cx).library.skins;
        let find = |old: &Arc<Skin>| skins.iter().find(|s| s.dir == old.dir).cloned();
        self.base = self.base.as_ref().and_then(find);
        self.swaps = self
            .swaps
            .iter()
            .filter_map(|(part, old)| Some((*part, find(old)?)))
            .collect();
        if let Some(dir) = self.store.read(cx).library.osu_dir.clone() {
            self.options = Some(Options::read(&dir));
            self.volume = effect_volume(&dir);
        }
        if self.base.is_none() {
            self.base = self.current_skin(cx);
        }
        self.scroll_to_choice(cx);
        cx.notify();
    }

    /// Brings the skin chosen for the open part into view.
    fn scroll_to_choice(&self, cx: &App) {
        let Some(chosen) = self.source(self.slot) else {
            return;
        };
        let skins = &self.store.read(cx).library.skins;
        if let Some(ix) = skins.iter().position(|s| s.dir == chosen.dir) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }

    /// The skin the player uses in osu!.
    fn current_skin(&self, cx: &App) -> Option<Arc<Skin>> {
        let library = &self.store.read(cx).library;
        let name = install::option(library.osu_dir.as_ref()?, "Skin")?;
        library.skins.iter().find(|s| s.name == name).cloned()
    }

    fn is_current(&self, cx: &App) -> bool {
        let dir = |skin: Option<&Arc<Skin>>| skin.map(|s| s.dir.clone());
        dir(self.base.as_ref()) == dir(self.current_skin(cx).as_ref())
    }

    /// Keeps the preview playing what is chosen.
    fn update_preview(&self, cx: &mut Context<Self>) {
        if let (Some(base), Some(options)) = (&self.base, self.options) {
            let sources = Sources::new(base, |part| self.swap(part).cloned());
            self.preview.update(cx, |preview, cx| {
                preview.show(sources, options, self.volume, cx)
            });
        }
    }

    /// Another section is about to open.
    pub fn leave(&self, cx: &mut Context<Self>) {
        self.preview.update(cx, |preview, cx| preview.leave(cx));
    }

    fn swap(&self, part: Part) -> Option<&Arc<Skin>> {
        self.swaps
            .iter()
            .find(|(p, _)| *p == part)
            .map(|(_, skin)| skin)
    }

    /// The skin each part of the result comes from.
    fn source(&self, slot: Slot) -> Option<&Arc<Skin>> {
        slot.and_then(|part| self.swap(part)).or(self.base.as_ref())
    }

    fn pick(&mut self, skin: Arc<Skin>, cx: &mut Context<Self>) {
        if self.slot == Some(Part::Sounds) {
            self.preview.update(cx, |preview, _| preview.try_sound());
        }
        self.status = None;
        match self.slot {
            None => self.base = Some(skin),
            Some(part) => {
                self.swaps.retain(|(p, _)| *p != part);
                // Choosing the base itself is the same as not swapping.
                if self.base.as_ref().is_none_or(|base| base.dir != skin.dir) {
                    self.swaps.push((part, skin));
                }
            }
        }
        cx.notify();
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let library = self.store.read(cx).library.clone();
        let (Some(dir), Some(base)) = (library.osu_dir.clone(), self.base.clone()) else {
            return;
        };
        let name = self.name.read(cx).value().trim().to_owned();
        let swaps = self.swaps.clone();
        self.creating = true;
        self.status = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let label = name.clone();
            let result = cx
                .background_spawn(async move {
                    let swaps: Vec<_> = swaps.iter().map(|(part, skin)| (*part, &**skin)).collect();
                    skin::mix(&dir, &name, &base, &swaps)
                })
                .await;
            this.update(cx, |this, cx| {
                this.creating = false;
                this.status = Some(match result {
                    Ok(_) => {
                        this.store.update(cx, |store, cx| store.reload(cx));
                        Ok(format!(
                            "Created \"{label}\". Select it in the osu! options."
                        ))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        Err("A skin with that name already exists. Choose another name.".to_owned())
                    }
                    Err(e) => Err(format!("Could not create the skin: {e}")),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_slot(&self, slot: Slot, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, icon_name) = slot_label(slot);
        let active = self.slot == slot;
        let swapped = slot.and_then(|part| self.swap(part));
        let value = match (slot, swapped, &self.base) {
            (_, Some(skin), _) => skin.name.clone(),
            (None, _, Some(base)) => base.name.clone(),
            (None, _, None) => "Choose from the list".to_owned(),
            (Some(_), None, _) => "Same as base".to_owned(),
        };
        let theme = cx.theme();
        h_flex()
            .id(label)
            .h(px(52.))
            .px_3()
            .gap_3()
            .rounded(theme.radius)
            .cursor_pointer()
            .when(active, |el| el.bg(theme.list_active))
            .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
            .child(
                icon(icon_name)
                    .size_4()
                    .flex_shrink_0()
                    .text_color(if active {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    }),
            )
            .child(
                v_flex().flex_1().min_w_0().child(label).child(
                    div()
                        .text_xs()
                        .truncate()
                        .text_color(if swapped.is_some() {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        })
                        .child(value),
                ),
            )
            .children(slot.filter(|_| swapped.is_some()).map(|part| {
                Button::new("undo")
                    .ghost()
                    .small()
                    .icon(icon("rotate-ccw"))
                    .accessibility_label("Back to base")
                    .tooltip("Back to base")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.swaps.retain(|(p, _)| *p != part);
                        this.status = None;
                        cx.notify();
                    }))
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.slot = slot;
                this.scroll_to_choice(cx);
                cx.notify();
            }))
    }

    fn render_skin(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.store.read(cx).library.skins[ix].clone();
        let active = self.source(self.slot).is_some_and(|s| s.dir == skin.dir);
        let slot = self.slot;
        let theme = cx.theme();
        let detail = slot.map(|part| match skin.count(part) {
            0 => "Uses the osu! default".to_owned(),
            n => count(n, "file", "files"),
        });
        div()
            .w_full()
            .px_2()
            .pb(px(2.))
            .child(
                h_flex()
                    .id(ix)
                    .h(px(64.))
                    .px_3()
                    .gap_4()
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .when(active, |el| el.bg(theme.list_active))
                    .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(skin.name.clone()))
                            .children(detail.map(|detail| {
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(detail)
                            })),
                    )
                    .child(thumbnails(&skin, slot))
                    .child(div().w_4().when(active, |el| {
                        el.child(icon("check").size_4().text_color(theme.primary))
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(skin.clone(), cx))),
            )
            .into_any_element()
    }

    /// The skin in action, and the numbers of the score.
    fn render_preview(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .gap_3()
            .map(|el| match self.base {
                Some(_) => el.child(div().flex_shrink_0().child(self.preview.clone())),
                None => el.child(
                    h_flex()
                        .h(px(300.))
                        .justify_center()
                        .text_color(theme.muted_foreground)
                        .child("Choose a base skin to see it in action"),
                ),
            })
            .child(
                h_flex()
                    .h(px(28.))
                    .justify_center()
                    .overflow_hidden()
                    .children(
                        self.source(Some(Part::Hud))
                            .into_iter()
                            .flat_map(|s| (0..=9).filter_map(|digit| s.score_number(digit)))
                            .map(|path| picture(path, 26.)),
                    ),
            )
    }

    fn render_result(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_name = !self.name.read(cx).value().trim().is_empty();
        let hint = match (&self.status, &self.base, has_name) {
            (Some(_), _, _) => None,
            (None, None, _) => Some("First, choose the base skin from the list.".to_owned()),
            (None, _, false) => Some("Give the new skin a name.".to_owned()),
            (None, _, true) => Some(match self.swaps.len() {
                0 => "With no swaps, the new skin will be a copy of the base.".to_owned(),
                n => format!("Base with {}.", count(n, "part swapped", "parts swapped")),
            }),
        };
        let preview = self.render_preview(cx).into_any_element();
        let theme = cx.theme();
        panel(cx)
            .id("result")
            .overflow_y_scroll()
            .w(relative(0.44))
            .flex_shrink_0()
            .h_full()
            .p_4()
            .gap_4()
            .child(preview)
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.name)))
                    .child(
                        Button::new("create")
                            .primary()
                            .label("Create skin")
                            .loading(self.creating)
                            .disabled(self.creating || self.base.is_none() || !has_name)
                            .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
                    ),
            )
            .children(hint.map(|hint| {
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(hint)
            }))
            .children(self.status.as_ref().map(|status| {
                let (name, color, text) = match status {
                    Ok(text) => ("check", theme.primary, text),
                    Err(text) => ("triangle-alert", theme.danger, text),
                };
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(icon(name).size_4().flex_shrink_0().text_color(color))
                    .child(div().flex_1().min_w_0().child(text.clone()))
            }))
    }
}

fn picture(path: PathBuf, size: f32) -> Img {
    img(path)
        .size(px(size))
        .flex_shrink_0()
        .object_fit(ObjectFit::Contain)
}

/// Samples of the part being chosen.
fn thumbnails(skin: &Skin, slot: Slot) -> Div {
    let first = |names: &[&str]| names.iter().find_map(|name| skin.image(name));
    let pictures: Vec<Option<PathBuf>> = match slot {
        None => vec![
            first(&["hitcircleoverlay", "hitcircle"]),
            skin.circle_number(1),
            first(&["cursor"]),
        ],
        Some(Part::Cursor) => vec![first(&["cursortrail"]), first(&["cursor"])],
        Some(Part::Circles) => vec![
            first(&["approachcircle"]),
            first(&["hitcircle"]),
            first(&["hitcircleoverlay"]),
            skin.circle_number(1),
        ],
        Some(Part::Sliders) => vec![
            first(&["reversearrow"]),
            first(&["sliderb0", "sliderb"]),
            first(&["sliderfollowcircle"]),
        ],
        Some(Part::Judgements) => vec![
            first(&["hit300", "hit300-0"]),
            first(&["hit100", "hit100-0"]),
            first(&["hit50", "hit50-0"]),
            first(&["hit0", "hit0-0"]),
        ],
        Some(Part::Hud) => (0..5).map(|digit| skin.score_number(digit)).collect(),
        Some(Part::Sounds) => Vec::new(),
    };
    h_flex().gap_2().flex_shrink_0().children(
        pictures
            .into_iter()
            .flatten()
            .map(|path| picture(path, 38.)),
    )
}

impl Render for SkinsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_preview(cx);
        let total = self.store.read(cx).library.skins.len();
        let slots: Vec<_> = SLOTS
            .into_iter()
            .map(|slot| self.render_slot(slot, cx).into_any_element())
            .collect();
        let result = self.render_result(cx).into_any_element();
        let reset = Button::new("reset")
            .outline()
            .label("Start over")
            .disabled(self.swaps.is_empty() && self.is_current(cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.base = this.current_skin(cx);
                this.swaps.clear();
                this.slot = None;
                this.status = None;
                cx.notify();
            }));
        let list = if total == 0 {
            empty(
                "palette",
                "No skins found",
                "The osu! Skins folder is empty.",
                cx,
            )
            .into_any_element()
        } else {
            uniform_list(
                "skins",
                total,
                cx.processor(|this, range: Range<usize>, _, cx| {
                    range.map(|ix| this.render_skin(ix, cx)).collect()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        h_flex()
            .size_full()
            .items_start()
            .gap_2()
            .child(
                panel(cx)
                    .w(px(256.))
                    .flex_shrink_0()
                    .h_full()
                    .child(panel_header("Mix", "", cx).child(reset.small()))
                    .child(
                        v_flex()
                            .id("slots")
                            .flex_1()
                            .min_h_0()
                            .px_2()
                            .pb_2()
                            .gap(px(2.))
                            .overflow_y_scroll()
                            .children(slots),
                    ),
            )
            .child(
                panel(cx)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(panel_header(
                        format!("Choose: {}", slot_label(self.slot).0),
                        count(total, "skin", "skins"),
                        cx,
                    ))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(list)
                            .vertical_scrollbar(&self.scroll),
                    ),
            )
            .child(result)
    }
}
