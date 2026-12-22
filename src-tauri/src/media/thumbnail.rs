use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

static FFMPEG_AVAILABLE: OnceLock<bool> = OnceLock::new();

#[derive(Debug, thiserror::Error)]
pub enum ThumbnailError {
    #[error("{0}")]
    Io(String),
    #[error("Media could not be decoded: {0}")]
    Corrupt(String),
    #[error("No compatible thumbnail decoder is available")]
    Unsupported,
}

fn ffmpeg_available() -> bool {
    *FFMPEG_AVAILABLE.get_or_init(|| {
        Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_ok_and(|output| output.status.success())
    })
}

pub fn thumbnail_path(cache_dir: &Path, source_path: &Path, size: u32, modified: u64) -> PathBuf {
    let key = format!("{}:{}:{}", source_path.display(), modified, size);
    let digest = blake3::hash(key.as_bytes()).to_hex().to_string();
    cache_dir.join(format!("{digest}.jpg"))
}

pub fn generate(
    source_path: &Path,
    cache_dir: &Path,
    size: u32,
) -> Result<PathBuf, ThumbnailError> {
    fs::create_dir_all(cache_dir).map_err(|error| ThumbnailError::Io(error.to_string()))?;
    let modified = fs::metadata(source_path)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let output = thumbnail_path(cache_dir, source_path, size, modified);
    if output.exists() {
        return Ok(output);
    }

    let extension = source_path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let temp = output.with_extension("tmp.jpg");

    if matches!(
        extension.as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "tif" | "tiff" | "gif"
    ) {
        let image = image::ImageReader::open(source_path)
            .and_then(|reader| reader.with_guessed_format())
            .map_err(|error| ThumbnailError::Io(error.to_string()))?
            .decode()
            .map_err(|error| ThumbnailError::Corrupt(error.to_string()))?;
        let thumbnail = image.thumbnail(size, size);
        thumbnail
            .save(&temp)
            .map_err(|error| ThumbnailError::Io(error.to_string()))?;
    } else if ffmpeg_available() {
        let seek = if matches!(extension.as_str(), "mp4" | "mov" | "m4v") {
            vec!["-ss".to_string(), "00:00:01".to_string()]
        } else {
            Vec::new()
        };
        let mut command = Command::new("ffmpeg");
        command
            .arg("-y")
            .args(&seek)
            .arg("-i")
            .arg(source_path)
            .args(["-frames:v", "1", "-vf"])
            .arg(format!(
                "scale={size}:{size}:force_original_aspect_ratio=increase,crop={size}:{size}"
            ))
            .arg(&temp);
        let status = command
            .status()
            .map_err(|error| ThumbnailError::Io(error.to_string()))?;
        if !status.success() {
            return Err(ThumbnailError::Unsupported);
        }
    } else {
        return Err(ThumbnailError::Unsupported);
    }

    if temp.exists() {
        fs::rename(&temp, &output).map_err(|error| ThumbnailError::Io(error.to_string()))?;
        Ok(output)
    } else {
        Err(ThumbnailError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_cached_png_thumbnail() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("chrona-thumb-{unique}"));
        fs::create_dir_all(&root).unwrap();
        let source = root.join("input.png");
        image::RgbImage::from_pixel(120, 80, image::Rgb([40, 120, 200]))
            .save(&source)
            .unwrap();
        let cache = root.join("cache");
        let first = generate(&source, &cache, 64).unwrap();
        let second = generate(&source, &cache, 64).unwrap();
        assert_eq!(first, second);
        assert!(first.exists());
        let _ = fs::remove_dir_all(root);
    }
}
