//! The question before anything is deleted. It darkens the whole window, asks
//! what is about to happen, and its button has to be held down.

use std::time::{Duration, Instant};

use gpui_kit::base::{A11yDisabledExt, FocusTrapElement};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::hold_sound::{self, Hold};
use super::motion::{self, Tween};
use super::{clipped, icon};
use crate::preview::sounds::{effect_volume, Speakers};
use crate::store::Store;

/// Long enough to change your mind, short enough not to annoy.
pub const HOLD_TIME: Duration = Duration::from_millis(1500);
/// How long the speakers stay open for the last sound.
const LAST_SOUND: Duration = Duration::from_millis(400);

type Run = Box<dyn FnOnce(bool, &mut Window, &mut App)>;

/// What the question says.
pub struct Question {
    /// The question at the top.
    pub title: String,
    pub message: String,
    /// What is in it, with the size or number of each.
    pub rows: Vec<(String, String)>,
    /// What the button says after "Hold to".
    pub action: String,
}

/// Something that only goes if the player also ticks it.
pub struct Extra {
    pub label: String,
    /// What is asked while it is ticked.
    pub question: Question,
    /// Nothing is left to delete without it, so the button waits for the tick.
    pub is_everything: bool,
}

/// What is about to be deleted.
pub struct Request {
    pub question: Question,
    pub extra: Option<Extra>,
    /// Runs once the button was held long enough, with whether the extra was
    /// ticked.
    pub run: Run,
}

impl Request {
    /// What is asked, with the extra ticked or not.
    fn asked(&self, ticked: bool) -> &Question {
        match &self.extra {
            Some(extra) if ticked => &extra.question,
            _ => &self.question,
        }
    }

    fn waits_for_the_tick(&self, ticked: bool) -> bool {
        let is_everything = self.extra.as_ref().is_some_and(|extra| extra.is_everything);
        is_everything && !ticked
    }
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
    /// Whether the extra of the question was ticked.
    ticked: bool,
    /// The bar going back after the button is let go.
    letting_go: Tween,
    dim: Tween,
    speakers: Option<Speakers>,
    speakers_task: Option<Task<()>>,
    /// The whole question, which the keyboard can't leave.
    focus: FocusHandle,
    hold_button: FocusHandle,
    /// What had the keyboard before.
    previous_focus: Option<FocusHandle>,
    _activation: Subscription,
    _hold_button_blur: Subscription,
}

impl Confirm {
    /// Creates it and makes [`ask`] use it.
    pub fn shared(store: Entity<Store>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let confirm = cx.new(|cx: &mut Context<Self>| {
            let hold_button = cx.focus_handle().tab_stop(true);
            let hold_button_blur = cx.on_blur(&hold_button, window, |this, _, cx| this.let_go(cx));
            Self {
                store,
                request: None,
                holding: None,
                ticked: false,
                letting_go: Tween::at(0.0),
                dim: Tween::at(0.0),
                speakers: None,
                speakers_task: None,
                focus: cx.focus_handle(),
                hold_button,
                _hold_button_blur: hold_button_blur,
                previous_focus: None,
                // The release may go to another window and never be seen here.
                _activation: cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                    if !window.is_window_active() {
                        this.let_go(cx);
                    }
                }),
            }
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
        self.ticked = false;
        self.holding = None;
        self.letting_go = Tween::at(0.0);
        self.dim.go(1.0, motion::FAST);
        self.hold_button.focus(window, cx);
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
        let Some(request) = &self.request else {
            return;
        };
        if self.holding.is_some() || request.waits_for_the_tick(self.ticked) {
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
            self.letting_go = Tween::between(self.progress(), 0.0, motion::FAST);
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
        let ticked = self.ticked;
        if let Some(request) = self.close(window, cx) {
            // Later, because it may ask something else.
            window.defer(cx, move |window, cx| (request.run)(ticked, window, cx));
        }
    }

    fn tick_extra(&mut self, on: bool, cx: &mut Context<Self>) {
        // What the button would delete changes, so the hold starts over.
        self.let_go(cx);
        self.ticked = on;
        cx.notify();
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
            // On Cancel these keys cancel. A key still down from before must
            // not start it.
            "space" | "enter" if !event.is_held && self.hold_button.is_focused(window) => {
                self.hold(HeldBy::Key, window, cx)
            }
            _ => {}
        }
        cx.stop_propagation();
    }

