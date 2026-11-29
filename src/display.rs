//! Color management for the main window.
//!
//! The window stack (winit + OpenGL) does not tag its surface with a color space, so macOS sends
//! its pixels to the display unconverted. On wide-gamut (Display P3) screens that makes every
//! sRGB color, including the video preview, look more saturated than the same video in QuickTime,
//! Safari or on YouTube. Tagging the window as sRGB makes macOS convert it like any other app.
#[cfg(target_os = "macos")]
pub fn use_srgb(handle: &impl raw_window_handle::HasWindowHandle) {
    use objc2::{class, msg_send, runtime::AnyObject};
    use raw_window_handle::RawWindowHandle;
    let Ok(handle) = handle.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: the handle comes from the live main window on the main thread (app creation);
    // NSView -window and NSWindow -setColorSpace: are plain AppKit calls on those objects.
    unsafe {
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return;
        }
        let srgb: *mut AnyObject = msg_send![class!(NSColorSpace), sRGBColorSpace];
        let _: () = msg_send![window, setColorSpace: srgb];
    }
}

#[cfg(not(target_os = "macos"))]
pub fn use_srgb(_: &impl raw_window_handle::HasWindowHandle) {}
