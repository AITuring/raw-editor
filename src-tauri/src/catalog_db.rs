//! Local SQLite WAL catalog and non-destructive edit-history store (`ARCH.1`).
//!
//! Stores library asset metadata, EXIF index fields, thumbnail cache keys, and
//! Git-style branched edit revisions in SQLite WAL mode while maintaining full
//! bidirectional compatibility with `sidecar-v1` JSON documents.

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Manager;

const CATALOG_SCHEMA_VERSION: i32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogAssetRecord {
    pub path: String,
    pub folder: String,
    pub filename: String,
    pub is_raw: bool,
    pub rating: i32,
    pub color_label: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub iso: Option<u32>,
    pub captured_at: Option<String>,
    pub file_size: Option<u64>,
    pub mtime_unix: Option<i64>,
    pub thumbnail_hash: Option<String>,
    pub exif_json: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogQuery {
    pub folder: Option<String>,
    pub min_rating: Option<i32>,
    pub color_label: Option<String>,
    pub is_raw: Option<bool>,
    pub search_text: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditRevision {
    pub id: i64,
    pub asset_path: String,
    pub branch_name: String,
    pub label: Option<String>,
    pub adjustments_json: String,
    pub parent_id: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogStats {
    pub asset_count: u64,
    pub revision_count: u64,
    pub journal_mode: String,
    pub schema_version: i32,
}

pub struct CatalogDb {
    conn: Connection,
}

fn unix_now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl CatalogDb {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create catalog directory: {e}"))?;
        }
        let conn = Connection::open(path)
            .map_err(|e| format!("Failed to open SQLite catalog at {}: {e}", path.display()))?;
        let db = Self { conn };
        db.configure_and_migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("Failed to open in-memory SQLite catalog: {e}"))?;
        let db = Self { conn };
        db.configure_and_migrate()?;
        Ok(db)
    }

    fn configure_and_migrate(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = NORMAL;
                 PRAGMA foreign_keys = ON;
                 PRAGMA busy_timeout = 5000;",
            )
            .map_err(|e| format!("Failed to configure SQLite WAL pragmas: {e}"))?;

        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS assets (
                    path TEXT PRIMARY KEY,
                    folder TEXT NOT NULL,
                    filename TEXT NOT NULL,
                    is_raw INTEGER NOT NULL DEFAULT 0,
                    rating INTEGER NOT NULL DEFAULT 0,
                    color_label TEXT,
                    width INTEGER,
                    height INTEGER,
                    camera_make TEXT,
                    camera_model TEXT,
                    lens_model TEXT,
                    iso INTEGER,
                    captured_at TEXT,
                    file_size INTEGER,
                    mtime_unix INTEGER,
                    thumbnail_hash TEXT,
                    exif_json TEXT,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_assets_folder ON assets(folder);
                CREATE INDEX IF NOT EXISTS idx_assets_rating ON assets(rating);
                CREATE INDEX IF NOT EXISTS idx_assets_color_label ON assets(color_label);
                CREATE INDEX IF NOT EXISTS idx_assets_camera_model ON assets(camera_model);
                CREATE INDEX IF NOT EXISTS idx_assets_folder_rating_label
                    ON assets(folder, rating, color_label);

                CREATE TABLE IF NOT EXISTS edit_revisions (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    asset_path TEXT NOT NULL,
                    branch_name TEXT NOT NULL DEFAULT 'main',
                    label TEXT,
                    adjustments_json TEXT NOT NULL,
                    parent_id INTEGER,
                    created_at INTEGER NOT NULL,
                    FOREIGN KEY(asset_path) REFERENCES assets(path) ON DELETE CASCADE
                );
                CREATE INDEX IF NOT EXISTS idx_revisions_asset_branch
                    ON edit_revisions(asset_path, branch_name, id DESC);",
            )
            .map_err(|e| format!("Failed to migrate SQLite catalog schema: {e}"))?;

        self.conn
            .pragma_update(None, "user_version", CATALOG_SCHEMA_VERSION)
            .map_err(|e| format!("Failed to update SQLite catalog schema version: {e}"))?;
        Ok(())
    }

    pub fn upsert_asset(&self, record: &CatalogAssetRecord) -> Result<(), String> {
        let now = unix_now_seconds();
        self.conn
            .execute(
                "INSERT INTO assets (
                    path, folder, filename, is_raw, rating, color_label,
                    width, height, camera_make, camera_model, lens_model,
                    iso, captured_at, file_size, mtime_unix, thumbnail_hash,
                    exif_json, updated_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11,
                    ?12, ?13, ?14, ?15, ?16,
                    ?17, ?18
                )
                ON CONFLICT(path) DO UPDATE SET
                    folder = excluded.folder,
                    filename = excluded.filename,
                    is_raw = excluded.is_raw,
                    rating = excluded.rating,
                    color_label = excluded.color_label,
                    width = excluded.width,
                    height = excluded.height,
                    camera_make = excluded.camera_make,
                    camera_model = excluded.camera_model,
                    lens_model = excluded.lens_model,
                    iso = excluded.iso,
                    captured_at = excluded.captured_at,
                    file_size = excluded.file_size,
                    mtime_unix = excluded.mtime_unix,
                    thumbnail_hash = excluded.thumbnail_hash,
                    exif_json = excluded.exif_json,
                    updated_at = excluded.updated_at",
                params![
                    record.path,
                    record.folder,
                    record.filename,
                    i32::from(record.is_raw),
                    record.rating,
                    record.color_label,
                    record.width.map(i64::from),
                    record.height.map(i64::from),
                    record.camera_make,
                    record.camera_model,
                    record.lens_model,
                    record.iso.map(i64::from),
                    record.captured_at,
                    record.file_size.map(|v| v as i64),
                    record.mtime_unix,
                    record.thumbnail_hash,
                    record.exif_json,
                    now,
                ],
            )
            .map_err(|e| format!("Failed to upsert catalog asset: {e}"))?;
        Ok(())
    }

    pub fn upsert_assets_batch(&mut self, records: &[CatalogAssetRecord]) -> Result<(), String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("Failed to start catalog batch transaction: {e}"))?;
        let now = unix_now_seconds();
        {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT INTO assets (
                        path, folder, filename, is_raw, rating, color_label,
                        width, height, camera_make, camera_model, lens_model,
                        iso, captured_at, file_size, mtime_unix, thumbnail_hash,
                        exif_json, updated_at
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6,
                        ?7, ?8, ?9, ?10, ?11,
                        ?12, ?13, ?14, ?15, ?16,
                        ?17, ?18
                    )
                    ON CONFLICT(path) DO UPDATE SET
                        folder = excluded.folder,
                        filename = excluded.filename,
                        is_raw = excluded.is_raw,
                        rating = excluded.rating,
                        color_label = excluded.color_label,
                        width = excluded.width,
                        height = excluded.height,
                        camera_make = excluded.camera_make,
                        camera_model = excluded.camera_model,
                        lens_model = excluded.lens_model,
                        iso = excluded.iso,
                        captured_at = excluded.captured_at,
                        file_size = excluded.file_size,
                        mtime_unix = excluded.mtime_unix,
                        thumbnail_hash = excluded.thumbnail_hash,
                        exif_json = excluded.exif_json,
                        updated_at = excluded.updated_at",
                )
                .map_err(|e| format!("Failed to prepare batch upsert: {e}"))?;
            for record in records {
                stmt.execute(params![
                    record.path,
                    record.folder,
                    record.filename,
                    i32::from(record.is_raw),
                    record.rating,
                    record.color_label,
                    record.width.map(i64::from),
                    record.height.map(i64::from),
                    record.camera_make,
                    record.camera_model,
                    record.lens_model,
                    record.iso.map(i64::from),
                    record.captured_at,
                    record.file_size.map(|v| v as i64),
                    record.mtime_unix,
                    record.thumbnail_hash,
                    record.exif_json,
                    now,
                ])
                .map_err(|e| format!("Failed to batch upsert catalog asset: {e}"))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Failed to commit catalog batch transaction: {e}"))?;
        Ok(())
    }

    pub fn query_assets(&self, query: &CatalogQuery) -> Result<Vec<CatalogAssetRecord>, String> {
        let mut sql = String::from(
            "SELECT path, folder, filename, is_raw, rating, color_label,
                    width, height, camera_make, camera_model, lens_model,
                    iso, captured_at, file_size, mtime_unix, thumbnail_hash, exif_json
             FROM assets WHERE 1 = 1",
        );
        let mut bound: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(folder) = &query.folder {
            sql.push_str(" AND folder = ?");
            bound.push(rusqlite::types::Value::Text(folder.clone()));
        }
        if let Some(min_rating) = query.min_rating {
            sql.push_str(" AND rating >= ?");
            bound.push(rusqlite::types::Value::Integer(i64::from(min_rating)));
        }
        if let Some(color_label) = &query.color_label {
            sql.push_str(" AND color_label = ?");
            bound.push(rusqlite::types::Value::Text(color_label.clone()));
        }
        if let Some(is_raw) = query.is_raw {
            sql.push_str(" AND is_raw = ?");
            bound.push(rusqlite::types::Value::Integer(i64::from(is_raw)));
        }
        if let Some(search) = &query.search_text {
            let trimmed = search.trim();
            if !trimmed.is_empty() {
                let pattern = format!("%{trimmed}%");
                sql.push_str(
                    " AND (filename LIKE ? OR COALESCE(camera_model, '') LIKE ? OR COALESCE(lens_model, '') LIKE ?)",
                );
                bound.push(rusqlite::types::Value::Text(pattern.clone()));
                bound.push(rusqlite::types::Value::Text(pattern.clone()));
                bound.push(rusqlite::types::Value::Text(pattern));
            }
        }

        sql.push_str(" ORDER BY filename ASC");
        let limit = query.limit.unwrap_or(500).min(10_000) as i64;
        let offset = query.offset.unwrap_or(0) as i64;
        sql.push_str(" LIMIT ? OFFSET ?");
        bound.push(rusqlite::types::Value::Integer(limit));
        bound.push(rusqlite::types::Value::Integer(offset));

        let mut stmt = self
            .conn
            .prepare(&sql)
            .map_err(|e| format!("Failed to prepare catalog asset query: {e}"))?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(bound.iter()), |row| {
                Ok(CatalogAssetRecord {
                    path: row.get(0)?,
                    folder: row.get(1)?,
                    filename: row.get(2)?,
                    is_raw: row.get::<_, i32>(3)? != 0,
                    rating: row.get(4)?,
                    color_label: row.get(5)?,
                    width: row.get::<_, Option<i64>>(6)?.map(|v| v as u32),
                    height: row.get::<_, Option<i64>>(7)?.map(|v| v as u32),
                    camera_make: row.get(8)?,
                    camera_model: row.get(9)?,
                    lens_model: row.get(10)?,
                    iso: row.get::<_, Option<i64>>(11)?.map(|v| v as u32),
                    captured_at: row.get(12)?,
                    file_size: row.get::<_, Option<i64>>(13)?.map(|v| v as u64),
                    mtime_unix: row.get(14)?,
                    thumbnail_hash: row.get(15)?,
                    exif_json: row.get(16)?,
                })
            })
            .map_err(|e| format!("Failed to query catalog assets: {e}"))?;

        let mut results = Vec::new();
        for row in rows {
            results.push(row.map_err(|e| format!("Failed to read catalog asset row: {e}"))?);
        }
        Ok(results)
    }

    pub fn record_edit_revision(
        &self,
        asset_path: &str,
        branch_name: &str,
        label: Option<&str>,
        adjustments_json: &str,
    ) -> Result<i64, String> {
        let branch = if branch_name.trim().is_empty() {
            "main"
        } else {
            branch_name.trim()
        };

        // Ensure parent asset row exists so foreign key constraint is satisfied.
        let path_obj = Path::new(asset_path);
        let folder = path_obj
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let filename = path_obj
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_else(|| asset_path.to_string());
        let now = unix_now_seconds();
        self.conn
            .execute(
                "INSERT OR IGNORE INTO assets (path, folder, filename, is_raw, rating, updated_at)
                 VALUES (?1, ?2, ?3, 0, 0, ?4)",
                params![asset_path, folder, filename, now],
            )
            .map_err(|e| format!("Failed to ensure catalog asset row: {e}"))?;

        let parent_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM edit_revisions
                 WHERE asset_path = ?1 AND branch_name = ?2
                 ORDER BY id DESC LIMIT 1",
                params![asset_path, branch],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| format!("Failed to read parent edit revision: {e}"))?;

        self.conn
            .execute(
                "INSERT INTO edit_revisions (asset_path, branch_name, label, adjustments_json, parent_id, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![asset_path, branch, label, adjustments_json, parent_id, now],
            )
            .map_err(|e| format!("Failed to insert edit revision: {e}"))?;

        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_edit_revisions(
        &self,
        asset_path: &str,
        branch_name: Option<&str>,
        limit: usize,
    ) -> Result<Vec<EditRevision>, String> {
        let clamped_limit = limit.clamp(1, 500) as i64;
        let mut results = Vec::new();
        if let Some(branch) = branch_name {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, asset_path, branch_name, label, adjustments_json, parent_id, created_at
                     FROM edit_revisions
                     WHERE asset_path = ?1 AND branch_name = ?2
                     ORDER BY id DESC LIMIT ?3",
                )
                .map_err(|e| format!("Failed to prepare revision list query: {e}"))?;
            let rows = stmt
                .query_map(params![asset_path, branch, clamped_limit], map_revision_row)
                .map_err(|e| format!("Failed to query revisions: {e}"))?;
            for row in rows {
                results.push(row.map_err(|e| format!("Failed to read revision row: {e}"))?);
            }
        } else {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, asset_path, branch_name, label, adjustments_json, parent_id, created_at
                     FROM edit_revisions
                     WHERE asset_path = ?1
                     ORDER BY id DESC LIMIT ?2",
                )
                .map_err(|e| format!("Failed to prepare revision list query: {e}"))?;
            let rows = stmt
                .query_map(params![asset_path, clamped_limit], map_revision_row)
                .map_err(|e| format!("Failed to query revisions: {e}"))?;
            for row in rows {
                results.push(row.map_err(|e| format!("Failed to read revision row: {e}"))?);
            }
        }
        Ok(results)
    }

    pub fn latest_edit_revision(
        &self,
        asset_path: &str,
        branch_name: &str,
    ) -> Result<Option<EditRevision>, String> {
        self.conn
            .query_row(
                "SELECT id, asset_path, branch_name, label, adjustments_json, parent_id, created_at
                 FROM edit_revisions
                 WHERE asset_path = ?1 AND branch_name = ?2
                 ORDER BY id DESC LIMIT 1",
                params![asset_path, branch_name],
                map_revision_row,
            )
            .optional()
            .map_err(|e| format!("Failed to read latest edit revision: {e}"))
    }

    pub fn sync_from_sidecar_json(
        &self,
        asset_path: &str,
        sidecar_json: &str,
    ) -> Result<i64, String> {
        self.record_edit_revision(asset_path, "main", Some("sidecar-sync"), sidecar_json)
    }

    pub fn export_latest_sidecar_json(
        &self,
        asset_path: &str,
        branch_name: &str,
    ) -> Result<Option<String>, String> {
        Ok(self
            .latest_edit_revision(asset_path, branch_name)?
            .map(|rev| rev.adjustments_json))
    }

    pub fn stats(&self) -> Result<CatalogStats, String> {
        let asset_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM assets", [], |row| row.get(0))
            .map_err(|e| format!("Failed to count catalog assets: {e}"))?;
        let revision_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM edit_revisions", [], |row| row.get(0))
            .map_err(|e| format!("Failed to count catalog revisions: {e}"))?;
        let journal_mode: String = self
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .map_err(|e| format!("Failed to inspect SQLite journal mode: {e}"))?;
        let schema_version: i32 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| format!("Failed to inspect SQLite schema version: {e}"))?;

        Ok(CatalogStats {
            asset_count: asset_count.max(0) as u64,
            revision_count: revision_count.max(0) as u64,
            journal_mode,
            schema_version,
        })
    }
}

