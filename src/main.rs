//! osu-toolbox: tools for osu! stable in a single app.

// Release builds don't open a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod download;
mod filter;
mod links;
mod osu;
mod store;
mod ui;

use gpui_kit::*;

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            ui::apply_theme(cx);
            app::bind_keys(cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1180.), px(760.)), cx)),
                window_min_size: Some(size(px(960.), px(600.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("osu-toolbox".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| app::Toolbox::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
