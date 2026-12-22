use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceAvailability {
    Available,
    Offline,
    Inaccessible,
}

impl SourceAvailability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Offline => "offline",
            Self::Inaccessible => "inaccessible",
        }
    }
}

pub fn volume_id(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        let metadata = fs::metadata(path).ok()?;
        use std::os::unix::fs::MetadataExt;
        Some(format!("unix-dev:{:x}", metadata.dev()))
    }

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{GetVolumeInformationW, GetVolumePathNameW};

        fs::metadata(path).ok()?;
        let input: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut volume_path = [0u16; 260];
        let volume_path_found = unsafe {
            GetVolumePathNameW(
                input.as_ptr(),
                volume_path.as_mut_ptr(),
                volume_path.len() as u32,
            )
        };
        if volume_path_found == 0 {
            return None;
        }

        let mut serial = 0u32;
        let volume_info_found = unsafe {
            GetVolumeInformationW(
                volume_path.as_ptr(),
                std::ptr::null_mut(),
                0,
                &mut serial,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
        (volume_info_found != 0).then(|| format!("windows-volume:{serial:08x}"))
    }

    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

pub fn inspect_source(path: &Path, expected_volume_id: Option<&str>) -> SourceAvailability {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return SourceAvailability::Offline;
        }
        Err(_) => return SourceAvailability::Inaccessible,
    };
    if !metadata.is_dir() {
        return SourceAvailability::Offline;
    }

    if let (Some(expected), Some(actual)) = (expected_volume_id, volume_id(path)) {
        if expected != actual {
            return SourceAvailability::Offline;
        }
    }

    match fs::read_dir(path) {
        Ok(_) => SourceAvailability::Available,
        Err(error) if error.kind() == io::ErrorKind::NotFound => SourceAvailability::Offline,
        Err(_) => SourceAvailability::Inaccessible,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_offline_and_wrong_volume_roots() {
        let missing = std::env::temp_dir().join(format!("chrona-offline-{}", uuid::Uuid::new_v4()));
        assert_eq!(inspect_source(&missing, None), SourceAvailability::Offline);

        let root = std::env::temp_dir().join(format!("chrona-volume-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        assert_eq!(
            inspect_source(&root, Some("different-volume")),
            SourceAvailability::Offline
        );
        assert_eq!(
            inspect_source(&root, volume_id(&root).as_deref()),
            SourceAvailability::Available
        );
        let _ = fs::remove_dir_all(root);
    }
}