fn map_revision_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EditRevision> {
    Ok(EditRevision {
        id: row.get(0)?,
        asset_path: row.get(1)?,
        branch_name: row.get(2)?,
        label: row.get(3)?,
        adjustments_json: row.get(4)?,
        parent_id: row.get(5)?,
        created_at: row.get(6)?,
    })
}

pub(crate) fn default_catalog_path(app_handle: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app_data_dir for catalog: {e}"))?;
    Ok(dir.join("catalog.sqlite3"))
}

#[tauri::command]
pub fn catalog_query_assets(
    app_handle: tauri::AppHandle,
    query: CatalogQuery,
) -> Result<Vec<CatalogAssetRecord>, String> {
    let db = CatalogDb::open(&default_catalog_path(&app_handle)?)?;
    db.query_assets(&query)
}

#[tauri::command]
pub fn catalog_record_revision(
    app_handle: tauri::AppHandle,
    asset_path: String,
    branch_name: Option<String>,
    label: Option<String>,
    adjustments_json: String,
) -> Result<i64, String> {
    let db = CatalogDb::open(&default_catalog_path(&app_handle)?)?;
    db.record_edit_revision(
        &asset_path,
        branch_name.as_deref().unwrap_or("main"),
        label.as_deref(),
        &adjustments_json,
    )
}

