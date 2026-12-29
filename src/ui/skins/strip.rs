//! The options strip: under the stage, one row of tiles that scrolls sideways,
//! each showing the selected part from one skin. Only the tiles in sight are
//! built, so a few hundred skins cost no more than a dozen.

use std::ops::Range;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::tile::{render_tile_art, tile_art};
use super::{SkinsView, Slot};
use crate::osu::skin::Skin;
use crate::ui::{clipped, count, empty, icon, panel, tab_stop, watch_size};

/// Between two tiles.
const TILE_GAP: f32 = 8.0;
/// How much of the next tile shows past the edge, to say there are more.
const PEEK: f32 = 24.0;
const MIN_TILE_WIDTH: f32 = 112.0;

/// The width of a tile in a row this wide: as many whole tiles as fit, with a
/// slice of the next one showing.
pub(super) fn tile_width(row_width: f32) -> f32 {
    let room = row_width - PEEK;
    let whole = (room / (MIN_TILE_WIDTH + TILE_GAP)).floor().max(1.0);
    (room / whole - TILE_GAP).floor().max(1.0)
}

/// From one tile's left edge to the next one's.
fn tile_step(row_width: f32) -> f32 {
    tile_width(row_width) + TILE_GAP
}

/// The places in the row that are at least partly in sight.
fn tiles_in_sight(scrolled: f32, row_width: f32, total: usize) -> Range<usize> {
    let step = tile_step(row_width);
    let first = (scrolled / step).floor().max(0.0) as usize;
    let last = ((scrolled + row_width) / step).ceil().max(0.0) as usize;
    first.min(total)..last.min(total)
}

/// What the strip keeps between frames.
pub(super) struct Strip {
    pub scroll: ScrollHandle,
    /// How wide the row of tiles was last painted.
    pub row_width: f32,
    pub focus: FocusHandle,
}

