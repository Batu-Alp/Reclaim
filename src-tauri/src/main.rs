// Prevents an extra console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod history;
mod settings;
mod state;

use tauri::Emitter;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state::AppState::default())
        .setup(|app| {
            let folder = settings::folder(app.handle())?;
            settings::Settings::load(&folder).apply(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            // The web page cannot tell on its own that it is minimized.
            // A minimized window has no size.
            if let tauri::WindowEvent::Resized(size) = event {
                let _ = window.emit("minimized", size.width == 0 || size.height == 0);
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::load_settings,
            commands::save_settings,
            commands::list_drives,
            commands::pick_folder,
            commands::start_scan,
            commands::cancel_scan,
            commands::query_entries,
            commands::folder_trail,
            commands::treemap,
            commands::skipped_locations,
            commands::load_suggestions,
            commands::prepare_deletion,
            commands::start_deletion,
            commands::load_history,
            commands::open_windows_setting,
            commands::reveal_in_explorer,
        ])
        .run(tauri::generate_context!())
        .expect("failed to start Reclaim");
}
