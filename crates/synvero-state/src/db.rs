use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use synvero_core::{BaselineEntry, ConflictKind, ConflictRecord, RunRecord, RunStatus, SyncMode};
use thiserror::Error;

/// Durable per-file record of every action performed during a sync run, enabling exact
/// run-scoped Undo bound to resolved endpoint identity, content hash, and prior baseline (P1-08, R01-R03, N01, N02, N07, N13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunManifestEntry {
    pub id: i64,
    pub run_id: String,
    pub job_id: String,
    pub side: String,
    pub action: String,
    pub relative_path: String,
    pub rename_from: Option<String>,
    pub archive_path: Option<String>,
    pub archive_size: Option<u64>,
    pub archive_hash: Option<String>,
    pub new_size: Option<u64>,
    pub new_modified_ms: Option<i64>,
    pub new_hash: Option<String>,
    pub undone: bool,
    pub source_root: String,
    pub target_root: String,
    pub source_marker_id: Option<String>,
    pub target_marker_id: Option<String>,
    pub prior_baseline_size: Option<u64>,
    pub prior_baseline_modified_ms: Option<i64>,
    pub prior_baseline_hash: Option<String>,
}

/// Independent archive integrity record persisted outside `run_manifest` so the version browser
/// can verify archived copies even for older runs (W06).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedVersionRecord {
    pub job_id: String,
    pub target_root: String,
    pub archive_rel_path: String,
    pub original_rel_path: String,
    pub size: u64,
    pub hash: String,
    pub created_at_ms: i64,
}

/// Persisted endpoint, sync mode, and comparison method binding for baseline trust (V07, W17, W20).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobBindingState {
    pub resolved_source_root: String,
    pub resolved_target_root: String,
    pub last_mode: String,
    pub last_compare_method: String,
}

#[derive(Debug, Error)]
pub enum DbError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

