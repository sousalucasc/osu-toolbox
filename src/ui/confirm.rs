//! The question before anything is deleted. It darkens the whole window, says
//! in capitals what will happen, and its button has to be held down.

use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::hold_sound::{self, Hold};
use super::icon;
use super::motion::{self, Tween};
use crate::preview::sounds::{effect_volume, Speakers};
use crate::store::Store;

/// Long enough to change your mind, short enough not to annoy.
pub const HOLD_TIME: Duration = Duration::from_millis(1500);
/// How long the speakers stay open for the last sound.
const LAST_SOUND: Duration = Duration::from_millis(400);

type Run = Box<dyn FnOnce(&mut Window, &mut App)>;

/// What is about to be deleted.
pub struct Request {
    /// Shown in capitals.
    pub warning: String,
    pub message: String,
    /// What is in it, with the size or number of each.
    pub rows: Vec<(String, String)>,
    /// What the button says after "Hold to".
    pub action: String,
    /// Runs once the button was held long enough.
    pub run: Run,
}

/// So that any screen can ask.
struct Shared(Entity<Confirm>);

impl Global for Shared {}

/// Asks before deleting. Nothing happens unless the button is held.
pub fn ask(request: Request, window: &mut Window, cx: &mut App) {
    let Some(shared) = cx.try_global::<Shared>() else {
        return;
    };
    let confirm = shared.0.clone();
    confirm.update(cx, |confirm, cx| confirm.open(request, window, cx));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeldBy {
    Mouse,
    Key,
}

struct Holding {
    by: HeldBy,
    since: Instant,
    _sound: Option<Hold>,
    _finish: Task<()>,
}

pub struct Confirm {
    store: Entity<Store>,
    request: Option<Request>,
    holding: Option<Holding>,
    /// The bar going back after the button is let go.
    letting_go: Tween,
    dim: Tween,
    speakers: Option<Speakers>,
    speakers_task: Option<Task<()>>,
    focus: FocusHandle,
    /// What had the keyboard before.
    previous_focus: Option<FocusHandle>,
    _activation: Subscription,
}

impl Confirm {
    /// Creates it and makes [`ask`] use it.
    pub fn shared(store: Entity<Store>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let confirm = cx.new(|cx| Self {
            store,
            request: None,
            holding: None,
            letting_go: Tween::at(0.0),
            dim: Tween::at(0.0),
            speakers: None,
            speakers_task: None,
            focus: cx.focus_handle(),
            previous_focus: None,
            // The release may go to another window and never be seen here.
            _activation: cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                if !window.is_window_active() {
                    this.let_go(cx);
                }
            }),
        });
        cx.set_global(Shared(confirm.clone()));
        confirm
    }

    pub fn is_open(&self) -> bool {
        self.request.is_some()
    }

    fn open(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_open() {
            self.previous_focus = window.focused(cx);
        }
        self.request = Some(request);
        self.holding = None;
        self.letting_go = Tween::at(0.0);
        self.dim.go(1.0, motion::FAST);
        self.focus.focus(window, cx);
        self.open_speakers(cx);
        cx.notify();
    }

    /// Opening them takes a moment, so it is done before the button is held.
    fn open_speakers(&mut self, cx: &mut Context<Self>) {
        let osu_dir = self.store.read(cx).library.osu_dir.clone();
        self.speakers_task = Some(cx.spawn(async move |this, cx| {
            let speakers = cx
                .background_spawn(async move {
                    let volume = osu_dir.as_deref().map_or(1.0, effect_volume);
                    Speakers::open(volume)
                })
                .await;
            this.update(cx, |this, _| this.speakers = speakers).ok();
        }));
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Request> {
        let request = self.request.take();
        self.holding = None;
        self.letting_go = Tween::at(0.0);
        self.dim.go(0.0, motion::FAST);
        if let Some(focus) = self.previous_focus.take() {
            focus.focus(window, cx);
        }
        self.speakers_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LAST_SOUND).await;
            this.update(cx, |this, _| this.speakers = None).ok();
        }));
        cx.notify();
        request
    }

    fn hold(&mut self, by: HeldBy, window: &mut Window, cx: &mut Context<Self>) {
        if self.holding.is_some() || !self.is_open() {
            return;
        }
        let sound = self.speakers.as_ref().map(|speakers| {
            let (hold, ticks) = hold_sound::ticks(HOLD_TIME);
            speakers.mix(ticks);
            hold
        });
        // Letting go drops the task, so only a full hold gets to the end.
        let finish = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(HOLD_TIME).await;
            this.update_in(cx, |this, window, cx| this.finish(window, cx))
                .ok();
        });
        self.holding = Some(Holding {
            by,
            since: Instant::now(),
            _sound: sound,
            _finish: finish,
        });
        cx.notify();
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if self.holding.is_some() {
            self.letting_go = Tween::between(self.progress(), 0.0, motion::SMOOTH);
            self.holding = None;
            cx.notify();
        }
    }

    fn let_go_of(&mut self, by: HeldBy, cx: &mut Context<Self>) {
        if self
            .holding
            .as_ref()
            .is_some_and(|holding| holding.by == by)
        {
            self.let_go(cx);
        }
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(speakers) = &self.speakers {
            speakers.mix(hold_sound::done());
        }
        if let Some(request) = self.close(window, cx) {
            // Later, because it may ask something else.
            window.defer(cx, move |window, cx| (request.run)(window, cx));
        }
    }

    /// How far the button is, from 0 to 1.
    fn progress(&self) -> f32 {
        match &self.holding {
            Some(holding) => {
                (holding.since.elapsed().as_secs_f32() / HOLD_TIME.as_secs_f32()).min(1.0)
            }
            None => self.letting_go.value(),
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
            }
            // A key still down from before must not start it.
            "space" | "enter" if !event.is_held => self.hold(HeldBy::Key, window, cx),
            _ => {}
        }
        cx.stop_propagation();
    }

    fn render_button(&self, action: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let progress = self.progress();
        let held = self.holding.is_some();
        let theme = cx.theme();
        let label = match held {
            true => "Keep holding…".to_owned(),
            false => format!("Hold to {action}"),
        };
        h_flex()
            .id("hold-to-delete")
            .debug_selector(|| "hold-to-delete".into())
            .role(Role::Button)
            .aria_label(format!("Hold to {action}"))
            .relative()
            .h(px(44.))
            .flex_1()
            .justify_center()
            .overflow_hidden()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.danger)
            .bg(theme.danger.opacity(0.16))
            .cursor_pointer()
            .when(!held, |el| el.hover(|s| s.bg(theme.danger.opacity(0.26))))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(relative(progress))
                    // Dark enough for the label to be read over it.
                    .bg(hsla(0.0, 0.72, 0.47, 1.0)),
            )
            .child(
                h_flex()
                    .relative()
                    .gap_2()
                    .font_weight(FontWeight::BOLD)
                    .child(icon("trash").size_4())
                    .child(label),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.hold(HeldBy::Mouse, window, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_go_of(HeldBy::Mouse, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_go_of(HeldBy::Mouse, cx)),
            )
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over {
                    this.let_go_of(HeldBy::Mouse, cx);
                }
            }))
    }

    fn render_card(&self, request: &Request, dim: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let button = self.render_button(&request.action, cx).into_any_element();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows = request.rows.iter().map(|(what, how_much)| {
            h_flex()
                .gap_3()
                .py_1()
                .child(div().flex_1().min_w_0().truncate().child(what.clone()))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(muted)
                        .child(how_much.clone()),
                )
        });
        v_flex()
            .id("confirm")
            .role(Role::AlertDialog)
            .aria_label(request.warning.to_uppercase())
            .occlude()
            .w(px(480.))
            .p_6()
            .gap_4()
            .rounded(px(14.))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.danger.opacity(0.35 + 0.65 * self.progress()))
            .shadow_lg()
            .mt(px(16.0 * (1.0 - dim)))
            .child(
                h_flex()
                    .gap_4()
                    .child(
                        icon("triangle-alert")
                            .size(px(44.))
                            .flex_shrink_0()
                            .text_color(theme.danger),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.danger)
                            .child(request.warning.to_uppercase()),
                    ),
            )
            .child(div().child(request.message.clone()))
            .when(!request.rows.is_empty(), |el| {
                el.child(
                    v_flex()
                        .id("confirm-rows")
                        .max_h(px(200.))
                        .overflow_y_scroll()
                        .px_3()
                        .py_2()
                        .rounded(theme.radius)
                        .bg(theme.background.opacity(0.6))
                        .children(rows),
                )
            })
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Button::new("cancel-delete")
                            .ghost()
                            .h(px(44.))
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close(window, cx);
                            })),
                    )
                    .child(button),
            )
    }
}

