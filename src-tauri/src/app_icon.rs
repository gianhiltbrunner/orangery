//! Light or dark Dock icon, following the theme: the bundle's icon (dark)
//! can't follow the appearance without an asset catalog built by Xcode, so the
//! running app swaps its Dock icon instead. Finder keeps the bundle's icon.

/// The light icon (design/icon-light.svg), 512 px: the Dock's largest size.
#[cfg(target_os = "macos")]
const LIGHT: &[u8] = include_bytes!("../icons/dock-light.png");

/// Shows the light icon in the Dock, or the bundle's own (dark) one. Must
/// run on the main thread; elsewhere, and off macOS, it does nothing.
#[cfg(target_os = "macos")]
pub fn set(light: bool) {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let image = light.then(|| NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(LIGHT))).flatten();
    // SAFETY: on the main thread; None restores the bundle's icon.
    unsafe { app.setApplicationIconImage(image.as_deref()) };
}

#[cfg(not(target_os = "macos"))]
pub fn set(_light: bool) {}

#[cfg(test)]
mod tests {
    #[test]
    fn light_icon_is_a_512px_png() {
        let png = include_bytes!("../icons/dock-light.png");
        assert_eq!(&png[1..4], b"PNG");
        // IHDR: width and height, big-endian, at bytes 16..24.
        let size = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        assert_eq!((size(16), size(20)), (512, 512));
    }

    #[test]
    fn off_the_main_thread_it_does_nothing() {
        // Test threads aren't the main thread: must return, not crash.
        super::set(true);
        super::set(false);
    }
}
