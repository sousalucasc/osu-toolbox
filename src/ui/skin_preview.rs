//! Shows the skin being mixed in action. A bot plays a map, until the player
//! takes over with the mouse and the keyboard.

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod frame_stats;
#[cfg_attr(target_os = "linux", path = "skin_preview/on_gpu.rs")]
#[cfg_attr(not(target_os = "linux"), path = "skin_preview/no_gpu.rs")]
mod gpu;
mod map_choice;
mod map_picker;
mod playback;
mod stage_controls;
mod timeline;

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use image::Frame;

use super::{clipped, icon};
use crate::osu::live;
use crate::osu::skin::color::Colors;
use crate::osu::skin::element::Group;
use crate::platform::HiddenPointer;
use crate::preview::assets::{Assets, Options, Sources};
use crate::preview::hitsounds::{play_cue, Cue};
use crate::preview::loaded::LoadedMap;
use crate::preview::play::Who;
use crate::preview::raster::{self, Draw};
use crate::preview::scene::{self, Moment, Screen, Stage};
use crate::preview::song::Song;
use crate::preview::sounds::{music_volume, Clip, Sample, SoundBank, Speakers, KINDS, SETS};
use crate::store::Store;
use map_choice::{choose_map, LiveOsu, OsuReader};
use map_picker::MapPicker;
use playback::{next_spinner, shows_countdown_and_pass, Playback};
use stage_controls::ScenePick;

const BACKGROUND: raster::Color = [0.05, 0.05, 0.06];
/// Plays this `.osu` file instead of osu!'s map, to measure with.
const MAP_VARIABLE: &str = "OSU_TOOLBOX_PREVIEW_MAP";
/// One scene fades into the next in this long.
const FADE: Duration = Duration::from_millis(150);
/// The timeline is drawn again at most this often while the map plays.
const TIMELINE_REFRESH: Duration = Duration::from_millis(100);
/// Seeks to this long before "Ready?", to see it come in.
const READY_LEAD: f64 = 300.0;

