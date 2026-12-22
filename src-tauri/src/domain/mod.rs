use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: i64,
    pub name: String,
    pub root_path: String,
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
    pub availability: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanProgress {
    pub source_id: i64,
    pub processed: usize,
    pub discovered: usize,
    pub canceled: bool,
}
