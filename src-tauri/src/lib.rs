mod commands;
mod database;
mod domain;
mod importer;
mod library;
mod media;

use rusqlite::{Connection, OpenFlags};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use tauri::Manager;

pub struct ScanState(pub Arc<AtomicBool>);
pub struct LibraryOperationLock(pub Arc<Mutex<()>>);
pub struct ImportState(pub Mutex<HashMap<String, domain::ImportPlan>>);
pub struct ImportCancelState(pub Arc<AtomicBool>);

fn migrate_legacy_app_data(
    legacy_dir: &Path,
    current_dir: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let legacy_database = legacy_dir.join("chrona.db");
    let current_database = current_dir.join("chrona.db");
    if current_database.exists() || !legacy_database.is_file() || legacy_dir == current_dir {
        return Ok(());
    }

    fs::create_dir_all(current_dir)?;
    copy_missing_files(
        &legacy_dir.join("thumbnails"),
        &current_dir.join("thumbnails"),
    )?;
    let source = Connection::open_with_flags(&legacy_database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let temporary_directory = tempfile::tempdir_in(current_dir)?;
    let temporary_database = temporary_directory.path().join("chrona.db");
    source.backup("main", &temporary_database, None)?;
    fs::rename(temporary_database, current_database)?;
    Ok(())
}

fn copy_missing_files(source: &Path, destination: &Path) -> std::io::Result<()> {
    if !source.exists() {
        return Ok(());
    }
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_missing_files(&source_path, &destination_path)?;
        } else if file_type.is_file() && !destination_path.exists() {
            fs::copy(source_path, destination_path)?;
        }
    }
    Ok(())
}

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

            let data_base = app.path().data_dir()?;
            let data_dir = app.path().app_data_dir()?;
            migrate_legacy_app_data(&data_base.join("com.tauri.dev"), &data_dir)?;
            std::fs::create_dir_all(&data_dir)?;
            let database = database::Database::open(data_dir.join("chrona.db"))?;
            database.rebuild_live_pairs()?;
            app.manage(database::DatabaseState(Arc::new(Mutex::new(database))));
            app.manage(ScanState(Arc::new(AtomicBool::new(false))));
            app.manage(LibraryOperationLock(Arc::new(Mutex::new(()))));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_database_and_thumbnails_without_overwriting_new_data() {
        let root =
            std::env::temp_dir().join(format!("chrona-data-migration-{}", uuid::Uuid::new_v4()));
        let legacy = root.join("com.tauri.dev");
        let current = root.join("com.chrona.desktop");
        fs::create_dir_all(legacy.join("thumbnails")).unwrap();
        fs::write(legacy.join("thumbnails/preview.jpg"), b"thumbnail").unwrap();
        let legacy_connection = Connection::open(legacy.join("chrona.db")).unwrap();
        legacy_connection
            .execute_batch("CREATE TABLE example (value INTEGER); INSERT INTO example VALUES (1);")
            .unwrap();

        migrate_legacy_app_data(&legacy, &current).unwrap();

        let migrated_connection = Connection::open(current.join("chrona.db")).unwrap();
        let migrated_value: i64 = migrated_connection
            .query_row("SELECT value FROM example", [], |row| row.get(0))
            .unwrap();
        assert_eq!(migrated_value, 1);
        assert_eq!(
            fs::read(current.join("thumbnails/preview.jpg")).unwrap(),
            b"thumbnail"
        );
        migrated_connection
            .execute("UPDATE example SET value = 2", [])
            .unwrap();

        migrate_legacy_app_data(&legacy, &current).unwrap();

        let preserved_value: i64 = migrated_connection
            .query_row("SELECT value FROM example", [], |row| row.get(0))
            .unwrap();
        assert_eq!(preserved_value, 2);
        drop(migrated_connection);
        drop(legacy_connection);
        let _ = fs::remove_dir_all(root);
    }
}