#[tauri::command]
pub fn catalog_list_revisions(
    app_handle: tauri::AppHandle,
    asset_path: String,
    branch_name: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<EditRevision>, String> {
    let db = CatalogDb::open(&default_catalog_path(&app_handle)?)?;
    db.list_edit_revisions(&asset_path, branch_name.as_deref(), limit.unwrap_or(50))
}

#[tauri::command]
pub fn catalog_stats(app_handle: tauri::AppHandle) -> Result<CatalogStats, String> {
    let db = CatalogDb::open(&default_catalog_path(&app_handle)?)?;
    db.stats()
}

#[cfg(test)]
mod catalog_db_tests {
    use super::*;

    #[test]
    fn disk_catalog_enables_wal_and_indexes_assets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("catalog.sqlite3");
        let db = CatalogDb::open(&db_path).expect("open catalog");

        let stats = db.stats().expect("stats");
        assert_eq!(stats.journal_mode.to_lowercase(), "wal");
        assert_eq!(stats.schema_version, CATALOG_SCHEMA_VERSION);

        for idx in 0..200 {
            let record = CatalogAssetRecord {
                path: format!("/photos/set1/DSC_{idx:04}.ARW"),
                folder: "/photos/set1".to_string(),
                filename: format!("DSC_{idx:04}.ARW"),
                is_raw: true,
                rating: idx % 6,
                color_label: if idx % 4 == 0 {
                    Some("red".to_string())
                } else {
                    None
                },
                width: Some(9504),
                height: Some(6336),
                camera_make: Some("SONY".to_string()),
                camera_model: Some("ILCE-7RM5".to_string()),
                lens_model: Some("FE 35mm F1.4 GM".to_string()),
                iso: Some(100),
                captured_at: Some("2026-12-08T10:00:00Z".to_string()),
                file_size: Some(65_000_000),
                mtime_unix: Some(1_765_188_000),
                thumbnail_hash: None,
                exif_json: None,
            };
            db.upsert_asset(&record).expect("upsert asset");
        }

        let five_star_red = db
            .query_assets(&CatalogQuery {
                folder: Some("/photos/set1".to_string()),
                min_rating: Some(4),
                color_label: Some("red".to_string()),
                is_raw: Some(true),
                search_text: Some("35mm".to_string()),
                limit: Some(100),
                offset: Some(0),
            })
            .expect("query");
        assert!(!five_star_red.is_empty());
        assert!(
            five_star_red
                .iter()
                .all(|a| a.rating >= 4 && a.color_label.as_deref() == Some("red"))
        );
    }

    #[test]
    fn branched_edit_revisions_and_sidecar_round_trip() {
        let db = CatalogDb::open_in_memory().expect("in-memory catalog");
        let asset = "/photos/set1/DSC_0001.ARW";
        let r1 = db
            .sync_from_sidecar_json(asset, r#"{"exposure":0.5,"highlights":-30}"#)
            .expect("rev1");
        let r2 = db
            .record_edit_revision(
                asset,
                "main",
                Some("Warm look"),
                r#"{"exposure":0.7,"temperature":6200}"#,
            )
            .expect("rev2");
        let r_bw = db
            .record_edit_revision(
                asset,
                "bw-alt",
                Some("High contrast B&W"),
                r#"{"saturation":-100,"contrast":35}"#,
            )
            .expect("rev bw");

        assert!(r2 > r1);
        assert!(r_bw > r2);

        let main_revs = db
            .list_edit_revisions(asset, Some("main"), 10)
            .expect("list main");
        assert_eq!(main_revs.len(), 2);
        assert_eq!(main_revs[0].parent_id, Some(r1));
        assert_eq!(
            db.export_latest_sidecar_json(asset, "bw-alt")
                .expect("export bw")
                .as_deref(),
            Some(r#"{"saturation":-100,"contrast":35}"#)
        );
    }

    #[test]
    fn ten_thousand_photo_wal_catalog_startup_filter_and_recovery() {
        use std::time::Instant;

        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("catalog.sqlite3");
        let mut db = CatalogDb::open(&db_path).expect("open catalog");

        let cameras = [
            ("SONY", "ILCE-7RM5", "FE 35mm F1.4 GM", 9504, 6336),
            ("SONY", "ILCE-7M4", "FE 50mm F1.2 GM", 7008, 4672),
            (
                "NIKON",
                "NIKON Z 7_2",
                "NIKKOR Z 24-70mm f/2.8 S",
                8256,
                5504,
            ),
            ("NIKON", "NIKON Z 6", "NIKKOR Z 85mm f/1.8 S", 6048, 4024),
        ];
        let labels = [
            Some("red"),
            Some("yellow"),
            Some("green"),
            Some("blue"),
            None,
        ];
        let records: Vec<CatalogAssetRecord> = (0..10_000usize)
            .map(|idx| {
                let (make, model, lens, w, h) = cameras[idx % cameras.len()];
                let folder = format!("/photos/shoot_{:02}", idx / 500);
                let is_raw = idx % 5 != 0;
                let ext = if is_raw { "ARW" } else { "JPG" };
                let filename = format!("DSC_{idx:05}.{ext}");
                CatalogAssetRecord {
                    path: format!("{folder}/{filename}"),
                    folder,
                    filename,
                    is_raw,
                    rating: (idx % 6) as i32,
                    color_label: labels[(idx / 5) % labels.len()].map(str::to_string),
                    width: Some(w),
                    height: Some(h),
                    camera_make: Some(make.to_string()),
                    camera_model: Some(model.to_string()),
                    lens_model: Some(lens.to_string()),
                    iso: Some([100, 400, 1600, 3200, 6400][idx % 5]),
                    captured_at: Some(format!("2026-12-{:02}T10:00:00Z", 1 + (idx % 28))),
                    file_size: Some(if is_raw { 62_000_000 } else { 8_500_000 }),
                    mtime_unix: Some(1_765_188_000 + idx as i64),
                    thumbnail_hash: Some(format!("thumb_{idx:05}")),
                    exif_json: None,
                }
            })
            .collect();

        let t_insert = Instant::now();
        db.upsert_assets_batch(&records).expect("batch insert 10k");
        let insert_ms = t_insert.elapsed().as_secs_f64() * 1000.0;

        let target_asset = &records[4242].path;
        let rev_id = db
            .record_edit_revision(
                target_asset,
                "main",
                Some("Crash durability check"),
                r#"{"processVersion":26,"exposure":0.6,"temperature":5800}"#,
            )
            .expect("record edit revision");
        drop(db);

        // Cold reopen + startup page load + multi-condition filter must each stay <= 100 ms.
        let t_open = Instant::now();
        let reopened = CatalogDb::open(&db_path).expect("reopen catalog");
        let stats = reopened.stats().expect("stats");
        let startup_page = reopened
            .query_assets(&CatalogQuery {
                folder: Some("/photos/shoot_08".to_string()),
                limit: Some(200),
                offset: Some(0),
                ..Default::default()
            })
            .expect("startup query");
        let startup_ms = t_open.elapsed().as_secs_f64() * 1000.0;

        let t_filter = Instant::now();
        let filtered = reopened
            .query_assets(&CatalogQuery {
                folder: Some("/photos/shoot_08".to_string()),
                min_rating: Some(4),
                color_label: Some("red".to_string()),
                is_raw: Some(true),
                search_text: Some("ILCE-7RM5".to_string()),
                limit: Some(200),
                offset: Some(0),
            })
            .expect("multi-condition filter");
        let filter_ms = t_filter.elapsed().as_secs_f64() * 1000.0;

        let t_global = Instant::now();
        let global_five_star = reopened
            .query_assets(&CatalogQuery {
                min_rating: Some(5),
                is_raw: Some(true),
                limit: Some(200),
                offset: Some(0),
                ..Default::default()
            })
            .expect("global 5-star raw query");
        let global_ms = t_global.elapsed().as_secs_f64() * 1000.0;

        eprintln!(
            "ARCH.1 10k WAL benchmark: insert={insert_ms:.2}ms startup+load={startup_ms:.2}ms multi_filter={filter_ms:.2}ms global_filter={global_ms:.2}ms"
        );
        assert_eq!(stats.asset_count, 10_000);
        assert_eq!(stats.revision_count, 1);
        assert_eq!(stats.journal_mode.to_lowercase(), "wal");
        assert_eq!(startup_page.len(), 200);
        assert!(!filtered.is_empty());
        assert_eq!(global_five_star.len(), 200);
        assert!(
            startup_ms <= 100.0,
            "10k startup+load took {startup_ms:.2}ms > 100ms"
        );
        assert!(
            filter_ms <= 100.0,
            "10k multi-filter took {filter_ms:.2}ms > 100ms"
        );
        assert!(
            global_ms <= 100.0,
            "10k global-filter took {global_ms:.2}ms > 100ms"
        );

        let revs = reopened
            .list_edit_revisions(target_asset, Some("main"), 5)
            .expect("list revisions after reopen");
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0].id, rev_id);
    }
}
