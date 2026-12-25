use std::collections::BTreeMap;

use chrono::Utc;

use crate::model::{
    ActionKind, BaselineEntry, CompareMethod, FileEntry, JobConfig, PlanItem, PlanSummary,
    SyncMode, SyncPlan,
};
use crate::safety::evaluate_safety;

/// Pure, I/O-free sync planner.
///
/// Accepts source snapshot, target snapshot, and the last known SQLite baseline.
/// Baseline is included from v0.1 so future two-way sync and rename detection extend
/// this function without changing the pipeline contract.
pub fn build_plan(
    job: &JobConfig,
    source: &BTreeMap<String, FileEntry>,
    target: &BTreeMap<String, FileEntry>,
    _baseline: &BTreeMap<String, BaselineEntry>,
) -> SyncPlan {
    let mut items = Vec::new();
    let mut summary = PlanSummary::default();
    let tolerance_ms = i64::from(job.timestamp_tolerance_secs) * 1000;

    match job.mode {
        SyncMode::Update | SyncMode::Mirror | SyncMode::AddOnly => {
            for (rel_path, src) in source {
                match target.get(rel_path) {
                    None => {
                        summary.files_to_copy += 1;
                        summary.bytes_to_transfer += src.size;
                        items.push(PlanItem {
                            relative_path: rel_path.clone(),
                            action: ActionKind::CopyToTarget,
                            source_size: Some(src.size),
                            target_size: None,
                            reason: "New file on source".to_string(),
                        });
                    }
                    Some(dst) => {
                        if job.mode == SyncMode::AddOnly {
                            summary.unchanged_files += 1;
                            continue;
                        }

                        if let Some(reason) =
                            files_differ(src, dst, job.compare_method, tolerance_ms)
                        {
                            summary.files_to_update += 1;
                            summary.bytes_to_transfer += src.size;
                            items.push(PlanItem {
                                relative_path: rel_path.clone(),
                                action: ActionKind::UpdateTarget,
                                source_size: Some(src.size),
                                target_size: Some(dst.size),
                                reason,
                            });
                        } else {
                            summary.unchanged_files += 1;
                        }
                    }
                }
            }

            if job.mode == SyncMode::Mirror {
                for (rel_path, dst) in target {
                    if !source.contains_key(rel_path) {
                        summary.files_to_delete += 1;
                        items.push(PlanItem {
                            relative_path: rel_path.clone(),
                            action: ActionKind::DeleteFromTarget,
                            source_size: None,
                            target_size: Some(dst.size),
                            reason: "Missing on source (mirror delete)".to_string(),
                        });
                    }
                }
            }
        }
        SyncMode::Restore => {
            for (rel_path, dst) in target {
                match source.get(rel_path) {
                    None => {
                        summary.files_to_copy += 1;
                        summary.bytes_to_transfer += dst.size;
                        items.push(PlanItem {
                            relative_path: rel_path.clone(),
                            action: ActionKind::CopyToSource,
                            source_size: None,
                            target_size: Some(dst.size),
                            reason: "Missing on source (restore from target)".to_string(),
                        });
                    }
                    Some(src) => {
                        if let Some(reason) =
                            files_differ(dst, src, job.compare_method, tolerance_ms)
                        {
                            summary.files_to_update += 1;
                            summary.bytes_to_transfer += dst.size;
                            items.push(PlanItem {
                                relative_path: rel_path.clone(),
                                action: ActionKind::UpdateSource,
                                source_size: Some(src.size),
                                target_size: Some(dst.size),
                                reason: format!("Restore overwrite: {reason}"),
                            });
                        } else {
                            summary.unchanged_files += 1;
                        }
                    }
                }
            }
        }
    }

    summary.total_actions = items.len() as u32;
    let safety = evaluate_safety(&job.deletion_guard, summary.files_to_delete, target.len());

    SyncPlan {
        job_id: job.id.clone(),
        mode: job.mode,
        generated_at_ms: Utc::now().timestamp_millis(),
        items,
        summary,
        safety,
    }
}

