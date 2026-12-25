use crate::model::{DeletionGuardConfig, SafetyCheck};

/// Evaluates whether a planned number of deletions exceeds configured safety limits.
pub fn evaluate_safety(
    config: &DeletionGuardConfig,
    delete_count: u32,
    target_total_files: usize,
) -> SafetyCheck {
    let delete_percent = if target_total_files == 0 || delete_count == 0 {
        0.0
    } else {
        (delete_count as f32 / target_total_files as f32) * 100.0
    };

    if !config.enabled || delete_count == 0 {
        return SafetyCheck {
            blocked: false,
            reasons: Vec::new(),
            delete_count,
            delete_percent,
        };
    }

    let mut reasons = Vec::new();
    if delete_count > config.max_delete_count {
        reasons.push(format!(
            "Planned deletions ({delete_count}) exceed the configured limit ({}).",
            config.max_delete_count
        ));
    }

    // Percentage check only triggers when target has enough files (>= 5) to avoid
    // false positives on tiny test folders of 1-3 files.
    if target_total_files >= 5 && delete_percent > config.max_delete_percent as f32 {
        reasons.push(format!(
            "Planned deletions ({delete_percent:.1}% of {target_total_files} target files) exceed the configured limit ({}%).",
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