impl Render for Confirm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dim = self.dim.animate(window);
        if self.holding.is_some() || self.letting_go.is_moving() {
            window.request_animation_frame();
        }
        let request = self.request.take();
        let card = request
            .as_ref()
            .map(|request| self.render_card(request, dim, cx).into_any_element());
        self.request = request;
        let open = self.is_open();
        h_flex()
            .absolute()
            .inset_0()
            .justify_center()
            .when(dim > 0.0, |el| el.bg(black().opacity(0.78 * dim)))
            .when(open, |el| {
                el.occlude()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key_down))
                    .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                            this.let_go_of(HeldBy::Key, cx);
                        }
                    }))
            })
            .children(card)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use gpui_kit::{
        AppContext, Entity, KeyDownEvent, Keystroke, Modifiers, MouseButton, TestAppContext,
        VisualTestContext,
    };

    use super::{ask, Confirm, Request, HOLD_TIME};
    use crate::store::tests::FakeOsu;

    /// The question open in a window, and how many times it was carried out.
    fn asked<'a>(
        osu: &FakeOsu,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Confirm>, Rc<Cell<u32>>, &'a mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let store = osu.store();
        let store = cx.new(|_| store);
        let mut confirm = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let shared = Confirm::shared(store, window, cx);
            confirm = Some(shared.clone());
            Holder(shared)
        });
        let runs = Rc::new(Cell::new(0));
        let ran = runs.clone();
        cx.update(|window, cx| {
            let request = Request {
                warning: "This deletes files".into(),
                message: "Gone".into(),
                rows: vec![("Videos".into(), "2 GB".into())],
                action: "delete".into(),
                run: Box::new(move |_, _| ran.set(ran.get() + 1)),
            };
            ask(request, window, cx);
        });
        cx.run_until_parked();
        (confirm.unwrap(), runs, cx)
    }

    struct Holder(Entity<Confirm>);

    impl gpui_kit::Render for Holder {
        fn render(
            &mut self,
            _: &mut gpui_kit::Window,
            _: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            use gpui_kit::{ParentElement, Styled};
            gpui_kit::div().size_full().child(self.0.clone())
        }
    }

    fn wait(time: Duration, cx: &mut VisualTestContext) {
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn only_a_full_hold_deletes(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-hold");
        let (confirm, runs, cx) = asked(&osu, cx);
        let button = cx.debug_bounds("hold-to-delete").unwrap().center();
        let none = Modifiers::default();

        // A click is not enough, nor is almost getting there.
        cx.simulate_click(button, none);
        wait(HOLD_TIME * 2, cx);
        cx.simulate_mouse_down(button, MouseButton::Left, none);
        wait(HOLD_TIME * 9 / 10, cx);
        cx.simulate_mouse_up(button, MouseButton::Left, none);
        wait(HOLD_TIME * 2, cx);
        assert_eq!(runs.get(), 0);
        assert!(confirm.read_with(cx, |confirm, _| confirm.is_open()));

        cx.simulate_mouse_down(button, MouseButton::Left, none);
        wait(HOLD_TIME, cx);
        assert_eq!(runs.get(), 1);
        assert!(!confirm.read_with(cx, |confirm, _| confirm.is_open()));
        wait(HOLD_TIME * 2, cx);
        assert_eq!(runs.get(), 1);
    }

    #[gpui_kit::test]
    fn leaving_the_button_or_pressing_escape_stops_it(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-leave");
        let (confirm, runs, cx) = asked(&osu, cx);
        let button = cx.debug_bounds("hold-to-delete").unwrap();
        let none = Modifiers::default();
        cx.simulate_mouse_move(button.center(), None, none);
        cx.simulate_mouse_down(button.center(), MouseButton::Left, none);
        cx.simulate_mouse_move(
            gpui_kit::point(gpui_kit::px(1.), gpui_kit::px(1.)),
            MouseButton::Left,
            none,
        );
        wait(HOLD_TIME * 2, cx);
        assert_eq!(runs.get(), 0);

        cx.simulate_mouse_down(button.center(), MouseButton::Left, none);
        cx.simulate_keystrokes("escape");
        wait(HOLD_TIME * 2, cx);
        assert_eq!(runs.get(), 0);
        assert!(!confirm.read_with(cx, |confirm, _| confirm.is_open()));
    }

    #[gpui_kit::test]
    fn a_key_already_down_does_not_start_it(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-key");
        let (_, runs, cx) = asked(&osu, cx);
        let enter = |is_held| KeyDownEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
            is_held,
            prefer_character_input: false,
        };
        cx.simulate_event(enter(true));
        wait(HOLD_TIME * 2, cx);
        assert_eq!(runs.get(), 0);
        cx.simulate_event(enter(false));
        wait(HOLD_TIME, cx);
        assert_eq!(runs.get(), 1);
    }
}
