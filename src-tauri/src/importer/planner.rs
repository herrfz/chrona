use crate::domain::{ImportDestination, ImportFile, ImportItem, ImportPlan, ImportSummary};
use crate::media::is_appledouble_sidecar;
use chrono::{NaiveDate, NaiveDateTime};
use exif::{In, Reader, Tag};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use walkdir::WalkDir;

#[derive(Clone)]
struct MediaFile {
    relative: String,
    path: PathBuf,
    name: String,
    kind: String,
    size: u64,
}

fn media_kind(path: &Path) -> Option<&'static str> {
    match path
        .extension()?
        .to_string_lossy()
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" | "png" | "heic" | "heif" | "webp" | "tif" | "tiff" | "gif" => Some("image"),
        "mp4" | "mov" | "m4v" => Some("video"),
        _ => None,
    }
}

fn file_hash(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0u8; 128 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn parse_date(value: &str) -> Option<String> {
    let value = value.trim().trim_end_matches('Z');
    if value.len() >= 19 {
        if let Some(prefix) = value.get(0..19) {
            let normalized = prefix.replace('T', " ");
            if let Ok(date) = NaiveDateTime::parse_from_str(&normalized, "%Y-%m-%d %H:%M:%S") {
                return Some(date.format("%Y-%m-%d %H:%M:%S").to_string());
            }
        }
    }
    for format in [
        "%Y:%m:%d %H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(date) = NaiveDateTime::parse_from_str(value, format) {
            return Some(date.format("%Y-%m-%d %H:%M:%S").to_string());
        }
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .map(|date| {
            date.and_hms_opt(12, 0, 0)
                .unwrap()
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
}

fn image_capture_date(path: &Path) -> Option<(String, &'static str)> {
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let exif = Reader::new().read_from_container(&mut reader).ok()?;
    for (tag, source) in [
        (Tag::DateTimeOriginal, "exif_original"),
        (Tag::DateTimeDigitized, "exif_digitized"),
        (Tag::DateTime, "exif"),
    ] {
        if let Some(field) = exif.get_field(tag, In::PRIMARY) {
            if let Some(date) = parse_date(&field.display_value().to_string()) {
                return Some((date, source));
            }
        }
    }
    None
}

fn video_capture_date(path: &Path) -> Option<(String, &'static str)> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format_tags=creation_time:stream_tags=creation_time",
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
    let format = json
        .pointer("/format/tags/creation_time")
        .and_then(serde_json::Value::as_str);
    let stream = json
        .pointer("/streams/0/tags/creation_time")
        .and_then(serde_json::Value::as_str);
    format
        .or(stream)
        .and_then(parse_date)
        .map(|date| (date, "video_metadata"))
}

fn date_in_text(text: &str) -> Option<String> {
    let regex = Regex::new(r"(20\d{2})[-_./]?([01]\d)[-_./]?([0-3]\d)").ok()?;
    let captures = regex.captures(text)?;
    let year = captures.get(1)?.as_str().parse::<i32>().ok()?;
    let month = captures.get(2)?.as_str().parse::<u32>().ok()?;
    let day = captures.get(3)?.as_str().parse::<u32>().ok()?;
    NaiveDate::from_ymd_opt(year, month, day).map(|date| {
        date.and_hms_opt(12, 0, 0)
            .unwrap()
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    })
}

fn capture_date(file: &MediaFile) -> (String, &'static str, bool) {
    if file.kind == "image" {
        if let Some((date, source)) = image_capture_date(&file.path) {
            return (date, source, false);
        }
    } else if let Some((date, source)) = video_capture_date(&file.path) {
        return (date, source, false);
    }
    if let Some(date) = date_in_text(&file.name) {
        return (date, "filename", false);
    }
    if let Some(date) = date_in_text(&file.relative) {
        return (date, "folder", false);
    }
    if let Ok(metadata) = fs::metadata(&file.path) {
        if let Ok(created) = metadata.created() {
            let date = chrono::DateTime::<chrono::Local>::from(created)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            return (date, "filesystem_created", false);
        }
        if let Ok(modified) = metadata.modified() {
            let date = chrono::DateTime::<chrono::Local>::from(modified)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            return (date, "filesystem_modified", true);
        }
    }
    ("Unknown".to_string(), "unknown", true)
}

fn destination_folder(template: &str, capture_date: &str) -> Result<PathBuf, String> {
    if template.trim().is_empty() {
        return Err("Folder template cannot be empty".to_string());
    }
    let (year, month, day) = if capture_date == "Unknown" {
        ("Unknown", "Unknown", "Unknown")
    } else {
        (
            capture_date.get(0..4).unwrap_or("Unknown"),
            capture_date.get(5..7).unwrap_or("Unknown"),
            capture_date.get(8..10).unwrap_or("Unknown"),
        )
    };
    let year_month = format!("{year}-{month}");
    let year_month_day = format!("{year}-{month}-{day}");
    let rendered = template
        .replace("{YYYY-MM-DD}", &year_month_day)
        .replace("{YYYY_MM_DD}", &year_month_day.replace('-', "_"))
        .replace("{YYYY-MM}", &year_month)
        .replace("{YYYY_MM}", &year_month.replace('-', "_"))
        .replace("{YYYY}", year)
        .replace("{MM}", month)
        .replace("{DD}", day);
    if rendered.contains('{') || rendered.contains('}') || rendered.contains(':') {
        return Err(format!("Unsupported or unsafe folder template: {template}"));
    }
    let portable = rendered.replace('\\', "/");
    if portable.starts_with('/') {
        return Err("Folder template must be relative to the destination".to_string());
    }
    let mut relative = PathBuf::new();
    for component in Path::new(&portable).components() {
        match component {
            Component::Normal(value) if value != ".." => relative.push(value),
            _ => return Err("Folder template escapes the destination root".to_string()),
        }
    }
    if relative.as_os_str().is_empty() {
        return Err("Folder template must produce a subfolder".to_string());
    }
    Ok(relative)
}

pub fn validate_template(template: &str) -> Result<(), String> {
    destination_folder(template, "2000-01-02 12:00:00").map(|_| ())
}

fn destination_hashes(root: &Path, source_sizes: &HashSet<u64>) -> Result<HashSet<String>, String> {
    let mut hashes = HashSet::new();
    for entry in WalkDir::new(root).follow_links(false) {
        let entry = entry.map_err(|error| error.to_string())?;
        if !entry.file_type().is_file() {
            continue;
        }
        let metadata = entry.metadata().map_err(|error| error.to_string())?;
        if source_sizes.contains(&metadata.len()) {
            hashes.insert(file_hash(entry.path())?);
        }
    }
    Ok(hashes)
}

pub fn plan(source_root: &Path, destination: ImportDestination) -> Result<ImportPlan, String> {
    if !source_root.is_dir() {
        return Err(format!(
            "Import source is unavailable: {}",
            source_root.display()
        ));
    }
    let destination_root = PathBuf::from(&destination.root_path);
    if !destination_root.is_dir() {
        return Err(format!(
            "Import destination is unavailable: {}",
            destination_root.display()
        ));
    }
    if !matches!(destination.duplicate_policy.as_str(), "skip" | "copy") {
        return Err("Unsupported duplicate handling policy".to_string());
    }
    if !matches!(
        destination.missing_date_policy.as_str(),
        "filesystem" | "unknown"
    ) {
        return Err("Unsupported missing-date handling policy".to_string());
    }
    let mut files = Vec::new();
    for entry in WalkDir::new(source_root).follow_links(false) {
        let entry = entry.map_err(|error| error.to_string())?;
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path().to_path_buf();
        if is_appledouble_sidecar(&path) {
            continue;
        }
        let Some(kind) = media_kind(&path) else {
            continue;
        };
        let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
        let relative = path
            .strip_prefix(source_root)
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        files.push(MediaFile {
            relative,
            name: path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("media")
                .to_string(),
            path,
            kind: kind.to_string(),
            size: metadata.len(),
        });
    }

    let mut images: HashMap<(String, String), Vec<usize>> = HashMap::new();
    let mut videos: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (index, file) in files.iter().enumerate() {
        let path = Path::new(&file.relative);
        let parent = path
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .to_string_lossy()
            .to_string();
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let map = if file.kind == "image" {
            &mut images
        } else {
            &mut videos
        };
        map.entry((parent, stem)).or_default().push(index);
    }
    let mut paired_images = HashSet::new();
    let mut paired_videos = HashSet::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (key, image_indexes) in &images {
        if let Some(video_indexes) = videos.get(key) {
            if image_indexes.len() == 1 && video_indexes.len() == 1 {
                groups.push(vec![image_indexes[0], video_indexes[0]]);
                paired_images.insert(image_indexes[0]);
                paired_videos.insert(video_indexes[0]);
            }
        }
    }
    for (index, _file) in files.iter().enumerate() {
        if !paired_images.contains(&index) && !paired_videos.contains(&index) {
            groups.push(vec![index]);
        }
    }

    let source_sizes: HashSet<u64> = files.iter().map(|file| file.size).collect();
    let known_hashes = destination_hashes(&destination_root, &source_sizes)?;
    let mut reserved = HashSet::new();
    let mut items = Vec::new();
    let mut summary = ImportSummary {
        photos: 0,
        videos: 0,
        live_photos: 0,
        duplicates: 0,
        uncertain_dates: 0,
        conflicts: 0,
        total_size: 0,
        available_space: fs2::available_space(&destination_root).ok(),
    };

    for group in groups {
        let primary_index = group
            .iter()
            .copied()
            .find(|index| files[*index].kind == "image")
            .unwrap_or(group[0]);
        let primary = &files[primary_index];
        let (mut date, mut date_source, uncertain) = capture_date(primary);
        if uncertain && destination.missing_date_policy == "unknown" {
            date = "Unknown".to_string();
            date_source = "unknown";
        }
        let folder = destination_folder(&destination.folder_template, &date)?;
        let hashes: Vec<String> = group
            .iter()
            .map(|index| file_hash(&files[*index].path))
            .collect::<Result<_, _>>()?;
        let matching_hashes: Vec<bool> = hashes
            .iter()
            .map(|hash| known_hashes.contains(hash))
            .collect();
        let duplicate_flags: Vec<bool> = matching_hashes
            .iter()
            .map(|duplicate| *duplicate && destination.duplicate_policy == "skip")
            .collect();
        let all_matching_hashes = matching_hashes.iter().all(|duplicate| *duplicate);
        let all_duplicate = duplicate_flags.iter().all(|duplicate| *duplicate);
        let mut file_names: Vec<String> = group
            .iter()
            .map(|index| files[*index].name.clone())
            .collect();
        let has_conflict = group.iter().enumerate().any(|(file_index, index)| {
            let target = destination_root.join(&folder).join(&file_names[file_index]);
            target.exists() && !duplicate_flags[file_index]
                || reserved.contains(&target.to_string_lossy().to_ascii_lowercase())
                || files[*index].name.is_empty()
        });
        if has_conflict && !all_duplicate {
            summary.conflicts += 1;
            let extension = Path::new(&file_names[0])
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_string();
            let stem = Path::new(&file_names[0])
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("media")
                .to_string();
            let mut suffix = 1;
            loop {
                let candidate_stem = format!("{stem}_{suffix:03}");
                for (index, name) in group.iter().zip(file_names.iter_mut()) {
                    let original_extension = Path::new(&files[*index].name)
                        .extension()
                        .and_then(|value| value.to_str())
                        .unwrap_or(&extension);
                    *name = if original_extension.is_empty() {
                        candidate_stem.clone()
                    } else {
                        format!("{candidate_stem}.{original_extension}")
                    };
                }
                if group.iter().zip(&file_names).all(|(index, name)| {
                    let candidate = destination_root.join(&folder).join(name);
                    !candidate.exists()
                        && !reserved.contains(&candidate.to_string_lossy().to_ascii_lowercase())
                        && files[*index].name != *name
                }) {
                    break;
                }
                suffix += 1;
            }
        }
        let mut import_files = Vec::new();
        for (position, index) in group.iter().enumerate() {
            let file = &files[*index];
            let target_relative = folder
                .join(&file_names[position])
                .to_string_lossy()
                .replace('\\', "/");
            reserved.insert(
                destination_root
                    .join(&target_relative)
                    .to_string_lossy()
                    .to_ascii_lowercase(),
            );
            import_files.push(ImportFile {
                source_relative_path: file.relative.clone(),
                destination_relative_path: target_relative,
                file_size: file.size,
                content_hash: hashes[position].clone(),
                duplicate: duplicate_flags[position],
            });
            if !duplicate_flags[position] {
                summary.total_size += file.size;
            }
            if file.kind == "image" {
                summary.photos += 1;
            } else {
                summary.videos += 1;
            }
        }
        let live_photo = group.len() == 2;
        if live_photo {
            summary.live_photos += 1;
        }
        if all_matching_hashes {
            summary.duplicates += 1;
        }
        if uncertain {
            summary.uncertain_dates += 1;
        }
        let status = if all_duplicate {
            "duplicate"
        } else if has_conflict {
            "renamed"
        } else if uncertain {
            "uncertain_date"
        } else {
            "ready"
        };
        items.push(ImportItem {
            id: uuid::Uuid::new_v4().to_string(),
            file_name: primary.name.clone(),
            media_type: primary.kind.clone(),
            capture_date: date,
            capture_date_source: date_source.to_string(),
            uncertain_date: uncertain,
            live_photo,
            status: status.to_string(),
            files: import_files,
        });
    }

    Ok(ImportPlan {
        plan_id: uuid::Uuid::new_v4().to_string(),
        source_root: source_root.to_string_lossy().to_string(),
        destination,
        items,
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_folders() -> (PathBuf, PathBuf) {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("chrona-import-{unique}"));
        let source = root.join("source");
        let destination = root.join("destination");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        (source, destination)
    }

    fn destination(root: &Path) -> ImportDestination {
        ImportDestination {
            id: 1,
            name: "Test".to_string(),
            root_path: root.to_string_lossy().to_string(),
            folder_template: "{YYYY}/{MM}/{DD}".to_string(),
            duplicate_policy: "skip".to_string(),
            missing_date_policy: "filesystem".to_string(),
        }
    }

    #[test]
    fn validates_templates_and_prevents_traversal() {
        assert_eq!(
            destination_folder("{YYYY}/{MM}/{DD}", "2026-12-22 12:00:00").unwrap(),
            PathBuf::from("2026/12/22")
        );
        assert_eq!(
            destination_folder("{YYYY}/{YYYY-MM}/{YYYY-MM-DD}", "2026-12-22 12:00:00").unwrap(),
            PathBuf::from("2026/2026-12/2026-12-22")
        );
        assert_eq!(
            destination_folder("{YYYY}/{YYYY_MM}/{YYYY_MM_DD}", "2026-12-22 12:00:00").unwrap(),
            PathBuf::from("2026/2026_12/2026_12_22")
        );
        assert!(validate_template("../outside").is_err());
        assert!(validate_template("{UNKNOWN}").is_err());
        assert!(validate_template("/absolute").is_err());
    }

    #[test]
    fn plans_live_photo_as_one_item_and_generates_paths() {
        let (source, destination_root) = temp_folders();
        fs::write(source.join("IMG_20261222.HEIC"), b"still-content").unwrap();
        fs::write(source.join("IMG_20261222.MOV"), b"video-content").unwrap();
        let plan = plan(&source, destination(&destination_root)).unwrap();
        assert_eq!(plan.items.len(), 1);
        assert!(plan.items[0].live_photo);
        assert_eq!(plan.items[0].files.len(), 2);
        assert_eq!(plan.summary.photos, 1);
        assert_eq!(plan.summary.videos, 1);
        assert_eq!(plan.summary.live_photos, 1);
        assert!(
            plan.items[0]
                .files
                .iter()
                .all(|file| file.destination_relative_path.starts_with("2026/12/22/"))
        );
        let _ = fs::remove_dir_all(source.parent().unwrap());
    }

    #[test]
    fn ignores_appledouble_video_sidecars() {
        let (source, destination_root) = temp_folders();
        fs::write(source.join("IMG_20261222.MOV"), b"video-content").unwrap();
        fs::write(source.join("._IMG_20261222.MOV"), b"resource-fork").unwrap();

        let plan = plan(&source, destination(&destination_root)).unwrap();

        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.summary.videos, 1);
        assert_eq!(
            plan.items[0].files[0].destination_relative_path,
            "2026/12/22/IMG_20261222.MOV"
        );
        let _ = fs::remove_dir_all(source.parent().unwrap());
    }

    #[test]
    fn proposes_suffix_for_different_file_name_conflict() {
        let (source, destination_root) = temp_folders();
        fs::write(source.join("IMG_20261222.JPG"), b"new-photo").unwrap();
        let existing_folder = destination_root.join("2026/12/22");
        fs::create_dir_all(&existing_folder).unwrap();
        fs::write(existing_folder.join("IMG_20261222.JPG"), b"different-photo").unwrap();

        let plan = plan(&source, destination(&destination_root)).unwrap();
        assert_eq!(plan.summary.conflicts, 1);
        assert_eq!(plan.items[0].status, "renamed");
        assert_eq!(
            plan.items[0].files[0].destination_relative_path,
            "2026/12/22/IMG_20261222_001.JPG"
        );
        let _ = fs::remove_dir_all(source.parent().unwrap());
    }

    #[test]
    fn duplicate_policy_can_skip_or_copy_identical_files() {
        let (source, destination_root) = temp_folders();
        let source_file = source.join("IMG_20261222.JPG");
        fs::write(&source_file, b"same-content").unwrap();
        let existing_folder = destination_root.join("2026/12/22");
        fs::create_dir_all(&existing_folder).unwrap();
        fs::write(existing_folder.join("IMG_20261222.JPG"), b"same-content").unwrap();
        let skip_plan = plan(&source, destination(&destination_root)).unwrap();
        assert_eq!(skip_plan.summary.duplicates, 1);
        assert_eq!(skip_plan.items[0].status, "duplicate");
        assert!(skip_plan.items[0].files[0].duplicate);

        let mut copy_destination = destination(&destination_root);
        copy_destination.duplicate_policy = "copy".to_string();
        let copy_plan = plan(&source, copy_destination).unwrap();
        assert_eq!(copy_plan.summary.duplicates, 1);
        assert_eq!(copy_plan.items[0].status, "renamed");
        assert!(!copy_plan.items[0].files[0].duplicate);
        assert_eq!(
            copy_plan.items[0].files[0].destination_relative_path,
            "2026/12/22/IMG_20261222_001.JPG"
        );
        let _ = fs::remove_dir_all(source.parent().unwrap());
    }
}