fn ensure_column(conn: &Connection, table: &str, col: &str, ddl: &str) -> Result<(), DbError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .any(|name| name == col);
    if !exists {
        conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {col} {ddl}"), [])?;
    }
    Ok(())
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

            CREATE TABLE IF NOT EXISTS job_endpoint_state (
                job_id TEXT PRIMARY KEY,
                resolved_source_root TEXT NOT NULL,
                resolved_target_root TEXT NOT NULL,
                last_mode TEXT NOT NULL DEFAULT '',
                last_compare_method TEXT NOT NULL DEFAULT ''
            );

            CREATE TABLE IF NOT EXISTS archived_versions (
                job_id TEXT NOT NULL,
                target_root TEXT NOT NULL,
                archive_rel_path TEXT NOT NULL,
                original_rel_path TEXT NOT NULL,
                size INTEGER NOT NULL,
                hash TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                PRIMARY KEY (job_id, target_root, archive_rel_path)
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
                message TEXT,
                parent_run_id TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_run_history_job_started
                ON run_history (job_id, started_at_ms DESC);

            CREATE TABLE IF NOT EXISTS run_manifest (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id TEXT NOT NULL,
                job_id TEXT NOT NULL,
                side TEXT NOT NULL,
                action TEXT NOT NULL,
                relative_path TEXT NOT NULL,
                rename_from TEXT,
                archive_path TEXT,
                archive_size INTEGER,
                archive_hash TEXT,
                new_size INTEGER,
                new_modified_ms INTEGER,
                new_hash TEXT,
                undone INTEGER NOT NULL DEFAULT 0,
                source_root TEXT NOT NULL DEFAULT '',
                target_root TEXT NOT NULL DEFAULT '',
                source_marker_id TEXT,
                target_marker_id TEXT,
                prior_baseline_size INTEGER,
                prior_baseline_modified_ms INTEGER,
                prior_baseline_hash TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_run_manifest_run
                ON run_manifest (run_id);

            CREATE TABLE IF NOT EXISTS conflicts (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL,
                job_name TEXT NOT NULL,
                relative_path TEXT NOT NULL,
                kind TEXT NOT NULL,
                source_size INTEGER,
                source_modified_ms INTEGER,
                target_size INTEGER,
                target_modified_ms INTEGER,
                source_hash TEXT,
                target_hash TEXT,
                detected_at_ms INTEGER NOT NULL,
                UNIQUE (job_id, relative_path)
            );
            "#,
        )?;
        // P1-06: Checked additive column migrations for existing databases (errors propagate).
        ensure_column(&conn, "run_history", "parent_run_id", "TEXT")?;
        ensure_column(&conn, "run_manifest", "archive_size", "INTEGER")?;
        ensure_column(&conn, "run_manifest", "archive_hash", "TEXT")?;
        ensure_column(&conn, "run_manifest", "new_hash", "TEXT")?;
        ensure_column(
            &conn,
            "run_manifest",
            "undone",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        ensure_column(
            &conn,
            "run_manifest",
            "source_root",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        ensure_column(
            &conn,
            "run_manifest",
            "target_root",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        ensure_column(&conn, "run_manifest", "source_marker_id", "TEXT")?;
        ensure_column(&conn, "run_manifest", "target_marker_id", "TEXT")?;
        ensure_column(&conn, "run_manifest", "prior_baseline_size", "INTEGER")?;
        ensure_column(
            &conn,
            "run_manifest",
            "prior_baseline_modified_ms",
            "INTEGER",
        )?;
        ensure_column(&conn, "run_manifest", "prior_baseline_hash", "TEXT")?;
        ensure_column(&conn, "conflicts", "source_hash", "TEXT")?;
        ensure_column(&conn, "conflicts", "target_hash", "TEXT")?;
        ensure_column(
            &conn,
            "job_endpoint_state",
            "last_mode",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        ensure_column(
            &conn,
            "job_endpoint_state",
            "last_compare_method",
            "TEXT NOT NULL DEFAULT ''",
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
        conn.execute("DELETE FROM conflicts WHERE job_id = ?1", [job_id])?;
        Ok(())
    }

    pub fn upsert_conflict(&self, conflict: &ConflictRecord) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO conflicts (
                id, job_id, job_name, relative_path, kind,
                source_size, source_modified_ms, target_size, target_modified_ms,
                source_hash, target_hash, detected_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(job_id, relative_path) DO UPDATE SET
               job_name = excluded.job_name,
               kind = excluded.kind,
               source_size = excluded.source_size,
               source_modified_ms = excluded.source_modified_ms,
               target_size = excluded.target_size,
               target_modified_ms = excluded.target_modified_ms,
               source_hash = excluded.source_hash,
               target_hash = excluded.target_hash,
               detected_at_ms = excluded.detected_at_ms",
            params![
                conflict.id,
                conflict.job_id,
                conflict.job_name,
                conflict.relative_path,
                conflict_kind_to_str(conflict.kind),
                conflict.source_size.map(|v| v as i64),
                conflict.source_modified_ms,
                conflict.target_size.map(|v| v as i64),
                conflict.target_modified_ms,
                conflict.source_hash,
                conflict.target_hash,
                conflict.detected_at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn list_conflicts(&self, job_id: Option<&str>) -> Result<Vec<ConflictRecord>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut out = Vec::new();
        if let Some(jid) = job_id {
            let mut stmt = conn.prepare(
                "SELECT id, job_id, job_name, relative_path, kind,
                        source_size, source_modified_ms, target_size, target_modified_ms,
                        source_hash, target_hash, detected_at_ms
                 FROM conflicts WHERE job_id = ?1 ORDER BY detected_at_ms DESC",
            )?;
            let rows = stmt.query_map([jid], map_conflict_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, job_id, job_name, relative_path, kind,
                        source_size, source_modified_ms, target_size, target_modified_ms,
                        source_hash, target_hash, detected_at_ms
                 FROM conflicts ORDER BY detected_at_ms DESC",
            )?;
            let rows = stmt.query_map([], map_conflict_row)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn get_conflict(&self, conflict_id: &str) -> Result<Option<ConflictRecord>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, job_id, job_name, relative_path, kind,
                    source_size, source_modified_ms, target_size, target_modified_ms,
                    source_hash, target_hash, detected_at_ms
             FROM conflicts WHERE id = ?1",
        )?;
        stmt.query_row([conflict_id], map_conflict_row)
            .optional()
            .map_err(DbError::from)
    }

    pub fn delete_conflict(&self, conflict_id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM conflicts WHERE id = ?1", [conflict_id])?;
        Ok(())
    }

    pub fn count_conflicts_for_job(&self, job_id: &str) -> Result<u32, DbError> {
        let conn = self.conn.lock().unwrap();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM conflicts WHERE job_id = ?1",
            [job_id],
            |row| row.get(0),
        )?;
        Ok(count as u32)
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

    /// P1-04: Updates an already-recorded run (e.g. after multi-target fan-out aggregates results).
    pub fn update_run_record(&self, record: &RunRecord) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE run_history
             SET finished_at_ms = ?2,
                 status = ?3,
                 files_copied = ?4,
                 files_updated = ?5,
                 files_deleted = ?6,
                 bytes_transferred = ?7,
                 error_count = ?8,
                 message = ?9
             WHERE id = ?1",
            params![
                record.id,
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

    pub fn record_sub_run(
        &self,
        record: &RunRecord,
        parent_run_id: &str,
    ) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO run_history (
                id, job_id, job_name, mode, started_at_ms, finished_at_ms, status,
                files_copied, files_updated, files_deleted, bytes_transferred, error_count, message, parent_run_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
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
                parent_run_id,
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
                 FROM run_history WHERE job_id = ?1 AND parent_run_id IS NULL ORDER BY started_at_ms DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![jid, limit as i64], map_run_row)?;
            for row in rows {
                records.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, job_id, job_name, mode, started_at_ms, finished_at_ms, status,
                        files_copied, files_updated, files_deleted, bytes_transferred, error_count, message
                 FROM run_history WHERE parent_run_id IS NULL ORDER BY started_at_ms DESC LIMIT ?1",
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
             FROM run_history WHERE job_id = ?1 AND parent_run_id IS NULL ORDER BY started_at_ms DESC LIMIT 1",
        )?;
        stmt.query_row([job_id], map_run_row)
            .optional()
            .map_err(DbError::from)
    }

    pub fn get_job_endpoint_state(
        &self,
        job_id: &str,
    ) -> Result<Option<(String, String)>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT resolved_source_root, resolved_target_root FROM job_endpoint_state WHERE job_id = ?1",
        )?;
        stmt.query_row([job_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
            .map_err(DbError::from)
    }

    pub fn set_job_endpoint_state(
        &self,
        job_id: &str,
        resolved_source_root: &str,
        resolved_target_root: &str,
    ) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO job_endpoint_state (job_id, resolved_source_root, resolved_target_root)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(job_id) DO UPDATE SET
               resolved_source_root = excluded.resolved_source_root,
               resolved_target_root = excluded.resolved_target_root",
            params![job_id, resolved_source_root, resolved_target_root],
        )?;
        Ok(())
    }

    pub fn get_job_binding_state(&self, job_id: &str) -> Result<Option<JobBindingState>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT resolved_source_root, resolved_target_root, last_mode, last_compare_method
             FROM job_endpoint_state WHERE job_id = ?1",
        )?;
        stmt.query_row([job_id], |row| {
            Ok(JobBindingState {
                resolved_source_root: row.get(0)?,
                resolved_target_root: row.get(1)?,
                last_mode: row.get(2)?,
                last_compare_method: row.get(3)?,
            })
        })
        .optional()
        .map_err(DbError::from)
    }

    pub fn set_job_binding_state(
        &self,
        job_id: &str,
        state: &JobBindingState,
    ) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO job_endpoint_state
                (job_id, resolved_source_root, resolved_target_root, last_mode, last_compare_method)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(job_id) DO UPDATE SET
               resolved_source_root = excluded.resolved_source_root,
               resolved_target_root = excluded.resolved_target_root,
               last_mode = excluded.last_mode,
               last_compare_method = excluded.last_compare_method",
            params![
                job_id,
                state.resolved_source_root,
                state.resolved_target_root,
                state.last_mode,
                state.last_compare_method,
            ],
        )?;
        Ok(())
    }

    pub fn record_archived_version(&self, rec: &ArchivedVersionRecord) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO archived_versions
                (job_id, target_root, archive_rel_path, original_rel_path, size, hash, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(job_id, target_root, archive_rel_path) DO UPDATE SET
               original_rel_path = excluded.original_rel_path,
               size = excluded.size,
               hash = excluded.hash,
               created_at_ms = excluded.created_at_ms",
            params![
                rec.job_id,
                rec.target_root,
                rec.archive_rel_path,
                rec.original_rel_path,
                rec.size as i64,
                rec.hash,
                rec.created_at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn get_archived_version(
        &self,
        job_id: &str,
        target_root: &str,
        archive_rel_path: &str,
    ) -> Result<Option<ArchivedVersionRecord>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT job_id, target_root, archive_rel_path, original_rel_path, size, hash, created_at_ms
             FROM archived_versions
             WHERE job_id = ?1 AND target_root = ?2 AND archive_rel_path = ?3",
        )?;
        stmt.query_row(params![job_id, target_root, archive_rel_path], |row| {
            Ok(ArchivedVersionRecord {
                job_id: row.get(0)?,
                target_root: row.get(1)?,
                archive_rel_path: row.get(2)?,
                original_rel_path: row.get(3)?,
                size: row.get::<_, i64>(4)? as u64,
                hash: row.get(5)?,
                created_at_ms: row.get(6)?,
            })
        })
        .optional()
        .map_err(DbError::from)
    }

    /// Atomically marks a manifest entry undone and rolls its SQLite baseline back in one transaction (P1-06).
    pub fn complete_manifest_undo_entry(
        &self,
        entry_id: i64,
        job_id: &str,
        rel_path: &str,
        delete_extra_baseline_path: Option<&str>,
        prior_baseline: Option<&BaselineEntry>,
    ) -> Result<(), DbError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE run_manifest SET undone = 1 WHERE id = ?1",
            params![entry_id],
        )?;
        if let Some(extra_path) = delete_extra_baseline_path {
            tx.execute(
                "DELETE FROM baseline_entries WHERE job_id = ?1 AND relative_path = ?2",
                params![job_id, extra_path],
            )?;
        }
        if let Some(bl) = prior_baseline {
            tx.execute(
                "INSERT INTO baseline_entries (job_id, relative_path, size, modified_ms, hash, synced_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(job_id, relative_path) DO UPDATE SET
                   size = excluded.size,
                   modified_ms = excluded.modified_ms,
                   hash = excluded.hash,
                   synced_at_ms = excluded.synced_at_ms",
                params![
                    job_id,
                    rel_path,
                    bl.size as i64,
                    bl.modified_ms,
                    bl.hash,
                    bl.synced_at_ms,
                ],
            )?;
        } else {
            tx.execute(
                "DELETE FROM baseline_entries WHERE job_id = ?1 AND relative_path = ?2",
                params![job_id, rel_path],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn insert_run_manifest_entry(&self, entry: &RunManifestEntry) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO run_manifest
                (run_id, job_id, side, action, relative_path, rename_from, archive_path, archive_size, archive_hash,
                 new_size, new_modified_ms, new_hash, undone, source_root, target_root, source_marker_id, target_marker_id,
                 prior_baseline_size, prior_baseline_modified_ms, prior_baseline_hash)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
            "#,
            params![
                entry.run_id,
                entry.job_id,
                entry.side,
                entry.action,
                entry.relative_path,
                entry.rename_from,
                entry.archive_path,
                entry.archive_size.map(|v| v as i64),
                entry.archive_hash,
                entry.new_size.map(|v| v as i64),
                entry.new_modified_ms,
                entry.new_hash,
                if entry.undone { 1i64 } else { 0i64 },
                entry.source_root,
                entry.target_root,
                entry.source_marker_id,
                entry.target_marker_id,
                entry.prior_baseline_size.map(|v| v as i64),
                entry.prior_baseline_modified_ms,
                entry.prior_baseline_hash,
            ],
        )?;
        Ok(())
    }

    pub fn list_run_manifest(&self, run_id: &str) -> Result<Vec<RunManifestEntry>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, run_id, job_id, side, action, relative_path, rename_from, archive_path, archive_size, archive_hash,
                   new_size, new_modified_ms, new_hash, undone, source_root, target_root, source_marker_id, target_marker_id,
                   prior_baseline_size, prior_baseline_modified_ms, prior_baseline_hash
            FROM run_manifest
            WHERE run_id = ?1
            ORDER BY id DESC
            "#,
        )?;
        let rows = stmt.query_map(params![run_id], map_manifest_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Returns manifest entries for `run_id` AND all child extra-target sub-runs (N07).
    pub fn list_run_manifest_with_sub_runs(
        &self,
        run_id: &str,
    ) -> Result<Vec<RunManifestEntry>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, run_id, job_id, side, action, relative_path, rename_from, archive_path, archive_size, archive_hash,
                   new_size, new_modified_ms, new_hash, undone, source_root, target_root, source_marker_id, target_marker_id,
                   prior_baseline_size, prior_baseline_modified_ms, prior_baseline_hash
            FROM run_manifest
            WHERE run_id = ?1 OR run_id IN (SELECT id FROM run_history WHERE parent_run_id = ?1)
            ORDER BY id DESC
            "#,
        )?;
        let rows = stmt.query_map(params![run_id], map_manifest_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn mark_manifest_entry_undone(&self, entry_id: i64) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE run_manifest SET undone = 1 WHERE id = ?1",
            params![entry_id],
        )?;
        Ok(())
    }

    pub fn delete_run_manifest(&self, run_id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM run_manifest WHERE run_id = ?1 OR run_id IN (SELECT id FROM run_history WHERE parent_run_id = ?1)",
            params![run_id],
        )?;
        Ok(())
    }
}

