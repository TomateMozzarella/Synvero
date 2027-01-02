use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;

use crate::model::{
    ActionKind, BaselineEntry, CompareMethod, ConflictKind, ConflictPolicy, CustomAction,
    FileEntry, JobConfig, PlanItem, PlanSummary, SyncMode, SyncPlan,
};
use crate::safety::evaluate_safety_per_side;

/// Pure, I/O-free sync planner supporting one-way modes (`Update`, `Mirror`, `AddOnly`,
/// `Restore`), full 3-way bidirectional sync (`TwoWay`), and user-defined `Custom` rules.
pub fn build_plan(
    job: &JobConfig,
    source: &BTreeMap<String, FileEntry>,
    target: &BTreeMap<String, FileEntry>,
    baseline: &BTreeMap<String, BaselineEntry>,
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
                        items.push(make_item(
                            rel_path,
                            ActionKind::CopyToTarget,
                            Some(src),
                            None,
                            None,
                            "New file on source",
                        ));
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
                            items.push(make_item(
                                rel_path,
                                ActionKind::UpdateTarget,
                                Some(src),
                                Some(dst),
                                None,
                                reason,
                            ));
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
                        items.push(make_item(
                            rel_path,
                            ActionKind::DeleteFromTarget,
                            None,
                            Some(dst),
                            None,
                            "Missing on source (mirror delete)",
                        ));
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
                        items.push(make_item(
                            rel_path,
                            ActionKind::CopyToSource,
                            None,
                            Some(dst),
                            None,
                            "Missing on source (restore from target)",
                        ));
                    }
                    Some(src) => {
                        if let Some(reason) =
                            files_differ(dst, src, job.compare_method, tolerance_ms)
                        {
                            summary.files_to_update += 1;
                            summary.bytes_to_transfer += dst.size;
                            items.push(make_item(
                                rel_path,
                                ActionKind::UpdateSource,
                                Some(src),
                                Some(dst),
                                None,
                                format!("Restore overwrite: {reason}"),
                            ));
                        } else {
                            summary.unchanged_files += 1;
                        }
                    }
                }
            }
        }
        SyncMode::TwoWay => {
            plan_two_way(
                job,
                source,
                target,
                baseline,
                tolerance_ms,
                &mut items,
                &mut summary,
            );
        }
        SyncMode::Custom => {
            plan_custom(
                job,
                source,
                target,
                baseline,
                tolerance_ms,
                &mut items,
                &mut summary,
            );
        }
    }

    if job.detect_renames {
        detect_target_renames(source, target, tolerance_ms, &mut items, &mut summary);
    }

    summary.total_actions = items.len() as u32;
    let target_deletes = items
        .iter()
        .filter(|i| i.action == ActionKind::DeleteFromTarget)
        .count() as u32;
    let source_deletes = items
        .iter()
        .filter(|i| i.action == ActionKind::DeleteFromSource)
        .count() as u32;
    let safety = evaluate_safety_per_side(
        &job.deletion_guard,
        target_deletes,
        target.len(),
        source_deletes,
        source.len(),
    );

    let fingerprint = compute_plan_fingerprint_for_job(job, &items, source, target);

    SyncPlan {
        job_id: job.id.clone(),
        mode: job.mode,
        generated_at_ms: Utc::now().timestamp_millis(),
        fingerprint,
        items,
        summary,
        safety,
    }
}

fn resolve_fingerprint_path(raw: &str) -> String {
    let expanded = crate::expand_path_macros(raw.trim());
    let lower = expanded.to_ascii_lowercase();
    if lower.starts_with("sftp://")
        || lower.starts_with("webdav://")
        || lower.starts_with("webdavs://")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
    {
        return expanded;
    }
    std::fs::canonicalize(&expanded)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or(expanded)
}

