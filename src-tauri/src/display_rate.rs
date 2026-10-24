//! Let the waveforms animate at the display's full refresh rate.
//!
//! WebKit holds web content animations (`requestAnimationFrame`) to about
//! 60 fps by default, even on 120 Hz ProMotion screens. Safari's developer
//! feature flag "Prefer page rendering updates near 60fps" switches that
//! off; this does the same for OpenCrate's window, through WebKit's feature
//! list. If a WebKit version doesn't offer the flag, nothing changes and
//! the waveforms simply run at 60 fps. The frame rate cap in Settings
//! still applies on top.

#[cfg(target_os = "macos")]
pub fn unlock(window: &tauri::WebviewWindow) {
    use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
    use objc2::{msg_send, sel};
    use std::ffi::{CStr, c_char};

    const FLAG: &CStr = c"PreferPageRenderingUpdatesNear60FPSEnabled";

    let _ = window.with_webview(|webview| {
        // SAFETY: every message goes to an object of the class WebKit
        // documents for it (WKWebView → WKWebViewConfiguration →
        // WKPreferences; NSArray of _WKFeature; NSString), and the two
        // private selectors are checked with respondsToSelector: first.
        unsafe {
            let wk = webview.inner() as *mut AnyObject;
            if wk.is_null() {
                return;
            }
            let Some(prefs_class) = AnyClass::get(c"WKPreferences") else {
                return;
            };
            let features_sel: Sel = sel!(_features);
            let set_sel: Sel = sel!(_setEnabled:forFeature:);
            let has_features: Bool = msg_send![prefs_class, respondsToSelector: features_sel];
            if !has_features.as_bool() {
                return;
            }
            let config: *mut AnyObject = msg_send![wk, configuration];
            let prefs: *mut AnyObject = msg_send![config, preferences];
            if prefs.is_null() {
                return;
            }
            let can_set: Bool = msg_send![prefs, respondsToSelector: set_sel];
            if !can_set.as_bool() {
                return;
            }
            let features: *mut AnyObject = msg_send![prefs_class, _features];
            if features.is_null() {
                return;
            }
            let count: usize = msg_send![features, count];
            for i in 0..count {
                let feature: *mut AnyObject = msg_send![features, objectAtIndex: i];
                let key: *mut AnyObject = msg_send![feature, key];
                if key.is_null() {
                    continue;
                }
                let utf8: *const c_char = msg_send![key, UTF8String];
                if !utf8.is_null() && CStr::from_ptr(utf8) == FLAG {
                    let _: () = msg_send![prefs, _setEnabled: Bool::NO, forFeature: feature];
                    break;
                }
            }
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn unlock(_window: &tauri::WebviewWindow) {
    // WebView2 (Windows) already follows the display's refresh rate.
}
