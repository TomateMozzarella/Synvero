use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use synvero_core::{BaselineEntry, RunRecord, RunStatus, SyncMode};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

pub struct StateDb {
    conn: Mutex<Connection>,
}

impl StateDb {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let conn = Connection::open(path)?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.init()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS baseline_entries (
                job_id TEXT NOT NULL,
                relative_path TEXT NOT NULL,
                size INTEGER NOT NULL,
                modified_ms INTEGER NOT NULL,
                hash TEXT,
                synced_at_ms INTEGER NOT NULL,
                PRIMARY KEY (job_id, relative_path)
            );

            CREATE TABLE IF NOT EXISTS run_history (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL,
                job_name TEXT NOT NULL,
                mode TEXT NOT NULL,
                started_at_ms INTEGER NOT NULL,
                finished_at_ms INTEGER NOT NULL,
                status TEXT NOT NULL,
                files_copied INTEGER NOT NULL,
                files_updated INTEGER NOT NULL,
                files_deleted INTEGER NOT NULL,
                bytes_transferred INTEGER NOT NULL,
                error_count INTEGER NOT NULL,
                message TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_run_history_job_started
                ON run_history (job_id, started_at_ms DESC);
            "#,
        )?;
        Ok(())
    }

    pub fn load_baseline(&self, job_id: &str) -> Result<BTreeMap<String, BaselineEntry>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT relative_path, size, modified_ms, hash, synced_at_ms
             FROM baseline_entries WHERE job_id = ?1",
        )?;
        let rows = stmt.query_map([job_id], |row| {
            let rel_path: String = row.get(0)?;
            Ok(BaselineEntry {
                relative_path: rel_path,
                size: row.get::<_, i64>(1)? as u64,
                modified_ms: row.get(2)?,
                hash: row.get(3)?,
                synced_at_ms: row.get(4)?,
            })
        })?;

        let mut map = BTreeMap::new();
        for item in rows {
            let entry = item?;
            map.insert(entry.relative_path.clone(), entry);
        }
        Ok(map)
    }

    pub fn upsert_baseline_entry(
        &self,
        job_id: &str,
        entry: &BaselineEntry,
    ) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO baseline_entries (job_id, relative_path, size, modified_ms, hash, synced_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(job_id, relative_path) DO UPDATE SET
               size = excluded.size,
               modified_ms = excluded.modified_ms,
               hash = excluded.hash,
               synced_at_ms = excluded.synced_at_ms",
            params![
                job_id,
                entry.relative_path,
                entry.size as i64,
                entry.modified_ms,
                entry.hash,
                entry.synced_at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn delete_baseline_entry(&self, job_id: &str, relative_path: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM baseline_entries WHERE job_id = ?1 AND relative_path = ?2",
            params![job_id, relative_path],
        )?;
        Ok(())
    }

    pub fn clear_job_baseline(&self, job_id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM baseline_entries WHERE job_id = ?1", [job_id])?;
        Ok(())
    }

    pub fn record_run(&self, record: &RunRecord) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO run_history (
                id, job_id, job_name, mode, started_at_ms, finished_at_ms, status,
                files_copied, files_updated, files_deleted, bytes_transferred, error_count, message
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                record.id,
                record.job_id,
                record.job_name,
                mode_to_str(record.mode),
                record.started_at_ms,
                record.finished_at_ms,
                status_to_str(record.status),
                record.files_copied,
                record.files_updated,
                record.files_deleted,
                record.bytes_transferred as i64,
                record.error_count,
                record.message,
            ],
        )?;
        Ok(())
    }

    pub fn list_runs(&self, job_id: Option<&str>, limit: usize) -> Result<Vec<RunRecord>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut records = Vec::new();
        if let Some(jid) = job_id {
            let mut stmt = conn.prepare(
                "SELECT id, job_id, job_name, mode, started_at_ms, finished_at_ms, status,
                        files_copied, files_updated, files_deleted, bytes_transferred, error_count, message
                 FROM run_history WHERE job_id = ?1 ORDER BY started_at_ms DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![jid, limit as i64], map_run_row)?;
            for row in rows {
                records.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, job_id, job_name, mode, started_at_ms, finished_at_ms, status,
                        files_copied, files_updated, files_deleted, bytes_transferred, error_count, message
                 FROM run_history ORDER BY started_at_ms DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit as i64], map_run_row)?;
            for row in rows {
                records.push(row?);
            }
        }
        Ok(records)
    }

    pub fn last_run_for_job(&self, job_id: &str) -> Result<Option<RunRecord>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, job_id, job_name, mode, started_at_ms, finished_at_ms, status,
                    files_copied, files_updated, files_deleted, bytes_transferred, error_count, message
             FROM run_history WHERE job_id = ?1 ORDER BY started_at_ms DESC LIMIT 1",
        )?;
        stmt.query_row([job_id], map_run_row).optional().map_err(DbError::from)
    }
}