/// R04 / N04 / V02 / P0-06: Deterministic BLAKE3 fingerprint of a planned action list bound to
/// resolved endpoint identities (expanded/canonicalized paths + markers), sync mode, comparison
/// method, deletion policy, and content hashes.
pub fn compute_plan_fingerprint_for_job(
    job: &JobConfig,
    items: &[PlanItem],
    source: &BTreeMap<String, FileEntry>,
    target: &BTreeMap<String, FileEntry>,
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(job.id.as_bytes());
    hasher.update(b"\0");
    hasher.update(format!("{:?}", job.mode).as_bytes());
    hasher.update(b"\0");
    hasher.update(resolve_fingerprint_path(&job.source.path).as_bytes());
    hasher.update(b"\0");
    if let Some(m) = &job.source.expected_marker_id {
        hasher.update(m.as_bytes());
    }
    hasher.update(b"\0");
    hasher.update(resolve_fingerprint_path(&job.target.path).as_bytes());
    hasher.update(b"\0");
    if let Some(m) = &job.target.expected_marker_id {
        hasher.update(m.as_bytes());
    }
    hasher.update(b"\0");
    hasher.update(
        format!(
            "{:?}|{:?}|{}|{}\0",
            job.compare_method,
            job.deletion_policy,
            job.source.require_marker,
            job.target.require_marker
        )
        .as_bytes(),
    );
    for item in items {
        hasher.update(item.relative_path.as_bytes());
        hasher.update(b"|");
        if let Some(from) = &item.from_relative_path {
            hasher.update(from.as_bytes());
        }
        hasher.update(b"|");
        hasher.update(format!("{:?}", item.action).as_bytes());
        hasher.update(b"|");
        let src_hash = source
            .get(&item.relative_path)
            .and_then(|e| e.hash.as_deref())
            .unwrap_or("");
        let dst_hash = target
            .get(&item.relative_path)
            .and_then(|e| e.hash.as_deref())
            .unwrap_or("");
        hasher.update(
            format!(
                "{:?}|{:?}|{:?}|{:?}|{}|{}\n",
                item.source_size,
                item.target_size,
                item.source_modified_ms,
                item.target_modified_ms,
                src_hash,
                dst_hash
            )
            .as_bytes(),
        );
    }
    hasher.finalize().to_hex().to_string()
}

pub fn compute_plan_fingerprint(job_id: &str, mode: SyncMode, items: &[PlanItem]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(job_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(format!("{mode:?}").as_bytes());
    hasher.update(b"\0");
    for item in items {
        hasher.update(item.relative_path.as_bytes());
        hasher.update(b"|");
        if let Some(from) = &item.from_relative_path {
            hasher.update(from.as_bytes());
        }
        hasher.update(b"|");
        hasher.update(format!("{:?}", item.action).as_bytes());
        hasher.update(b"|");
        hasher.update(
            format!(
                "{:?}|{:?}|{:?}|{:?}\n",
                item.source_size, item.target_size, item.source_modified_ms, item.target_modified_ms
            )
            .as_bytes(),
        );
    }
    hasher.finalize().to_hex().to_string()
}

fn apply_custom_action(
    rel_path: &str,
    custom_action: CustomAction,
    src: Option<&FileEntry>,
    dst: Option<&FileEntry>,
    reason: &str,
    items: &mut Vec<PlanItem>,
    summary: &mut PlanSummary,
) {
    match custom_action {
        CustomAction::None => {
            summary.unchanged_files += 1;
        }
        CustomAction::CopyToTarget => {
            if let Some(s) = src {
                let kind = if dst.is_some() {
                    summary.files_to_update += 1;
                    ActionKind::UpdateTarget
                } else {
                    summary.files_to_copy += 1;
                    ActionKind::CopyToTarget
                };
                summary.bytes_to_transfer += s.size;
                items.push(make_item(rel_path, kind, src, dst, None, reason));
            }
        }
        CustomAction::CopyToSource => {
            if let Some(d) = dst {
                let kind = if src.is_some() {
                    summary.files_to_update += 1;
                    ActionKind::UpdateSource
                } else {
                    summary.files_to_copy += 1;
                    ActionKind::CopyToSource
                };
                summary.bytes_to_transfer += d.size;
                items.push(make_item(rel_path, kind, src, dst, None, reason));
            }
        }
        CustomAction::DeleteTarget => {
            if dst.is_some() {
                summary.files_to_delete += 1;
                items.push(make_item(
                    rel_path,
                    ActionKind::DeleteFromTarget,
                    src,
                    dst,
                    None,
                    reason,
                ));
            }
        }
        CustomAction::DeleteSource => {
            if src.is_some() {
                summary.files_to_delete += 1;
                items.push(make_item(
                    rel_path,
                    ActionKind::DeleteFromSource,
                    src,
                    dst,
                    None,
                    reason,
                ));
            }
        }
        CustomAction::KeepBoth => {
            if let Some(s) = src {
                summary.files_to_update += 1;
                summary.bytes_to_transfer += s.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::KeepBoth,
                    src,
                    dst,
                    Some(ConflictKind::BothModified),
                    reason,
                ));
            }
        }
        CustomAction::Conflict => {
            summary.conflicts_detected += 1;
            items.push(make_item(
                rel_path,
                ActionKind::Conflict,
                src,
                dst,
                Some(ConflictKind::BothModified),
                reason,
            ));
        }
    }
}

