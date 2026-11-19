//! The app icon the user picked (Settings → Appearance → App icon).
//!
//! The icons are embedded PNGs (`app_icon_data.rs`, made by
//! `scripts/make-app-icons.py`). On macOS the Dock icon is swapped while
//! OpenCrate runs; on Windows the window and taskbar icon is. Neither changes
//! the icon of the installed app in Finder / Explorer, and the choice is
//! applied again at every start. "default" is the icon bundled with the app.

use crate::app_icon_data::ICONS;

/// The id of the bundled icon.
pub const DEFAULT: &str = "default";

pub fn exists(id: &str) -> bool {
    ICONS.iter().any(|(i, _)| *i == id)
}

/// Show icon `id` now. Unknown ids are ignored.
pub fn apply(app: &tauri::AppHandle, id: &str) {
    let Some((_, png)) = ICONS.iter().find(|(i, _)| *i == id) else {
        return;
    };
    let png: &'static [u8] = png;
    let default = id == DEFAULT;
    let handle = app.clone();
    // Dock and window icons must be changed on the main thread.
    let _ = app.run_on_main_thread(move || set(&handle, png, default));
}

#[cfg(target_os = "macos")]
fn set(_app: &tauri::AppHandle, png: &'static [u8], default: bool) {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    use std::ffi::c_void;

    // SAFETY: plain AppKit calls on the main thread, on classes AppKit
    // documents (NSApplication, NSData, NSImage). `nil` for the image puts
    // back the icon from the app bundle. The image we create is released
    // once NSApplication holds its own reference.
    unsafe {
        let Some(app_class) = AnyClass::get(c"NSApplication") else {
            return;
        };
        let ns_app: *mut AnyObject = msg_send![app_class, sharedApplication];
        if ns_app.is_null() {
            return;
        }
        if default {
            let nil: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![ns_app, setApplicationIconImage: nil];
            return;
        }
        let (Some(data_class), Some(image_class)) =
            (AnyClass::get(c"NSData"), AnyClass::get(c"NSImage"))
        else {
            return;
        };
        let data: *mut AnyObject = msg_send![
            data_class,
            dataWithBytes: png.as_ptr() as *const c_void,
            length: png.len()
        ];
        let image: *mut AnyObject = msg_send![image_class, alloc];
        let image: *mut AnyObject = msg_send![image, initWithData: data];
        if image.is_null() {
            return;
        }
        let _: () = msg_send![ns_app, setApplicationIconImage: image];
        let _: () = msg_send![image, release];
    }
}

#[cfg(not(target_os = "macos"))]
fn set(app: &tauri::AppHandle, png: &'static [u8], default: bool) {
    use tauri::Manager;
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let icon = if default {
        app.default_window_icon().cloned()
    } else {
        tauri::image::Image::from_bytes(png).ok()
    };
    if let Some(icon) = icon {
        let _ = window.set_icon(icon);
    }
}
