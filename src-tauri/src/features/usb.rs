//! USB feature: Check USB stick (read-only, plus junk removal).

use std::path::Path;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::state::*;

/// Mounted drives with a Rekordbox export or Engine DJ library.
#[tauri::command]
pub async fn usb_sticks() -> CmdResult<Vec<krate_core::usb::Stick>> {
    blocking(|| Ok(krate_core::usb::detect())).await
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct UsbProgress {
    stage: String,
    done: usize,
    total: usize,
}

/// Check a stick (read-only). Emits `usb-progress`.
#[tauri::command]
pub async fn usb_check(app: AppHandle, root: String) -> CmdResult<krate_core::usb::UsbReport> {
    blocking(move || {
        let mut last = std::time::Instant::now();
        Ok(krate_core::usb::check(
            Path::new(&root),
            |stage, done, total| {
                if done == total || last.elapsed().as_millis() >= 100 {
                    last = std::time::Instant::now();
                    let _ = app.emit(
                        "usb-progress",
                        UsbProgress {
                            stage: stage.to_string(),
                            done,
                            total,
                        },
                    );
                }
            },
        )?)
    })
    .await
}

/// Delete the chosen kinds of junk from a stick.
#[tauri::command]
pub async fn usb_remove_junk(
    root: String,
    kinds: Vec<krate_core::usb::JunkKind>,
) -> CmdResult<krate_core::usb::Removed> {
    blocking(move || {
        Ok(krate_core::usb::remove_junk(
            Path::new(&root),
            &kinds,
            rbox_running(),
        )?)
    })
    .await
}