fn map_manifest_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunManifestEntry> {
    Ok(RunManifestEntry {
        id: row.get(0)?,
        run_id: row.get(1)?,
        job_id: row.get(2)?,
        side: row.get(3)?,
        action: row.get(4)?,
        relative_path: row.get(5)?,
        rename_from: row.get(6)?,
        archive_path: row.get(7)?,
        archive_size: row.get::<_, Option<i64>>(8)?.map(|v| v as u64),
        archive_hash: row.get(9)?,
        new_size: row.get::<_, Option<i64>>(10)?.map(|v| v as u64),
        new_modified_ms: row.get(11)?,
        new_hash: row.get(12)?,
        undone: row.get::<_, i64>(13)? != 0,
        source_root: row.get(14)?,
        target_root: row.get(15)?,
        source_marker_id: row.get(16)?,
        target_marker_id: row.get(17)?,
        prior_baseline_size: row.get::<_, Option<i64>>(18)?.map(|v| v as u64),
        prior_baseline_modified_ms: row.get(19)?,
        prior_baseline_hash: row.get(20)?,
    })
}

fn map_conflict_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ConflictRecord> {
    let kind_str: String = row.get(4)?;
    Ok(ConflictRecord {
        id: row.get(0)?,
        job_id: row.get(1)?,
        job_name: row.get(2)?,
        relative_path: row.get(3)?,
        kind: str_to_conflict_kind(&kind_str),
        source_size: row.get::<_, Option<i64>>(5)?.map(|v| v as u64),
        source_modified_ms: row.get(6)?,
        target_size: row.get::<_, Option<i64>>(7)?.map(|v| v as u64),
        target_modified_ms: row.get(8)?,
        source_hash: row.get(9)?,
        target_hash: row.get(10)?,
        detected_at_ms: row.get(11)?,
    })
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

fn conflict_kind_to_str(kind: ConflictKind) -> &'static str {
    match kind {
        ConflictKind::BothModified => "both_modified",
        ConflictKind::BothCreatedDifferent => "both_created_different",
        ConflictKind::ModifiedOnSourceDeletedOnTarget => "modified_on_source_deleted_on_target",
        ConflictKind::DeletedOnSourceModifiedOnTarget => "deleted_on_source_modified_on_target",
    }
}

