use crate::database::Database;
use chrono::{DateTime, Local};
use std::fs;
use std::path::Path;
use walkdir::WalkDir;
use exif::{In, Reader, Tag};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::process::Command;
use crate::domain::ScanProgress;
use crate::media::thumbnail;
use regex::Regex;

fn media_type(extension: &str) -> Option<&'static str> {
    match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "png" | "heic" | "heif" | "webp" | "tif" | "tiff" | "gif" => {
            Some("image")
        }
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
    let regex = Regex::new(r"(?:^|[^0-9])(20\d{2})[-_.]?([01]\d)[-_.]?([0-3]\d)").ok()?;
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
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "json"])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let duration = json.pointer("/format/duration")?.as_str()?.parse::<f64>().ok()?;
    Some((duration * 1000.0) as i64)
}

pub fn scan(
    source_id: i64,
    root: &Path,
    database: &Database,
    cache_dir: &Path,
    canceled: Arc<AtomicBool>,
    mut on_progress: impl FnMut(ScanProgress),
) -> Result<usize, String> {
    if !root.is_dir() {
        return Err(format!("Source folder is unavailable: {}", root.display()));
    }

    let entries: Vec<_> = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| !entry.path().is_dir())
        .collect();
    let discovered = entries.len();
    let mut count = 0usize;
    for entry in entries {
        if canceled.load(Ordering::Relaxed) {
            on_progress(ScanProgress {
                source_id,
                processed: count,
                discovered,
                canceled: true,
            });
            return Ok(count);
        }
        let path = match entry.path().canonicalize() {
            Ok(path) => path,
            Err(_) => continue,
        };
        if path.is_dir() {
            continue;
        }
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
            Err(_) => continue,
        };
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        if !database
            .needs_indexing(source_id, &relative, metadata.len() as i64, modified)
            .map_err(|error| error.to_string())?
        {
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
            .map(|(date, w, h)| (Some(date), Some("exif"), (w > 0).then_some(w), (h > 0).then_some(h)))
            .or_else(|| filename_capture(&path).map(|date| (Some(date), Some("filename"), None, None)))
            .unwrap_or_else(|| {
                let modified = metadata.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                let fallback = DateTime::<Local>::from(modified)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string();
                (Some(fallback), Some("filesystem"), None, None)
            });
        let (width, height) = match (width, height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => (Some(width), Some(height)),
            _ => image_dimensions(&path).map(|(w, h)| (Some(w), Some(h))).unwrap_or((None, None)),
        };
        let duration = if kind == "video" { video_duration(&path) } else { None };
        database
            .upsert_asset(
                source_id,
                &relative,
                path.file_name().and_then(|value| value.to_str()).unwrap_or(""),
                &extension,
                kind,
                metadata.len() as i64,
                modified,
                capture.as_deref(),
                capture_source,
                width,
                height,
            )
            .map_err(|error| error.to_string())?;
        if let Ok(thumbnail_path) = thumbnail::generate(&path, cache_dir, 480) {
            let cache_ref = thumbnail_path.to_string_lossy().to_string();
            let _ = database.set_asset_processing(source_id, &relative, duration, Some(&cache_ref));
        } else if duration.is_some() {
            let _ = database.set_asset_processing(source_id, &relative, duration, None);
        }
        count += 1;
        on_progress(ScanProgress {
            source_id,
            processed: count,
            discovered,
            canceled: false,
        });
    }
    Ok(count)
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
        let db = Database::open(db_path).unwrap();
        let canceled = Arc::new(AtomicBool::new(true));
        let count = scan(
            1,
            &root,
            &db,
            &root.join("cache"),
            canceled,
            |_| {},
        )
        .unwrap();
        assert_eq!(count, 0);
        let _ = fs::remove_dir_all(root);
    }
}
