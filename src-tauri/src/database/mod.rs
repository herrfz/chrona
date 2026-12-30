use crate::domain::{Asset, ImportDestination, Source};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub struct DatabaseState(pub Arc<Mutex<Database>>);

pub struct ScannedAsset {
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

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: std::path::PathBuf) -> Result<Self, rusqlite::Error> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            r#"
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS sources (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                root_path TEXT NOT NULL UNIQUE,
                volume_id TEXT,
                enabled INTEGER NOT NULL DEFAULT 1,
                availability TEXT NOT NULL DEFAULT 'unknown'
            );
            CREATE TABLE IF NOT EXISTS assets (
                id INTEGER PRIMARY KEY,
                source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
                relative_path TEXT NOT NULL,
                file_name TEXT NOT NULL,
                extension TEXT NOT NULL,
                media_type TEXT NOT NULL,
                file_size INTEGER NOT NULL,
                modified_at INTEGER NOT NULL,
                capture_date TEXT,
                capture_date_source TEXT,
                width INTEGER,
                height INTEGER,
                duration_ms INTEGER,
                availability TEXT NOT NULL DEFAULT 'available',
                live_video_relative TEXT,
                live_photo_hidden INTEGER NOT NULL DEFAULT 0,
                UNIQUE(source_id, relative_path)
            );
            CREATE TABLE IF NOT EXISTS import_destinations (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                root_path TEXT NOT NULL UNIQUE,
                folder_template TEXT NOT NULL DEFAULT '{YYYY}/{MM}/{DD}',
                duplicate_policy TEXT NOT NULL DEFAULT 'skip',
                missing_date_policy TEXT NOT NULL DEFAULT 'filesystem'
            );
            CREATE INDEX IF NOT EXISTS idx_assets_capture ON assets(capture_date DESC);
            CREATE INDEX IF NOT EXISTS idx_assets_source ON assets(source_id);
            "#,
        )?;
        Self::migrate_source_columns(&conn)?;
        Self::migrate_asset_columns(&conn)?;
        Self::migrate_destination_columns(&conn)?;
        conn.execute("DROP INDEX IF EXISTS idx_assets_visible_order", [])?;
        conn.execute(
            "CREATE INDEX idx_assets_visible_order
             ON assets(COALESCE(capture_date, '9999') ASC, file_name, id)
             WHERE live_photo_hidden = 0",
            [],
        )?;
        Ok(Self { conn })
    }

    pub fn rebuild_live_pairs(&self) -> Result<usize, rusqlite::Error> {
        self.conn.execute(
            "UPDATE assets SET live_video_relative = NULL, live_photo_hidden = 0",
            [],
        )?;

        let mut stmt = self.conn.prepare(
            "SELECT source_id, relative_path, media_type
             FROM assets WHERE availability != 'missing'",
        )?;
        let indexed: Vec<(i64, String, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut image_paths: HashMap<(i64, String, String), Vec<String>> = HashMap::new();
        let mut video_paths: HashMap<(i64, String, String), Vec<String>> = HashMap::new();

        for (source_id, relative_path, kind) in indexed {
            let path = std::path::Path::new(&relative_path);
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let parent = path
                .parent()
                .unwrap_or_else(|| std::path::Path::new(""))
                .to_string_lossy()
                .replace('\\', "/");
            let key = (source_id, parent, stem.to_ascii_lowercase());
            let target = if kind == "image" {
                &mut image_paths
            } else if kind == "video" {
                &mut video_paths
            } else {
                continue;
            };
            target.entry(key).or_default().push(relative_path);
        }

        let mut pair_count = 0;
        for (key, images) in image_paths {
            let Some(videos) = video_paths.get(&key) else {
                continue;
            };
            if images.len() != 1 || videos.len() != 1 {
                continue;
            }
            self.set_live_pair(key.0, &images[0], &videos[0])?;
            pair_count += 1;
        }
        Ok(pair_count)
    }

    fn migrate_asset_columns(conn: &Connection) -> Result<(), rusqlite::Error> {
        let mut stmt = conn.prepare("PRAGMA table_info(assets)")?;
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        if !columns.iter().any(|column| column == "thumbnail_cache_ref") {
            conn.execute("ALTER TABLE assets ADD COLUMN thumbnail_cache_ref TEXT", [])?;
        }
        if !columns.iter().any(|column| column == "duration_ms") {
            conn.execute("ALTER TABLE assets ADD COLUMN duration_ms INTEGER", [])?;
        }
        if !columns.iter().any(|column| column == "live_video_relative") {
            conn.execute("ALTER TABLE assets ADD COLUMN live_video_relative TEXT", [])?;
        }
        if !columns.iter().any(|column| column == "live_photo_hidden") {
            conn.execute(
                "ALTER TABLE assets ADD COLUMN live_photo_hidden INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        Ok(())
    }

    fn migrate_source_columns(conn: &Connection) -> Result<(), rusqlite::Error> {
        let mut stmt = conn.prepare("PRAGMA table_info(sources)")?;
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        if !columns.iter().any(|column| column == "volume_id") {
            conn.execute("ALTER TABLE sources ADD COLUMN volume_id TEXT", [])?;
        }
        Ok(())
    }

    fn migrate_destination_columns(conn: &Connection) -> Result<(), rusqlite::Error> {
        let mut stmt = conn.prepare("PRAGMA table_info(import_destinations)")?;
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        if !columns.iter().any(|column| column == "duplicate_policy") {
            conn.execute(
                "ALTER TABLE import_destinations ADD COLUMN duplicate_policy TEXT NOT NULL DEFAULT 'skip'",
                [],
            )?;
        }
        if !columns.iter().any(|column| column == "missing_date_policy") {
            conn.execute(
                "ALTER TABLE import_destinations ADD COLUMN missing_date_policy TEXT NOT NULL DEFAULT 'filesystem'",
                [],
            )?;
        }
        Ok(())
    }

    pub fn list_sources(&self) -> Result<Vec<Source>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, root_path, volume_id, enabled, availability FROM sources ORDER BY name",
        )?;
        stmt.query_map([], |row| {
            Ok(Source {
                id: row.get(0)?,
                name: row.get(1)?,
                root_path: row.get(2)?,
                volume_id: row.get(3)?,
                enabled: row.get::<_, i64>(4)? != 0,
                availability: row.get(5)?,
            })
        })?
        .collect()
    }

    pub fn list_destinations(&self) -> Result<Vec<ImportDestination>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, root_path, folder_template, duplicate_policy, missing_date_policy
             FROM import_destinations ORDER BY name",
        )?;
        stmt.query_map([], |row| {
            Ok(ImportDestination {
                id: row.get(0)?,
                name: row.get(1)?,
                root_path: row.get(2)?,
                folder_template: row.get(3)?,
                duplicate_policy: row.get(4)?,
                missing_date_policy: row.get(5)?,
            })
        })?
        .collect()
    }

    pub fn add_destination(&self, name: &str, root_path: &str) -> Result<i64, rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO import_destinations(name, root_path)
             VALUES (?1, ?2)
             ON CONFLICT(root_path) DO UPDATE SET name = excluded.name",
            params![name, root_path],
        )?;
        self.conn.query_row(
            "SELECT id FROM import_destinations WHERE root_path = ?1",
            params![root_path],
            |row| row.get(0),
        )
    }

    pub fn destination(&self, id: i64) -> Result<Option<ImportDestination>, rusqlite::Error> {
        self.conn
            .query_row(
                "SELECT id, name, root_path, folder_template, duplicate_policy, missing_date_policy
                 FROM import_destinations WHERE id = ?1",
                params![id],
                |row| {
                    Ok(ImportDestination {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        root_path: row.get(2)?,
                        folder_template: row.get(3)?,
                        duplicate_policy: row.get(4)?,
                        missing_date_policy: row.get(5)?,
                    })
                },
            )
            .optional()
    }

    pub fn update_destination_template(
        &self,
        id: i64,
        folder_template: &str,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE import_destinations SET folder_template = ?1 WHERE id = ?2",
            params![folder_template, id],
        )?;
        Ok(())
    }

    pub fn update_destination_policies(
        &self,
        id: i64,
        duplicate_policy: &str,
        missing_date_policy: &str,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE import_destinations
             SET duplicate_policy = ?1, missing_date_policy = ?2
             WHERE id = ?3",
            params![duplicate_policy, missing_date_policy, id],
        )?;
        Ok(())
    }

    pub fn remove_destination(&self, id: i64) -> Result<(), rusqlite::Error> {
        self.conn
            .execute("DELETE FROM import_destinations WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn add_source(
        &self,
        name: &str,
        root_path: &str,
        volume_id: Option<&str>,
    ) -> Result<i64, rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO sources(name, root_path, volume_id, availability)
             VALUES (?1, ?2, ?3, 'available')
             ON CONFLICT(root_path) DO UPDATE SET
                 name = excluded.name,
                 volume_id = COALESCE(excluded.volume_id, sources.volume_id),
                 availability = 'available'",
            params![name, root_path, volume_id],
        )?;
        self.conn.query_row(
            "SELECT id FROM sources WHERE root_path = ?1",
            params![root_path],
            |row| row.get(0),
        )
    }

    pub fn remove_source(&self, id: i64) -> Result<(), rusqlite::Error> {
        self.conn
            .execute("DELETE FROM sources WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn remove_appledouble_assets(&self, source_id: i64) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "DELETE FROM assets WHERE source_id = ?1 AND substr(file_name, 1, 2) = '._'",
            params![source_id],
        )?;
        Ok(())
    }

    pub fn source(&self, id: i64) -> Result<Option<Source>, rusqlite::Error> {
        self.conn
            .query_row(
                "SELECT id, name, root_path, volume_id, enabled, availability FROM sources WHERE id = ?1",
                params![id],
                |row| {
                    Ok(Source {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        root_path: row.get(2)?,
                        volume_id: row.get(3)?,
                        enabled: row.get::<_, i64>(4)? != 0,
                        availability: row.get(5)?,
                    })
                },
            )
            .optional()
    }

    pub fn set_source_availability(
        &self,
        id: i64,
        availability: &str,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE sources SET availability = ?1 WHERE id = ?2",
            params![availability, id],
        )?;
        Ok(())
    }

    pub fn set_source_volume_id(
        &self,
        id: i64,
        volume_id: Option<&str>,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE sources SET volume_id = COALESCE(?1, volume_id) WHERE id = ?2",
            params![volume_id, id],
        )?;
        Ok(())
    }

    pub fn update_source_location(
        &self,
        id: i64,
        root_path: &str,
        volume_id: Option<&str>,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE sources SET root_path = ?1, volume_id = ?2, availability = 'available'
             WHERE id = ?3",
            params![root_path, volume_id, id],
        )?;
        Ok(())
    }

    pub fn source_asset_samples(
        &self,
        source_id: i64,
    ) -> Result<Vec<(String, i64)>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT relative_path, file_size FROM assets
             WHERE source_id = ?1 AND substr(file_name, 1, 2) != '._'
             ORDER BY id LIMIT 64",
        )?;
        stmt.query_map(params![source_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    pub fn source_asset_index(
        &self,
        source_id: i64,
    ) -> Result<HashMap<String, (i64, i64, String)>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT relative_path, file_size, modified_at, availability
             FROM assets WHERE source_id = ?1",
        )?;
        let entries = stmt.query_map(params![source_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                (row.get(1)?, row.get(2)?, row.get(3)?),
            ))
        })?;
        entries.collect()
    }

    pub fn set_assets_availability(
        &self,
        source_id: i64,
        relative_paths: &[String],
        availability: &str,
    ) -> Result<(), rusqlite::Error> {
        if relative_paths.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut statement = tx.prepare_cached(
                "UPDATE assets SET availability = ?1
                 WHERE source_id = ?2 AND relative_path = ?3",
            )?;
            for relative_path in relative_paths {
                statement.execute(params![availability, source_id, relative_path])?;
            }
        }
        tx.commit()
    }

    pub fn mark_assets_missing_except(
        &self,
        source_id: i64,
        relative_paths: &[String],
    ) -> Result<(), rusqlite::Error> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS scan_seen_paths (
                 source_id INTEGER NOT NULL,
                 relative_path TEXT NOT NULL,
                 PRIMARY KEY(source_id, relative_path)
             );",
        )?;
        tx.execute(
            "DELETE FROM scan_seen_paths WHERE source_id = ?1",
            params![source_id],
        )?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT OR IGNORE INTO scan_seen_paths(source_id, relative_path)
                 VALUES (?1, ?2)",
            )?;
            for relative_path in relative_paths {
                insert.execute(params![source_id, relative_path])?;
            }
        }
        tx.execute(
            "UPDATE assets SET availability = 'missing'
             WHERE source_id = ?1 AND relative_path NOT IN (
                 SELECT relative_path FROM scan_seen_paths WHERE source_id = ?1
             )",
            params![source_id],
        )?;
        tx.execute(
            "DELETE FROM scan_seen_paths WHERE source_id = ?1",
            params![source_id],
        )?;
        tx.commit()
    }

    pub fn set_asset_processing(
        &self,
        source_id: i64,
        relative_path: &str,
        duration_ms: Option<i64>,
        thumbnail_cache_ref: Option<&str>,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE assets SET duration_ms = COALESCE(?1, duration_ms),
                              thumbnail_cache_ref = COALESCE(?2, thumbnail_cache_ref)
             WHERE source_id = ?3 AND relative_path = ?4",
            params![duration_ms, thumbnail_cache_ref, source_id, relative_path],
        )?;
        Ok(())
    }

    pub fn set_live_pair(
        &self,
        source_id: i64,
        image_relative: &str,
        video_relative: &str,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE assets SET live_video_relative = ?1
             WHERE source_id = ?2 AND relative_path = ?3",
            params![video_relative, source_id, image_relative],
        )?;
        self.conn.execute(
            "UPDATE assets SET live_photo_hidden = 1
             WHERE source_id = ?1 AND relative_path = ?2",
            params![source_id, video_relative],
        )?;
        Ok(())
    }

    pub fn count_assets(&self) -> Result<i64, rusqlite::Error> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM assets WHERE live_photo_hidden = 0",
            [],
            |row| row.get(0),
        )
    }

    pub fn asset(&self, id: i64) -> Result<Option<Asset>, rusqlite::Error> {
        self.conn
            .query_row(
                r#"SELECT id, source_id, relative_path, file_name, extension, media_type,
                          file_size, modified_at, capture_date, capture_date_source,
                          width, height, duration_ms, thumbnail_cache_ref,
                          live_video_relative, live_photo_hidden, availability
                   FROM assets WHERE id = ?1"#,
                params![id],
                asset_from_row,
            )
            .optional()
    }

    pub fn list_assets(&self, limit: i64, offset: i64) -> Result<Vec<Asset>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            r#"SELECT id, source_id, relative_path, file_name, extension, media_type,
                      file_size, modified_at, capture_date, capture_date_source,
                      width, height, duration_ms, thumbnail_cache_ref,
                      live_video_relative, live_photo_hidden, availability
               FROM assets
               WHERE live_photo_hidden = 0
               ORDER BY COALESCE(capture_date, '9999') ASC, file_name, id
               LIMIT ?1 OFFSET ?2"#,
        )?;
        let rows = stmt.query_map(params![limit, offset], asset_from_row)?;
        rows.collect()
    }

    #[cfg(test)]
    pub fn upsert_asset(
        &self,
        source_id: i64,
        relative_path: &str,
        file_name: &str,
        extension: &str,
        media_type: &str,
        file_size: i64,
        modified_at: i64,
        capture_date: Option<&str>,
        capture_date_source: Option<&str>,
        width: Option<i64>,
        height: Option<i64>,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            r#"INSERT INTO assets(
                   source_id, relative_path, file_name, extension, media_type,
                   file_size, modified_at, capture_date, capture_date_source,
                   width, height, availability
               ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'available')
               ON CONFLICT(source_id, relative_path) DO UPDATE SET
                   file_name=excluded.file_name,
                   extension=excluded.extension,
                   media_type=excluded.media_type,
                   file_size=excluded.file_size,
                   modified_at=excluded.modified_at,
                   capture_date=COALESCE(excluded.capture_date, assets.capture_date),
                   capture_date_source=COALESCE(excluded.capture_date_source, assets.capture_date_source),
                   width=excluded.width,
                   height=excluded.height,
                   availability='available'"#,
            params![
                source_id,
                relative_path,
                file_name,
                extension,
                media_type,
                file_size,
                modified_at,
                capture_date,
                capture_date_source,
                width,
                height
            ],
        )?;
        Ok(())
    }

    pub fn upsert_scanned_assets(
        &self,
        source_id: i64,
        assets: &[ScannedAsset],
    ) -> Result<(), rusqlite::Error> {
        if assets.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut statement = tx.prepare_cached(
                r#"INSERT INTO assets(
                       source_id, relative_path, file_name, extension, media_type,
                       file_size, modified_at, capture_date, capture_date_source,
                       width, height, duration_ms, thumbnail_cache_ref, availability
                   ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                   ON CONFLICT(source_id, relative_path) DO UPDATE SET
                       file_name=excluded.file_name,
                       extension=excluded.extension,
                       media_type=excluded.media_type,
                       file_size=excluded.file_size,
                       modified_at=excluded.modified_at,
                       capture_date=COALESCE(excluded.capture_date, assets.capture_date),
                       capture_date_source=COALESCE(excluded.capture_date_source, assets.capture_date_source),
                       width=excluded.width,
                       height=excluded.height,
                       duration_ms=COALESCE(excluded.duration_ms, assets.duration_ms),
                       thumbnail_cache_ref=COALESCE(excluded.thumbnail_cache_ref, assets.thumbnail_cache_ref),
                       availability=excluded.availability"#,
            )?;
            for asset in assets {
                statement.execute(params![
                    source_id,
                    asset.relative_path,
                    asset.file_name,
                    asset.extension,
                    asset.media_type,
                    asset.file_size,
                    asset.modified_at,
                    asset.capture_date,
                    asset.capture_date_source,
                    asset.width,
                    asset.height,
                    asset.duration_ms,
                    asset.thumbnail_cache_ref,
                    asset.availability,
                ])?;
            }
        }
        tx.commit()
    }
}

