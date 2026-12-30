use crate::database::{Database, ScannedAsset};
use crate::domain::{ScanOutcome, ScanPhase, ScanProgress};
use crate::media::is_appledouble_sidecar;
use crate::media::thumbnail;
use chrono::{DateTime, Local};
use exif::{In, Reader, Tag};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::thread;
use std::time::{Duration, Instant, SystemTime};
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

struct ScanJob {
    path: std::path::PathBuf,
}

struct ScanResult {
    relative_path: String,
    asset: Option<ScannedAsset>,
    inaccessible: bool,
}

fn process_scan_job(
    job: ScanJob,
    root: &Path,
    indexed_assets: &HashMap<String, (i64, i64, String)>,
    cache_dir: &Path,
) -> ScanResult {
    let relative_path = job
        .path
        .strip_prefix(root)
        .unwrap_or(&job.path)
        .to_string_lossy()
        .replace('\\', "/");
    let path = match job.path.canonicalize() {
        Ok(path) => path,
        Err(_) => {
            return ScanResult {
                relative_path,
                asset: None,
                inaccessible: true,
            };
        }
    };
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let Some(media_type) = media_type(&extension) else {
        return ScanResult {
            relative_path,
            asset: None,
            inaccessible: false,
        };
    };
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(_) => {
            return ScanResult {
                relative_path,
                asset: None,
                inaccessible: true,
            };
        }
    };
    if fs::File::open(&path).is_err() {
        return ScanResult {
            relative_path,
            asset: None,
            inaccessible: true,
        };
    }
    let file_size = metadata.len() as i64;
    let modified_at = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    if indexed_assets.get(&relative_path).is_some_and(
        |(indexed_size, indexed_modified, availability)| {
            *indexed_size == file_size
                && *indexed_modified == modified_at
                && !matches!(availability.as_str(), "missing" | "inaccessible")
        },
    ) {
        return ScanResult {
            relative_path,
            asset: None,
            inaccessible: false,
        };
    }

    let (capture_date, capture_date_source, exif_width, exif_height) = capture_from_exif(&job.path)
        .map(|(date, width, height)| {
            (
                Some(date),
                Some("exif".to_string()),
                (width > 0).then_some(width),
                (height > 0).then_some(height),
            )
        })
        .or_else(|| {
            filename_capture(&job.path)
                .map(|date| (Some(date), Some("filename".to_string()), None, None))
        })
        .unwrap_or_else(|| {
            let modified_time = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let fallback = DateTime::<Local>::from(modified_time)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            (Some(fallback), Some("filesystem".to_string()), None, None)
        });
    let (width, height) = match (exif_width, exif_height) {
        (Some(width), Some(height)) => (Some(width), Some(height)),
        _ => image_dimensions(&job.path)
            .map(|(width, height)| (Some(width), Some(height)))
            .unwrap_or((None, None)),
    };
    let duration_ms = (media_type == "video")
        .then(|| video_duration(&job.path))
        .flatten();
    let mut thumbnail_cache_ref = None;
    let mut availability = "available";
    match thumbnail::generate(&job.path, cache_dir, 480) {
        Ok(path) => thumbnail_cache_ref = Some(path.to_string_lossy().into_owned()),
        Err(thumbnail::ThumbnailError::Corrupt(_)) => availability = "corrupt",
        Err(thumbnail::ThumbnailError::Unsupported) => availability = "unsupported",
        Err(thumbnail::ThumbnailError::Io(_)) => {}
    }

    ScanResult {
        asset: Some(ScannedAsset {
            relative_path: relative_path.clone(),
            file_name: path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_string(),
            extension,
            media_type: media_type.to_string(),
            file_size,
            modified_at,
            capture_date,
            capture_date_source,
            width,
            height,
            duration_ms,
            thumbnail_cache_ref,
            availability: availability.to_string(),
        }),
        relative_path,
        inaccessible: false,
    }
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
    let mut last_discovery_progress = Instant::now();
    on_progress(ScanProgress {
        source_id,
        phase: ScanPhase::Discovering,
        processed: 0,
        discovered: 0,
        canceled: false,
    });
    for result in WalkDir::new(root).follow_links(false) {
        if canceled.load(Ordering::Relaxed) {
            on_progress(ScanProgress {
                source_id,
                phase: ScanPhase::Discovering,
                processed: 0,
                discovered: entries.len(),
                canceled: true,
            });
            return Ok(ScanOutcome {
                processed: 0,
                complete: false,
                canceled: true,
                inaccessible_entries,
            });
        }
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
            entries.push(entry.into_path());
        }
        if last_discovery_progress.elapsed() >= Duration::from_millis(100) {
            on_progress(ScanProgress {
                source_id,
                phase: ScanPhase::Discovering,
                processed: 0,
                discovered: entries.len(),
                canceled: false,
            });
            last_discovery_progress = Instant::now();
        }
    }
    let discovered = entries.len();
    let mut processed = 0usize;
    let mut inaccessible_paths = Vec::new();
    let mut seen_paths = HashSet::with_capacity(discovered);
    on_progress(ScanProgress {
        source_id,
        phase: ScanPhase::Indexing,
        processed: 0,
        discovered,
        canceled: false,
    });
    let indexed_assets = Arc::new(with_database(database, |db| {
        db.source_asset_index(source_id)
    })?);
    let jobs = entries.into_iter().map(|path| ScanJob { path });

    let worker_count = thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(2)
        .clamp(1, 8);
    let channel_capacity = worker_count * 2;
    let (job_sender, job_receiver) = sync_channel(channel_capacity);
    let job_receiver = Arc::new(Mutex::new(job_receiver));
    let (result_sender, result_receiver) = sync_channel(channel_capacity);
    let mut write_error = None;
    let mut batch = Vec::with_capacity(64);

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let job_receiver = Arc::clone(&job_receiver);
            let result_sender = result_sender.clone();
            let canceled = Arc::clone(&canceled);
            let indexed_assets = Arc::clone(&indexed_assets);
            scope.spawn(move || {
                loop {
                    let job = job_receiver
                        .lock()
                        .expect("scan job receiver mutex poisoned")
                        .recv();
                    let Ok(job) = job else {
                        break;
                    };
                    let result = if canceled.load(Ordering::Relaxed) {
                        None
                    } else {
                        Some(process_scan_job(job, root, &indexed_assets, cache_dir))
                    };
                    if result_sender.send(result).is_err() {
                        break;
                    }
                }
            });
        }
        drop(result_sender);

        let dispatch_canceled = Arc::clone(&canceled);
        scope.spawn(move || {
            for job in jobs {
                if dispatch_canceled.load(Ordering::Relaxed) || job_sender.send(job).is_err() {
                    break;
                }
            }
        });

        while let Ok(result) = result_receiver.recv() {
            if let Some(result) = result {
                processed += 1;
                if result.inaccessible {
                    scan_complete = false;
                    inaccessible_entries += 1;
                    inaccessible_paths.push(result.relative_path);
                } else {
                    seen_paths.insert(result.relative_path);
                }
                if let Some(asset) = result.asset {
                    batch.push(asset);
                }
                if batch.len() >= 64 {
                    if write_error.is_none() {
                        if let Err(error) = with_database(database, |db| {
                            db.upsert_scanned_assets(source_id, &batch)
                        }) {
                            write_error = Some(error);
                        }
                    }
                    batch.clear();
                }
                if inaccessible_paths.len() >= 64 {
                    if write_error.is_none() {
                        if let Err(error) = with_database(database, |db| {
                            db.set_assets_availability(
                                source_id,
                                &inaccessible_paths,
                                "inaccessible",
                            )
                        }) {
                            write_error = Some(error);
                        }
                    }
                    inaccessible_paths.clear();
                }
                on_progress(ScanProgress {
                    source_id,
                    phase: ScanPhase::Indexing,
                    processed,
                    discovered,
                    canceled: false,
                });
            }
        }
    });

    if write_error.is_none() {
        if let Err(error) = with_database(database, |db| {
            db.upsert_scanned_assets(source_id, &batch)?;
            db.set_assets_availability(source_id, &inaccessible_paths, "inaccessible")
        }) {
            write_error = Some(error);
        }
    }
    if let Some(error) = write_error {
        return Err(error);
    }
    if canceled.load(Ordering::Relaxed) {
        on_progress(ScanProgress {
            source_id,
            phase: ScanPhase::Indexing,
            processed,
            discovered,
            canceled: true,
        });
        return Ok(ScanOutcome {
            processed,
            complete: false,
            canceled: true,
            inaccessible_entries,
        });
    }
    if scan_complete {
        with_database(database, |db| {
            db.mark_assets_missing_except(source_id, &seen_paths.into_iter().collect::<Vec<_>>())
        })?;
    }
    with_database(database, Database::rebuild_live_pairs)?;
    Ok(ScanOutcome {
        processed,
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

        let mut phases = Vec::new();
        let count = scan(
            source_id,
            &source,
            &db,
            &cache,
            Arc::new(AtomicBool::new(false)),
            |progress| {
                assert!(db.try_lock().is_ok());
                phases.push(progress.phase);
            },
        )
        .unwrap();

        assert_eq!(count.processed, 1);
        assert!(count.complete);
        assert!(phases.contains(&ScanPhase::Discovering));
        assert!(phases.contains(&ScanPhase::Indexing));
        let assets = db.lock().unwrap().list_assets(100, 0).unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].file_name, "IMG_20261222.png");
        drop(db);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn scan_processes_parallel_batches_and_indexes_every_media_file() {
        let root =
            std::env::temp_dir().join(format!("chrona-parallel-scan-{}", uuid::Uuid::new_v4()));
        let source = root.join("source");
        let cache = root.join("cache");
        fs::create_dir_all(&source).unwrap();
        for index in 0..65 {
            image::RgbImage::from_pixel(24, 24, image::Rgb([index as u8, 120, 200]))
                .save(source.join(format!("photo-{index}.png")))
                .unwrap();
        }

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
            &cache,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        )
        .unwrap();

        assert!(outcome.complete);
        assert_eq!(outcome.processed, 65);
        assert_eq!(db.lock().unwrap().list_assets(100, 0).unwrap().len(), 65);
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

        let canceled = Arc::new(AtomicBool::new(false));
        let cancel_during_indexing = Arc::clone(&canceled);
        let outcome = scan(
            source_id,
            &source,
            &db,
            &root.join("cache"),
            canceled,
            |progress| {
                if progress.phase == ScanPhase::Indexing {
                    cancel_during_indexing.store(true, Ordering::Relaxed);
                }
            },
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
