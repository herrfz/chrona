use crate::database::DatabaseState;
use crate::domain::{Asset, Source};
use crate::library::scanner;
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub fn list_sources(state: State<'_, DatabaseState>) -> Result<Vec<Source>, String> {
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.list_sources().map_err(|error| error.to_string())
}

#[tauri::command]
pub fn add_source(
    state: State<'_, DatabaseState>,
    name: String,
    root_path: String,
) -> Result<Source, String> {
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    let id = db.add_source(&name, &root_path).map_err(|error| error.to_string())?;
    db.source(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Source was not created".to_string())
}

#[tauri::command]
pub fn remove_source(state: State<'_, DatabaseState>, id: i64) -> Result<(), String> {
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.remove_source(id).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn scan_source(state: State<'_, DatabaseState>, id: i64) -> Result<usize, String> {
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    let source = db
        .source(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Source not found".to_string())?;
    let root = PathBuf::from(&source.root_path);
    if !root.is_dir() {
        db.set_source_availability(id, "offline")
            .map_err(|error| error.to_string())?;
        return Err(format!("Source is offline: {}", root.display()));
    }
    db.set_source_availability(id, "available")
        .map_err(|error| error.to_string())?;
    scanner::scan(id, &root, &db)
}

#[tauri::command]
pub fn list_assets(
    state: State<'_, DatabaseState>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<Asset>, String> {
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.list_assets(limit.unwrap_or(500), offset.unwrap_or(0))
        .map_err(|error| error.to_string())
}