/// A scene fading in over the one before.
#[derive(Debug, Clone, Copy)]
struct Fade {
    from: Screen,
    since: Instant,
}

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
    options: Option<Options>,
    /// The base skin alone, for "Before". Loaded the first time it is asked
    /// for.
    before_assets: Option<Arc<Assets>>,
    /// Nothing is mixed in, so "Before" shows the mix's images, whichever
    /// are loaded.
    before_is_after: bool,
    loading_before: Option<Task<()>>,
    showing_before: bool,

    stage: Option<Arc<Stage>>,
    making_stage: bool,
    /// Where the picture is in the window, and the pixels per unit there.
    place: Rc<Cell<(Bounds<Pixels>, f32)>>,

    /// The library to pick maps from, and where osu! is.
    store: Option<Entity<Store>>,
    /// Kept between reads; away while a read is going on.
    reader: Option<Box<dyn OsuReader>>,
    /// Reading osu!'s map and loading it, or one picked from the library.
    reading_map: Option<Task<()>>,
    playback: Playback,
    /// The map picked, while the demo stands in to show a part it lacks.
    set_aside: Option<Playback>,
    demo: Arc<LoadedMap>,
    music_volume: f32,

    scene_pick: ScenePick,
    /// What the part being edited asks for, which Auto shows.
    asked_screen: Screen,
    key_overlay: bool,
    /// The scene drawn last, to see when it changes.
    drawn_screen: Screen,
    fade: Option<Fade>,

    /// The pointer is over the picture, which shows the scene switcher and
    /// the moving parts of the timeline.
    hovering_stage: bool,
    timeline_focus: FocusHandle,
    /// Where the timeline's bar is in the window.
    timeline_place: Rc<Cell<Bounds<Pixels>>>,
    dragging_timeline: bool,
    /// The time and playhead on screen, and when they were drawn.
    timeline_drawn: ((u64, i32), Instant),
    map_picker: Option<Entity<MapPicker>>,
    map_picker_subscription: Option<Subscription>,

    /// Draws instead of the CPU painter where it can.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    gpu: gpu::Gpu,
    drawing: bool,
    shown: Option<Arc<RenderImage>>,
    /// The picture before, which may still be on screen.
    previous: Option<Arc<RenderImage>>,

    game_focus: FocusHandle,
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
        let demo = Arc::new(LoadedMap::demo());
        Self {
            sources: None,
            assets: None,
            colors: Colors::default(),
            sounds: None,
            loading: None,
            try_sound: false,
            options: None,
            before_assets: None,
            before_is_after: false,
            loading_before: None,
            showing_before: false,
            stage: None,
            making_stage: false,
            place: Rc::default(),
            store: None,
            reader: None,
            reading_map: None,
            playback: Playback::new(Arc::clone(&demo), None),
            set_aside: None,
            demo,
            music_volume: 1.0,
            scene_pick: ScenePick::Auto,
            asked_screen: Screen::Gameplay,
            key_overlay: false,
            drawn_screen: Screen::Gameplay,
            fade: None,
            hovering_stage: false,
            timeline_focus: cx.focus_handle().tab_stop(true),
            timeline_place: Rc::default(),
            dragging_timeline: false,
            timeline_drawn: ((0, 0), Instant::now()),
            map_picker: None,
            map_picker_subscription: None,
            gpu: Default::default(),
            drawing: false,
            shown: None,
            previous: None,
            game_focus: cx.focus_handle(),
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
            // Kept, not opened again: the song plays through them.
            if let Some(speakers) = &mut self.speakers {
                speakers.set_volume(volume);
            }
        }
        self.sources = Some(sources.clone());
        self.options = Some(options);
        self.before_assets = None;
        self.before_is_after = false;
        if self.showing_before {
            self.load_before_assets(cx);
        }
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

    /// The library to pick maps from, and where osu! is.
    pub fn use_store(&mut self, store: Entity<Store>) {
        self.store = Some(store);
    }

    /// [`SkinPreview::use_store`], for a preview being made.
    pub fn with_store(mut self, store: Entity<Store>) -> Self {
        self.use_store(store);
        self
    }

    /// The Skins tab was opened: reads the map osu! has selected, else the
    /// Trainer's last one, else the demo, and plays it once it is loaded.
    fn read_the_map(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = std::env::var_os(MAP_VARIABLE) {
            self.load_map(PathBuf::from(path), cx);
            return;
        }
        let Some(store) = &self.store else {
            return;
        };
        let library = store.read(cx).library.clone();
        let reader = self.reader.take();
        let last_seen = live::last_seen();
        self.reading_map = Some(cx.spawn(async move |this, cx| {
            let started = Instant::now();
            let (reader, chosen, song, music) = cx
                .background_spawn(async move {
                    let mut reader = reader.unwrap_or_else(|| Box::new(LiveOsu::new()));
                    let osu_dir = library.osu_dir.as_deref();
                    let chosen =
                        choose_map(reader.as_mut(), osu_dir, &library.songs_dir, last_seen);
                    let song = chosen.loaded.map.audio.as_deref().and_then(Song::open);
                    let music = osu_dir.map_or(1.0, music_volume);
                    (reader, chosen, song, music)
                })
                .await;
            frame_stats::report("map_load", started.elapsed());
            frame_stats::note(&format!("map {:?}", chosen.choice));
            this.update(cx, |this, cx| {
                this.reader = Some(reader);
                this.music_volume = music;
                this.reading_map = None;
                this.play_map(Arc::new(chosen.loaded), song, cx);
            })
            .ok();
        }));
        cx.notify();
    }

    /// Loads a map in the background and plays it once it is ready. A map
    /// that doesn't load leaves the one playing.
    fn load_map(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let osu_dir = self
            .store
            .as_ref()
            .and_then(|store| store.read(cx).library.osu_dir.clone());
        self.reading_map = Some(cx.spawn(async move |this, cx| {
            let started = Instant::now();
            let loaded = cx
                .background_spawn(async move {
                    let loaded = LoadedMap::load(&path)?;
                    let song = loaded.map.audio.as_deref().and_then(Song::open);
                    let music = osu_dir.as_deref().map_or(1.0, music_volume);
                    Ok::<_, crate::preview::loaded::LoadError>((loaded, song, music))
                })
                .await;
            frame_stats::report("map_load", started.elapsed());
            this.update(cx, |this, cx| {
                this.reading_map = None;
                match loaded {
                    Ok((loaded, song, music)) => {
                        this.music_volume = music;
                        this.play_map(Arc::new(loaded), song, cx);
                    }
                    Err(error) => {
                        eprintln!("Could not load the preview's map: {error}");
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// The bot plays `loaded` from its start.
    fn play_map(&mut self, loaded: Arc<LoadedMap>, song: Option<Song>, cx: &mut Context<Self>) {
        self.stop_loops();
        self.set_aside = None;
        self.playback = Playback::new(loaded, song);
        self.forget_buttons();
        self.pointer = None;
        cx.notify();
    }

    /// Loads the base skin alone, for "Before".
    fn load_before_assets(&mut self, cx: &mut Context<Self>) {
        let (Some(sources), Some(options)) = (self.sources.clone(), self.options) else {
            return;
        };
        let base_only = sources.base_only();
        // Nothing mixed in: before is the same as after.
        if base_only == sources {
            self.before_is_after = true;
            return;
        }
        let colors = sources.base.colors.clone();
        self.loading_before = Some(cx.spawn(async move |this, cx| {
            let assets = cx
                .background_spawn(async move { Assets::load(&base_only, &colors, options) })
                .await;
            this.update(cx, |this, cx| {
                this.before_assets = Some(Arc::new(assets));
                this.loading_before = None;
                cx.notify();
            })
            .ok();
        }));
    }

    fn show_before(&mut self, before: bool, cx: &mut Context<Self>) {
        self.showing_before = before;
        let has_before = self.before_assets.is_some() || self.before_is_after;
        if before && !has_before && self.loading_before.is_none() {
            self.load_before_assets(cx);
        }
        cx.notify();
    }

    /// The images the picture is drawn with: the base skin's for "Before"
    /// once they are loaded, else the mix's.
    fn assets_shown(&self) -> Option<&Arc<Assets>> {
        let before = self.before_assets.as_ref();
        if self.showing_before && !self.before_is_after {
            return before.or(self.assets.as_ref());
        }
        self.assets.as_ref()
    }

    /// Shows where `part` of the skin can be seen: its scene, or the moment
    /// of the map where it shows. `None` and the sounds leave it as it is.
    // The Skins tab calls this once it follows the part being edited.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn focus(&mut self, part: Option<Group>, cx: &mut Context<Self>) {
        let Some(part) = part else {
            return;
        };
        match part {
            Group::Sounds => return,
            Group::Ranking => self.asked_screen = Screen::Results,
            Group::Menus => self.asked_screen = Screen::SongSelect,
            _ => self.asked_screen = Screen::Gameplay,
        }
        self.key_overlay = part == Group::InputOverlay;
        self.back_to_the_chosen_map();
        match part {
            Group::Spinner => self.show_a_spinner(cx),
            Group::Countdown => self.show_the_countdown(cx),
            _ => {}
        }
        cx.notify();
    }

    /// The scene on screen: picked by hand, or the one the part asks for.
    fn screen(&self) -> Screen {
        match self.scene_pick {
            ScenePick::Auto => self.asked_screen,
            ScenePick::Fixed(screen) => screen,
        }
    }

    /// Seeks to the next spinner, the demo's if the map has none.
    fn show_a_spinner(&mut self, cx: &mut Context<Self>) {
        let mut next = next_spinner(self.playback.map(), self.playback.play.now);
        if next.is_none() {
            self.stand_in_with_the_demo();
            next = next_spinner(self.playback.map(), self.playback.map().start);
        }
        if let Some(t) = next {
            self.seek(t, cx);
        }
    }

    /// Seeks to "Ready?" before the countdown. The demo stands in for a map
    /// without a countdown or a break long enough for a section pass.
    fn show_the_countdown(&mut self, cx: &mut Context<Self>) {
        if !shows_countdown_and_pass(self.playback.map()) {
            self.stand_in_with_the_demo();
        }
        let map = self.playback.map();
        let ready = map.countdown.map_or(map.start, |plan| plan.ready_at());
        self.seek(ready - READY_LEAD, cx);
    }

    /// The demo plays instead of the map picked, which waits where it was.
    fn stand_in_with_the_demo(&mut self) {
        if self.set_aside.is_some() {
            return;
        }
        self.stop_loops();
        let demo = Playback::new(Arc::clone(&self.demo), None);
        let mut picked = std::mem::replace(&mut self.playback, demo);
        picked.set_held(true);
        picked.sync_song(false, None, 0.0);
        self.set_aside = Some(picked);
    }

    /// The map picked plays again, from where it was.
    fn back_to_the_chosen_map(&mut self) {
        if let Some(picked) = self.set_aside.take() {
            self.stop_loops();
            self.playback = picked;
        }
    }

    /// Jumps to `t` of the map; the bot takes over from the person.
    fn seek(&mut self, t: f64, cx: &mut Context<Self>) {
        let started = Instant::now();
        if self.is_playing() {
            self.forget_buttons();
            self.pointer = None;
        }
        let cues = self.playback.seek(t);
        self.play_cues(cues);
        self.sync_song();
        frame_stats::report("seek", started.elapsed());
        cx.notify();
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let paused = !self.playback.is_paused();
        self.playback.set_paused(paused);
        if paused {
            self.stop_loops();
        }
        self.sync_song();
        cx.notify();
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
        self.hold_still();
    }

    fn is_playing(&self) -> bool {
        self.playback.play.who() == Who::Person
    }

    fn forget_buttons(&mut self) {
        self.held.clear();
        self.stop_loops();
    }

    /// Stops the slide and spin loops.
    fn stop_loops(&mut self) {
        if let Some(speakers) = &mut self.speakers {
            speakers.stop_slide();
            speakers.stop_spin();
        }
    }

    /// The player takes over the map where the bot is.
    fn start_playing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.playback.set_paused(false);
        self.catch_up();
        self.playback.play.hand_to_person();
        self.forget_buttons();
        self.game_focus.focus(window, cx);
        self.aim(window.mouse_position());
        cx.notify();
    }

    /// The bot takes the map back where the player is, as it would have
    /// played it up to there.
    fn stop_playing(&mut self, cx: &mut Context<Self>) {
        if self.is_playing() {
            self.catch_up();
            let cues = self.playback.hand_to_bot();
            self.play_cues(cues);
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
    /// The song pauses with it.
    fn hold_still(&mut self) {
        self.playback.set_held(true);
        self.stop_loops();
        self.sync_song();
    }

    /// Brings the game to this moment, and plays the sounds it made.
    fn catch_up(&mut self) {
        let Some(assets) = self.assets.clone() else {
            return;
        };
        self.playback.set_held(false);
        let layered = self.sounds.as_ref().is_some_and(|sounds| sounds.layered);
        let cues = self.playback.catch_up(Some(&assets), layered);
        self.play_cues(cues);
        self.sync_song();
    }

    /// Plays the game's sounds with the skin's, if the sound is on. Loops
    /// stop either way.
    fn play_cues(&mut self, cues: Vec<Cue>) {
        let Some(sounds) = self.sounds.clone() else {
            return;
        };
        let sound_on = self.is_sound_on();
        for cue in cues {
            let stops = matches!(cue, Cue::StopSlide | Cue::StopSpin);
            if stops {
                if let Some(speakers) = &mut self.speakers {
                    play_cue(cue, &sounds, speakers);
                }
            } else if sound_on {
                if let Some(speakers) = self.speakers() {
                    play_cue(cue, &sounds, speakers);
                }
            }
        }
    }

    /// The song plays with the sound on, and waits while the bar is dragged.
    fn sync_song(&mut self) {
        let wanted = self.is_sound_on() && !self.dragging_timeline;
        if wanted && self.playback.has_song() {
            self.speakers();
        }
        let volume = self.music_volume;
        self.playback
            .sync_song(wanted, self.speakers.as_ref(), volume);
    }

    /// Moves the skin's cursor to a place in the window.
    fn aim(&mut self, position: gpui_kit::Point<Pixels>) {
        let (bounds, scale) = self.place.get();
        if let Some(stage) = &self.stage {
            let pixels = |length: Pixels| f32::from(length) * scale;
            let at = position - bounds.origin;
            self.playback
                .play
                .aim(stage.point((pixels(at.x), pixels(at.y))));
        }
    }

    fn mouse_moved(&mut self, position: gpui_kit::Point<Pixels>, cx: &mut Context<Self>) {
        if self.dragging_timeline {
            self.seek_to_x(position.x, cx);
            return;
        }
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
            self.playback.play.press();
            let layered = self.sounds.as_ref().is_some_and(|sounds| sounds.layered);
            let cues = self.playback.take_cues(layered);
            self.play_cues(cues);
        }
    }

    fn release(&mut self, button: &str) {
        if self.held.remove(button) && self.held.is_empty() {
            self.catch_up();
            self.playback.play.release();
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
        let Some(stage) = self.stage.clone() else {
            return;
        };
        let Some(draws) = self.draws(&stage) else {
            return;
        };
        self.drawing = true;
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

    /// What to draw now: the scene, fading in over the one before for a
    /// moment after it changes. `None` until the skin is loaded.
    fn draws(&mut self, stage: &Stage) -> Option<Vec<Draw>> {
        let assets = Arc::clone(self.assets_shown()?);
        let screen = self.screen();
        if screen != self.drawn_screen {
            let from = self.drawn_screen;
            self.fade = Some(Fade {
                from,
                since: Instant::now(),
            });
            self.drawn_screen = screen;
        }
        let mut draws = Vec::new();
        let mut opacity = 1.0;
        if let Some(fade) = self.fade {
            let done = fade.since.elapsed().as_secs_f32() / FADE.as_secs_f32();
            if done >= 1.0 {
                self.fade = None;
            } else {
                draws = scene::draw(&self.moment(fade.from, 1.0), &assets, stage);
                opacity = ease_out(done);
            }
        }
        draws.extend(scene::draw(&self.moment(screen, opacity), &assets, stage));
        Some(draws)
    }

    fn moment(&self, screen: Screen, opacity: f32) -> Moment<'_> {
        Moment {
            play: &self.playback.play,
            trail: &self.playback.trail,
            background: self.playback.loaded.background.as_ref(),
            screen,
            opacity,
            key_overlay: self.key_overlay,
        }
    }

    /// The time shown and where the playhead is, in pixels of the bar.
    fn timeline_now(&self) -> (u64, i32) {
        let now = self.playback.play.now;
        let share = timeline::share_of(now, self.playback.map());
        let width = f32::from(self.timeline_place.get().size.width);
        let seconds = (now.max(0.0) / 1000.0) as u64;
        (seconds, (share * width).round() as i32)
    }

    /// Whether the timeline shows the time and the playhead: only while it
    /// is being used, as moving them redraws the whole window.
    fn is_timeline_live(&self, window: &Window) -> bool {
        self.hovering_stage || self.dragging_timeline || self.timeline_focus.is_focused(window)
    }

    /// Draws the controls again if the time or the playhead moved, at most
    /// every [`TIMELINE_REFRESH`]: the picture itself is drawn without them.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn refresh_timeline(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.is_timeline_live(window) {
            return;
        }
        let (drawn, when) = self.timeline_drawn;
        if self.timeline_now() != drawn && when.elapsed() >= TIMELINE_REFRESH {
            cx.notify();
        }
    }

    /// The Skins tab was opened, by a click or the keyboard, if the preview
    /// wasn't on screen at the last frame. Refocusing the window doesn't
    /// count.
    fn notice_opening(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seen = window.use_keyed_state("skin-preview-opened", cx, |_, _| Cell::new(false));
        if !seen.read(cx).replace(true) {
            self.read_the_map(cx);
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
                        this.game_focus.focus(window, cx);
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
            .on_hover(cx.listener(|this, hovering: &bool, _, cx| {
                this.hovering_stage = *hovering;
                cx.notify();
            }))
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
                                moving.update(cx, |this, cx| this.mouse_moved(event.position, cx));
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                view.update(cx, |this, cx| {
                                    this.release(match event.button {
                                        MouseButton::Left => "left button",
                                        _ => "right button",
                                    });
                                    this.stop_dragging(cx);
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
            .child(self.render_stage_overlay(window, cx))
    }

    /// The timeline's bar was let go: the song starts again from there.
    fn stop_dragging(&mut self, cx: &mut Context<Self>) {
        if self.dragging_timeline {
            self.dragging_timeline = false;
            self.sync_song();
            cx.notify();
        }
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let playing = self.is_playing();
        let sound_on = self.is_sound_on();
        // The map's name is on the stage already.
        let hint = if playing {
            "Hit with any letter or a click. Esc stops."
        } else {
            "Or click the picture."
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
                            this.stop_loops();
                        }
                        this.sync_song();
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
            self.game_focus.focus(window, cx);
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

/// Fast at first, gentle at the end: 1 - (1 - t)³.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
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
        self.notice_opening(window, cx);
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
        self.timeline_drawn = (self.timeline_now(), Instant::now());
        let picture = self.render_picture(window, cx).into_any_element();
        let controls = self.render_controls(cx).into_any_element();
        let sounds = self.render_sounds(cx).into_any_element();
        v_flex()
            .w_full()
            .gap_3()
            .track_focus(&self.game_focus)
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
        TestAppContext, VisualTestContext, Window,
    };

    use super::playback::tests::loaded;
    use super::{is_letter, Group, ScenePick, Screen, SkinPreview, KINDS, READY_LEAD};

    /// The inside of the result panel at its narrowest: 360 less its padding.
    const NARROWEST: f32 = 328.0;
    const ALL_KINDS: &str = include_str!("../osu/beatmap/fixtures/all_kinds.osu");

    struct Narrow(Entity<SkinPreview>);

    impl Render for Narrow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(NARROWEST)).child(self.0.clone())
        }
    }

    /// A preview on screen in the narrowest panel.
    fn narrow_preview(cx: &mut TestAppContext) -> (Entity<SkinPreview>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let mut preview = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(SkinPreview::new);
            preview = Some(view.clone());
            let narrow = cx.new(|_| Narrow(view));
            Root::new(narrow, window, cx)
        });
        cx.simulate_resize(size(px(800.), px(900.)));
        cx.run_until_parked();
        (preview.unwrap(), cx)
    }

    /// A preview, not on screen, playing the fixture with every kind of
    /// object, which has a spinner but no countdown.
    fn preview_of_all_kinds(cx: &mut TestAppContext) -> Entity<SkinPreview> {
        let preview = cx.new(SkinPreview::new);
        preview.update(cx, |preview, cx| {
            preview.play_map(loaded(ALL_KINDS), None, cx)
        });
        preview
    }

    #[gpui_kit::test]
    fn holds_still_while_the_window_is_in_the_background(cx: &mut TestAppContext) {
        let (preview, cx) = narrow_preview(cx);

        cx.deactivate_window();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        // The game's clock stops, so it carries on from where it was.
        preview.update(cx, |preview, _| assert!(preview.playback.is_held()));
    }

    #[gpui_kit::test]
    fn sound_buttons_fit_the_narrowest_panel(cx: &mut TestAppContext) {
        let (_, cx) = narrow_preview(cx);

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

    #[gpui_kit::test]
    fn the_stage_controls_fit_inside_the_stage_at_the_narrowest(cx: &mut TestAppContext) {
        let (preview, cx) = narrow_preview(cx);
        preview.update(cx, |preview, cx| {
            preview.hovering_stage = true;
            cx.notify();
        });
        cx.run_until_parked();
        let stage = cx.debug_bounds("skin-picture").unwrap();
        let switcher = cx.debug_bounds("scene-switcher").unwrap();
        let bottom = cx.debug_bounds("stage-bottom").unwrap();
        let before_after = cx.debug_bounds("before-after").unwrap();
        let track = cx.debug_bounds("timeline-track").unwrap();

        for (name, part) in [
            ("switcher", switcher),
            ("bottom", bottom),
            ("before/after", before_after),
        ] {
            assert!(part.left() >= stage.left(), "{name} {part:?} in {stage:?}");
            assert!(
                part.right() <= stage.right(),
                "{name} {part:?} in {stage:?}"
            );
            assert!(
                part.bottom() <= stage.bottom(),
                "{name} {part:?} in {stage:?}"
            );
        }
        assert!(switcher.bottom() < bottom.top(), "they overlap");
        assert!(track.size.width >= px(40.), "no room to seek: {track:?}");
    }

    #[gpui_kit::test]
    fn arrow_keys_skip_five_seconds(cx: &mut TestAppContext) {
        let (preview, cx) = narrow_preview(cx);
        // Still, so that only the keys move the time.
        cx.deactivate_window();
        preview.update(cx, |preview, cx| {
            preview.play_map(loaded(ALL_KINDS), None, cx)
        });
        cx.update(|window, cx| {
            preview.update(cx, |preview, cx| {
                preview.seek(1000.0, cx);
                preview.timeline_focus.focus(window, cx);
            })
        });
        let now = |cx: &mut VisualTestContext| preview.read_with(cx, |p, _| p.playback.play.now);

        cx.simulate_keystrokes("right");
        assert_eq!(now(cx), 6000.0);
        cx.simulate_keystrokes("left left");
        // Not before the map's start.
        let start = preview.read_with(cx, |p, _| p.playback.map().start);
        assert_eq!(now(cx), start);
    }

    #[gpui_kit::test]
    fn focus_on_ranking_shows_results(cx: &mut TestAppContext) {
        let preview = cx.new(SkinPreview::new);
        preview.update(cx, |preview, cx| {
            preview.focus(Some(Group::Ranking), cx);
            assert_eq!(preview.screen(), Screen::Results);

            // Picked by hand, the scene stays until Auto is picked again.
            preview.scene_pick = ScenePick::Fixed(Screen::Gameplay);
            preview.focus(Some(Group::Menus), cx);
            assert_eq!(preview.screen(), Screen::Gameplay);
            preview.scene_pick = ScenePick::Auto;
            assert_eq!(preview.screen(), Screen::SongSelect);
        });
    }

    #[gpui_kit::test]
    fn focus_on_input_overlay_shows_the_keys(cx: &mut TestAppContext) {
        let preview = cx.new(SkinPreview::new);
        preview.update(cx, |preview, cx| {
            preview.focus(Some(Group::Menus), cx);
            preview.focus(Some(Group::InputOverlay), cx);
            assert!(preview.key_overlay);
            assert_eq!(preview.screen(), Screen::Gameplay);

            preview.focus(Some(Group::Score), cx);
            assert!(!preview.key_overlay);
        });
    }

    #[gpui_kit::test]
    fn focus_on_spinner_seeks_to_the_maps_spinner(cx: &mut TestAppContext) {
        let preview = preview_of_all_kinds(cx);
        preview.update(cx, |preview, cx| {
            preview.focus(Some(Group::Spinner), cx);
            // Half a second before the spinner at 3000, to see it come in.
            assert_eq!(preview.playback.play.now, 2500.0);
            assert!(preview.set_aside.is_none());
        });
    }

    #[gpui_kit::test]
    fn focus_on_countdown_without_room_uses_the_demo(cx: &mut TestAppContext) {
        let preview = preview_of_all_kinds(cx);
        preview.update(cx, |preview, cx| {
            let label = preview.playback.map().label.clone();

            preview.focus(Some(Group::Countdown), cx);
            let demo = preview.playback.map();
            assert!(demo.label.contains("[Demo]"), "{}", demo.label);
            let ready = demo.countdown.unwrap().ready_at();
            assert_eq!(preview.playback.play.now, ready - READY_LEAD);

            // Another part brings the map back, where it was.
            preview.focus(Some(Group::Score), cx);
            assert_eq!(preview.playback.map().label, label);
        });
    }

    #[gpui_kit::test]
    fn before_follows_a_new_skin(cx: &mut TestAppContext) {
        use crate::preview::scene::tests::blank_assets;
        use std::sync::Arc;

        let preview = cx.new(SkinPreview::new);
        preview.update(cx, |preview, _| {
            // A skin with nothing mixed in: before is the same as after.
            preview.assets = Some(Arc::new(blank_assets()));
            preview.before_is_after = true;
            preview.showing_before = true;

            let next = Arc::new(blank_assets());
            preview.assets = Some(Arc::clone(&next));

            assert!(Arc::ptr_eq(preview.assets_shown().unwrap(), &next));
        });
    }

    #[test]
    fn only_letters_hit() {
        assert!(is_letter("z") && is_letter("B") && is_letter("ç"));
        for other in ["1", " ", ",", "space", "enter", "f5", ""] {
            assert!(!is_letter(other), "{other:?}");
        }
    }
}
