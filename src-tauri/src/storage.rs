use rusqlite::{Connection, Result};
use std::path::Path;

const CURRENT_SCHEMA_VERSION: i64 = 1;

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
        tx.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
        tx.commit()?;
    }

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
            "job-1",
            "https://example.com/model.gguf",
            "/models/model.gguf",
            "DOWNLOADING",
            42.5,
            425,
            Some(1000),
            None,
        )
        .expect("download should persist");
        let rows = list_downloads(&path).expect("download rows should load");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "job-1");
        assert_eq!(rows[0].3, "DOWNLOADING");
        assert_eq!(rows[0].4, 42.5);
        recover_interrupted_downloads(&path).expect("interrupted jobs should recover");
        let rows = list_downloads(&path).expect("recovered rows should load");
        assert_eq!(rows[0].3, "INTERRUPTED");
        assert!(rows[0].7.as_deref().unwrap_or_default().contains("بسته"));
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

pub fn save_download(
    path: &Path,
    id: &str,
    url: &str,
    destination: &str,
    status: &str,
    progress: f64,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    error: Option<&str>,
) -> Result<()> {
    let conn = Connection::open(path)?;
    conn.execute(
        "INSERT INTO downloads (id, model_id, url, destination, status, progress, downloaded_bytes, total_bytes, error, updated_at)
         VALUES (?1, '', ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP)
         ON CONFLICT(id) DO UPDATE SET
           url=excluded.url, destination=excluded.destination, status=excluded.status,
           progress=excluded.progress, downloaded_bytes=excluded.downloaded_bytes,
           total_bytes=excluded.total_bytes, error=excluded.error, updated_at=CURRENT_TIMESTAMP",
        rusqlite::params![id, url, destination, status, progress, downloaded_bytes as i64, total_bytes.map(|v| v as i64), error],
    )?;
    Ok(())
}

pub fn list_downloads(
    path: &Path,
) -> Result<
    Vec<(
        String,
        String,
        String,
        String,
        f64,
        u64,
        Option<u64>,
        Option<String>,
    )>,
> {
    let conn = Connection::open(path)?;
    let mut statement = conn.prepare(
        "SELECT id, url, destination, status, progress, downloaded_bytes, total_bytes, error
         FROM downloads ORDER BY updated_at DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get::<_, i64>(5)? as u64,
            row.get::<_, Option<i64>>(6)?.map(|v| v as u64),
            row.get(7)?,
        ))
    })?;
    rows.collect()
}

pub fn recover_interrupted_downloads(path: &Path) -> Result<()> {
    let conn = Connection::open(path)?;
    conn.execute(
        "UPDATE downloads SET status='INTERRUPTED', error='برنامه پیش از پایان دانلود بسته شده است.', updated_at=CURRENT_TIMESTAMP
         WHERE status IN ('QUEUED', 'DOWNLOADING', 'PAUSED')",
        [],
    )?;
    Ok(())
}