fn asset_from_row(row: &rusqlite::Row<'_>) -> Result<Asset, rusqlite::Error> {
    Ok(Asset {
        id: row.get(0)?,
        source_id: row.get(1)?,
        relative_path: row.get(2)?,
        file_name: row.get(3)?,
        extension: row.get(4)?,
        media_type: row.get(5)?,
        file_size: row.get(6)?,
        modified_at: row.get(7)?,
        capture_date: row.get(8)?,
        capture_date_source: row.get(9)?,
        width: row.get(10)?,
        height: row.get(11)?,
        duration_ms: row.get(12)?,
        thumbnail_cache_ref: row.get(13)?,
        live_video_relative: row.get(14)?,
        live_photo_hidden: row.get::<_, i64>(15)? != 0,
        availability: row.get(16)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_database() -> Database {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("chrona-test-{unique}.db"));
        Database::open(path).unwrap()
    }

    #[test]
    fn creates_sources_and_assets() {
        let db = temp_database();
        let id = db.add_source("Photos", "/tmp/photos", None).unwrap();
        db.upsert_asset(
            id,
            "2026/photo.jpg",
            "photo.jpg",
            "jpg",
            "image",
            123,
            100,
            Some("2026-01-01 12:00:00"),
            Some("exif"),
            Some(100),
            Some(100),
        )
        .unwrap();

        assert_eq!(db.list_sources().unwrap().len(), 1);
        assert_eq!(db.list_assets(100, 0).unwrap().len(), 1);
    }

    #[test]
    fn lists_assets_oldest_first_and_places_unknown_dates_last() {
        let db = temp_database();
        let source_id = db.add_source("Photos", "/tmp/photos", None).unwrap();
        db.upsert_asset(
            source_id,
            "new.jpg",
            "new.jpg",
            "jpg",
            "image",
            100,
            100,
            Some("2026-01-01 12:00:00"),
            Some("exif"),
            None,
            None,
        )
        .unwrap();
        db.upsert_asset(
            source_id,
            "old.jpg",
            "old.jpg",
            "jpg",
            "image",
            100,
            100,
            Some("2020-01-01 12:00:00"),
            Some("exif"),
            None,
            None,
        )
        .unwrap();
        db.upsert_asset(
            source_id,
            "unknown.jpg",
            "unknown.jpg",
            "jpg",
            "image",
            100,
            100,
            None,
            None,
            None,
            None,
        )
        .unwrap();

        let assets = db.list_assets(100, 0).unwrap();
        assert_eq!(assets[0].file_name, "old.jpg");
        assert_eq!(assets[1].file_name, "new.jpg");
        assert_eq!(assets[2].file_name, "unknown.jpg");
    }

    #[test]
    fn looks_up_one_asset_and_uses_the_visible_order_index() {
        let db = temp_database();
        let source_id = db.add_source("Photos", "/tmp/photos", None).unwrap();
        db.upsert_asset(
            source_id,
            "photo.jpg",
            "photo.jpg",
            "jpg",
            "image",
            123,
            100,
            Some("2026-01-01 12:00:00"),
            Some("exif"),
            None,
            None,
        )
        .unwrap();
        let asset_id = db.list_assets(1, 0).unwrap()[0].id;

        assert_eq!(db.asset(asset_id).unwrap().unwrap().file_name, "photo.jpg");

        let mut statement = db
            .conn
            .prepare(
                "EXPLAIN QUERY PLAN
                 SELECT id FROM assets WHERE live_photo_hidden = 0
                 ORDER BY COALESCE(capture_date, '9999') ASC, file_name, id
                 LIMIT 500 OFFSET 0",
            )
            .unwrap();
        let details = statement
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(
            details
                .iter()
                .any(|detail| detail.contains("idx_assets_visible_order"))
        );
    }

    #[test]
    fn migrates_legacy_tables_before_creating_current_indexes() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("chrona-legacy-{unique}.db"));
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE sources (
                    id INTEGER PRIMARY KEY,
                    name TEXT NOT NULL,
                    root_path TEXT NOT NULL UNIQUE,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    availability TEXT NOT NULL DEFAULT 'unknown'
                 );
                 CREATE TABLE assets (
                    id INTEGER PRIMARY KEY,
                    source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
                    relative_path TEXT NOT NULL,
                    file_name TEXT NOT NULL,
                    extension TEXT NOT NULL,
                    media_type TEXT NOT NULL,
                    file_size INTEGER NOT NULL,
                    modified_at INTEGER NOT NULL,
                    capture_date TEXT,
                    capture_date_source TEXT,
                    width INTEGER,
                    height INTEGER,
                    availability TEXT NOT NULL DEFAULT 'available',
                    UNIQUE(source_id, relative_path)
                 );
                 CREATE TABLE import_destinations (
                    id INTEGER PRIMARY KEY,
                    name TEXT NOT NULL,
                    root_path TEXT NOT NULL UNIQUE,
                    folder_template TEXT NOT NULL DEFAULT '{YYYY}/{MM}/{DD}'
                 );
                 INSERT INTO sources(id, name, root_path) VALUES (1, 'Photos', '/photos');
                 INSERT INTO assets(
                    id, source_id, relative_path, file_name, extension, media_type,
                    file_size, modified_at
                 ) VALUES (1, 1, 'photo.jpg', 'photo.jpg', 'jpg', 'image', 123, 100);
                 INSERT INTO import_destinations(id, name, root_path)
                    VALUES (1, 'Imports', '/imports');",
            )
            .unwrap();
        }

        let db = Database::open(path.clone()).unwrap();
        assert_eq!(db.source(1).unwrap().unwrap().volume_id, None);
        assert_eq!(db.asset(1).unwrap().unwrap().availability, "available");
        let destination = db.destination(1).unwrap().unwrap();
        assert_eq!(destination.duplicate_policy, "skip");
        assert_eq!(destination.missing_date_policy, "filesystem");
        let order_index_exists: bool = db
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master
                 WHERE type = 'index' AND name = 'idx_assets_visible_order')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(order_index_exists);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rebuilds_pairs_for_existing_indexed_assets_and_hides_video() {
        let db = temp_database();
        let id = db.add_source("Photos", "/tmp/photos", None).unwrap();
        for (path, name, extension, kind) in [
            ("2026/IMG_1234.HEIC", "IMG_1234.HEIC", "heic", "image"),
            ("2026/IMG_1234.MOV", "IMG_1234.MOV", "mov", "video"),
        ] {
            db.upsert_asset(
                id,
                path,
                name,
                extension,
                kind,
                123,
                100,
                Some("2026-01-01 12:00:00"),
                Some("exif"),
                None,
                None,
            )
            .unwrap();
        }

        assert_eq!(db.rebuild_live_pairs().unwrap(), 1);
        assert_eq!(db.count_assets().unwrap(), 1);
        let assets = db.list_assets(100, 0).unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(
            assets[0].live_video_relative.as_deref(),
            Some("2026/IMG_1234.MOV")
        );

        db.rebuild_live_pairs().unwrap();
        assert_eq!(db.count_assets().unwrap(), 1);
    }

    #[test]
    fn does_not_hide_ambiguous_matching_stills() {
        let db = temp_database();
        let id = db.add_source("Photos", "/tmp/photos", None).unwrap();
        for (path, name, extension, kind) in [
            ("IMG_1234.HEIC", "IMG_1234.HEIC", "heic", "image"),
            ("IMG_1234.JPG", "IMG_1234.JPG", "jpg", "image"),
            ("IMG_1234.MOV", "IMG_1234.MOV", "mov", "video"),
        ] {
            db.upsert_asset(
                id, path, name, extension, kind, 123, 100, None, None, None, None,
            )
            .unwrap();
        }

        assert_eq!(db.rebuild_live_pairs().unwrap(), 0);
        assert_eq!(db.count_assets().unwrap(), 3);
    }

    #[test]
    fn keeps_missing_assets_and_reconciles_only_unseen_paths() {
        let db = temp_database();
        let id = db.add_source("Photos", "/tmp/photos", None).unwrap();
        for (path, name) in [
            ("present.jpg", "present.jpg"),
            ("missing.jpg", "missing.jpg"),
        ] {
            db.upsert_asset(
                id, path, name, "jpg", "image", 123, 100, None, None, None, None,
            )
            .unwrap();
        }

        db.mark_assets_missing_except(id, &["present.jpg".to_string()])
            .unwrap();

        let assets = db.list_assets(100, 0).unwrap();
        assert_eq!(db.count_assets().unwrap(), 2);
        assert_eq!(
            assets
                .iter()
                .find(|asset| asset.file_name == "missing.jpg")
                .unwrap()
                .availability,
            "missing"
        );
        assert_eq!(
            assets
                .iter()
                .find(|asset| asset.file_name == "present.jpg")
                .unwrap()
                .availability,
            "available"
        );
    }

    #[test]
    fn updates_source_location_without_replacing_source_identity() {
        let db = temp_database();
        let id = db
            .add_source("Photos", "/old/volume/photos", Some("volume-old"))
            .unwrap();

        db.update_source_location(id, "/new/volume/photos", Some("volume-new"))
            .unwrap();

        let source = db.source(id).unwrap().unwrap();
        assert_eq!(source.id, id);
        assert_eq!(source.root_path, "/new/volume/photos");
        assert_eq!(source.volume_id.as_deref(), Some("volume-new"));
        assert_eq!(source.availability, "available");
    }
}