fn plan_custom(
    job: &JobConfig,
    source: &BTreeMap<String, FileEntry>,
    target: &BTreeMap<String, FileEntry>,
    baseline: &BTreeMap<String, BaselineEntry>,
    tolerance_ms: i64,
    items: &mut Vec<PlanItem>,
    summary: &mut PlanSummary,
) {
    let rules = job.custom_rules.clone().unwrap_or_default();
    let mut all_paths = BTreeSet::new();
    for k in source.keys() {
        all_paths.insert(k.as_str());
    }
    for k in target.keys() {
        all_paths.insert(k.as_str());
    }

    for rel_path in all_paths {
        let src = source.get(rel_path);
        let dst = target.get(rel_path);
        let base = baseline.get(rel_path);
        match (src, dst) {
            (Some(s), None) => {
                if base.is_some() {
                    apply_custom_action(
                        rel_path,
                        rules.deleted_on_target,
                        Some(s),
                        None,
                        "Custom rule: deleted on target",
                        items,
                        summary,
                    );
                } else {
                    apply_custom_action(
                        rel_path,
                        rules.source_only,
                        Some(s),
                        None,
                        "Custom rule: source only",
                        items,
                        summary,
                    );
                }
            }
            (None, Some(d)) => {
                if base.is_some() {
                    apply_custom_action(
                        rel_path,
                        rules.deleted_on_source,
                        None,
                        Some(d),
                        "Custom rule: deleted on source",
                        items,
                        summary,
                    );
                } else {
                    apply_custom_action(
                        rel_path,
                        rules.target_only,
                        None,
                        Some(d),
                        "Custom rule: target only",
                        items,
                        summary,
                    );
                }
            }
            (Some(s), Some(d)) => {
                if files_differ(s, d, job.compare_method, tolerance_ms).is_none() {
                    summary.unchanged_files += 1;
                } else if s.modified_ms >= d.modified_ms {
                    apply_custom_action(
                        rel_path,
                        rules.source_newer,
                        Some(s),
                        Some(d),
                        "Custom rule: source newer",
                        items,
                        summary,
                    );
                } else {
                    apply_custom_action(
                        rel_path,
                        rules.target_newer,
                        Some(s),
                        Some(d),
                        "Custom rule: target newer",
                        items,
                        summary,
                    );
                }
            }
            (None, None) => {}
        }
    }
}

