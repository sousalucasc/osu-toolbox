//! What sits over the picture: the scene switcher at the top-left, and at the
//! bottom the map's name, "Pick another map", the timeline and Before/After.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{h_flex, v_flex, Selectable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::map_picker::{MapPicked, MapPicker};
use super::SkinPreview;
use crate::preview::scene::Screen;
use crate::ui::clipped;

/// The scene picked by hand, or Auto to follow the part being edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScenePick {
    #[default]
    Auto,
    Fixed(Screen),
}

const SCENES: [(&str, ScenePick); 4] = [
    ("Auto", ScenePick::Auto),
    ("Gameplay", ScenePick::Fixed(Screen::Gameplay)),
    ("Song select", ScenePick::Fixed(Screen::SongSelect)),
    ("Results", ScenePick::Fixed(Screen::Results)),
];

/// Behind the text at the bottom, dark enough for small white text over
/// any picture.
const SCRIM: f32 = 0.7;

/// One choice of a segmented control: filled when it is the one chosen.
fn segment(id: impl Into<ElementId>, label: &'static str, chosen: bool) -> Button {
    let button = Button::new(id).xsmall().label(label).selected(chosen);
    if chosen {
        button.primary()
    } else {
        button.ghost()
    }
}

/// Keeps a click on the controls from reaching the picture, where it would
/// start "Play it yourself".
fn keep_clicks(element: Div) -> Div {
    element.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

impl SkinPreview {
    pub(super) fn render_stage_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .id("stage-overlay")
            .debug_selector(|| "stage-overlay".into())
            // Here and not on the picture, which can be on a layer that takes
            // the mouse from what is under it.
            .on_mouse_down(
                MouseButton::Left,
                // A click no longer starts "Play it yourself": it's hidden
                // until it's less buggy.
                cx.listener(|this, _, window, cx| {
                    if this.is_playing() {
                        this.game_focus.focus(window, cx);
                        this.press("left button".into());
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, _| this.press("right button".into())),
            )
            .on_hover(cx.listener(|this, hovering: &bool, _, cx| {
                this.hovering_stage = *hovering;
                cx.notify();
            }))
            .absolute()
            .inset_0()
            .p_2()
            .justify_between()
            // Only while the pointer is over the stage, as it covers the
            // health bar.
            .child(h_flex().when(self.hovering_stage, |row| {
                row.child(keep_clicks(div()).child(self.render_scene_switcher(cx)))
            }))
            .child(
                keep_clicks(v_flex())
                    .debug_selector(|| "stage-bottom".into())
                    .w_full()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(black().opacity(SCRIM))
                    .child(self.render_map_line(cx))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.render_timeline(window, cx)),
                            )
                            .child(self.render_before_after(cx)),
                    ),
            )
    }

    fn render_scene_switcher(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = SCENES.iter().enumerate().map(|(ix, (label, pick))| {
            let pick = *pick;
            segment(("scene", ix), label, self.scene_pick == pick).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.scene_pick = pick;
                    cx.notify();
                },
            ))
        });
        h_flex()
            .debug_selector(|| "scene-switcher".into())
            .p_0p5()
            .gap_0p5()
            .rounded(px(6.0))
            .bg(black().opacity(SCRIM))
            .children(buttons)
    }

    fn render_map_line(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if self.reading_map.is_some() {
            "Loading map…".to_owned()
        } else {
            self.playback.map().label.clone()
        };
        h_flex()
            .gap_2()
            .text_xs()
            .text_color(white().opacity(0.85))
            .child(clipped("map-label", label).flex_1())
            .children(self.store.is_some().then(|| self.render_pick_map(cx)))
    }

    fn render_pick_map(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let picker = self.map_picker.clone();
        Popover::new("pick-map")
            .open(self.map_picker.is_some())
            .on_open_change(move |open, window, cx| {
                view.update(cx, |this, cx| {
                    if *open {
                        this.open_map_picker(window, cx);
                    } else {
                        this.map_picker = None;
                        cx.notify();
                    }
                });
            })
            .trigger(
                Button::new("pick-map-button")
                    .xsmall()
                    .link()
                    .label("Pick another map"),
            )
            .content(move |_, _, _| match &picker {
                Some(picker) => picker.clone().into_any_element(),
                None => div().into_any_element(),
            })
    }

    fn open_map_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = &self.store else {
            return;
        };
        let library = store.read(cx).library.clone();
        let picker = cx.new(|cx| MapPicker::new(library, window, cx));
        let search = picker.read(cx).search_focus(cx);
        search.focus(window, cx);
        self.map_picker_subscription =
            Some(cx.subscribe(&picker, |this, _, MapPicked(path), cx| {
                this.map_picker = None;
                this.load_map(path.clone(), cx);
            }));
        self.map_picker = Some(picker);
        cx.notify();
    }

    fn render_before_after(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let choice = |id: &'static str, label: &'static str, before: bool| {
            segment(id, label, self.showing_before == before)
                .tooltip(if before {
                    "The base skin alone"
                } else {
                    "The skin as mixed"
                })
                .on_click(cx.listener(move |this, _, _, cx| this.show_before(before, cx)))
        };
        h_flex()
            .debug_selector(|| "before-after".into())
            .flex_shrink_0()
            .gap_0p5()
            .child(choice("before", "Before", true))
            .child(choice("after", "After", false))
    }
}
