use crate::model::{DeletionGuardConfig, SafetyCheck};

/// Evaluates whether a planned number of deletions exceeds configured safety limits.
pub fn evaluate_safety(
    config: &DeletionGuardConfig,
    delete_count: u32,
    total_files_on_side: usize,
) -> SafetyCheck {
    evaluate_safety_labeled(config, None, delete_count, total_files_on_side)
}

/// P1-14: Evaluates deletion safety independently per affected side (source and target) so a
/// complete wipe of a smaller folder is never masked by a larger opposite folder.
pub fn evaluate_safety_per_side(
    config: &DeletionGuardConfig,
    target_deletes: u32,
    target_total_files: usize,
    source_deletes: u32,
    source_total_files: usize,
) -> SafetyCheck {
    let target_check =
        evaluate_safety_labeled(config, Some("target"), target_deletes, target_total_files);
    let source_check =
        evaluate_safety_labeled(config, Some("source"), source_deletes, source_total_files);

    let mut reasons = target_check.reasons;
    reasons.extend(source_check.reasons);

    let total_deletes = target_deletes.saturating_add(source_deletes);
    if config.enabled
        && total_deletes > config.max_delete_count
        && target_deletes <= config.max_delete_count
        && source_deletes <= config.max_delete_count
    {
        reasons.push(format!(
            "Total planned deletions ({total_deletes}) exceed the configured limit ({}).",
            config.max_delete_count
        ));
    }

    SafetyCheck {
        blocked: !reasons.is_empty(),
        reasons,
        delete_count: total_deletes,
        delete_percent: target_check.delete_percent.max(source_check.delete_percent),
    }
}

fn evaluate_safety_labeled(
    config: &DeletionGuardConfig,
    side_label: Option<&str>,
    delete_count: u32,
    total_files: usize,
) -> SafetyCheck {
    let delete_percent = if total_files == 0 || delete_count == 0 {
        0.0
    } else {
        (delete_count as f32 / total_files as f32) * 100.0
    };

    if !config.enabled || delete_count == 0 {
        return SafetyCheck {
            blocked: false,
            reasons: Vec::new(),
            delete_count,
            delete_percent,
        };
    }

    let side_prefix = side_label.map(|s| format!(" on {s}")).unwrap_or_default();
    let mut reasons = Vec::new();
    if delete_count > config.max_delete_count {
        reasons.push(format!(
            "Planned deletions{side_prefix} ({delete_count}) exceed the configured limit ({}).",
            config.max_delete_count
        ));
    }

    // P1-14: Check percentage when side has >= 5 files OR when 100% of files on that side
    // would be wiped (e.g. 4 of 4 files) and the configured limit is < 100%.
    let wipes_entire_side = total_files > 0
        && (delete_count as usize) >= total_files
        && config.max_delete_percent < 100;
    if (total_files >= 5 && delete_percent > config.max_delete_percent as f32) || wipes_entire_side
    {
        reasons.push(format!(
            "Planned deletions{side_prefix} ({delete_percent:.1}% of {total_files} files) exceed the configured limit ({}%).",
            config.max_delete_percent
        ));
    }

    SafetyCheck {
        blocked: !reasons.is_empty(),
        reasons,
        delete_count,
        delete_percent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_mass_deletions_by_count_and_percent() {
        let guard = DeletionGuardConfig {
            enabled: true,
            max_delete_count: 50,
            max_delete_percent: 20,
        };

        let ok = evaluate_safety(&guard, 5, 100);
        assert!(!ok.blocked);

        let pct_blocked = evaluate_safety(&guard, 25, 100);
        assert!(pct_blocked.blocked);
        assert_eq!(pct_blocked.reasons.len(), 1);

        let count_blocked = evaluate_safety(&guard, 60, 1000);
        assert!(count_blocked.blocked);
        assert_eq!(count_blocked.reasons.len(), 1);
    }

    #[test]
    fn p1_14_blocks_full_wipe_of_small_folder_and_smaller_side_in_two_way() {
        let guard = DeletionGuardConfig {
            enabled: true,
            max_delete_count: 50,
            max_delete_percent: 20,
        };
        // 4 of 4 files wiped must be blocked even though total < 5:
        let small_wipe = evaluate_safety(&guard, 4, 4);
        assert!(small_wipe.blocked);

        // 6 of 6 files on source wiped while target has 100 files must be blocked per-side:
        let two_way = evaluate_safety_per_side(&guard, 0, 100, 6, 6);
        assert!(two_way.blocked);
        assert_eq!(two_way.delete_percent, 100.0);
    }

    #[test]
    fn disabled_guard_never_blocks() {
        let guard = DeletionGuardConfig {
            enabled: false,
            max_delete_count: 1,
            max_delete_percent: 1,
        };
        let res = evaluate_safety(&guard, 500, 500);
        assert!(!res.blocked);
    }
}
