use rusqlite::{Connection, Result};
use std::path::Path;
use std::time::Duration;

const CURRENT_SCHEMA_VERSION: i64 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct DownloadRecord {
    pub id: String,
    pub url: String,
    pub destination: String,
    pub status: String,
    pub progress: f64,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub expected_sha256: Option<String>,
    pub error: Option<String>,
}

pub fn initialize(path: &Path) -> Result<()> {
    let mut conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;

    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version > CURRENT_SCHEMA_VERSION {
        return Err(rusqlite::Error::InvalidQuery);
    }

    if version < 1 {
        let tx = conn.transaction()?;
        tx.execute_batch(
            "PRAGMA foreign_keys=ON;
         PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS settings(
           key TEXT PRIMARY KEY,
           value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS hardware_profiles(
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           payload_json TEXT NOT NULL,
           created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS models(
           id TEXT PRIMARY KEY,
           name TEXT NOT NULL,
           provider TEXT NOT NULL,
           task TEXT,
           metadata_json TEXT,
           created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS model_variants(
           id TEXT NOT NULL,
           model_id TEXT NOT NULL,
           format TEXT NOT NULL,
           quantization TEXT,
           file_size INTEGER NOT NULL DEFAULT 0,
           estimated_ram INTEGER,
           estimated_vram INTEGER,
           PRIMARY KEY(id, model_id),
           FOREIGN KEY(model_id) REFERENCES models(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS installed_models(
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           model_id TEXT NOT NULL,
           variant_id TEXT,
           path TEXT NOT NULL UNIQUE,
           status TEXT NOT NULL,
           last_used_at TEXT,
           created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS downloads(
           id TEXT PRIMARY KEY,
           model_id TEXT NOT NULL,
           url TEXT NOT NULL,
           destination TEXT NOT NULL,
           status TEXT NOT NULL,
           progress REAL NOT NULL DEFAULT 0,
           downloaded_bytes INTEGER NOT NULL DEFAULT 0,
           total_bytes INTEGER,
           error TEXT,
           updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS chat_sessions(
           id TEXT PRIMARY KEY,
           model_id TEXT,
           title TEXT NOT NULL,
           created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
           updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS chat_messages(
           id TEXT PRIMARY KEY,
           session_id TEXT NOT NULL,
           role TEXT NOT NULL,
           content TEXT NOT NULL,
           created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
           FOREIGN KEY(session_id) REFERENCES chat_sessions(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS model_benchmarks(
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           model_id TEXT NOT NULL,
           tokens_per_second REAL,
           prompt_tokens_per_second REAL,
           load_ms INTEGER,
           peak_ram INTEGER,
           peak_vram INTEGER,
           created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );",
        )?;
        tx.pragma_update(None, "user_version", 1_i64)?;
        tx.commit()?;
    }

    let current_version: i64 =
        conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current_version < 2 {
        let tx = conn.transaction()?;
        tx.execute(
            "ALTER TABLE downloads ADD COLUMN expected_sha256 TEXT",
            [],
        )?;
        tx.pragma_update(None, "user_version", 2_i64)?;
        tx.commit()?;
    }

    Ok(())
}

pub fn save_download(path: &Path, download: &DownloadRecord) -> Result<()> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute(
        "INSERT INTO downloads (id, model_id, url, destination, status, progress, downloaded_bytes, total_bytes, expected_sha256, error, updated_at)
         VALUES (?1, '', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, CURRENT_TIMESTAMP)
         ON CONFLICT(id) DO UPDATE SET
           url=excluded.url, destination=excluded.destination, status=excluded.status,
           progress=excluded.progress, downloaded_bytes=excluded.downloaded_bytes,
           total_bytes=excluded.total_bytes, expected_sha256=excluded.expected_sha256,
           error=excluded.error, updated_at=CURRENT_TIMESTAMP",
        rusqlite::params![
            download.id,
            download.url,
            download.destination,
            download.status,
            download.progress,
            download.downloaded_bytes as i64,
            download.total_bytes.map(|value| value as i64),
            download.expected_sha256,
            download.error
        ],
    )?;
    Ok(())
}

pub fn list_downloads(path: &Path) -> Result<Vec<DownloadRecord>> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let mut statement = conn.prepare(
        "SELECT id, url, destination, status, progress, downloaded_bytes, total_bytes, expected_sha256, error
         FROM downloads ORDER BY updated_at DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(DownloadRecord {
            id: row.get(0)?,
            url: row.get(1)?,
            destination: row.get(2)?,
            status: row.get(3)?,
            progress: row.get(4)?,
            downloaded_bytes: row.get::<_, i64>(5)? as u64,
            total_bytes: row.get::<_, Option<i64>>(6)?.map(|value| value as u64),
            expected_sha256: row.get(7)?,
            error: row.get(8)?,
        })
    })?;
    rows.collect()
}

pub fn recover_interrupted_downloads(path: &Path) -> Result<()> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute(
        "UPDATE downloads SET status='INTERRUPTED', error='برنامه پیش از پایان دانلود بسته شده است.', updated_at=CURRENT_TIMESTAMP
         WHERE status IN ('QUEUED', 'DOWNLOADING', 'PAUSED')",
        [],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_database(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "localai-studio-{name}-{}.sqlite",
            std::process::id()
        ))
    }

    #[test]
    fn initializes_and_reopens_current_schema() {
        let path = test_database("migration");
        let _ = std::fs::remove_file(&path);

        initialize(&path).expect("first initialization should succeed");
        initialize(&path).expect("reopening current schema should be idempotent");

        let conn = Connection::open(&path).expect("database should open");
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("schema version should be readable");
        assert_eq!(version, CURRENT_SCHEMA_VERSION);

        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn persists_download_jobs_and_marks_interrupted_jobs() {
        let path = test_database("download-persistence");
        let _ = std::fs::remove_file(&path);
        initialize(&path).expect("database should initialize");
        save_download(
            &path,
            &DownloadRecord {
                id: "job-1".into(),
                url: "https://example.com/model.gguf".into(),
                destination: "/models/model.gguf".into(),
                status: "DOWNLOADING".into(),
                progress: 42.5,
                downloaded_bytes: 425,
                total_bytes: Some(1000),
                expected_sha256: Some("a".repeat(64)),
                error: None,
            },
        )
        .expect("download should persist");
        let rows = list_downloads(&path).expect("download rows should load");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "job-1");
        assert_eq!(rows[0].status, "DOWNLOADING");
        assert_eq!(rows[0].progress, 42.5);
        let expected_checksum = "a".repeat(64);
        assert_eq!(rows[0].expected_sha256.as_deref(), Some(expected_checksum.as_str()));
        recover_interrupted_downloads(&path).expect("interrupted jobs should recover");
        let rows = list_downloads(&path).expect("recovered rows should load");
        assert_eq!(rows[0].status, "INTERRUPTED");
        assert!(rows[0]
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("بسته"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn migrates_version_one_downloads_with_checksum_column() {
        let path = test_database("migration-v1-downloads");
        let _ = std::fs::remove_file(&path);
        let conn = Connection::open(&path).expect("v1 database should open");
        conn.execute_batch(
            "CREATE TABLE downloads(id TEXT PRIMARY KEY);
             PRAGMA user_version=1;",
        )
        .expect("v1 schema should be created");
        drop(conn);

        initialize(&path).expect("v1 schema should migrate");
        let conn = Connection::open(&path).expect("migrated database should open");
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("schema version should be readable");
        let has_checksum: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('downloads') WHERE name='expected_sha256'",
                [],
                |row| row.get(0),
            )
            .expect("checksum column should exist");
        assert_eq!(version, 2);
        assert_eq!(has_checksum, 1);
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rejects_newer_schema_versions() {
        let path = test_database("future-schema");
        let _ = std::fs::remove_file(&path);

        let conn = Connection::open(&path).expect("database should open");
        conn.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION + 1)
            .expect("future schema version should be writable");
        drop(conn);

        assert!(initialize(&path).is_err());
        let _ = std::fs::remove_file(path);
    }
}
