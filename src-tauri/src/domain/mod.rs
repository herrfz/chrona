use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: i64,
    pub name: String,
    pub root_path: String,
    pub volume_id: Option<String>,
    pub enabled: bool,
    pub availability: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    pub id: i64,
    pub source_id: i64,
    pub relative_path: String,
    pub file_name: String,
    pub extension: String,
    pub media_type: String,
    pub file_size: i64,
    pub modified_at: i64,
    pub capture_date: Option<String>,
    pub capture_date_source: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration_ms: Option<i64>,
    pub thumbnail_cache_ref: Option<String>,
    pub live_video_relative: Option<String>,
    pub live_photo_hidden: bool,
    pub availability: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanPhase {
    Discovering,
    Indexing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanProgress {
    pub source_id: i64,
    pub phase: ScanPhase,
    pub processed: usize,
    pub discovered: usize,
    pub canceled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanOutcome {
    pub processed: usize,
    pub complete: bool,
    pub canceled: bool,
    pub inaccessible_entries: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportDestination {
    pub id: i64,
    pub name: String,
    pub root_path: String,
    pub folder_template: String,
    pub duplicate_policy: String,
    pub missing_date_policy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportFile {
    pub source_relative_path: String,
    pub destination_relative_path: String,
    pub file_size: u64,
    pub content_hash: String,
    pub duplicate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportItem {
    pub id: String,
    pub file_name: String,
    pub media_type: String,
    pub capture_date: String,
    pub capture_date_source: String,
    pub uncertain_date: bool,
    pub live_photo: bool,
    pub status: String,
    pub files: Vec<ImportFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportSummary {
    pub photos: usize,
    pub videos: usize,
    pub live_photos: usize,
    pub duplicates: usize,
    pub uncertain_dates: usize,
    pub conflicts: usize,
    pub total_size: u64,
    pub available_space: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportPlan {
    pub plan_id: String,
    pub source_root: String,
    pub destination: ImportDestination,
    pub items: Vec<ImportItem>,
    pub summary: ImportSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportResult {
    pub imported: usize,
    pub skipped: usize,
    pub renamed: usize,
    pub failed: Vec<String>,
    pub canceled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportProgress {
    pub processed: usize,
    pub total: usize,
    pub current_file: String,
    pub canceled: bool,
}