    fn render_tick(&self, extra: &Extra, cx: &mut Context<Self>) -> impl IntoElement {
        let tick = Checkbox::new("confirm-extra-box")
            .label(extra.label.clone())
            .checked(self.ticked)
            .on_click(cx.listener(|this, on: &bool, _, cx| this.tick_extra(*on, cx)));
        div().debug_selector(|| "confirm-extra".into()).child(tick)
    }

    fn render_button(
        &self,
        action: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let progress = self.progress();
        let held = self.holding.is_some();
        let theme = cx.theme();
        let ring = theme.ring;
        let hover = theme.secondary_hover;
        let label = match held {
            true => "Keep holding…".to_owned(),
            false => format!("Hold to {action}"),
        };
        h_flex()
            .id("hold-to-delete")
            .track_focus(&self.hold_button)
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
            .border_color(theme.input)
            .bg(theme.secondary)
            .focus_visible(move |s| s.border_color(ring))
            .when(!enabled, |el| el.opacity(0.5).cursor_default())
            .when(enabled, |el| el.cursor_pointer())
            .when(enabled && !held, |el| el.hover(move |s| s.bg(hover)))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(relative(progress))
                    // Dark enough for the label to be read over it.
                    .bg(theme.popover.blend(theme.danger.opacity(0.34)))
                    // A bright edge leads the fill, once there is some.
                    .when(progress > 0.0, |el| {
                        el.border_r_2().border_color(theme.danger)
                    }),
            )
            .child(
                h_flex()
                    .relative()
                    .gap_2()
                    .font_weight(FontWeight::BOLD)
                    .child(icon("trash").size_4().text_color(theme.danger))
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
            .a11y_disabled(!enabled)
    }

