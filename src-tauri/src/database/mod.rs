use crate::domain::{Asset, Source};
use rusqlite::{params, Connection, OptionalExtension};
use std::sync::Mutex;

pub struct DatabaseState(pub Mutex<Database>);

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
                UNIQUE(source_id, relative_path)
            );
            CREATE INDEX IF NOT EXISTS idx_assets_capture ON assets(capture_date DESC);
            CREATE INDEX IF NOT EXISTS idx_assets_source ON assets(source_id);
            "#,
        )?;
        Self::migrate_asset_columns(&conn)?;
        Ok(Self { conn })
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
        Ok(())
    }

    pub fn list_sources(&self) -> Result<Vec<Source>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, root_path, enabled, availability FROM sources ORDER BY name",
        )?;
        stmt.query_map([], |row| {
            Ok(Source {
                id: row.get(0)?,
                name: row.get(1)?,
                root_path: row.get(2)?,
                enabled: row.get::<_, i64>(3)? != 0,
                availability: row.get(4)?,
            })
        })?
        .collect()
    }

    pub fn add_source(&self, name: &str, root_path: &str) -> Result<i64, rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO sources(name, root_path) VALUES (?1, ?2)
             ON CONFLICT(root_path) DO UPDATE SET name = excluded.name",
            params![name, root_path],
        )?;
        self.conn.query_row(
            "SELECT id FROM sources WHERE root_path = ?1",
            params![root_path],
            |row| row.get(0),
        )
    }

    pub fn remove_source(&self, id: i64) -> Result<(), rusqlite::Error> {
        self.conn.execute("DELETE FROM sources WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn source(&self, id: i64) -> Result<Option<Source>, rusqlite::Error> {
        self.conn
            .query_row(
                "SELECT id, name, root_path, enabled, availability FROM sources WHERE id = ?1",
                params![id],
                |row| {
                    Ok(Source {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        root_path: row.get(2)?,
                        enabled: row.get::<_, i64>(3)? != 0,
                        availability: row.get(4)?,
                    })
                },
            )
            .optional()
    }

    pub fn set_source_availability(&self, id: i64, availability: &str) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE sources SET availability = ?1 WHERE id = ?2",
            params![availability, id],
        )?;
        Ok(())
    }

    pub fn needs_indexing(
        &self,
        source_id: i64,
        relative_path: &str,
        file_size: i64,
        modified_at: i64,
    ) -> Result<bool, rusqlite::Error> {
        let existing = self.conn.query_row(
            "SELECT file_size, modified_at FROM assets
             WHERE source_id = ?1 AND relative_path = ?2",
            params![source_id, relative_path],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        );
        match existing {
            Ok((size, modified)) => Ok(size != file_size || modified != modified_at),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(true),
            Err(error) => Err(error),
        }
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

    pub fn count_assets(&self) -> Result<i64, rusqlite::Error> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM assets WHERE availability != 'missing'",
            [],
            |row| row.get(0),
        )
    }

    pub fn list_assets(&self, limit: i64, offset: i64) -> Result<Vec<Asset>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            r#"SELECT id, source_id, relative_path, file_name, extension, media_type,
                      file_size, modified_at, capture_date, capture_date_source,
                      width, height, duration_ms, thumbnail_cache_ref, availability
               FROM assets
               WHERE availability != 'missing'
               ORDER BY COALESCE(capture_date, '0000') DESC, file_name
               LIMIT ?1 OFFSET ?2"#,
        )?;
        let rows = stmt.query_map(params![limit, offset], |row| {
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
                availability: row.get(14)?,
            })
        })?;
        rows.collect()
    }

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
        let id = db.add_source("Photos", "/tmp/photos").unwrap();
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
}
