//! Tauri shell: window setup and the IPC commands the frontend can call.
//! Keep this layer thin - real logic belongs in `krate-core`.

mod commands;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![commands::core_version])
        .run(tauri::generate_context!())
        .expect("error while running Krate");
}