fn plan_two_way(
    job: &JobConfig,
    source: &BTreeMap<String, FileEntry>,
    target: &BTreeMap<String, FileEntry>,
    baseline: &BTreeMap<String, BaselineEntry>,
    tolerance_ms: i64,
    items: &mut Vec<PlanItem>,
    summary: &mut PlanSummary,
) {
    let mut all_paths = BTreeSet::new();
    all_paths.extend(source.keys().cloned());
    all_paths.extend(target.keys().cloned());
    all_paths.extend(baseline.keys().cloned());

    for rel_path in all_paths {
        let src = source.get(&rel_path);
        let dst = target.get(&rel_path);
        let base = baseline.get(&rel_path);

        match (src, dst, base) {
            (Some(s), Some(d), _) => {
                if files_differ(s, d, job.compare_method, tolerance_ms).is_none() {
                    summary.unchanged_files += 1;
                    continue;
                }

                if let Some(b) = base {
                    let s_changed = changed_from_baseline(s, b, job.compare_method, tolerance_ms);
                    let d_changed = changed_from_baseline(d, b, job.compare_method, tolerance_ms);

                    if s_changed && !d_changed {
                        summary.files_to_update += 1;
                        summary.bytes_to_transfer += s.size;
                        items.push(make_item(
                            &rel_path,
                            ActionKind::UpdateTarget,
                            Some(s),
                            Some(d),
                            None,
                            "Modified on source since last sync",
                        ));
                    } else if !s_changed && d_changed {
                        summary.files_to_update += 1;
                        summary.bytes_to_transfer += d.size;
                        items.push(make_item(
                            &rel_path,
                            ActionKind::UpdateSource,
                            Some(s),
                            Some(d),
                            None,
                            "Modified on target since last sync",
                        ));
                    } else {
                        emit_conflict(
                            job.conflict_policy,
                            &rel_path,
                            ConflictKind::BothModified,
                            Some(s),
                            Some(d),
                            items,
                            summary,
                        );
                    }
                } else {
                    emit_conflict(
                        job.conflict_policy,
                        &rel_path,
                        ConflictKind::BothCreatedDifferent,
                        Some(s),
                        Some(d),
                        items,
                        summary,
                    );
                }
            }
            (Some(s), None, None) => {
                summary.files_to_copy += 1;
                summary.bytes_to_transfer += s.size;
                items.push(make_item(
                    &rel_path,
                    ActionKind::CopyToTarget,
                    Some(s),
                    None,
                    None,
                    "New file on source",
                ));
            }
            (Some(s), None, Some(b)) => {
                if !changed_from_baseline(s, b, job.compare_method, tolerance_ms) {
                    summary.files_to_delete += 1;
                    items.push(make_item(
                        &rel_path,
                        ActionKind::DeleteFromSource,
                        Some(s),
                        None,
                        None,
                        "Deleted on target since last sync",
                    ));
                } else {
                    emit_conflict(
                        job.conflict_policy,
                        &rel_path,
                        ConflictKind::ModifiedOnSourceDeletedOnTarget,
                        Some(s),
                        None,
                        items,
                        summary,
                    );
                }
            }
            (None, Some(d), None) => {
                summary.files_to_copy += 1;
                summary.bytes_to_transfer += d.size;
                items.push(make_item(
                    &rel_path,
                    ActionKind::CopyToSource,
                    None,
                    Some(d),
                    None,
                    "New file on target",
                ));
            }
            (None, Some(d), Some(b)) => {
                if !changed_from_baseline(d, b, job.compare_method, tolerance_ms) {
                    summary.files_to_delete += 1;
                    items.push(make_item(
                        &rel_path,
                        ActionKind::DeleteFromTarget,
                        None,
                        Some(d),
                        None,
                        "Deleted on source since last sync",
                    ));
                } else {
                    emit_conflict(
                        job.conflict_policy,
                        &rel_path,
                        ConflictKind::DeletedOnSourceModifiedOnTarget,
                        None,
                        Some(d),
                        items,
                        summary,
                    );
                }
            }
            (None, None, Some(_)) | (None, None, None) => {
                // Deleted on both sides; no file action required.
            }
        }
    }
}

