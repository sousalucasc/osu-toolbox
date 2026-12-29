//! Shows the skin being mixed in action. A bot plays a map, until the player
//! takes over with the mouse and the keyboard.

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod frame_stats;
#[cfg_attr(target_os = "linux", path = "skin_preview/on_gpu.rs")]
#[cfg_attr(not(target_os = "linux"), path = "skin_preview/no_gpu.rs")]
mod gpu;
mod map_choice;
mod playback;

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use image::Frame;

use super::{clipped, icon};
use crate::osu::skin::color::Colors;
use crate::platform::HiddenPointer;
use crate::preview::assets::Judgement;
use crate::preview::assets::{Assets, Options, Sources};
use crate::preview::loaded::LoadedMap;
use crate::preview::map::ObjectKind;
use crate::preview::play::{Event, Play, Who};
use crate::preview::raster;
use crate::preview::scene::{self, Moment, Screen, Stage, Trail};
use crate::preview::sounds::{Clip, Sample, SoundBank, Speakers, KINDS, SETS};

const BACKGROUND: raster::Color = [0.05, 0.05, 0.06];
/// The map plays again from the start this long after its end.
const PAUSE_BEFORE_REPLAY: f64 = 1000.0;
/// Plays this `.osu` file instead of the demo map, to measure with.
const MAP_VARIABLE: &str = "OSU_TOOLBOX_PREVIEW_MAP";

pub struct SkinPreview {
    sources: Option<Sources>,
    assets: Option<Arc<Assets>>,
    /// The colors of the mix, which change without the images.
    colors: Colors,
    sounds: Option<Arc<SoundBank>>,
    /// Replacing the task forgets the skin that was being loaded.
    loading: Option<Task<()>>,
    /// Play the main hitsound once the new skin is loaded.
    try_sound: bool,

    stage: Option<Arc<Stage>>,
    making_stage: bool,
    /// Where the picture is in the window, and the pixels per unit there.
    place: Rc<Cell<(Bounds<Pixels>, f32)>>,

    loaded: Arc<LoadedMap>,
    play: Play,
    trail: Trail,
    last: Instant,

    /// Draws instead of the CPU painter where it can.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    gpu: gpu::Gpu,
    drawing: bool,
    shown: Option<Arc<RenderImage>>,
    /// The picture before, which may still be on screen.
    previous: Option<Arc<RenderImage>>,

    focus: FocusHandle,
    /// Letters and buttons that are down.
    held: HashSet<String>,
    pointer: Option<HiddenPointer>,

    speakers: Option<Speakers>,
    volume: f32,
    /// `None` leaves sound on only while the player plays.
    sound: Option<bool>,
}