impl Strip {
    pub fn new(cx: &mut App) -> Self {
        Self {
            scroll: ScrollHandle::new(),
            row_width: 0.0,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// How far the row is scrolled, as a positive distance.
    fn scrolled(&self) -> f32 {
        -f32::from(self.scroll.offset().x)
    }

    fn scroll_to(&self, scrolled: f32, total: usize) {
        let content = total as f32 * tile_step(self.row_width) - TILE_GAP;
        let furthest = (content - self.row_width).max(0.0);
        let x = scrolled.clamp(0.0, furthest);
        self.scroll.set_offset(point(px(-x), px(0.)));
    }

    /// Scrolls by one tile, back with a negative `tiles`.
    fn scroll_by(&self, tiles: f32, total: usize) {
        let step = tile_step(self.row_width);
        self.scroll_to(self.scrolled() + tiles * step, total);
    }

    /// Scrolls the least that brings the tile of this place into sight.
    pub fn bring_into_sight(&self, place: usize, total: usize) {
        let step = tile_step(self.row_width);
        let left = place as f32 * step;
        let right = left + tile_width(self.row_width);
        let scrolled = self.scrolled();
        if left < scrolled {
            self.scroll_to(left, total);
        } else if right > scrolled + self.row_width {
            self.scroll_to(right - self.row_width, total);
        }
    }

    fn is_at_start(&self) -> bool {
        self.scrolled() <= 0.5
    }

    fn is_at_end(&self, total: usize) -> bool {
        let content = total as f32 * tile_step(self.row_width) - TILE_GAP;
        self.scrolled() + self.row_width >= content - 0.5
    }
}

impl SkinsView {
    pub(super) fn render_strip(&self, cx: &mut Context<Self>) -> Div {
        let total = self.store.read(cx).library.skins.len();
        let strip = panel(cx).size_full().px_2().pt_2().gap_2();
        if total == 0 {
            return strip.child(empty(
                "palette",
                "No skins found",
                "The osu! Skins folder is empty.",
                cx,
            ));
        }
        let header = h_flex()
            .flex_shrink_0()
            .justify_between()
            .gap_4()
            .child(
                clipped("strip-title", self.slot.label())
                    .px_1()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                div()
                    .debug_selector(|| "strip-search".into())
                    .w(px(220.))
                    .max_w(relative(0.6))
                    .child(
                        Input::new(&self.search)
                            .small()
                            .prefix(icon("search").size_3p5())
                            .cleanable(true),
                    ),
            );
        let shown = self.shown_skins.len();
        let earlier = Button::new("strip-earlier")
            .debug_selector(|| "strip-earlier".into())
            .ghost()
            .small()
            .icon(icon("chevron-left"))
            .accessibility_label("Earlier skins")
            .tooltip("Earlier skins")
            .disabled(self.strip.is_at_start())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.strip.scroll_by(-1.0, shown);
                cx.notify();
            }));
        let later = Button::new("strip-later")
            .debug_selector(|| "strip-later".into())
            .ghost()
            .small()
            .icon(icon("chevron-right"))
            .accessibility_label("Later skins")
            .tooltip("Later skins")
            .disabled(self.strip.is_at_end(shown))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.strip.scroll_by(1.0, shown);
                cx.notify();
            }));
        strip.child(header).child(
            h_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .gap_1()
                .child(earlier)
                .child(self.render_tile_row(cx))
                .child(later),
        )
    }

    fn render_tile_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let watch = watch_size(
            cx.entity(),
            |this: &Self| this.strip.row_width,
            |seen| seen.width,
            |this, width, cx| {
                let first_time = this.strip.row_width == 0.0;
                this.strip.row_width = width;
                // Until now there was no knowing where the chosen tile is.
                if first_time {
                    this.scroll_to_choice(cx);
                }
                cx.notify();
            },
        );
        let row = tab_stop(div().id("tiles"), cx)
            .debug_selector(|| "tiles".into())
            .track_focus(&self.strip.focus)
            .role(Role::ListBox)
            .aria_label("Skins")
            .on_key_down(cx.listener(Self::strip_key_down))
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(watch);
        if self.shown_skins.is_empty() {
            let query = self.search.read(cx).value().trim().to_owned();
            return row.child(
                h_flex()
                    .size_full()
                    .justify_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .debug_selector(|| "no-match".into())
                    .child(format!("No skin matches \"{query}\".")),
            );
        }
        let width = tile_width(self.strip.row_width);
        let step = tile_step(self.strip.row_width);
        let total = self.shown_skins.len();
        let in_sight = tiles_in_sight(self.strip.scrolled(), self.strip.row_width, total);
        let tiles: Vec<_> = in_sight
            .map(|place| {
                let ix = self.shown_skins[place];
                self.render_tile(ix, cx)
                    .absolute()
                    .top_0()
                    .left(px(place as f32 * step))
                    .w(px(width))
                    .h_full()
            })
            .collect();
        row.child(
            div()
                .id("tiles-scroll")
                .size_full()
                .overflow_x_scroll()
                .track_scroll(&self.strip.scroll)
                .pb_2()
                .child(
                    div()
                        .relative()
                        .h_full()
                        .w(px(total as f32 * step - TILE_GAP))
                        .children(tiles),
                ),
        )
    }

    /// One skin's version of the selected part, and its name.
    fn render_tile(&self, ix: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let skin = self.store.read(cx).library.skins[ix].clone();
        let chosen = self.source(self.slot).is_some_and(|s| s.dir == skin.dir);
        let art = render_tile_art(tile_art(&skin, self.slot), cx);
        let theme = cx.theme();
        let (hovered, clicked) = (skin.clone(), skin.clone());
        v_flex()
            .id(("tile", ix))
            .debug_selector(move || format!("tile-{ix}"))
            .role(Role::ListBoxOption)
            .aria_label(tile_description(&skin, self.slot))
            .aria_selected(chosen)
            .items_center()
            .px_1()
            .pt_1()
            .pb_1()
            .gap_1()
            .border_2()
            .rounded(theme.radius)
            .cursor_pointer()
            .map(|el| match chosen {
                true => el.border_color(theme.primary).bg(theme.list_active),
                false => el
                    .border_color(transparent_black())
                    .bg(theme.list_hover)
                    .hover(|s| s.bg(theme.list_active)),
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(art),
            )
            .child(
                clipped(("tile-name", ix), skin.name.clone())
                    .w_full()
                    .text_center()
                    .text_xs(),
            )
            .on_hover(cx.listener(move |this, is_hovered: &bool, _, cx| {
                this.hover_tile(&hovered, *is_hovered, cx)
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.pick(clicked.clone(), cx)))
    }

    /// The stage shows the skin under the pointer, without choosing it.
    fn hover_tile(&mut self, skin: &Arc<Skin>, is_hovered: bool, cx: &mut Context<Self>) {
        let is_this = |hovered: &Arc<Skin>| hovered.dir == skin.dir;
        if is_hovered {
            if !self.hovered.as_ref().is_some_and(is_this) {
                self.hovered = Some(skin.clone());
                cx.notify();
            }
        } else if self.hovered.as_ref().is_some_and(is_this) {
            self.hovered = None;
            cx.notify();
        }
    }

    /// Left and Right, or Up and Down, pick the skin before or after.
    fn strip_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let step = match event.keystroke.key.as_str() {
            "left" | "up" => -1,
            "right" | "down" => 1,
            _ => return,
        };
        cx.stop_propagation();
        self.step_skin(step, cx);
    }

    /// The place in the row of the skin chosen for the slot.
    pub(super) fn chosen_place(&self, cx: &App) -> Option<usize> {
        let chosen = self.source(self.slot)?;
        let skins = &self.store.read(cx).library.skins;
        self.shown_skins
            .iter()
            .position(|&ix| skins[ix].dir == chosen.dir)
    }

    /// Picks the skin `step` tiles away, stopping at both ends. With none
    /// picked yet, it starts at the first.
    pub(super) fn step_skin(&mut self, step: isize, cx: &mut Context<Self>) {
        let last = self.shown_skins.len().saturating_sub(1);
        let place = match self.chosen_place(cx) {
            Some(place) => place.saturating_add_signed(step).min(last),
            None => 0,
        };
        let Some(&ix) = self.shown_skins.get(place) else {
            return;
        };
        let skin = self.store.read(cx).library.skins[ix].clone();
        self.pick(skin, cx);
        self.strip.bring_into_sight(place, self.shown_skins.len());
    }

    /// The skins whose name has what the search says, in the library's order.
    pub(super) fn find_shown_skins(&mut self, cx: &App) {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let skins = &self.store.read(cx).library.skins;
        self.shown_skins = (0..skins.len())
            .filter(|&ix| query.is_empty() || skins[ix].name.to_lowercase().contains(&query))
            .collect();
    }
}

/// What a screen reader says of a tile: the skin, and how much of the part
/// it has.
fn tile_description(skin: &Skin, slot: Slot) -> String {
    match slot {
        Slot::Part(target) => match skin.count(target) {
            0 => format!("{}, uses the osu! default", skin.name),
            n => format!("{}, {}", skin.name, count(n, "file", "files")),
        },
        Slot::Base | Slot::Colors => skin.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::{tile_width, tiles_in_sight};

    #[test]
    fn tiles_fit_whole_with_a_peek() {
        assert_eq!(tile_width(600.0), 136.0);
        // Always at least one, however narrow.
        assert_eq!(tile_width(100.0), 68.0);
    }

    #[test]
    fn only_the_tiles_in_sight_are_built() {
        // Tiles of 136 every 144: 600 from 300 shows places 2 to 6.
        assert_eq!(tiles_in_sight(300.0, 600.0, 400), 2..7);
        assert_eq!(tiles_in_sight(0.0, 600.0, 3), 0..3);
    }
}
