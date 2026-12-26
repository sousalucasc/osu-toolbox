//! stable-utility: ferramentas para o osu! stable num app só.

// Na versão release, não abre um console junto com a janela.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod collections_view;
mod osu;

use collections_view::CollectionsView;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(900.), px(640.)), cx)),
                window_min_size: Some(size(px(480.), px(320.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("stable-utility".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| CollectionsView::new()))
                .detach_and_log_err(cx);
        });
}