fn str_to_conflict_kind(s: &str) -> ConflictKind {
    match s {
        "both_created_different" => ConflictKind::BothCreatedDifferent,
        "modified_on_source_deleted_on_target" => ConflictKind::ModifiedOnSourceDeletedOnTarget,
        "deleted_on_source_modified_on_target" => ConflictKind::DeletedOnSourceModifiedOnTarget,
        _ => ConflictKind::BothModified,
    }
}

fn mode_to_str(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::Update => "update",
        SyncMode::Mirror => "mirror",
        SyncMode::AddOnly => "add_only",
        SyncMode::Restore => "restore",
        SyncMode::TwoWay => "two_way",
        SyncMode::Custom => "custom",
    }
}

fn str_to_mode(s: &str) -> SyncMode {
    match s {
        "mirror" => SyncMode::Mirror,
        "add_only" => SyncMode::AddOnly,
        "restore" => SyncMode::Restore,
        "two_way" => SyncMode::TwoWay,
        "custom" => SyncMode::Custom,
        _ => SyncMode::Update,
    }
}

fn status_to_str(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Succeeded => "succeeded",
        RunStatus::PartialFailure => "partial_failure",
        RunStatus::Cancelled => "cancelled",
        RunStatus::BlockedBySafety => "blocked_by_safety",
        RunStatus::TargetUnavailable => "target_unavailable",
        RunStatus::Failed => "failed",
    }
}

