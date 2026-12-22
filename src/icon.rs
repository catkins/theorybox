//! Application (Dock) icon.

/// Set the running application's Dock icon from the embedded PNG. On macOS a
/// bare `cargo run` executable has no bundle icon, so this gives it the right
/// icon in the Dock and app switcher. Bundled `.app` builds use `AppIcon.icns`
/// from `Info.plist` as well.
#[cfg(target_os = "macos")]
pub fn set_dock_icon() {
    use objc2::AnyThread;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let data = unsafe { NSData::dataWithBytes_length(ICON_PNG.as_ptr().cast(), ICON_PNG.len()) };
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    unsafe {
        app.setApplicationIconImage(Some(&image));
    }
}

#[cfg(not(target_os = "macos"))]
pub fn set_dock_icon() {}
