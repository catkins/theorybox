//! TheoryBox — a little music theory trainer built on gpui-kit.

mod app;
mod audio;
mod chord_builder;
mod chords;
mod circle;
mod ear_training;
mod exercise;
mod icon;
mod intervals;
mod midi;
mod piano;
mod player;
mod roman;
mod scales;
mod staff;
mod teacher;
mod theme;
mod theory;
mod tonnetz;
mod voice_leading;

#[cfg(all(feature = "sim", target_os = "macos"))]
mod sim;

use gpui_kit::{
    point, prelude::*, px, size, App, Bounds, KeyBinding, TitlebarOptions, WindowBounds,
    WindowOptions,
};

gpui_kit::actions!(theorybox, [Quit]);

fn main() {
    #[cfg(all(feature = "sim", target_os = "macos"))]
    {
        if let Some(out_dir) = sim::requested_output_dir() {
            if let Err(err) = sim::run(&out_dir) {
                eprintln!("simulation failed: {err:#}");
                std::process::exit(1);
            }
            return;
        }
    }

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx: &mut App| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
            icon::set_dock_icon();
            staff::load_fonts(cx);
            audio::init();
            let bounds = Bounds::centered(None, size(px(1200.), px(860.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("TheoryBox".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(16.0), px(17.0))),
                    }),
                    app_owns_titlebar_drag: true,
                    window_min_size: Some(size(px(1200.), px(860.))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(app::TheoryBox::new),
            )
            .detach_and_log_err(cx);
            cx.activate(true);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);

            // Closing the last window quits the app (on macOS apps otherwise
            // keep running after the window closes).
            let _quit_on_window_close = cx.on_window_closed(|cx, _window_id| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            });
        });
}
