use crate::domain::{ImportPlan, ImportProgress, ImportResult};
use std::fs::{self, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn hash_file(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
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

fn safe_relative(value: &str) -> Result<PathBuf, String> {
    let portable = value.replace('\\', "/");
    let path = Path::new(&portable);
    if path.is_absolute() {
        return Err("Import plan contains an absolute path".to_string());
    }
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) if part != ".." => result.push(part),
            _ => return Err("Import plan contains an unsafe relative path".to_string()),
        }
    }
    Ok(result)
}

fn persist_without_clobber(
    temporary: tempfile::NamedTempFile,
    target: &Path,
    modified: Option<std::time::SystemTime>,
) -> Result<bool, String> {
    match temporary.persist_noclobber(target) {
        Ok(_) => Ok(true),
        Err(error)
            if error.error.kind() == std::io::ErrorKind::Unsupported
                || error.error.raw_os_error() == Some(45) =>
        {
            fallback_copy_without_clobber(error.file, target, modified)
        }
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let target_type = fs::symlink_metadata(target).map_err(|e| e.to_string())?;
            if target_type.is_file() && !target_type.file_type().is_symlink() {
                let incoming_hash = hash_file(error.file.path())?;
                if hash_file(target)? == incoming_hash {
                    return Ok(false);
                }
            }
            Err(format!(
                "Destination conflict appeared after preview: {}",
                target.display()
            ))
        }
        Err(error) => Err(format!("Failed to persist temporary file: {}", error.error)),
    }
}

fn fallback_copy_without_clobber(
    temporary: tempfile::NamedTempFile,
    target: &Path,
    modified: Option<std::time::SystemTime>,
) -> Result<bool, String> {
    let expected_hash = hash_file(temporary.path())?;
    let mut input = temporary.reopen().map_err(|error| error.to_string())?;
    input
        .seek(SeekFrom::Start(0))
        .map_err(|error| error.to_string())?;
    let mut output = match OpenOptions::new().write(true).create_new(true).open(target) {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let target_type = fs::symlink_metadata(target).map_err(|e| e.to_string())?;
            if target_type.is_file() && !target_type.file_type().is_symlink() {
                if hash_file(target)? == hash_file(temporary.path())? {
                    return Ok(false);
                }
            }
            return Err(format!(
                "Destination conflict appeared after preview: {}",
                target.display()
            ));
        }
        Err(error) => return Err(error.to_string()),
    };
    let copy_result = std::io::copy(&mut input, &mut output)
        .and_then(|_| output.sync_all())
        .and_then(|_| {
            if let Some(modified) = modified {
                output.set_times(fs::FileTimes::new().set_modified(modified))?;
            }
            Ok(())
        });
    if let Err(error) = copy_result {
        drop(output);
        let _ = fs::remove_file(target);
        return Err(error.to_string());
    }
    drop(output);
    if hash_file(target)? != expected_hash {
        let _ = fs::remove_file(target);
        return Err(format!(
            "Copied file verification failed after filesystem fallback: {}",
            target.display()
        ));
    }
    Ok(true)
}

