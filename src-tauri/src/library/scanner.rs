use crate::database::Database;
use chrono::{DateTime, Local};
use std::fs;
use std::path::Path;
use walkdir::WalkDir;
use exif::{In, Reader, Tag};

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

pub fn scan(source_id: i64, root: &Path, database: &Database) -> Result<usize, String> {
    if !root.is_dir() {
        return Err(format!("Source folder is unavailable: {}", root.display()));
    }

    let mut count = 0usize;
    for entry in WalkDir::new(root).follow_links(false).into_iter().filter_map(Result::ok) {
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
        let (capture, capture_source, width, height) = capture_from_exif(&path)
            .map(|(date, w, h)| (Some(date), Some("exif"), (w > 0).then_some(w), (h > 0).then_some(h)))
            .unwrap_or_else(|| {
                let modified = metadata.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                let fallback = DateTime::<Local>::from(modified)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string();
                (Some(fallback), Some("filesystem"), None, None)
            });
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
        count += 1;
    }
    Ok(count)
}
