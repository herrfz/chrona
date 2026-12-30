use crate::database::{Database, DatabaseState};
use crate::domain::{
    Asset, ImportDestination, ImportPlan, ImportProgress, ImportResult, ScanOutcome, ScanPhase,
    Source,
};
use crate::importer::{executor, planner};
use crate::library::availability::{self, SourceAvailability};
use crate::library::scanner;
use crate::media::thumbnail;
use crate::{ImportCancelState, ImportState, LibraryOperationLock, ScanState};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::atomic::Ordering as AtomicOrdering;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};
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
    let root = PathBuf::from(root_path)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if availability::inspect_source(&root, None) != SourceAvailability::Available {
        return Err(format!(
            "Source folder is not accessible: {}",
            root.display()
        ));
    }
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    let id = db
        .add_source(
            &name,
            &root.to_string_lossy(),
            availability::volume_id(&root).as_deref(),
        )
        .map_err(|error| error.to_string())?;
    db.source(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Source was not created".to_string())
}

#[tauri::command]
pub fn refresh_source_availability(
    state: State<'_, DatabaseState>,
    id: i64,
) -> Result<Source, String> {
    let source = {
        let db = state.0.lock().map_err(|_| "Database is locked")?;
        db.source(id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Source not found".to_string())?
    };
    let root = PathBuf::from(&source.root_path);
    let inspected = availability::inspect_source(&root, source.volume_id.as_deref());
    let next_availability =
        if inspected == SourceAvailability::Available && source.availability == "partial" {
            "partial"
        } else {
            inspected.as_str()
        };
    let volume_id = availability::volume_id(&root);
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    let current = db
        .source(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Source not found".to_string())?;
    if current.root_path != source.root_path || current.volume_id != source.volume_id {
        return Ok(current);
    }
    db.set_source_availability(id, next_availability)
        .map_err(|error| error.to_string())?;
    if inspected == SourceAvailability::Available && source.volume_id.is_none() {
        db.set_source_volume_id(id, volume_id.as_deref())
            .map_err(|error| error.to_string())?;
    }
    db.source(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Source was not found after availability check".to_string())
}

#[tauri::command]
pub fn reconnect_source(
    state: State<'_, DatabaseState>,
    operation_lock: State<'_, LibraryOperationLock>,
    id: i64,
    root_path: String,
) -> Result<Source, String> {
    let _operation_guard = operation_lock
        .0
        .lock()
        .map_err(|_| "Library operation lock is poisoned".to_string())?;
    let root = PathBuf::from(root_path)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if availability::inspect_source(&root, None) != SourceAvailability::Available {
        return Err(format!(
            "Selected folder is not accessible: {}",
            root.display()
        ));
    }

    let db = state.0.lock().map_err(|_| "Database is locked")?;
    let source = db
        .source(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Source not found".to_string())?;
    let root_path = root.to_string_lossy();
    let samples = db
        .source_asset_samples(id)
        .map_err(|error| error.to_string())?;
    if !samples.is_empty()
        && !samples.iter().any(|(relative_path, expected_size)| {
            let relative = PathBuf::from(relative_path);
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|component| !matches!(component, std::path::Component::Normal(_)))
            {
                return false;
            }
            fs::symlink_metadata(root.join(relative)).is_ok_and(|metadata| {
                metadata.file_type().is_file() && metadata.len() as i64 == *expected_size
            })
        })
    {
        return Err(
            "Selected folder does not appear to contain files from this library source".to_string(),
        );
    }
    db.update_source_location(
        source.id,
        &root_path,
        availability::volume_id(&root).as_deref(),
    )
    .map_err(|error| error.to_string())?;
    db.source(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Source was not found after reconnecting".to_string())
}

#[tauri::command]
pub fn remove_source(
    state: State<'_, DatabaseState>,
    operation_lock: State<'_, LibraryOperationLock>,
    id: i64,
) -> Result<(), String> {
    let _operation_guard = operation_lock
        .0
        .lock()
        .map_err(|_| "Library operation lock is poisoned".to_string())?;
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.remove_source(id).map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn scan_source(
    app: AppHandle,
    state: State<'_, DatabaseState>,
    scan_state: State<'_, ScanState>,
    operation_lock: State<'_, LibraryOperationLock>,
    id: i64,
) -> Result<ScanOutcome, String> {
    let database = Arc::clone(&state.0);
    let canceled = Arc::clone(&scan_state.0);
    let operation_lock = Arc::clone(&operation_lock.0);
    tauri::async_runtime::spawn_blocking(move || {
        scan_source_blocking(app, database, canceled, operation_lock, id)
    })
    .await
    .map_err(|error| format!("Scan task failed: {error}"))?
}

fn scan_source_blocking(
    app: AppHandle,
    database: Arc<Mutex<Database>>,
    scan_state: Arc<std::sync::atomic::AtomicBool>,
    operation_lock: Arc<Mutex<()>>,
    id: i64,
) -> Result<ScanOutcome, String> {
    let _operation_guard = operation_lock.try_lock().map_err(|error| match error {
        TryLockError::Poisoned(_) => "Library operation lock is poisoned".to_string(),
        TryLockError::WouldBlock => {
            "Another library scan or source change is already in progress".to_string()
        }
    })?;
    scan_state.store(false, Ordering::Relaxed);
    let source = {
        let db = database.lock().map_err(|_| "Database is locked")?;
        db.source(id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Source not found".to_string())?
    };
    let root = PathBuf::from(&source.root_path);
    let availability = availability::inspect_source(&root, source.volume_id.as_deref());
    let db = database.lock().map_err(|_| "Database is locked")?;
    let current = db
        .source(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Source not found".to_string())?;
    if current.root_path != source.root_path || current.volume_id != source.volume_id {
        return Err("Source location changed during scan setup; retry the scan".to_string());
    }
    db.set_source_availability(id, availability.as_str())
        .map_err(|error| error.to_string())?;
    if availability != SourceAvailability::Available {
        return Err(format!(
            "Source is {}: {}",
            availability.as_str(),
            root.display()
        ));
    }
    if source.volume_id.is_none() {
        db.set_source_volume_id(id, availability::volume_id(&root).as_deref())
            .map_err(|error| error.to_string())?;
    }
    drop(db);
    let cache_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("thumbnails");
    let mut last_progress_at = Instant::now();
    let mut last_phase = None;
    let outcome = scanner::scan(id, &root, &database, &cache_dir, scan_state, |progress| {
        let now = Instant::now();
        let completed = progress.canceled
            || (progress.phase == ScanPhase::Indexing && progress.processed >= progress.discovered);
        if last_phase != Some(progress.phase)
            || completed
            || now.duration_since(last_progress_at) >= Duration::from_millis(100)
        {
            let _ = app.emit("scan-progress", progress.clone());
            last_progress_at = now;
            last_phase = Some(progress.phase);
        }
    })?;
    let source_availability = if outcome.complete || outcome.canceled {
        "available"
    } else {
        "partial"
    };
    let db = database.lock().map_err(|_| "Database is locked")?;
    db.set_source_availability(id, source_availability)
        .map_err(|error| error.to_string())?;
    Ok(outcome)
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
    let (asset, source) = {
        let db = state.0.lock().map_err(|_| "Database is locked")?;
        let asset = db
            .asset(asset_id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Asset not found".to_string())?;
        let source = db
            .source(asset.source_id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Source not found".to_string())?;
        (asset, source)
    };
    let source_path = PathBuf::from(&source.root_path).join(&asset.relative_path);
    let cache_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join("thumbnails");
    let path = thumbnail::generate(&source_path, &cache_dir, size.unwrap_or(480))
        .map_err(|error| error.to_string())?;
    let cache_ref = path.to_string_lossy().to_string();
    let db = state.0.lock().map_err(|_| "Database is locked")?;
    db.set_asset_processing(
        asset.source_id,
        &asset.relative_path,
        None,
        Some(cache_ref.as_str()),
    )
    .map_err(|error| error.to_string())?;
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
pub fn list_destinations(
    state: State<'_, DatabaseState>,
) -> Result<Vec<ImportDestination>, String> {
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
    let mut stored_plans = plans.0.lock().map_err(|_| "Import plan store is locked")?;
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
        executor::execute(
            &plan,
            &selected_ids,
            canceled,
            |progress: ImportProgress| {
                let _ = app.emit("import-progress", progress);
            },
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn cancel_import(cancel: State<'_, ImportCancelState>) -> Result<(), String> {
    cancel.0.store(true, AtomicOrdering::Relaxed);
    Ok(())
}