pub fn execute(
    plan: &ImportPlan,
    selected_ids: &[String],
    canceled: Arc<AtomicBool>,
    mut on_progress: impl FnMut(ImportProgress),
) -> Result<ImportResult, String> {
    let source_root = PathBuf::from(&plan.source_root);
    let destination_root = PathBuf::from(&plan.destination.root_path);
    if !source_root.is_dir() || !destination_root.is_dir() {
        return Err("Import source or destination is no longer available".to_string());
    }
    let canonical_destination = destination_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let mut result = ImportResult {
        imported: 0,
        skipped: 0,
        renamed: 0,
        failed: Vec::new(),
        canceled: false,
    };
    let selected_items: Vec<_> = plan
        .items
        .iter()
        .filter(|item| selected_ids.contains(&item.id))
        .collect();
    let total = selected_items.iter().map(|item| item.files.len()).sum();
    let mut processed = 0;

    for item in selected_items {
        for file in &item.files {
            if canceled.load(Ordering::Relaxed) {
                result.canceled = true;
                on_progress(ImportProgress {
                    processed,
                    total,
                    current_file: file.source_relative_path.clone(),
                    canceled: true,
                });
                return Ok(result);
            }
            if file.duplicate {
                result.skipped += 1;
                processed += 1;
                on_progress(ImportProgress {
                    processed,
                    total,
                    current_file: file.source_relative_path.clone(),
                    canceled: false,
                });
                continue;
            }
            let operation = (|| -> Result<bool, String> {
                let source_relative = safe_relative(&file.source_relative_path)?;
                let destination_relative = safe_relative(&file.destination_relative_path)?;
                let source = source_root.join(source_relative);
                let target = destination_root.join(destination_relative);
                let source_metadata = fs::metadata(&source).map_err(|error| error.to_string())?;
                if !source_metadata.is_file() || source_metadata.len() != file.file_size {
                    return Err(format!(
                        "Source changed since preview: {}",
                        file.source_relative_path
                    ));
                }
                if hash_file(&source)? != file.content_hash {
                    return Err(format!(
                        "Source contents changed since preview: {}",
                        file.source_relative_path
                    ));
                }

                let parent = target
                    .parent()
                    .ok_or_else(|| "Destination path has no parent".to_string())?;
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                let canonical_parent = parent.canonicalize().map_err(|error| error.to_string())?;
                if !canonical_parent.starts_with(&canonical_destination) {
                    return Err("Destination path resolves outside the configured root".to_string());
                }
                if target.exists() {
                    let target_type =
                        fs::symlink_metadata(&target).map_err(|error| error.to_string())?;
                    if target_type.file_type().is_symlink() {
                        return Err(format!(
                            "Refusing to follow destination symlink: {}",
                            target.display()
                        ));
                    }
                    if target_type.is_file() && hash_file(&target)? == file.content_hash {
                        return Ok(false);
                    }
                    return Err(format!(
                        "Destination conflict appeared after preview: {}",
                        target.display()
                    ));
                }

                let mut temporary = tempfile::NamedTempFile::new_in(&canonical_parent)
                    .map_err(|error| error.to_string())?;
                let mut input = fs::File::open(&source).map_err(|error| error.to_string())?;
                std::io::copy(&mut input, &mut temporary).map_err(|error| error.to_string())?;
                temporary
                    .as_file()
                    .sync_all()
                    .map_err(|error| error.to_string())?;
                if hash_file(temporary.path())? != file.content_hash {
                    return Err(format!(
                        "Copied file verification failed: {}",
                        file.source_relative_path
                    ));
                }
                if let Ok(modified) = source_metadata.modified() {
                    temporary
                        .as_file()
                        .set_times(fs::FileTimes::new().set_modified(modified))
                        .map_err(|error| error.to_string())?;
                }
                persist_without_clobber(temporary, &target, source_metadata.modified().ok())
            })();

            match operation {
                Ok(true) => {
                    result.imported += 1;
                    let source_name = Path::new(&file.source_relative_path)
                        .file_name()
                        .and_then(|name| name.to_str());
                    let destination_name = Path::new(&file.destination_relative_path)
                        .file_name()
                        .and_then(|name| name.to_str());
                    if source_name != destination_name {
                        result.renamed += 1;
                    }
                }
                Ok(false) => result.skipped += 1,
                Err(error) => result.failed.push(error),
            }
            processed += 1;
            on_progress(ImportProgress {
                processed,
                total,
                current_file: file.source_relative_path.clone(),
                canceled: false,
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ImportDestination, ImportFile, ImportItem};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn copies_and_verifies_original_file() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("chrona-execute-{unique}"));
        let source_root = root.join("source");
        let destination_root = root.join("destination");
        fs::create_dir_all(&source_root).unwrap();
        fs::create_dir_all(&destination_root).unwrap();
        let source_path = source_root.join("photo.jpg");
        fs::write(&source_path, b"original-bytes").unwrap();
        let hash = hash_file(&source_path).unwrap();
        let plan = ImportPlan {
            plan_id: "plan".to_string(),
            source_root: source_root.to_string_lossy().to_string(),
            destination: ImportDestination {
                id: 1,
                name: "Destination".to_string(),
                root_path: destination_root.to_string_lossy().to_string(),
                folder_template: "{YYYY}/{MM}/{DD}".to_string(),
                duplicate_policy: "skip".to_string(),
                missing_date_policy: "filesystem".to_string(),
            },
            items: vec![ImportItem {
                id: "item".to_string(),
                file_name: "photo.jpg".to_string(),
                media_type: "image".to_string(),
                capture_date: "2026-12-22 12:00:00".to_string(),
                capture_date_source: "filename".to_string(),
                uncertain_date: false,
                live_photo: false,
                status: "ready".to_string(),
                files: vec![ImportFile {
                    source_relative_path: "photo.jpg".to_string(),
                    destination_relative_path: "2026/12/22/photo.jpg".to_string(),
                    file_size: 14,
                    content_hash: hash,
                    duplicate: false,
                }],
            }],
            summary: crate::domain::ImportSummary {
                photos: 1,
                videos: 0,
                live_photos: 0,
                duplicates: 0,
                uncertain_dates: 0,
                conflicts: 0,
                total_size: 14,
                available_space: None,
            },
        };
        let result = execute(
            &plan,
            &["item".to_string()],
            Arc::new(AtomicBool::new(false)),
            |_| {},
        )
        .unwrap();
        assert_eq!(result.imported, 1);
        assert_eq!(
            fs::read(destination_root.join("2026/12/22/photo.jpg")).unwrap(),
            b"original-bytes"
        );
        assert_eq!(fs::read(&source_path).unwrap(), b"original-bytes");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn fallback_copy_is_no_clobber_and_preserves_existing_file() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("chrona-fallback-{unique}"));
        fs::create_dir_all(&root).unwrap();
        let target = root.join("photo.jpg");
        let mut temporary = tempfile::NamedTempFile::new_in(&root).unwrap();
        std::io::Write::write_all(&mut temporary, b"original").unwrap();
        temporary.as_file().sync_all().unwrap();

        assert!(fallback_copy_without_clobber(temporary, &target, None).unwrap());
        assert_eq!(fs::read(&target).unwrap(), b"original");

        let mut second = tempfile::NamedTempFile::new_in(&root).unwrap();
        std::io::Write::write_all(&mut second, b"replacement").unwrap();
        assert!(fallback_copy_without_clobber(second, &target, None).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"original");
        let _ = fs::remove_dir_all(root);
    }
}