fn str_to_status(s: &str) -> RunStatus {
    match s {
        "succeeded" => RunStatus::Succeeded,
        "partial_failure" => RunStatus::PartialFailure,
        "cancelled" => RunStatus::Cancelled,
        "blocked_by_safety" => RunStatus::BlockedBySafety,
        "target_unavailable" => RunStatus::TargetUnavailable,
        _ => RunStatus::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_baseline_conflicts_and_run_history() {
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

        db.upsert_conflict(&ConflictRecord {
            id: "c-1".into(),
            job_id: "job-1".into(),
            job_name: "Docs".into(),
            relative_path: "a.txt".into(),
            kind: ConflictKind::BothModified,
            source_size: Some(42),
            source_modified_ms: Some(1500),
            target_size: Some(50),
            target_modified_ms: Some(1800),
            source_hash: None,
            target_hash: None,
            detected_at_ms: 2000,
        })
        .unwrap();
        assert_eq!(db.count_conflicts_for_job("job-1").unwrap(), 1);
        assert_eq!(db.list_conflicts(Some("job-1")).unwrap().len(), 1);
        db.delete_conflict("c-1").unwrap();
        assert_eq!(db.count_conflicts_for_job("job-1").unwrap(), 0);

        let run = RunRecord {
            id: "run-1".into(),
            job_id: "job-1".into(),
            job_name: "Docs".into(),
            mode: SyncMode::TwoWay,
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