fn map_run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunRecord> {
    let mode_str: String = row.get(3)?;
    let status_str: String = row.get(6)?;
    Ok(RunRecord {
        id: row.get(0)?,
        job_id: row.get(1)?,
        job_name: row.get(2)?,
        mode: str_to_mode(&mode_str),
        started_at_ms: row.get(4)?,
        finished_at_ms: row.get(5)?,
        status: str_to_status(&status_str),
        files_copied: row.get(7)?,
        files_updated: row.get(8)?,
        files_deleted: row.get(9)?,
        bytes_transferred: row.get::<_, i64>(10)? as u64,
        error_count: row.get(11)?,
        message: row.get(12)?,
    })
}

fn mode_to_str(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::Update => "update",
        SyncMode::Mirror => "mirror",
        SyncMode::AddOnly => "add_only",
        SyncMode::Restore => "restore",
    }
}

fn str_to_mode(s: &str) -> SyncMode {
    match s {
        "mirror" => SyncMode::Mirror,
        "add_only" => SyncMode::AddOnly,
        "restore" => SyncMode::Restore,
        _ => SyncMode::Update,
    }
}

fn status_to_str(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Succeeded => "succeeded",
        RunStatus::PartialFailure => "partial_failure",
        RunStatus::BlockedBySafety => "blocked_by_safety",
        RunStatus::TargetUnavailable => "target_unavailable",
        RunStatus::Failed => "failed",
    }
}

fn str_to_status(s: &str) -> RunStatus {
    match s {
        "succeeded" => RunStatus::Succeeded,
        "partial_failure" => RunStatus::PartialFailure,
        "blocked_by_safety" => RunStatus::BlockedBySafety,
        "target_unavailable" => RunStatus::TargetUnavailable,
        _ => RunStatus::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_baseline_and_run_history() {
        let db = StateDb::open_in_memory().unwrap();
        db.upsert_baseline_entry(
            "job-1",
            &BaselineEntry {
                relative_path: "a.txt".into(),
                size: 42,
                modified_ms: 1000,
                hash: Some("abc".into()),
                synced_at_ms: 2000,
            },
        )
        .unwrap();

        let loaded = db.load_baseline("job-1").unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded["a.txt"].size, 42);

        let run = RunRecord {
            id: "run-1".into(),
            job_id: "job-1".into(),
            job_name: "Docs".into(),
            mode: SyncMode::Update,
            started_at_ms: 1000,
            finished_at_ms: 1500,
            status: RunStatus::Succeeded,
            files_copied: 1,
            files_updated: 0,
            files_deleted: 0,
            bytes_transferred: 42,
            error_count: 0,
            message: None,
        };
        db.record_run(&run).unwrap();
        assert_eq!(db.last_run_for_job("job-1").unwrap().unwrap().id, "run-1");
        assert_eq!(db.list_runs(None, 10).unwrap().len(), 1);
    }
}