impl SkinPreview {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let loaded = Arc::new(LoadedMap::demo());
        let play = bot_play(&loaded);
        if let Some(path) = std::env::var_os(MAP_VARIABLE) {
            Self::load_map(PathBuf::from(path), cx);
        }
        Self {
            sources: None,
            assets: None,
            colors: Colors::default(),
            sounds: None,
            loading: None,
            try_sound: false,
            stage: None,
            making_stage: false,
            place: Rc::default(),
            trail: Trail::new(play.cursor),
            play,
            loaded,
            last: Instant::now(),
            gpu: Default::default(),
            drawing: false,
            shown: None,
            previous: None,
            focus: cx.focus_handle(),
            held: HashSet::new(),
            pointer: None,
            speakers: None,
            volume: 1.0,
            sound: None,
        }
    }

    /// Changes the skin or its colors. Until a new skin is loaded, the old one
    /// plays on.
    pub fn show(
        &mut self,
        sources: Sources,
        colors: &Colors,
        options: Options,
        volume: f32,
        cx: &mut Context<Self>,
    ) {
        if self.colors != *colors {
            self.colors = colors.clone();
            self.apply_colors_to_assets();
            cx.notify();
        }
        if self.sources.as_ref() == Some(&sources) {
            return;
        }
        if volume != self.volume {
            self.volume = volume;
            self.speakers = None;
        }
        self.sources = Some(sources.clone());
        let colors = self.colors.clone();
        self.loading = Some(cx.spawn(async move |this, cx| {
            let (assets, sounds) = cx
                .background_spawn(async move {
                    let assets = Assets::load(&sources, &colors, options);
                    let (hitsounds, combo_break) = sources.sound_skins();
                    (assets, SoundBank::load(hitsounds, combo_break))
                })
                .await;
            this.update(cx, |this, cx| {
                this.assets = Some(Arc::new(assets));
                // They may have changed while the images were loading.
                this.apply_colors_to_assets();
                this.sounds = Some(Arc::new(sounds));
                if std::mem::take(&mut this.try_sound) {
                    this.play(Sample::HIT);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Loads a map in the background and plays it once it is ready.
    fn load_map(path: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move { LoadedMap::load(&path) })
                .await;
            match loaded {
                Ok(loaded) => this
                    .update(cx, |this, cx| {
                        this.loaded = Arc::new(loaded);
                        this.start_over();
                        cx.notify();
                    })
                    .ok(),
                Err(error) => {
                    eprintln!("Could not load the preview's map: {error}");
                    None
                }
            };
        })
        .detach();
    }

    fn apply_colors_to_assets(&mut self) {
        if let Some(assets) = &mut self.assets {
            Arc::make_mut(assets).apply_colors(&self.colors);
        }
    }

    #[cfg(test)]
    pub fn assets(&self) -> Option<&Assets> {
        self.assets.as_deref()
    }

    /// Plays the main hitsound of the next skin when it is ready.
    pub fn try_sound(&mut self) {
        self.try_sound = true;
    }

    /// Goes quiet, as the screen is about to change.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.stop_playing(cx);
        if let Some(speakers) = &mut self.speakers {
            speakers.stop_slide();
        }
    }

    fn is_playing(&self) -> bool {
        self.play.who() == Who::Person
    }

    /// The bot plays the map from its start.
    fn start_over(&mut self) {
        self.play = bot_play(&self.loaded);
        self.trail = Trail::new(self.play.cursor);
        self.last = Instant::now();
        self.forget_buttons();
    }

    fn forget_buttons(&mut self) {
        self.held.clear();
        if let Some(speakers) = &mut self.speakers {
            speakers.stop_slide();
        }
    }

    /// The player takes over the map where the bot is.
    fn start_playing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.catch_up();
        self.play.hand_to_person();
        self.forget_buttons();
        self.focus.focus(window, cx);
        self.aim(window.mouse_position());
        cx.notify();
    }

    /// The bot takes the map back where the player is, as it would have
    /// played it up to there.
    fn stop_playing(&mut self, cx: &mut Context<Self>) {
        if self.is_playing() {
            self.catch_up();
            let now = self.play.now;
            self.play.seek(now, &self.loaded.replay);
            self.forget_buttons();
            self.pointer = None;
            cx.notify();
        }
    }

    fn is_sound_on(&self) -> bool {
        self.sound.unwrap_or(self.is_playing())
    }

    /// Opening the speakers takes a moment, so it waits for the first sound.
    fn speakers(&mut self) -> Option<&mut Speakers> {
        if self.speakers.is_none() {
            self.speakers = Speakers::open(self.volume);
        }
        self.speakers.as_mut()
    }

    fn play(&mut self, sample: Sample) {
        let Some(sounds) = self.sounds.clone() else {
            return;
        };
        if let (Some(sound), Some(speakers)) = (sounds.get(sample), self.speakers()) {
            speakers.play(sound);
        }
    }

    /// Stops drawing while another window has the focus, like osu! while you
    /// play, so the game picks up where it was and costs nothing meanwhile.
    fn hold_still(&mut self) {
        self.last = Instant::now();
        if let Some(speakers) = &mut self.speakers {
            speakers.stop_slide();
        }
    }

    /// Brings the game to this moment.
    fn catch_up(&mut self) {
        let Some(assets) = self.assets.clone() else {
            return;
        };
        let elapsed = self.last.elapsed().as_secs_f64() * 1000.0;
        self.last = Instant::now();
        self.play
            .advance(elapsed, |play| self.trail.follow(play, &assets));
        self.play_game_sounds();
        self.replay_after_the_end();
    }

    /// Plays the map again once it is over, the player too.
    fn replay_after_the_end(&mut self) {
        let map = &self.loaded.map;
        if self.play.now < map.end + PAUSE_BEFORE_REPLAY {
            return;
        }
        let was_playing = self.is_playing();
        self.play.seek(map.start, &self.loaded.replay);
        if was_playing {
            self.play.hand_to_person();
        }
        self.trail = Trail::new(self.play.cursor);
        self.forget_buttons();
    }

    /// The simple sounds of today: a hit, a tick and the slide, whatever
    /// the map asks for.
    fn play_game_sounds(&mut self) {
        for event in self.play.take_events() {
            match event {
                Event::Judged {
                    object, judgement, ..
                } => {
                    if self.is_slider(object) {
                        self.stop_slide();
                    }
                    if judgement != Judgement::Miss {
                        self.play_if_on(Sample::HIT);
                    }
                }
                Event::SliderHead { judgement, .. } if judgement != Judgement::Miss => {
                    self.play_if_on(Sample::HIT);
                }
                Event::SliderRepeat { hit: true, .. } => self.play_if_on(Sample::HIT),
                Event::SliderTick { hit: true, .. } => self.play_if_on(Sample::TICK),
                Event::FollowStart { .. } => self.start_slide(),
                Event::FollowLost { .. } => self.stop_slide(),
                _ => {}
            }
        }
    }

    fn is_slider(&self, object: usize) -> bool {
        let kind = &self.loaded.map.objects[object].kind;
        matches!(kind, ObjectKind::Slider(_))
    }

    fn play_if_on(&mut self, sample: Sample) {
        if self.is_sound_on() {
            self.play(sample);
        }
    }

    fn start_slide(&mut self) {
        if !self.is_sound_on() {
            return;
        }
        let sounds = self.sounds.clone();
        let slide = sounds.as_ref().and_then(|s| s.get(Sample::SLIDE));
        if let (Some(slide), Some(speakers)) = (slide, self.speakers()) {
            speakers.start_slide(slide);
        }
    }

    fn stop_slide(&mut self) {
        if let Some(speakers) = &mut self.speakers {
            speakers.stop_slide();
        }
    }

    /// Moves the skin's cursor to a place in the window.
    fn aim(&mut self, position: gpui_kit::Point<Pixels>) {
        let (bounds, scale) = self.place.get();
        if let Some(stage) = &self.stage {
            let pixels = |length: Pixels| f32::from(length) * scale;
            let at = position - bounds.origin;
            self.play.aim(stage.point((pixels(at.x), pixels(at.y))));
        }
    }

    fn mouse_moved(&mut self, position: gpui_kit::Point<Pixels>) {
        if !self.is_playing() {
            return;
        }
        self.catch_up();
        self.aim(position);
        let inside = self.place.get().0.contains(&position);
        if inside != self.pointer.is_some() {
            self.pointer = inside.then(HiddenPointer::new);
        }
    }

    fn press(&mut self, button: String) {
        if self.is_playing() && self.held.insert(button) {
            self.catch_up();
            self.play.press();
            self.play_game_sounds();
        }
    }

    fn release(&mut self, button: &str) {
        if self.held.remove(button) && self.held.is_empty() {
            self.catch_up();
            self.play.release();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if !self.is_playing() || key.modifiers.control || key.modifiers.alt {
            return;
        }
        if key.key == "escape" {
            self.stop_playing(cx);
            cx.stop_propagation();
        } else if is_letter(&key.key) {
            if !event.is_held {
                self.press(key.key.clone());
            }
            cx.stop_propagation();
        }
    }

    fn fit_stage(&mut self, cx: &mut Context<Self>) {
        let (bounds, scale) = self.place.get();
        let pixels = |length: Pixels| (f32::from(length) * scale).round() as usize;
        let (width, height) = (pixels(bounds.size.width), pixels(bounds.size.height));
        let fits = |s: &Arc<Stage>| (s.width, s.height) == (width, height);
        if self.making_stage || width < 32 || height < 32 || self.stage.as_ref().is_some_and(fits) {
            return;
        }
        self.making_stage = true;
        cx.spawn(async move |this, cx| {
            let stage = cx
                .background_spawn(async move { Stage::new(width, height) })
                .await;
            this.update(cx, |this, cx| {
                this.stage = Some(Arc::new(stage));
                this.making_stage = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Starts drawing this moment, unless the last picture is not done yet.
    fn draw(&mut self, cx: &mut Context<Self>) {
        if self.drawing {
            return;
        }
        self.catch_up();
        let (Some(assets), Some(stage)) = (&self.assets, &self.stage) else {
            return;
        };
        self.drawing = true;
        let draws = scene::draw(&self.moment(), assets, stage);
        let (width, height) = (stage.width, stage.height);
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_spawn(async move {
                    let picture = raster::render(width, height, BACKGROUND, &draws);
                    RenderImage::new(vec![Frame::new(picture)])
                })
                .await;
            this.update(cx, |this, cx| {
                this.drawing = false;
                if let Some(old) = this.previous.take() {
                    cx.drop_image(old, None);
                }
                this.previous = this.shown.replace(Arc::new(image));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn moment(&self) -> Moment<'_> {
        Moment {
            play: &self.play,
            trail: &self.trail,
            background: self.loaded.background.as_ref(),
            screen: Screen::Gameplay,
            opacity: 1.0,
            key_overlay: false,
        }
    }

    fn render_picture(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // As tall as the window has room for, at most.
        let tallest = window.viewport_size().height - px(HEIGHT_AROUND_PICTURE);
        let view = cx.entity();
        let place = self.place.clone();
        let painted = view.clone();
        let theme = cx.theme();
        let playing = self.is_playing();
        div()
            .id("picture")
            .debug_selector(|| "skin-picture".into())
            .relative()
            .w_full()
            .max_w(tallest * (4.0 / 3.0))
            .mx_auto()
            .aspect_ratio(4.0 / 3.0)
            .rounded(theme.radius)
            .overflow_hidden()
            .bg(rgb(0x0d0d0f))
            .border_2()
            .border_color(if playing {
                theme.primary
            } else {
                theme.primary.opacity(0.0)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.is_playing() {
                        this.focus.focus(window, cx);
                        this.press("left button".into());
                    } else {
                        this.start_playing(window, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, _| this.press("right button".into())),
            )
            .children(self.shown.clone().map(|image| {
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(theme.radius)
                    .object_fit(ObjectFit::Fill)
            }))
            .child(
                canvas(
                    move |bounds, window, _| place.set((bounds, window.scale_factor())),
                    move |bounds, _, window, cx| {
                        painted.update(cx, |this, cx| this.paint_gpu(bounds, window, cx));
                        // The whole window counts, or a fast hand would leave
                        // the cursor or a button behind.
                        let moving = view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                moving.update(cx, |this, _| this.mouse_moved(event.position));
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                view.update(cx, |this, _| {
                                    this.release(match event.button {
                                        MouseButton::Left => "left button",
                                        _ => "right button",
                                    })
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let playing = self.is_playing();
        let sound_on = self.is_sound_on();
        let hint = if playing {
            "Hit with any letter or a click. Esc stops.".to_string()
        } else {
            format!("Autoplay: {}", self.loaded.map.label)
        };
        h_flex()
            .gap_2()
            .child(
                Button::new("take-over")
                    .small()
                    .map(|b| if playing { b.outline() } else { b.primary() })
                    .icon(icon(if playing { "square" } else { "play" }))
                    .label(if playing { "Stop" } else { "Play it yourself" })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.is_playing() {
                            this.stop_playing(cx);
                        } else {
                            this.start_playing(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("sound")
                    .small()
                    .ghost()
                    .icon(icon(if sound_on { "volume-2" } else { "volume-x" }))
                    .accessibility_label("Sound")
                    .tooltip(if sound_on {
                        "Turn the sound off"
                    } else {
                        "Turn the sound on"
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.sound = Some(!this.is_sound_on());
                        if this.sound == Some(false) {
                            if let Some(speakers) = &mut this.speakers {
                                speakers.stop_slide();
                            }
                        }
                        this.keep_keyboard(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                clipped("preview-hint", hint)
                    .flex_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            )
    }

    /// The buttons take the keyboard when clicked; the game needs it back.
    fn keep_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_playing() {
            self.focus.focus(window, cx);
        }
    }

    fn sound_button(
        &self,
        label: &'static str,
        sample: Sample,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let problem = match self.sounds.as_ref().map(|s| s.clip(sample)) {
            Some(Clip::Ready(_)) => None,
            Some(Clip::Silent) => Some("Silent in this skin"),
            Some(Clip::Unreadable) => Some("This file's format is not supported"),
            Some(Clip::Missing) | None => Some("The skin leaves this one to osu!"),
        };
        let id = match sample {
            Sample::Set(set, kind) => set * KINDS.len() + kind,
            Sample::ComboBreak => 100,
        };
        Button::new(("sound", id))
            .small()
            .label(label)
            .disabled(problem.is_some())
            .when_some(problem, |b, problem| b.tooltip(problem))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.play(sample);
                this.keep_keyboard(window, cx);
            }))
    }

    fn render_sounds(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let rows: Vec<_> = SETS
            .iter()
            .enumerate()
            .map(|(set, (name, _))| {
                let mut buttons: Vec<_> = KINDS
                    .iter()
                    .enumerate()
                    .map(|(kind, (label, sound_name))| {
                        let button = self.sound_button(label, Sample::Set(set, kind), cx);
                        div()
                            .debug_selector(|| (*sound_name).into())
                            .flex_1()
                            .child(button)
                    })
                    .collect();
                // In a narrow panel the second half goes under the first.
                let second_half = buttons.split_off(KINDS.len() / 2);
                let halves =
                    [buttons, second_half].map(|half| h_flex().flex_1().gap_1().children(half));
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .w(px(52.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(muted)
                            .child(*name),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_1()
                            .children(halves),
                    )
            })
            .collect();
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .h(px(28.))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Hitsounds"),
                    )
                    .child(self.sound_button("Combo break", Sample::ComboBreak, cx)),
            )
            .children(rows)
    }
}

fn bot_play(loaded: &LoadedMap) -> Play {
    Play::with_plan(Arc::clone(&loaded.map), Arc::clone(&loaded.plan))
}

/// The bar, the switch and the margins of the window, above and below the
/// picture.
const HEIGHT_AROUND_PICTURE: f32 = 132.0;
/// Any letter hits, so that everyone finds their own keys.
fn is_letter(key: &str) -> bool {
    let mut chars = key.chars();
    chars.next().is_some_and(char::is_alphabetic) && chars.next().is_none()
}

impl Render for SkinPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fit_stage(cx);
        if window.is_window_active() {
            if !self.keep_drawing_on_gpu(window, cx) {
                self.draw(cx);
                if self.assets.is_some() {
                    // Only happens while this is on screen.
                    window.request_animation_frame();
                }
            }
        } else {
            // Focusing the window again draws it all, which wakes this up.
            self.hold_still();
        }
        let picture = self.render_picture(window, cx).into_any_element();
        let controls = self.render_controls(cx).into_any_element();
        let sounds = self.render_sounds(cx).into_any_element();
        v_flex()
            .w_full()
            .gap_3()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                this.release(&event.keystroke.key);
            }))
            // Going to do something else gives the preview back to the bot.
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.stop_playing(cx)))
            .child(picture)
            .child(controls)
            .child(sounds)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::Root;
    use gpui_kit::{
        div, px, size, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled,
        TestAppContext, Window,
    };

    use std::time::{Duration, Instant};

    use super::{is_letter, SkinPreview, KINDS};

    /// The inside of the result panel at its narrowest: 360 less its padding.
    const NARROWEST: f32 = 328.0;

    struct Narrow(Entity<SkinPreview>);

    impl Render for Narrow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(NARROWEST)).child(self.0.clone())
        }
    }

    #[gpui_kit::test]
    fn holds_still_while_the_window_is_in_the_background(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut preview = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(SkinPreview::new);
            preview = Some(view.clone());
            Root::new(view, window, cx)
        });
        let preview = preview.unwrap();
        cx.run_until_parked();
        let long_ago = Instant::now() - Duration::from_secs(5);
        preview.update(cx, |preview, _| preview.last = long_ago);

        cx.deactivate_window();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        // Coming back carries on from where it stopped, not 5 seconds later.
        preview.update(cx, |preview, _| {
            assert!(preview.last.elapsed() < Duration::from_secs(1));
        });
    }

    #[gpui_kit::test]
    fn sound_buttons_fit_the_narrowest_panel(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let preview = cx.new(SkinPreview::new);
            let narrow = cx.new(|_| Narrow(preview));
            Root::new(narrow, window, cx)
        });
        cx.simulate_resize(size(px(800.), px(900.)));
        cx.run_until_parked();

        for (label, name) in KINDS {
            let button = cx.debug_bounds(name).unwrap();
            // The test font is 0.6em wide, and a small button pads 8px a side.
            let needed = px(label.len() as f32 * 8.4 + 16.0);
            assert!(button.size.width >= needed, "{label} is cut: {button:?}");
            assert!(
                button.right() <= px(NARROWEST),
                "{label} is out: {button:?}"
            );
        }
    }

    #[test]
    fn only_letters_hit() {
        assert!(is_letter("z") && is_letter("B") && is_letter("ç"));
        for other in ["1", " ", ",", "space", "enter", "f5", ""] {
            assert!(!is_letter(other), "{other:?}");
        }
    }
}
