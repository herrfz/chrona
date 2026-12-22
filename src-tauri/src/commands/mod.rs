use crate::database::DatabaseState;
use crate::domain::{Asset, ImportDestination, ImportPlan, ImportProgress, ImportResult, Source};
use crate::importer::{executor, planner};
use crate::library::scanner;
use crate::media::thumbnail;
use crate::{ImportCancelState, ImportState, ScanState};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::atomic::Ordering as AtomicOrdering;
use tauri::{AppHandle, Emitter, Manager, State};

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
pub fn scan_source(
    app: AppHandle,
    state: State<'_, DatabaseState>,
    scan_state: State<'_, ScanState>,
    id: i64,
) -> Result<usize, String> {
    scan_state.0.store(false, Ordering::Relaxed);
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
    let cache_dir = app.path().app_data_dir().map_err(|error| error.to_string())?.join("thumbnails");
    let canceled = scan_state.0.clone();
    scanner::scan(id, &root, &db, &cache_dir, canceled, |progress| {
        let _ = app.emit("scan-progress", progress);
    })
}

#[tauri::command]
pub fn cancel_scan(scan_state: State<'_, ScanState>) -> Result<(), String> {
    scan_state.0.store(true, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
pub fn generate_thumbnail(
    app: AppHandle,
    state: State<'_, DatabaseState>,
    asset_id: i64,
    size: Option<u32>,
) -> Result<String, String> {
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    let assets = db.list_assets(100000, 0).map_err(|error| error.to_string())?;
    let asset = assets
        .iter()
        .find(|asset| asset.id == asset_id)
        .ok_or_else(|| "Asset not found".to_string())?;
    let sources = db.list_sources().map_err(|error| error.to_string())?;
    let source = sources
        .iter()
        .find(|source| source.id == asset.source_id)
        .ok_or_else(|| "Source not found".to_string())?;
    let source_path = PathBuf::from(&source.root_path).join(&asset.relative_path);
    let cache_dir = app.path().app_data_dir().map_err(|error| error.to_string())?.join("thumbnails");
    let path = thumbnail::generate(&source_path, &cache_dir, size.unwrap_or(480))?;
    let cache_ref = path.to_string_lossy().to_string();
    let _ = db.set_asset_processing(
        asset.source_id,
        &asset.relative_path,
        None,
        Some(cache_ref.as_str()),
    );
    Ok(path.to_string_lossy().to_string())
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

#[tauri::command]
pub fn count_assets(state: State<'_, DatabaseState>) -> Result<i64, String> {
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.count_assets().map_err(|error| error.to_string())
}

#[tauri::command]
pub fn list_destinations(state: State<'_, DatabaseState>) -> Result<Vec<ImportDestination>, String> {
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.list_destinations().map_err(|error| error.to_string())
}

#[tauri::command]
pub fn add_destination(
    state: State<'_, DatabaseState>,
    name: String,
    root_path: String,
) -> Result<ImportDestination, String> {
    if !PathBuf::from(&root_path).is_dir() {
        return Err("Import destination must be an existing folder".to_string());
    }
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    let id = db
        .add_destination(&name, &root_path)
        .map_err(|error| error.to_string())?;
    db.destination(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Destination was not created".to_string())
}

#[tauri::command]
pub fn remove_destination(state: State<'_, DatabaseState>, id: i64) -> Result<(), String> {
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.remove_destination(id).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn update_destination_template(
    state: State<'_, DatabaseState>,
    id: i64,
    folder_template: String,
) -> Result<(), String> {
    planner::validate_template(&folder_template)?;
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.update_destination_template(id, &folder_template)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn update_destination_policies(
    state: State<'_, DatabaseState>,
    id: i64,
    duplicate_policy: String,
    missing_date_policy: String,
) -> Result<(), String> {
    if !matches!(duplicate_policy.as_str(), "skip" | "copy") {
        return Err("Invalid duplicate handling policy".to_string());
    }
    if !matches!(missing_date_policy.as_str(), "filesystem" | "unknown") {
        return Err("Invalid missing-date handling policy".to_string());
    }
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.update_destination_policies(id, &duplicate_policy, &missing_date_policy)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn plan_import(
    database: State<'_, DatabaseState>,
    plans: State<'_, ImportState>,
    source_root: String,
    destination_id: i64,
) -> Result<ImportPlan, String> {
    let destination = {
        let db = database.0.lock().map_err(|_| "Database is locked")?;
        db.destination(destination_id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Import destination not found".to_string())?
    };
    let source_root = PathBuf::from(source_root);
    let plan = planner::plan(&source_root, destination)?;
    let mut stored_plans = plans
        .0
        .lock()
        .map_err(|_| "Import plan store is locked")?;
    if stored_plans.len() >= 8 {
        if let Some(expired_id) = stored_plans.keys().next().cloned() {
            stored_plans.remove(&expired_id);
        }
    }
    stored_plans.insert(plan.plan_id.clone(), plan.clone());
    Ok(plan)
}

#[tauri::command]
pub async fn execute_import(
    app: AppHandle,
    plans: State<'_, ImportState>,
    cancel: State<'_, ImportCancelState>,
    plan_id: String,
    selected_ids: Vec<String>,
) -> Result<ImportResult, String> {
    let plan = plans
        .0
        .lock()
        .map_err(|_| "Import plan store is locked")?
        .get(&plan_id)
        .cloned()
        .ok_or_else(|| "Import plan expired; generate a new preview".to_string())?;
    cancel.0.store(false, AtomicOrdering::Relaxed);
    let canceled = cancel.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        executor::execute(&plan, &selected_ids, canceled, |progress: ImportProgress| {
            let _ = app.emit("import-progress", progress);
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn cancel_import(cancel: State<'_, ImportCancelState>) -> Result<(), String> {
    cancel.0.store(true, AtomicOrdering::Relaxed);
    Ok(())
}