fn emit_conflict(
    policy: ConflictPolicy,
    rel_path: &str,
    kind: ConflictKind,
    src: Option<&FileEntry>,
    dst: Option<&FileEntry>,
    items: &mut Vec<PlanItem>,
    summary: &mut PlanSummary,
) {
    match policy {
        ConflictPolicy::Manual => {
            summary.conflicts_detected += 1;
            items.push(make_item(
                rel_path,
                ActionKind::Conflict,
                src,
                dst,
                Some(kind),
                format!("Conflict ({kind:?}): requires manual resolution"),
            ));
        }
        ConflictPolicy::KeepSource => match (src, dst) {
            (Some(s), Some(_)) => {
                summary.files_to_update += 1;
                summary.bytes_to_transfer += s.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::UpdateTarget,
                    src,
                    dst,
                    Some(kind),
                    "Conflict auto-resolved: keep source",
                ));
            }
            (Some(s), None) => {
                summary.files_to_copy += 1;
                summary.bytes_to_transfer += s.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::CopyToTarget,
                    src,
                    None,
                    Some(kind),
                    "Conflict auto-resolved: keep source",
                ));
            }
            (None, Some(_)) => {
                summary.files_to_delete += 1;
                items.push(make_item(
                    rel_path,
                    ActionKind::DeleteFromTarget,
                    None,
                    dst,
                    Some(kind),
                    "Conflict auto-resolved: keep source deletion",
                ));
            }
            (None, None) => {}
        },
        ConflictPolicy::KeepTarget => match (src, dst) {
            (Some(_), Some(d)) => {
                summary.files_to_update += 1;
                summary.bytes_to_transfer += d.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::UpdateSource,
                    src,
                    dst,
                    Some(kind),
                    "Conflict auto-resolved: keep target",
                ));
            }
            (None, Some(d)) => {
                summary.files_to_copy += 1;
                summary.bytes_to_transfer += d.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::CopyToSource,
                    None,
                    dst,
                    Some(kind),
                    "Conflict auto-resolved: keep target",
                ));
            }
            (Some(_), None) => {
                summary.files_to_delete += 1;
                items.push(make_item(
                    rel_path,
                    ActionKind::DeleteFromSource,
                    src,
                    None,
                    Some(kind),
                    "Conflict auto-resolved: keep target deletion",
                ));
            }
            (None, None) => {}
        },
        ConflictPolicy::KeepNewest => match (src, dst) {
            (Some(s), Some(d)) => {
                if s.modified_ms >= d.modified_ms {
                    summary.files_to_update += 1;
                    summary.bytes_to_transfer += s.size;
                    items.push(make_item(
                        rel_path,
                        ActionKind::UpdateTarget,
                        src,
                        dst,
                        Some(kind),
                        "Conflict auto-resolved: source is newer",
                    ));
                } else {
                    summary.files_to_update += 1;
                    summary.bytes_to_transfer += d.size;
                    items.push(make_item(
                        rel_path,
                        ActionKind::UpdateSource,
                        src,
                        dst,
                        Some(kind),
                        "Conflict auto-resolved: target is newer",
                    ));
                }
            }
            (Some(s), None) => {
                summary.files_to_copy += 1;
                summary.bytes_to_transfer += s.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::CopyToTarget,
                    src,
                    None,
                    Some(kind),
                    "Conflict auto-resolved: keep modified source",
                ));
            }
            (None, Some(d)) => {
                summary.files_to_copy += 1;
                summary.bytes_to_transfer += d.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::CopyToSource,
                    None,
                    dst,
                    Some(kind),
                    "Conflict auto-resolved: keep modified target",
                ));
            }
            (None, None) => {}
        },
        ConflictPolicy::KeepBoth => match (src, dst) {
            (Some(s), Some(d)) => {
                summary.files_to_update += 1;
                summary.bytes_to_transfer += s.size + d.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::KeepBoth,
                    src,
                    dst,
                    Some(kind),
                    "Conflict auto-resolved: keep both versions",
                ));
            }
            (Some(s), None) => {
                summary.files_to_copy += 1;
                summary.bytes_to_transfer += s.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::CopyToTarget,
                    src,
                    None,
                    Some(kind),
                    "Conflict auto-resolved: preserve modified source",
                ));
            }
            (None, Some(d)) => {
                summary.files_to_copy += 1;
                summary.bytes_to_transfer += d.size;
                items.push(make_item(
                    rel_path,
                    ActionKind::CopyToSource,
                    None,
                    dst,
                    Some(kind),
                    "Conflict auto-resolved: preserve modified target",
                ));
            }
            (None, None) => {}
        },
    }
}