fn files_differ(
    a: &FileEntry,
    b: &FileEntry,
    method: CompareMethod,
    tolerance_ms: i64,
) -> Option<String> {
    if a.size != b.size {
        return Some(format!("Size changed ({} -> {} bytes)", b.size, a.size));
    }

    match method {
        CompareMethod::ContentHash => match (&a.hash, &b.hash) {
            (Some(ha), Some(hb)) if ha != hb => Some("Content hash differs (BLAKE3)".to_string()),
            (Some(_), Some(_)) => None,
            _ => compare_mtime(a.modified_ms, b.modified_ms, tolerance_ms),
        },
        CompareMethod::SizeAndTime => compare_mtime(a.modified_ms, b.modified_ms, tolerance_ms),
    }
}

fn compare_mtime(a_ms: i64, b_ms: i64, tolerance_ms: i64) -> Option<String> {
    if (a_ms - b_ms).abs() > tolerance_ms {
        Some("Modification time differs".to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DeletionGuardConfig, EndpointConfig, FilterConfig};

    fn sample_job(mode: SyncMode) -> JobConfig {
        JobConfig {
            id: "job-1".into(),
            name: "Docs to NAS".into(),
            source: EndpointConfig {
                path: "/src".into(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: "/dst".into(),
                expected_marker_id: None,
                require_marker: false,
            },
            mode,
            compare_method: CompareMethod::SizeAndTime,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            deletion_policy: crate::model::DeletionPolicy::default(),
            transfer: crate::model::TransferConfig::default(),
            trigger: crate::model::TriggerConfig::default(),
            timestamp_tolerance_secs: 2,
            enabled: true,
        }
    }

    fn entry(path: &str, size: u64, modified_ms: i64) -> (String, FileEntry) {
        (
            path.to_string(),
            FileEntry {
                relative_path: path.to_string(),
                size,
                modified_ms,
                hash: None,
            },
        )
    }

    #[test]
    fn update_mode_copies_and_updates_without_deleting() {
        let src = BTreeMap::from([
            entry("a.txt", 10, 10_000),
            entry("b.txt", 20, 20_000),
            entry("same.txt", 30, 30_000),
        ]);
        let dst = BTreeMap::from([
            entry("b.txt", 20, 10_000),
            entry("same.txt", 30, 31_500), // within 2s tolerance
            entry("extra.txt", 99, 10_000),
        ]);

        let plan = build_plan(&sample_job(SyncMode::Update), &src, &dst, &BTreeMap::new());
        assert_eq!(plan.summary.files_to_copy, 1);
        assert_eq!(plan.summary.files_to_update, 1);
        assert_eq!(plan.summary.files_to_delete, 0);
        assert_eq!(plan.summary.unchanged_files, 1);
        assert!(!plan.safety.blocked);
    }

    #[test]
    fn mirror_mode_plans_deletes_and_triggers_safety_guard() {
        let src = BTreeMap::from([entry("keep.txt", 10, 10_000)]);
        let mut dst = BTreeMap::from([entry("keep.txt", 10, 10_000)]);
        for i in 0..10 {
            let (k, v) = entry(&format!("old_{i}.txt"), 5, 10_000);
            dst.insert(k, v);
        }

        let plan = build_plan(&sample_job(SyncMode::Mirror), &src, &dst, &BTreeMap::new());
        assert_eq!(plan.summary.files_to_delete, 10);
        assert!(plan.safety.blocked);
    }

    #[test]
    fn add_only_never_overwrites_existing_files() {
        let src = BTreeMap::from([entry("a.txt", 100, 50_000), entry("new.txt", 50, 50_000)]);
        let dst = BTreeMap::from([entry("a.txt", 10, 10_000)]);

        let plan = build_plan(&sample_job(SyncMode::AddOnly), &src, &dst, &BTreeMap::new());
        assert_eq!(plan.summary.files_to_copy, 1);
        assert_eq!(plan.summary.files_to_update, 0);
        assert_eq!(plan.summary.unchanged_files, 1);
    }

    #[test]
    fn restore_mode_copies_from_target_to_source() {
        let src = BTreeMap::new();
        let dst = BTreeMap::from([entry("backup.doc", 42, 10_000)]);

        let plan = build_plan(&sample_job(SyncMode::Restore), &src, &dst, &BTreeMap::new());
        assert_eq!(plan.summary.files_to_copy, 1);
        assert_eq!(plan.items[0].action, ActionKind::CopyToSource);
    }
}
