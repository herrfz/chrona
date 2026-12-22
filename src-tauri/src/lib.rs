mod commands;
mod database;
mod domain;
mod importer;
mod library;
mod media;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use tauri::Manager;

pub struct ScanState(pub Arc<AtomicBool>);
pub struct ImportState(pub Mutex<HashMap<String, domain::ImportPlan>>);
pub struct ImportCancelState(pub Arc<AtomicBool>);

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }

            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let database = database::Database::open(data_dir.join("chrona.db"))?;
            database.rebuild_live_pairs()?;
            app.manage(database::DatabaseState(Mutex::new(database)));
            app.manage(ScanState(Arc::new(AtomicBool::new(false))));
            app.manage(ImportState(Mutex::new(HashMap::new())));
            app.manage(ImportCancelState(Arc::new(AtomicBool::new(false))));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_sources,
            commands::add_source,
            commands::refresh_source_availability,
            commands::reconnect_source,
            commands::remove_source,
            commands::scan_source,
            commands::cancel_scan,
            commands::generate_thumbnail,
            commands::list_assets,
            commands::count_assets,
            commands::list_destinations,
            commands::add_destination,
            commands::remove_destination,
            commands::update_destination_template,
            commands::update_destination_policies,
            commands::plan_import,
            commands::execute_import,
            commands::cancel_import,
        ])
        .run(tauri::generate_context!())
        .expect("error while building tauri application");
}
