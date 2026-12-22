use crate::database::Database;
use crate::domain::{ScanOutcome, ScanProgress};
use crate::media::is_appledouble_sidecar;
use crate::media::thumbnail;
use chrono::{DateTime, Local};
use exif::{In, Reader, Tag};
use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use walkdir::WalkDir;

static FILENAME_CAPTURE_PATTERN: OnceLock<Regex> = OnceLock::new();
static FFPROBE_AVAILABLE: OnceLock<bool> = OnceLock::new();

fn with_database<T>(
    database: &Mutex<Database>,
    operation: impl FnOnce(&Database) -> Result<T, rusqlite::Error>,
) -> Result<T, String> {
    let database = database
        .lock()
        .map_err(|_| "Database is locked".to_string())?;
    operation(&database).map_err(|error| error.to_string())
}

fn media_type(extension: &str) -> Option<&'static str> {
    match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "png" | "heic" | "heif" | "webp" | "tif" | "tiff" | "gif" => Some("image"),
        "mp4" | "mov" | "m4v" => Some("video"),
        _ => None,
    }
}

fn capture_from_exif(path: &Path) -> Option<(String, i64, i64)> {
    let file = fs::File::open(path).ok()?;
    let mut buf = std::io::BufReader::new(file);
    let exif = Reader::new().read_from_container(&mut buf).ok()?;
    let date = exif
        .get_field(Tag::DateTimeOriginal, In::PRIMARY)
        .or_else(|| exif.get_field(Tag::DateTime, In::PRIMARY))
        .map(|field| field.display_value().to_string());
    let width = exif
        .get_field(Tag::PixelXDimension, In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .map(|value| value as i64);
    let height = exif
        .get_field(Tag::PixelYDimension, In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .map(|value| value as i64);
    date.map(|date| (date, width.unwrap_or(0), height.unwrap_or(0)))
}

fn filename_capture(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let regex = FILENAME_CAPTURE_PATTERN.get_or_init(|| {
        Regex::new(r"(?:^|[^0-9])(20\d{2})[-_.]?([01]\d)[-_.]?([0-3]\d)")
            .expect("capture-date regex is valid")
    });
    let captures = regex.captures(&name)?;
    Some(format!(
        "{}-{}-{} 12:00:00",
        captures.get(1)?.as_str(),
        captures.get(2)?.as_str(),
        captures.get(3)?.as_str()
    ))
}

fn image_dimensions(path: &Path) -> Option<(i64, i64)> {
    let (width, height) = image::image_dimensions(path).ok()?;
    Some((width as i64, height as i64))
}

fn video_duration(path: &Path) -> Option<i64> {
    if !*FFPROBE_AVAILABLE.get_or_init(|| {
        Command::new("ffprobe")
            .arg("-version")
            .output()
            .is_ok_and(|output| output.status.success())
    }) {
        return None;
    }
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let duration = json
        .pointer("/format/duration")?
        .as_str()?
        .parse::<f64>()
        .ok()?;
    Some((duration * 1000.0) as i64)
}

pub fn scan(
    source_id: i64,
    root: &Path,
    database: &Mutex<Database>,
    cache_dir: &Path,
    canceled: Arc<AtomicBool>,
    mut on_progress: impl FnMut(ScanProgress),
) -> Result<ScanOutcome, String> {
    if !root.is_dir() {
        return Err(format!("Source folder is unavailable: {}", root.display()));
    }

    with_database(database, |db| db.remove_appledouble_assets(source_id))?;

    let mut entries = Vec::new();
    let mut scan_complete = true;
    let mut inaccessible_entries = 0;
    for result in WalkDir::new(root).follow_links(false) {
        let entry = match result {
            Ok(entry) => entry,
            Err(_) => {
                scan_complete = false;
                inaccessible_entries += 1;
                continue;
            }
        };
        if entry.file_type().is_file()
            && !is_appledouble_sidecar(entry.path())
            && entry
                .path()
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|extension| media_type(extension).is_some())
        {
            entries.push(entry);
        }
    }
    let discovered = entries.len();
    let mut count = 0usize;
    let mut seen_paths = HashSet::with_capacity(discovered);
    for entry in entries {
        if canceled.load(Ordering::Relaxed) {
            on_progress(ScanProgress {
                source_id,
                processed: count,
                discovered,
                canceled: true,
            });
            return Ok(ScanOutcome {
                processed: count,
                complete: false,
                canceled: true,
                inaccessible_entries,
            });
        }
        let entry_path = entry.path();
        let relative = entry_path
            .strip_prefix(root)
            .unwrap_or(entry_path)
            .to_string_lossy()
            .replace('\\', "/");
        let path = match entry_path.canonicalize() {
            Ok(path) => path,
            Err(_) => {
                scan_complete = false;
                inaccessible_entries += 1;
                with_database(database, |db| {
                    db.set_asset_availability(source_id, &relative, "inaccessible")
                })?;
                count += 1;
                on_progress(ScanProgress {
                    source_id,
                    processed: count,
                    discovered,
                    canceled: false,
                });
                continue;
            }
        };
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(kind) = media_type(&extension) else {
            continue;
        };
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(_) => {
                scan_complete = false;
                inaccessible_entries += 1;
                with_database(database, |db| {
                    db.set_asset_availability(source_id, &relative, "inaccessible")
                })?;
                count += 1;
                on_progress(ScanProgress {
                    source_id,
                    processed: count,
                    discovered,
                    canceled: false,
                });
                continue;
            }
        };
        if fs::File::open(&path).is_err() {
            scan_complete = false;
            inaccessible_entries += 1;
            with_database(database, |db| {
                db.set_asset_availability(source_id, &relative, "inaccessible")
            })?;
            count += 1;
            on_progress(ScanProgress {
                source_id,
                processed: count,
                discovered,
                canceled: false,
            });
            continue;
        }
        seen_paths.insert(relative.clone());
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let needs_indexing = with_database(database, |db| {
            db.needs_indexing(source_id, &relative, metadata.len() as i64, modified)
        })?;
        if !needs_indexing {
            count += 1;
            on_progress(ScanProgress {
                source_id,
                processed: count,
                discovered,
                canceled: false,
            });
            continue;
        }
        let (capture, capture_source, width, height) = capture_from_exif(&path)
            .map(|(date, w, h)| {
                (
                    Some(date),
                    Some("exif"),
                    (w > 0).then_some(w),
                    (h > 0).then_some(h),
                )
            })
            .or_else(|| {
                filename_capture(&path).map(|date| (Some(date), Some("filename"), None, None))
            })
            .unwrap_or_else(|| {
                let modified = metadata
                    .modified()
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                let fallback = DateTime::<Local>::from(modified)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string();
                (Some(fallback), Some("filesystem"), None, None)
            });
        let (width, height) = match (width, height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => (Some(width), Some(height)),
            _ => image_dimensions(&path)
                .map(|(w, h)| (Some(w), Some(h)))
                .unwrap_or((None, None)),
        };
        let duration = if kind == "video" {
            video_duration(&path)
        } else {
            None
        };
        with_database(database, |db| {
            db.upsert_asset(
                source_id,
                &relative,
                path.file_name()
                    .and_then(|value| value.to_str())
                    .unwrap_or(""),
                &extension,
                kind,
                metadata.len() as i64,
                modified,
                capture.as_deref(),
                capture_source,
                width,
                height,
            )
        })?;
        let mut cache_ref = None;
        match thumbnail::generate(&path, cache_dir, 480) {
            Ok(thumbnail_path) => {
                cache_ref = Some(thumbnail_path.to_string_lossy().to_string());
            }
            Err(thumbnail::ThumbnailError::Corrupt(_)) => with_database(database, |db| {
                db.set_asset_availability(source_id, &relative, "corrupt")
            })?,
            Err(thumbnail::ThumbnailError::Unsupported) => with_database(database, |db| {
                db.set_asset_availability(source_id, &relative, "unsupported")
            })?,
            Err(thumbnail::ThumbnailError::Io(_)) => {}
        }
        if cache_ref.is_some() || duration.is_some() {
            with_database(database, |db| {
                db.set_asset_processing(source_id, &relative, duration, cache_ref.as_deref())
            })?;
        }
        count += 1;
        on_progress(ScanProgress {
            source_id,
            processed: count,
            discovered,
            canceled: false,
        });
    }
    if scan_complete {
        with_database(database, |db| {
            db.mark_assets_missing_except(source_id, &seen_paths.into_iter().collect::<Vec<_>>())
        })?;
    }
    with_database(database, Database::rebuild_live_pairs)?;
    Ok(ScanOutcome {
        processed: count,
        complete: scan_complete,
        canceled: false,
        inaccessible_entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_capture_date_from_filename() {
        let date = filename_capture(Path::new("/photos/IMG_20261222_101500.JPG")).unwrap();
        assert_eq!(date, "2026-12-22 12:00:00");
    }

    #[test]
    fn cancellation_stops_scan() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("chrona-cancel-{unique}"));
        fs::create_dir_all(&root).unwrap();
        for index in 0..20 {
            fs::write(root.join(format!("photo-{index}.txt")), b"not media").unwrap();
        }
        let db_path = std::env::temp_dir().join(format!("chrona-cancel-{unique}.db"));
        let db = Mutex::new(Database::open(db_path).unwrap());
        let canceled = Arc::new(AtomicBool::new(true));
        let count = scan(1, &root, &db, &root.join("cache"), canceled, |_| {}).unwrap();
        assert_eq!(count.processed, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn scan_ignores_appledouble_files_and_removes_stale_index_entries() {
        let root = std::env::temp_dir().join(format!("chrona-scan-{}", uuid::Uuid::new_v4()));
        let source = root.join("source");
        let cache = root.join("cache");
        fs::create_dir_all(&source).unwrap();
        let photo_path = source.join("IMG_20261222.png");
        image::RgbImage::from_pixel(24, 24, image::Rgb([40, 120, 200]))
            .save(&photo_path)
            .unwrap();
        fs::write(source.join("._IMG_20261222.png"), b"resource-fork").unwrap();

        let db = Mutex::new(Database::open(root.join("chrona.db")).unwrap());
        let source_id = db
            .lock()
            .unwrap()
            .add_source("Photos", source.to_str().unwrap(), None)
            .unwrap();
        db.lock()
            .unwrap()
            .upsert_asset(
                source_id,
                "._IMG_20261222.png",
                "._IMG_20261222.png",
                "png",
                "image",
                13,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();

        let count = scan(
            source_id,
            &source,
            &db,
            &cache,
            Arc::new(AtomicBool::new(false)),
            |_| assert!(db.try_lock().is_ok()),
        )
        .unwrap();

        assert_eq!(count.processed, 1);
        assert!(count.complete);
        let assets = db.lock().unwrap().list_assets(100, 0).unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].file_name, "IMG_20261222.png");
        drop(db);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn scan_does_not_mark_assets_missing_after_cancellation() {
        let root = std::env::temp_dir().join(format!("chrona-cancel-{}", uuid::Uuid::new_v4()));
        let source = root.join("source");
        fs::create_dir_all(&source).unwrap();
        image::RgbImage::from_pixel(24, 24, image::Rgb([40, 120, 200]))
            .save(source.join("new.png"))
            .unwrap();
        let db = Mutex::new(Database::open(root.join("chrona.db")).unwrap());
        let source_id = db
            .lock()
            .unwrap()
            .add_source("Photos", source.to_str().unwrap(), None)
            .unwrap();
        db.lock()
            .unwrap()
            .upsert_asset(
                source_id, "old.png", "old.png", "png", "image", 123, 100, None, None, None, None,
            )
            .unwrap();

        let outcome = scan(
            source_id,
            &source,
            &db,
            &root.join("cache"),
            Arc::new(AtomicBool::new(true)),
            |_| {},
        )
        .unwrap();

        assert!(outcome.canceled);
        assert!(!outcome.complete);
        assert_eq!(
            db.lock().unwrap().list_assets(100, 0).unwrap()[0].availability,
            "available"
        );
        drop(db);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn scan_marks_corrupt_media_without_aborting_the_source_scan() {
        let root = std::env::temp_dir().join(format!("chrona-corrupt-{}", uuid::Uuid::new_v4()));
        let source = root.join("source");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("broken.png"), b"not a png").unwrap();
        let db = Mutex::new(Database::open(root.join("chrona.db")).unwrap());
        let source_id = db
            .lock()
            .unwrap()
            .add_source("Photos", source.to_str().unwrap(), None)
            .unwrap();

        let outcome = scan(
            source_id,
            &source,
            &db,
            &root.join("cache"),
            Arc::new(AtomicBool::new(false)),
            |_| {},
        )
        .unwrap();

        assert!(outcome.complete);
        let assets = db.lock().unwrap().list_assets(100, 0).unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].availability, "corrupt");
        drop(db);
        let _ = fs::remove_dir_all(root);
    }
}
