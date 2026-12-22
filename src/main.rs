//! TheoryBox — a little music theory trainer built on gpui.

mod app;
mod ear_training;
mod midi;
mod theory;

use gpui::{
    actions, prelude::*, px, App, Application, Bounds, KeyBinding, WindowBounds, WindowOptions,
    size,
};

actions!(theorybox, [Quit]);

fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(960.), px(640.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|cx| app::TheoryBox::new(cx)),
        )
        .unwrap();
        cx.activate(true);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);

        // Closing the last window quits the app (on macOS apps otherwise
        // keep running after the window closes).
        let _quit_on_window_close = cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        });
    });
}