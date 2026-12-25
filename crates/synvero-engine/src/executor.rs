use chrono::Utc;
use synvero_core::{
    build_plan, ActionKind, BaselineEntry, CompareMethod, ExecutionResult, FilterError, JobConfig,
    PathFilter, ProbeStatus, RunErrorItem, RunRecord, RunStatus, SafetyCheck, SyncPlan,
};
use synvero_state::{ConfigError, DbError, PathsError, StateDb};
use synvero_storage::{Endpoint, StorageError};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("paths error: {0}")]
    Paths(#[from] PathsError),
    #[error("config error: {0}")]
    Config(#[from] ConfigError),
    #[error("database error: {0}")]
    Database(#[from] DbError),
    #[error("storage error: {0}")]
    Storage(#[from] StorageError),
    #[error("filter error: {0}")]
    Filter(#[from] FilterError),
    #[error("job not found: {0}")]
    JobNotFound(String),
    #[error("endpoint unavailable ({side}): {reason}")]
    EndpointUnavailable { side: &'static str, reason: String },
    #[error("endpoint identity mismatch ({side}): expected '{expected}', found {actual:?}")]
    IdentityMismatch {
        side: &'static str,
        expected: String,
        actual: Option<String>,
    },
    #[error("sync blocked by deletion safety guard: {}", .0.reasons.join(" "))]
    BlockedBySafety(SafetyCheck),
}

fn ensure_ready(side: &'static str, status: ProbeStatus) -> Result<(), EngineError> {
    match status {
        ProbeStatus::Ready { .. } => Ok(()),
        ProbeStatus::TargetUnavailable { reason } => {
            Err(EngineError::EndpointUnavailable { side, reason })
        }
        ProbeStatus::TargetIdentityMismatch { expected, actual } => {
            Err(EngineError::IdentityMismatch {
                side,
                expected,
                actual,
            })
        }
    }
}

pub fn plan_with_endpoints(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
) -> Result<SyncPlan, EngineError> {
    let source_probe = source_ep.probe(
        job.source.expected_marker_id.as_deref(),
        job.source.require_marker,
    );
    ensure_ready("source", source_probe)?;

    let target_probe = target_ep.probe(
        job.target.expected_marker_id.as_deref(),
        job.target.require_marker,
    );
    ensure_ready("target", target_probe)?;

    let filter = PathFilter::from_config(&job.filters)?;
    let compute_hash = job.compare_method == CompareMethod::ContentHash;

    let source_entries = source_ep.scan(&filter, compute_hash)?;
    let target_entries = target_ep.scan(&filter, compute_hash)?;
    let baseline = db.load_baseline(&job.id)?;

    Ok(build_plan(job, &source_entries, &target_entries, &baseline))
}

pub fn execute_with_endpoints(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
    allow_guarded_deletions: bool,
) -> Result<ExecutionResult, EngineError> {
    let started_at_ms = Utc::now().timestamp_millis();
    let run_id = Uuid::new_v4().to_string();

    let plan = match plan_with_endpoints(job, source_ep, target_ep, db) {
        Ok(p) => p,
        Err(err @ EngineError::EndpointUnavailable { .. })
        | Err(err @ EngineError::IdentityMismatch { .. }) => {
            let record = RunRecord {
                id: run_id,
                job_id: job.id.clone(),
                job_name: job.name.clone(),
                mode: job.mode,
                started_at_ms,
                finished_at_ms: Utc::now().timestamp_millis(),
                status: RunStatus::TargetUnavailable,
                files_copied: 0,
                files_updated: 0,
                files_deleted: 0,
                bytes_transferred: 0,
                error_count: 1,
                message: Some(err.to_string()),
            };
            let _ = db.record_run(&record);
            return Err(err);
        }
        Err(err) => return Err(err),
    };

    if plan.safety.blocked && !allow_guarded_deletions {
        let record = RunRecord {
            id: run_id,
            job_id: job.id.clone(),
            job_name: job.name.clone(),
            mode: job.mode,
            started_at_ms,
            finished_at_ms: Utc::now().timestamp_millis(),
            status: RunStatus::BlockedBySafety,
            files_copied: 0,
            files_updated: 0,
            files_deleted: 0,
            bytes_transferred: 0,
            error_count: 0,
            message: Some(plan.safety.reasons.join(" ")),
        };
        let _ = db.record_run(&record);
        return Err(EngineError::BlockedBySafety(plan.safety));
    }

    let mut files_copied = 0u32;
    let mut files_updated = 0u32;
    let mut files_deleted = 0u32;
    let mut bytes_transferred = 0u64;
    let mut errors = Vec::new();

    for item in &plan.items {
        let now_ms = Utc::now().timestamp_millis();
        match item.action {
            ActionKind::CopyToTarget | ActionKind::UpdateTarget => {
                match copy_between(source_ep, target_ep, &item.relative_path) {
                    Ok((bytes, modified_ms)) => {
                        bytes_transferred += bytes;
                        if item.action == ActionKind::CopyToTarget {
                            files_copied += 1;
                        } else {
                            files_updated += 1;
                        }
                        let _ = db.upsert_baseline_entry(
                            &job.id,
                            &BaselineEntry {
                                relative_path: item.relative_path.clone(),
                                size: bytes,
                                modified_ms,
                                hash: None,
                                synced_at_ms: now_ms,
                            },
                        );
                    }
                    Err(err) => {
                        errors.push(RunErrorItem {
                            relative_path: item.relative_path.clone(),
                            message: err.to_string(),
                        });
                    }
                }
            }
            ActionKind::DeleteFromTarget => match target_ep.delete_file(&item.relative_path) {
                Ok(()) => {
                    files_deleted += 1;
                    let _ = db.delete_baseline_entry(&job.id, &item.relative_path);
                }
                Err(err) => {
                    errors.push(RunErrorItem {
                        relative_path: item.relative_path.clone(),
                        message: err.to_string(),
                    });
                }
            },
            ActionKind::CopyToSource | ActionKind::UpdateSource => {
                match copy_between(target_ep, source_ep, &item.relative_path) {
                    Ok((bytes, modified_ms)) => {
                        bytes_transferred += bytes;
                        if item.action == ActionKind::CopyToSource {
                            files_copied += 1;
                        } else {
                            files_updated += 1;
                        }
                        let _ = db.upsert_baseline_entry(
                            &job.id,
                            &BaselineEntry {
                                relative_path: item.relative_path.clone(),
                                size: bytes,
                                modified_ms,
                                hash: None,
                                synced_at_ms: now_ms,
                            },
                        );
                    }
                    Err(err) => {
                        errors.push(RunErrorItem {
                            relative_path: item.relative_path.clone(),
                            message: err.to_string(),
                        });
                    }
                }
            }
        }
    }

    let status = if errors.is_empty() {
        RunStatus::Succeeded
    } else {
        RunStatus::PartialFailure
    };

    let run = RunRecord {
        id: run_id,
        job_id: job.id.clone(),
        job_name: job.name.clone(),
        mode: job.mode,
        started_at_ms,
        finished_at_ms: Utc::now().timestamp_millis(),
        status,
        files_copied,
        files_updated,
        files_deleted,
        bytes_transferred,
        error_count: errors.len() as u32,
        message: if errors.is_empty() {
            None
        } else {
            Some(format!("{} file(s) failed during transfer", errors.len()))
        },
    };
    db.record_run(&run)?;

    Ok(ExecutionResult { run, errors })
}

fn copy_between(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    relative_path: &str,
) -> Result<(u64, i64), StorageError> {
    let (mut reader, modified_ms) = from.open_read(relative_path)?;
    let bytes = to.write_atomic(relative_path, &mut *reader, modified_ms)?;
    Ok((bytes, modified_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use synvero_core::{DeletionGuardConfig, EndpointConfig, FilterConfig, SyncMode};
    use synvero_storage::MockEndpoint;

    fn test_job(mode: SyncMode, require_marker: bool) -> JobConfig {
        JobConfig {
            id: "job-test".into(),
            name: "Test Job".into(),
            source: EndpointConfig {
                path: "/src".into(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: "/dst".into(),
                expected_marker_id: require_marker.then(|| "nas-expected".into()),
                require_marker,
            },
            mode,
            compare_method: CompareMethod::SizeAndTime,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            timestamp_tolerance_secs: 2,
            enabled: true,
        }
    }

    #[test]
    fn offline_target_aborts_without_touching_files() {
        let src = MockEndpoint::new();
        let dst = MockEndpoint::new();
        src.insert_file("a.txt", b"data".to_vec(), 10_000);
        dst.set_available(false);

        let db = StateDb::open_in_memory().unwrap();
        let err = execute_with_endpoints(&test_job(SyncMode::Mirror, false), &src, &dst, &db, false)
            .unwrap_err();
        assert!(matches!(err, EngineError::EndpointUnavailable { side: "target", .. }));
        assert_eq!(
            db.last_run_for_job("job-test").unwrap().unwrap().status,
            RunStatus::TargetUnavailable
        );
    }

    #[test]
    fn executes_update_and_records_baseline() {
        let src = MockEndpoint::new();
        let dst = MockEndpoint::new();
        dst.init_marker("nas-expected").unwrap();
        src.insert_file("docs/report.txt", b"hello world".to_vec(), 50_000);

        let db = StateDb::open_in_memory().unwrap();
        let res = execute_with_endpoints(&test_job(SyncMode::Update, true), &src, &dst, &db, false)
            .unwrap();
        assert_eq!(res.run.status, RunStatus::Succeeded);
        assert_eq!(res.run.files_copied, 1);
        assert_eq!(dst.get_file("docs/report.txt").unwrap(), b"hello world");

        let baseline = db.load_baseline("job-test").unwrap();
        assert_eq!(baseline.len(), 1);
        assert_eq!(baseline["docs/report.txt"].size, 11);
    }
}
