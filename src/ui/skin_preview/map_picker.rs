//! The library's osu!standard maps, searchable, to play one in the preview.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{v_flex, ActiveTheme, Sizable};
use gpui_kit::*;

use crate::osu::osu_db::Beatmap;
use crate::store::Library;
use crate::ui::clipped;

const WIDTH: f32 = 300.0;
const ROW_HEIGHT: f32 = 40.0;
const LIST_HEIGHT: f32 = 280.0;

/// A map was picked: the `.osu` file to play.
pub struct MapPicked(pub PathBuf);

pub struct MapPicker {
    search: Entity<InputState>,
    library: Arc<Library>,
    /// The places in the library of the maps that fit the search.
    shown: Vec<usize>,
    scroll: UniformListScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<MapPicked> for MapPicker {}

impl MapPicker {
    pub fn new(library: Arc<Library>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search artist, title or difficulty")
        });
        let subscription = cx.subscribe(&search, |this: &mut Self, _, event, cx| {
            if let InputEvent::Change = event {
                this.refresh(cx);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        });
        let shown = matching(&library.maps, "");
        Self {
            search,
            library,
            shown,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
        }
    }

    /// The search's, which the typing goes to when the list opens.
    pub fn search_focus(&self, cx: &App) -> FocusHandle {
        self.search.read(cx).focus_handle(cx)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_lowercase();
        self.shown = matching(&self.library.maps, &query);
        cx.notify();
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (hover, muted) = (theme.list_hover, theme.muted_foreground);
        range
            .filter_map(|row| {
                let map = &self.library.maps[*self.shown.get(row)?];
                let path = self.library.map_path(map);
                let song = format!("{} – {}", map.artist, map.title);
                let element = v_flex()
                    .id(("map", row))
                    .role(Role::ListBoxOption)
                    .aria_label(format!("{song} [{}]", map.difficulty))
                    .h(px(ROW_HEIGHT))
                    .px_2()
                    .justify_center()
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .hover(|s| s.bg(hover))
                    .child(clipped(("map-song", row), song).text_sm())
                    .child(
                        clipped(("map-difficulty", row), map.difficulty.clone())
                            .text_xs()
                            .text_color(muted),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(MapPicked(path.clone()))));
                Some(element.into_any_element())
            })
            .collect()
    }
}

/// The osu!standard maps whose search text has every word of `query`,
/// which is in lowercase.
pub fn matching(maps: &[Beatmap], query: &str) -> Vec<usize> {
    let words: Vec<&str> = query.split_whitespace().collect();
    let fits = |map: &Beatmap| map.mode == 0 && words.iter().all(|w| map.search.contains(w));
    (0..maps.len()).filter(|ix| fits(&maps[*ix])).collect()
}

impl Render for MapPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let list = if self.shown.is_empty() {
            let why = if self.library.maps.is_empty() {
                "No maps in the library yet"
            } else {
                "No osu!standard map fits the search"
            };
            div()
                .h(px(LIST_HEIGHT))
                .p_2()
                .text_sm()
                .text_color(muted)
                .child(why)
                .into_any_element()
        } else {
            let rows = uniform_list(
                "preview-maps",
                self.shown.len(),
                cx.processor(|this, range: Range<usize>, _, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .size_full();
            div()
                .id("preview-maps-list")
                .role(Role::ListBox)
                .aria_label("Maps")
                .h(px(LIST_HEIGHT))
                .child(rows)
                .into_any_element()
        };
        v_flex()
            .debug_selector(|| "map-picker".into())
            .w(px(WIDTH))
            .gap_2()
            .child(Input::new(&self.search).small())
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::{matching, Beatmap};

    fn map(mode: u8, search: &str) -> Beatmap {
        Beatmap {
            mode,
            search: search.into(),
            ..Beatmap::default()
        }
    }

    #[test]
    fn every_word_has_to_fit_and_only_standard_maps_show() {
        let maps = [
            map(0, "camellia ghost [extra]"),
            map(3, "camellia ghost [7k]"),
            map(0, "camellia flamewall [insane]"),
        ];

        assert_eq!(matching(&maps, "camellia ghost"), [0]);
        assert_eq!(matching(&maps, ""), [0, 2]);
        assert!(matching(&maps, "nothing").is_empty());
    }
}
