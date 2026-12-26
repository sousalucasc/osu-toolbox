//! Tela que lista as coleções do osu!.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::component::button::Button;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::osu::collection_db::{self, Collection};
use crate::osu::install;

pub struct CollectionsView {
    osu_dir: Option<PathBuf>,
    collections: Vec<Collection>,
    /// Mapas distintos: o mesmo mapa pode estar em várias coleções.
    unique_maps: usize,
    error: Option<SharedString>,
    scroll: UniformListScrollHandle,
}

impl CollectionsView {
    pub fn new() -> Self {
        let mut view = Self {
            osu_dir: None,
            collections: Vec::new(),
            unique_maps: 0,
            error: None,
            scroll: UniformListScrollHandle::new(),
        };
        view.load();
        view
    }

    fn load(&mut self) {
        self.osu_dir = install::find();
        self.collections.clear();
        self.error = None;

        match &self.osu_dir {
            None => self.error = Some(
                "Não achei o osu! stable. Defina a variável de ambiente OSU_PATH com a pasta dele."
                    .into(),
            ),
            Some(dir) => match collection_db::read(&dir.join("collection.db")) {
                Ok(collections) => self.collections = collections,
                Err(e) => {
                    self.error = Some(format!("Não consegui ler o collection.db: {e}").into())
                }
            },
        }

        self.unique_maps = self
            .collections
            .iter()
            .flat_map(|c| &c.beatmap_md5s)
            .collect::<HashSet<_>>()
            .len();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        h_flex()
            .justify_between()
            .gap_4()
            .child(
                v_flex()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Coleções"),
                    )
                    .when_some(self.osu_dir.as_ref(), |el, dir| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .truncate()
                                .child(dir.display().to_string()),
                        )
                    }),
            )
            .child(
                Button::new("reload")
                    .label("Recarregar")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.load();
                        cx.notify();
                    })),
            )
    }

    fn render_row(&self, ix: usize, cx: &App) -> impl IntoElement {
        let collection = &self.collections[ix];
        let theme = cx.theme();
        h_flex()
            .id(ix)
            .w_full()
            .h(px(40.))
            .px_3()
            .gap_4()
            .justify_between()
            .border_b_1()
            .border_color(theme.border)
            .hover(|style| style.bg(theme.list_hover))
            .child(div().min_w_0().truncate().child(collection.name.clone()))
            .child(
                div()
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(count(collection.beatmap_md5s.len(), "mapa", "mapas")),
            )
    }
}

impl Render for CollectionsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (background, foreground, muted, danger) = (
            theme.background,
            theme.foreground,
            theme.muted_foreground,
            theme.danger,
        );

        let root = v_flex()
            .size_full()
            .p_4()
            .gap_4()
            .bg(background)
            .text_color(foreground)
            .child(self.render_header(cx));

        if let Some(error) = &self.error {
            return root.child(div().text_color(danger).child(error.clone()));
        }
        if self.collections.is_empty() {
            return root.child(
                div()
                    .text_color(muted)
                    .child("Você ainda não tem nenhuma coleção no osu!."),
            );
        }

        let summary = format!(
            "{} · {}",
            count(self.collections.len(), "coleção", "coleções"),
            count(self.unique_maps, "mapa diferente", "mapas diferentes"),
        );
        root.child(div().text_sm().text_color(muted).child(summary))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "collections",
                            self.collections.len(),
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                range.map(|ix| this.render_row(ix, cx)).collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
    }
}

fn count(n: usize, singular: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { singular } else { plural })
}