fn detect_target_renames(
    source: &BTreeMap<String, FileEntry>,
    target: &BTreeMap<String, FileEntry>,
    _tolerance_ms: i64,
    items: &mut Vec<PlanItem>,
    summary: &mut PlanSummary,
) {
    // Collect indices of DeleteFromTarget and CopyToTarget candidates.
    let mut delete_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            if item.action == ActionKind::DeleteFromTarget {
                Some(idx)
            } else {
                None
            }
        })
        .collect();
    if delete_indices.is_empty() {
        return;
    }

    let mut matched_deletes = BTreeSet::new();
    let mut matched_copies = BTreeSet::new();
    let mut renames: Vec<PlanItem> = Vec::new();

    for (copy_idx, copy_item) in items.iter().enumerate() {
        if copy_item.action != ActionKind::CopyToTarget {
            continue;
        }
        let Some(src_entry) = source.get(&copy_item.relative_path) else {
            continue;
        };
        if src_entry.size == 0 {
            continue;
        }

        let mut best_del_pos: Option<usize> = None;
        for (pos, &del_idx) in delete_indices.iter().enumerate() {
            if matched_deletes.contains(&del_idx) {
                continue;
            }
            let del_item = &items[del_idx];
            let Some(dst_entry) = target.get(&del_item.relative_path) else {
                continue;
            };
            if dst_entry.size != src_entry.size {
                continue;
            }
            // P0-01: Never rename without a verified matching content hash on both sides.
            let same_content = match (&src_entry.hash, &dst_entry.hash) {
                (Some(sh), Some(dh)) => sh == dh,
                _ => false,
            };
            if same_content {
                best_del_pos = Some(pos);
                break;
            }
        }

        if let Some(pos) = best_del_pos {
            let del_idx = delete_indices.remove(pos);
            let old_path = items[del_idx].relative_path.clone();
            let dst_entry = target.get(&old_path);
            matched_deletes.insert(del_idx);
            matched_copies.insert(copy_idx);

            summary.files_to_copy = summary.files_to_copy.saturating_sub(1);
            summary.files_to_delete = summary.files_to_delete.saturating_sub(1);
            summary.bytes_to_transfer = summary.bytes_to_transfer.saturating_sub(src_entry.size);
            summary.files_to_rename += 1;

            renames.push(PlanItem {
                relative_path: copy_item.relative_path.clone(),
                from_relative_path: Some(old_path.clone()),
                action: ActionKind::RenameOnTarget,
                source_size: Some(src_entry.size),
                target_size: dst_entry.map(|d| d.size),
                source_modified_ms: Some(src_entry.modified_ms),
                target_modified_ms: dst_entry.map(|d| d.modified_ms),
                conflict_kind: None,
                reason: format!("Renamed/moved from {old_path}"),
                target_id: None,
                action_id: crate::model::plan_item_action_id(
                    "primary",
                    ActionKind::RenameOnTarget,
                    &copy_item.relative_path,
                ),
            });
        }
    }

    if renames.is_empty() {
        return;
    }

    let mut filtered = Vec::with_capacity(items.len() - matched_deletes.len());
    for (idx, item) in items.drain(..).enumerate() {
        if !matched_deletes.contains(&idx) && !matched_copies.contains(&idx) {
            filtered.push(item);
        }
    }
    filtered.extend(renames);
    *items = filtered;
}

fn make_item(
    rel_path: &str,
    action: ActionKind,
    src: Option<&FileEntry>,
    dst: Option<&FileEntry>,
    conflict_kind: Option<ConflictKind>,
    reason: impl Into<String>,
) -> PlanItem {
    PlanItem {
        relative_path: rel_path.to_string(),
        from_relative_path: None,
        action,
        source_size: src.map(|e| e.size),
        target_size: dst.map(|e| e.size),
        source_modified_ms: src.map(|e| e.modified_ms),
        target_modified_ms: dst.map(|e| e.modified_ms),
        conflict_kind,
        reason: reason.into(),
        target_id: None,
        action_id: crate::model::plan_item_action_id("primary", action, rel_path),
    }
}

