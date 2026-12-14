// A release build is a window, not a console program: no black box beside it on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! UwUDocs for macOS, Windows and Linux. All server talk is `uwudocs-core`'s; this is the window.

mod app;
mod config;

use gpui_kit::*;

fn main() {
    config::clear_open_dir();
    gpui_kit::application().with_assets(uwu_gpui::Assets).run(|cx| {
        // Our fonts on the kit's theme before its init, as UwUNotes does: saves a slow font lookup.
        let mut theme = gpui_kit::component::Theme::default();
        theme.font_family = uwu_gpui::SANS.into();
        theme.mono_font_family = uwu_gpui::MONO.into();
        cx.set_global(theme);
        gpui_kit::init(cx);
        uwu_gpui::init(cx);
        // The painted poses are private: a `nyu/` folder beside the executable, else no Nyu.
        if let Some(dir) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("nyu"))) {
            uwu_gpui::nyu::set_poses(uwu_gpui::NyuPoses::dir(dir), cx);
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(960.), px(680.)), cx)),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            uwu_gpui::follow_system_appearance(window, cx);
            window.on_window_should_close(cx, |_, cx| {
                config::clear_open_dir();
                cx.quit();
                true
            });
            cx.new(|cx| app::Docs::new(window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
