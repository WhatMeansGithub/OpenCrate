//! The main window's size and place: remembered when OpenCrate closes and
//! restored at startup, as long as it still fits a connected screen.
//! Otherwise (the first time, or a screen gone) the window opens at about
//! 90% of the screen, centred. The window starts hidden
//! (`tauri.conf.json`); it's shown first and then sized, because macOS
//! ignores sizes set while it's hidden.

use serde::{Deserialize, Serialize};
use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewWindow, WindowEvent};

use crate::state::AppState;

/// Settings key (JSON, physical pixels).
pub(crate) const KEY: &str = "window_state";

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Saved {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    maximized: bool,
}

fn load(window: &WebviewWindow) -> Option<Saved> {
    let state = window.app_handle().state::<AppState>();
    let json = state.library.lock().ok()?.setting(KEY).ok()??;
    serde_json::from_str(&json).ok()
}

fn store(window: &WebviewWindow, saved: &Saved) {
    let state = window.app_handle().state::<AppState>();
    if let (Ok(mut lib), Ok(json)) = (state.library.lock(), serde_json::to_string(saved)) {
        let _ = lib.set_setting(KEY, &json);
    }
}

/// Show the window, then size and place it (macOS ignores sizes set
/// while it's hidden, and may restore a zoomed frame of its own).
pub fn restore(window: &WebviewWindow) {
    let _ = window.show();
    let monitors = window.available_monitors().unwrap_or_default();
    let fits = |s: &Saved| {
        let (cx, cy) = (s.x + s.width as i32 / 2, s.y + s.height as i32 / 2);
        monitors.iter().any(|m| {
            let (p, z) = (m.position(), m.size());
            cx >= p.x && cy >= p.y && cx < p.x + z.width as i32 && cy < p.y + z.height as i32
        })
    };
    let saved = load(window).filter(fits);
    if !saved.is_some_and(|s| s.maximized) && window.is_maximized().unwrap_or(false) {
        let _ = window.unmaximize();
    }
    match saved {
        Some(s) => {
            let _ = window.set_size(PhysicalSize::new(s.width, s.height));
            let _ = window.set_position(PhysicalPosition::new(s.x, s.y));
            if s.maximized {
                let _ = window.maximize();
            }
        }
        None => {
            let monitor = window
                .current_monitor()
                .ok()
                .flatten()
                .or_else(|| window.primary_monitor().ok().flatten());
            if let Some(m) = monitor {
                let area = m.work_area();
                let (w, h) = (area.size.width * 9 / 10, area.size.height * 9 / 10);
                let _ = window.set_size(PhysicalSize::new(w, h));
                let _ = window.set_position(PhysicalPosition::new(
                    area.position.x + (area.size.width - w) as i32 / 2,
                    area.position.y + (area.size.height - h) as i32 / 2,
                ));
            }
        }
    }
}

/// Remember the window's size and place. A maximized window keeps the
/// size it had before (to go back to) and is maximized again next time.
pub fn save(w: &WebviewWindow) {
    let maximized = w.is_maximized().unwrap_or(false);
    let saved = if maximized {
        load(w).map(|s| Saved {
            maximized: true,
            ..s
        })
    } else {
        match (w.outer_position(), w.outer_size()) {
            (Ok(p), Ok(z)) if z.width > 0 && z.height > 0 => Some(Saved {
                x: p.x,
                y: p.y,
                width: z.width,
                height: z.height,
                maximized: false,
            }),
            _ => None,
        }
    };
    if let Some(s) = saved {
        store(w, &s);
    }
}

/// Save when the window is closed (quitting with Cmd+Q is handled by the
/// app's exit event, see `lib.rs`).
pub fn remember_on_close(window: &WebviewWindow) {
    let w = window.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::CloseRequested { .. }) {
            save(&w);
        }
    });
}