fn changed_from_baseline(
    entry: &FileEntry,
    base: &BaselineEntry,
    method: CompareMethod,
    tolerance_ms: i64,
) -> bool {
    if entry.size != base.size {
        return true;
    }
    if method == CompareMethod::ContentHash {
        // P0-04: In ContentHash mode, treat a missing hash conservatively as changed so an
        // equal-length same-mtime edit raises a conflict instead of being silently deleted.
        return match (&entry.hash, &base.hash) {
            (Some(eh), Some(bh)) => eh != bh,
            _ => true,
        };
    }
    (entry.modified_ms - base.modified_ms).abs() > tolerance_ms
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
    use crate::model::{
        DeletionGuardConfig, DeletionPolicy, EndpointConfig, FilterConfig, HooksConfig,
        TransferConfig, TriggerConfig,
    };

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
            extra_targets: Vec::new(),
            mode,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: crate::model::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            deletion_policy: DeletionPolicy::default(),
            transfer: TransferConfig::default(),
            trigger: TriggerConfig::default(),
            conflict_policy: ConflictPolicy::Manual,
            hooks: HooksConfig::default(),
            min_free_space_mb: 0,
            detect_renames: true,
            app_exit_process: None,
            trigger_on_resume: false,
            pause_on_battery: false,
            timestamp_tolerance_secs: 2,
            enabled: true,
        }
    }

    #[test]
    fn custom_rules_apply_per_event_actions() {
        let mut job = sample_job(SyncMode::Custom);
        job.custom_rules = Some(crate::model::CustomSyncRules {
            source_only: CustomAction::CopyToTarget,
            target_only: CustomAction::CopyToSource,
            source_newer: CustomAction::CopyToTarget,
            target_newer: CustomAction::KeepBoth,
            deleted_on_source: CustomAction::DeleteTarget,
            deleted_on_target: CustomAction::None,
        });
        let source = BTreeMap::from([entry("only_src.txt", 10, 1000)]);
        let target = BTreeMap::from([entry("only_dst.txt", 20, 2000)]);
        let plan = build_plan(&job, &source, &target, &BTreeMap::new());
        assert_eq!(plan.summary.files_to_copy, 2);
        assert!(plan
            .items
            .iter()
            .any(|i| i.relative_path == "only_src.txt" && i.action == ActionKind::CopyToTarget));
        assert!(plan
            .items
            .iter()
            .any(|i| i.relative_path == "only_dst.txt" && i.action == ActionKind::CopyToSource));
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

    fn entry_with_hash(path: &str, size: u64, modified_ms: i64, hash: &str) -> (String, FileEntry) {
        (
            path.to_string(),
            FileEntry {
                relative_path: path.to_string(),
                size,
                modified_ms,
                hash: Some(hash.to_string()),
            },
        )
    }

    #[test]
    fn mirror_mode_detects_renamed_file_in_place() {
        let job = sample_job(SyncMode::Mirror);
        let source = BTreeMap::from([entry_with_hash(
            "docs/renamed.pdf",
            4096,
            1_700_000_000_000,
            "hash-pdf-1",
        )]);
        let target = BTreeMap::from([entry_with_hash(
            "docs/original.pdf",
            4096,
            1_700_000_000_000,
            "hash-pdf-1",
        )]);
        let plan = build_plan(&job, &source, &target, &BTreeMap::new());
        assert_eq!(plan.summary.files_to_rename, 1);
        assert_eq!(plan.summary.files_to_copy, 0);
        assert_eq!(plan.summary.files_to_delete, 0);
        assert_eq!(plan.summary.bytes_to_transfer, 0);
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].action, ActionKind::RenameOnTarget);
        assert_eq!(
            plan.items[0].from_relative_path.as_deref(),
            Some("docs/original.pdf")
        );
        assert_eq!(plan.items[0].relative_path, "docs/renamed.pdf");
    }

    #[test]
    fn p0_01_never_renames_without_matching_content_hash() {
        let job = sample_job(SyncMode::Mirror);
        // Same size and identical mtime, but no hash or mismatched hashes:
        let source = BTreeMap::from([entry("docs/neu.txt", 3, 1_700_000_000_000)]);
        let target = BTreeMap::from([entry("docs/alt.txt", 3, 1_700_000_000_000)]);
        let plan = build_plan(&job, &source, &target, &BTreeMap::new());
        assert_eq!(plan.summary.files_to_rename, 0);
        assert_eq!(plan.summary.files_to_copy, 1);
        assert_eq!(plan.summary.files_to_delete, 1);
    }

    #[test]
    fn p0_04_content_hash_protects_equal_length_same_mtime_edit_against_deletion() {
        let mut job = sample_job(SyncMode::TwoWay);
        job.compare_method = CompareMethod::ContentHash;
        let base = BTreeMap::from([(
            "secret.bin".to_string(),
            BaselineEntry {
                relative_path: "secret.bin".to_string(),
                size: 4,
                modified_ms: 50_000,
                hash: Some("hash-old".to_string()),
                synced_at_ms: 50_000,
            },
        )]);
        // Source edited with SAME size & SAME mtime, target deleted:
        let src = BTreeMap::from([entry_with_hash("secret.bin", 4, 50_000, "hash-new")]);
        let dst = BTreeMap::new();
        let plan = build_plan(&job, &src, &dst, &base);
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].action, ActionKind::Conflict);
    }

    fn base_entry(path: &str, size: u64, modified_ms: i64) -> (String, BaselineEntry) {
        (
            path.to_string(),
            BaselineEntry {
                relative_path: path.to_string(),
                size,
                modified_ms,
                hash: None,
                synced_at_ms: modified_ms,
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
            entry("same.txt", 30, 31_500),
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

    #[test]
    fn two_way_propagates_changes_deletions_and_detects_conflicts() {
        let base = BTreeMap::from([
            base_entry("edited_src.txt", 10, 10_000),
            base_entry("edited_dst.txt", 10, 10_000),
            base_entry("deleted_on_src.txt", 10, 10_000),
            base_entry("deleted_on_dst.txt", 10, 10_000),
            base_entry("both_edited.txt", 10, 10_000),
            base_entry("del_src_mod_dst.txt", 10, 10_000),
        ]);

        let src = BTreeMap::from([
            entry("edited_src.txt", 25, 20_000),
            entry("edited_dst.txt", 10, 10_000),
            entry("deleted_on_dst.txt", 10, 10_000),
            entry("both_edited.txt", 30, 30_000),
            entry("new_on_src.txt", 5, 40_000),
        ]);

        let dst = BTreeMap::from([
            entry("edited_src.txt", 10, 10_000),
            entry("edited_dst.txt", 40, 25_000),
            entry("deleted_on_src.txt", 10, 10_000),
            entry("both_edited.txt", 35, 35_000),
            entry("del_src_mod_dst.txt", 99, 50_000),
            entry("new_on_dst.txt", 7, 45_000),
        ]);

        let plan = build_plan(&sample_job(SyncMode::TwoWay), &src, &dst, &base);
        let actions: BTreeMap<_, _> = plan
            .items
            .iter()
            .map(|i| (i.relative_path.as_str(), i.action))
            .collect();

        assert_eq!(actions["edited_src.txt"], ActionKind::UpdateTarget);
        assert_eq!(actions["edited_dst.txt"], ActionKind::UpdateSource);
        assert_eq!(actions["deleted_on_src.txt"], ActionKind::DeleteFromTarget);
        assert_eq!(actions["deleted_on_dst.txt"], ActionKind::DeleteFromSource);
        assert_eq!(actions["new_on_src.txt"], ActionKind::CopyToTarget);
        assert_eq!(actions["new_on_dst.txt"], ActionKind::CopyToSource);
        assert_eq!(actions["both_edited.txt"], ActionKind::Conflict);
        assert_eq!(actions["del_src_mod_dst.txt"], ActionKind::Conflict);
        assert_eq!(plan.summary.conflicts_detected, 2);
    }

    #[test]
    fn two_way_keep_newest_resolves_conflicts_automatically() {
        let mut job = sample_job(SyncMode::TwoWay);
        job.conflict_policy = ConflictPolicy::KeepNewest;
        let base = BTreeMap::from([base_entry("doc.txt", 10, 10_000)]);
        let src = BTreeMap::from([entry("doc.txt", 20, 20_000)]);
        let dst = BTreeMap::from([entry("doc.txt", 30, 50_000)]);

        let plan = build_plan(&job, &src, &dst, &base);
        assert_eq!(plan.summary.conflicts_detected, 0);
        assert_eq!(plan.items[0].action, ActionKind::UpdateSource);
    }
}