    fn render_card(
        &self,
        request: &Request,
        dim: f32,
        window_height: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let question = request.asked(self.ticked);
        let enabled = !request.waits_for_the_tick(self.ticked);
        let button = self
            .render_button(&question.action, enabled, cx)
            .into_any_element();
        let extra = request.extra.as_ref();
        let tick = extra.map(|extra| self.render_tick(extra, cx).into_any_element());
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows = question
            .rows
            .iter()
            .enumerate()
            .map(|(row, (what, how_much))| {
                h_flex()
                    .gap_3()
                    .py_1()
                    .child(clipped(("row", row), what.clone()).flex_1())
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(muted)
                            .child(how_much.clone()),
                    )
            });
        v_flex()
            .id("confirm")
            .debug_selector(|| "confirm-card".into())
            .role(Role::AlertDialog)
            .aria_label(question.title.clone())
            .occlude()
            .w(px(480.))
            // In a short window the rows give up height, and scroll.
            .max_h(window_height - px(16.))
            .p_6()
            .gap_4()
            .rounded(px(14.))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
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
                            .child(question.title.clone()),
                    ),
            )
            .child(div().child(question.message.clone()))
            .when(!question.rows.is_empty(), |el| {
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
            .children(tick)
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
        let card = request.as_ref().map(|request| {
            let height = window.viewport_size().height;
            self.render_card(request, dim, height, cx)
                .into_any_element()
        });
        self.request = request;
        let overlay = h_flex()
            .absolute()
            .inset_0()
            .justify_center()
            .when(dim > 0.0, |el| el.bg(black().opacity(0.78 * dim)))
            .children(card);
        if !self.is_open() {
            return overlay.into_any_element();
        }
        overlay
            .occlude()
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                    this.let_go_of(HeldBy::Key, cx);
                }
            }))
            .focus_trap("confirm-overlay", &self.focus)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would replace #[test] with GPUI's own.
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::Duration;

    use gpui_kit::base::Root;
    use gpui_kit::component::button::Button;
    use gpui_kit::{
        AppContext, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
        TestAppContext, VisualTestContext,
    };

    use super::{ask, Confirm, Extra, Question, Request, HOLD_TIME};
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
        // Under a Root, as in the app: it is what moves the focus on Tab.
        let (_, cx) = cx.add_window_view(|window, cx| {
            let shared = Confirm::shared(store, window, cx);
            confirm = Some(shared.clone());
            let holder = cx.new(|_| Holder(shared));
            Root::new(holder, window, cx)
        });
        // As when someone is using it: only an active window reports a lost focus.
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        let runs = Rc::new(Cell::new(0));
        let ran = runs.clone();
        cx.update(|window, cx| {
            let request = Request {
                question: question(),
                extra: None,
                run: Box::new(move |_, _, _| ran.set(ran.get() + 1)),
            };
            ask(request, window, cx);
        });
        cx.run_until_parked();
        (confirm.unwrap(), runs, cx)
    }

    struct Holder(Entity<Confirm>);

    fn question() -> Question {
        Question {
            title: "Delete 2 files forever?".into(),
            message: "Gone".into(),
            rows: vec![("Videos".into(), "2 GB".into())],
            action: "delete".into(),
        }
    }

    /// Whether the extra was ticked, each time a question was carried out.
    type Ticks = Rc<RefCell<Vec<bool>>>;

    fn ask_with_extra(is_everything: bool, ticks: &Ticks, cx: &mut VisualTestContext) {
        let ticks = ticks.clone();
        cx.update(|window, cx| {
            let request = Request {
                question: question(),
                extra: Some(Extra {
                    label: "Also the backgrounds".into(),
                    question: question(),
                    is_everything,
                }),
                run: Box::new(move |ticked, _, _| ticks.borrow_mut().push(ticked)),
            };
            ask(request, window, cx);
        });
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_long_question_fits_the_smallest_window(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-smallest");
        let (_, _, cx) = asked(&osu, cx);
        cx.simulate_resize(gpui_kit::size(gpui_kit::px(640.), gpui_kit::px(480.)));
        cx.update(|window, cx| {
            let mut long = question();
            long.message = "What is deleted can't be brought back. ".repeat(4);
            long.rows = vec![("A row".into(), "1 MB".into()); 30];
            let request = Request {
                question: long,
                extra: Some(Extra {
                    label: "Also the backgrounds".into(),
                    question: question(),
                    is_everything: false,
                }),
                run: Box::new(|_, _, _| {}),
            };
            ask(request, window, cx);
        });
        // Until the card has finished coming up.
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let card = cx.debug_bounds("confirm-card").unwrap();
        assert!(card.top() >= gpui_kit::px(0.), "{card:?}");
        assert!(card.bottom() <= gpui_kit::px(480.), "{card:?}");
    }

    fn hold_with_the_mouse(cx: &mut VisualTestContext) {
        let button = cx.debug_bounds("hold-to-delete").unwrap().center();
        cx.simulate_mouse_down(button, MouseButton::Left, Modifiers::default());
        wait(HOLD_TIME, cx);
        cx.simulate_mouse_up(button, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
    }

    fn click_the_tick(cx: &mut VisualTestContext) {
        let tick = cx.debug_bounds("confirm-extra").expect("the tick").center();
        cx.simulate_click(tick, Modifiers::default());
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn the_extra_is_off_until_ticked(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-extra");
        let (_, _, cx) = asked(&osu, cx);
        let ticks = Ticks::default();

        ask_with_extra(false, &ticks, cx);
        hold_with_the_mouse(cx);
        assert_eq!(*ticks.borrow(), [false]);

        ask_with_extra(false, &ticks, cx);
        click_the_tick(cx);
        hold_with_the_mouse(cx);
        assert_eq!(*ticks.borrow(), [false, true]);

        // Ticking it once says nothing about the next question.
        ask_with_extra(false, &ticks, cx);
        hold_with_the_mouse(cx);
        assert_eq!(*ticks.borrow(), [false, true, false]);
    }

    #[gpui_kit::test]
    fn nothing_is_deleted_before_the_tick_when_the_extra_is_everything(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-everything");
        let (confirm, _, cx) = asked(&osu, cx);
        let ticks = Ticks::default();
        ask_with_extra(true, &ticks, cx);

        hold_with_the_mouse(cx);
        cx.simulate_event(enter_down(false));
        wait(HOLD_TIME, cx);
        cx.simulate_event(enter_up());
        assert!(ticks.borrow().is_empty());
        assert!(is_open(&confirm, cx));

        click_the_tick(cx);
        hold_with_the_mouse(cx);
        assert_eq!(*ticks.borrow(), [true]);
    }

    #[gpui_kit::test]
    fn ticking_lets_go_of_the_button(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-tick-holding");
        let (confirm, _, cx) = asked(&osu, cx);
        let ticks = Ticks::default();
        ask_with_extra(false, &ticks, cx);

        let button = cx.debug_bounds("hold-to-delete").unwrap().center();
        cx.simulate_mouse_down(button, MouseButton::Left, Modifiers::default());
        confirm.update(cx, |confirm, cx| confirm.tick_extra(true, cx));
        wait(HOLD_TIME, cx);
        assert!(ticks.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn tab_reaches_the_tick_and_cancel(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-extra-tab");
        let (confirm, _, cx) = asked(&osu, cx);
        let ticks = Ticks::default();
        ask_with_extra(false, &ticks, cx);

        cx.simulate_keystrokes("tab");
        let space = Keystroke::parse("space").unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: space.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke: space });
        cx.run_until_parked();
        assert!(
            confirm.read_with(cx, |confirm, _| confirm.ticked),
            "the tick"
        );

        cx.simulate_keystrokes("tab");
        cx.simulate_event(enter_down(false));
        cx.simulate_event(enter_up());
        cx.run_until_parked();
        assert!(!is_open(&confirm, cx), "Cancel");
        assert!(ticks.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn tab_stays_inside_the_question_with_a_tick(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-extra-trap");
        let (confirm, _, cx) = asked(&osu, cx);
        ask_with_extra(false, &Ticks::default(), cx);
        for press in 1..=5 {
            cx.simulate_keystrokes("tab");
            assert!(has_the_focus(&confirm, cx), "Tab number {press}");
        }
    }

    impl gpui_kit::Render for Holder {
        fn render(
            &mut self,
            _: &mut gpui_kit::Window,
            _: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            use gpui_kit::{ParentElement, Styled};
            // Something behind the question that Tab could wander off to.
            let behind = Button::new("behind").label("Behind");
            gpui_kit::div()
                .size_full()
                .child(behind)
                .child(self.0.clone())
        }
    }

    fn wait(time: Duration, cx: &mut VisualTestContext) {
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    }

    fn enter_down(is_held: bool) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
            is_held,
            prefer_character_input: false,
        }
    }

    fn enter_up() -> KeyUpEvent {
        KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        }
    }

    fn is_open(confirm: &Entity<Confirm>, cx: &mut VisualTestContext) -> bool {
        confirm.read_with(cx, |confirm, _| confirm.is_open())
    }

    fn has_the_focus(confirm: &Entity<Confirm>, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| confirm.read(cx).focus.contains_focused(window, cx))
    }

    #[gpui_kit::test]
    fn enter_on_cancel_cancels(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-cancel");
        let (confirm, runs, cx) = asked(&osu, cx);
        // From where the question opens, Tab reaches Cancel.
        cx.simulate_keystrokes("tab");
        cx.simulate_event(enter_down(false));
        wait(HOLD_TIME, cx);
        cx.simulate_event(enter_up());
        cx.run_until_parked();
        assert_eq!(runs.get(), 0);
        assert!(!is_open(&confirm, cx));
    }

    #[gpui_kit::test]
    fn tab_stays_inside_the_question(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-tab");
        let (confirm, _, cx) = asked(&osu, cx);
        for press in 1..=3 {
            cx.simulate_keystrokes("tab");
            assert!(has_the_focus(&confirm, cx), "Tab number {press}");
        }
    }

    #[gpui_kit::test]
    fn losing_the_focus_stops_the_hold(cx: &mut TestAppContext) {
        let osu = FakeOsu::new("confirm-blur");
        let (confirm, runs, cx) = asked(&osu, cx);
        cx.simulate_event(enter_down(false));
        cx.simulate_keystrokes("tab");
        wait(HOLD_TIME, cx);
        assert_eq!(runs.get(), 0);
        assert!(is_open(&confirm, cx));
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
        cx.simulate_event(enter_down(true));
        wait(HOLD_TIME * 2, cx);
        assert_eq!(runs.get(), 0);
        cx.simulate_event(enter_down(false));
        wait(HOLD_TIME, cx);
        assert_eq!(runs.get(), 1);
    }
}
