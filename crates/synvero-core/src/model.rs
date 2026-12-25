use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    /// Copy new and modified files from source to target; never deletes on target.
    Update,
    /// Make target match source exactly (copies, updates, and deletes extra target files).
    Mirror,
    /// Copy only files that do not yet exist on target.
    AddOnly,
    /// Copy missing or modified files from target back to source.
    Restore,
    /// 3-way bidirectional sync using the SQLite baseline to propagate changes and deletions safely.
    TwoWay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompareMethod {
    #[default]
    SizeAndTime,
    ContentHash,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct EndpointConfig {
    pub path: String,
    #[serde(default)]
    pub expected_marker_id: Option<String>,
    #[serde(default)]
    pub require_marker: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FilterConfig {
    #[serde(default)]
    pub include_globs: Vec<String>,
    #[serde(default)]
    pub exclude_globs: Vec<String>,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            include_globs: Vec::new(),
            exclude_globs: vec![
                "Thumbs.db".to_string(),
                "desktop.ini".to_string(),
                ".DS_Store".to_string(),
                "~$*".to_string(),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DeletionGuardConfig {
    pub enabled: bool,
    pub max_delete_count: u32,
    pub max_delete_percent: u8,
}

impl Default for DeletionGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_delete_count: 100,
            max_delete_percent: 20,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "policy", rename_all = "snake_case")]
pub enum DeletionPolicy {
    /// Permanently remove deleted or overwritten files.
    Permanent,
    /// Move deleted or overwritten files to the OS Recycle Bin / Trash.
    RecycleBin,
    /// Archive deleted or overwritten files inside a versioned subfolder with retention limits.
    Versioning {
        folder_name: String,
        max_versions: u32,
        max_age_days: u32,
    },
}

impl Default for DeletionPolicy {
    fn default() -> Self {
        Self::Versioning {
            folder_name: crate::paths::DEFAULT_VERSIONS_DIR.to_string(),
            max_versions: 5,
            max_age_days: 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TransferConfig {
    /// Number of parallel file transfer workers (1..=16).
    pub concurrency: u32,
    /// Optional global bandwidth cap in KB/s (null = unlimited).
    #[ts(type = "number | null")]
    pub bandwidth_limit_kbps: Option<u64>,
    /// Number of automatic retries when a file is locked or temporarily busy.
    pub max_retries: u32,
    /// Base delay in milliseconds before retrying a locked file (uses exponential backoff).
    #[ts(type = "number")]
    pub retry_delay_ms: u64,
}

impl Default for TransferConfig {
    fn default() -> Self {
        Self {
            concurrency: 4,
            bandwidth_limit_kbps: None,
            max_retries: 3,
            retry_delay_ms: 400,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TriggerConfig {
    #[default]
    Manual,
    Realtime {
        /// Quiet window in seconds after the last file change before syncing.
        debounce_secs: u32,
        /// Optional periodic catch-up scan interval in minutes (0 = disabled).
        fallback_scan_minutes: u32,
    },
    Interval {
        every_minutes: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    /// Record conflicts in the Conflict Center for explicit user resolution.
    #[default]
    Manual,
    /// Automatically keep whichever side was modified more recently.
    KeepNewest,
    /// Always prefer the source version.
    KeepSource,
    /// Always prefer the target version.
    KeepTarget,
    /// Preserve both versions by saving the target copy with a conflict suffix.
    KeepBoth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct JobConfig {
    pub id: String,
    pub name: String,
    pub source: EndpointConfig,
    pub target: EndpointConfig,
    pub mode: SyncMode,
    #[serde(default)]
    pub compare_method: CompareMethod,
    #[serde(default)]
    pub filters: FilterConfig,
    #[serde(default)]
    pub deletion_guard: DeletionGuardConfig,
    #[serde(default)]
    pub deletion_policy: DeletionPolicy,
    #[serde(default)]
    pub transfer: TransferConfig,
    #[serde(default)]
    pub trigger: TriggerConfig,
    #[serde(default)]
    pub conflict_policy: ConflictPolicy,
    /// Timestamp comparison tolerance in seconds (default 2s for FAT32/exFAT/SMB).
    #[serde(default = "default_timestamp_tolerance_secs")]
    pub timestamp_tolerance_secs: u32,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_timestamp_tolerance_secs() -> u32 {
    2
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FileEntry {
    pub relative_path: String,
    #[ts(type = "number")]
    pub size: u64,
    #[ts(type = "number")]
    pub modified_ms: i64,
    pub hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BaselineEntry {
    pub relative_path: String,
    #[ts(type = "number")]
    pub size: u64,
    #[ts(type = "number")]
    pub modified_ms: i64,
    pub hash: Option<String>,
    #[ts(type = "number")]
    pub synced_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProbeStatus {
    Ready { marker_id: Option<String> },
    TargetUnavailable { reason: String },
    TargetIdentityMismatch {
        expected: String,
        actual: Option<String>,
    },
}

impl ProbeStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, ProbeStatus::Ready { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    CopyToTarget,
    UpdateTarget,
    DeleteFromTarget,
    CopyToSource,
    UpdateSource,
    DeleteFromSource,
    KeepBoth,
    Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    BothModified,
    BothCreatedDifferent,
    ModifiedOnSourceDeletedOnTarget,
    DeletedOnSourceModifiedOnTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    KeepSource,
    KeepTarget,
    KeepBoth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ConflictRecord {
    pub id: String,
    pub job_id: String,
    pub job_name: String,
    pub relative_path: String,
    pub kind: ConflictKind,
    #[ts(type = "number | null")]
    pub source_size: Option<u64>,
    #[ts(type = "number | null")]
    pub source_modified_ms: Option<i64>,
    #[ts(type = "number | null")]
    pub target_size: Option<u64>,
    #[ts(type = "number | null")]
    pub target_modified_ms: Option<i64>,
    #[ts(type = "number")]
    pub detected_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PlanItem {
    pub relative_path: String,
    pub action: ActionKind,
    #[ts(type = "number | null")]
    pub source_size: Option<u64>,
    #[ts(type = "number | null")]
    pub target_size: Option<u64>,
    #[ts(type = "number | null")]
    pub source_modified_ms: Option<i64>,
    #[ts(type = "number | null")]
    pub target_modified_ms: Option<i64>,
    pub conflict_kind: Option<ConflictKind>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
pub struct PlanSummary {
    pub total_actions: u32,
    pub files_to_copy: u32,
    pub files_to_update: u32,
    pub files_to_delete: u32,
    pub conflicts_detected: u32,
    #[ts(type = "number")]
    pub bytes_to_transfer: u64,
    pub unchanged_files: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS, Default)]
pub struct SafetyCheck {
    pub blocked: bool,
    pub reasons: Vec<String>,
    pub delete_count: u32,
    pub delete_percent: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SyncPlan {
    pub job_id: String,
    pub mode: SyncMode,
    #[ts(type = "number")]
    pub generated_at_ms: i64,
    pub items: Vec<PlanItem>,
    pub summary: PlanSummary,
    pub safety: SafetyCheck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Succeeded,
    PartialFailure,
    BlockedBySafety,
    TargetUnavailable,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RunRecord {
    pub id: String,
    pub job_id: String,
    pub job_name: String,
    pub mode: SyncMode,
    #[ts(type = "number")]
    pub started_at_ms: i64,
    #[ts(type = "number")]
    pub finished_at_ms: i64,
    pub status: RunStatus,
    pub files_copied: u32,
    pub files_updated: u32,
    pub files_deleted: u32,
    #[ts(type = "number")]
    pub bytes_transferred: u64,
    pub error_count: u32,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RunErrorItem {
    pub relative_path: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ExecutionResult {
    pub run: RunRecord,
    pub errors: Vec<RunErrorItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum LanguagePreference {
    #[default]
    En,
    De,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct NtfyConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_ntfy_server")]
    pub server_url: String,
    #[serde(default)]
    pub topic: String,
    #[serde(default = "default_true")]
    pub notify_on_error: bool,
    #[serde(default)]
    pub notify_on_success: bool,
}

fn default_ntfy_server() -> String {
    "https://ntfy.sh".to_string()
}

impl Default for NtfyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            server_url: default_ntfy_server(),
            topic: String::new(),
            notify_on_error: true,
            notify_on_success: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AppPreferences {
    #[serde(default)]
    pub language: LanguagePreference,
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default)]
    pub start_on_boot: bool,
    #[serde(default)]
    pub start_minimized_to_tray: bool,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub ntfy: NtfyConfig,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            language: LanguagePreference::En,
            theme: ThemePreference::System,
            start_on_boot: false,
            start_minimized_to_tray: false,
            close_to_tray: true,
            ntfy: NtfyConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AppInfo {
    pub version: String,
    pub portable_mode: bool,
    pub config_path: String,
    pub data_dir: String,
    pub logs_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum RuntimeJobPhase {
    #[default]
    ManualOnly,
    Watching,
    WaitingForTarget {
        retry_in_secs: u32,
        attempt: u32,
        reason: String,
    },
    Syncing,
    Paused,
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RuntimeJobSnapshot {
    pub job_id: String,
    pub phase: RuntimeJobPhase,
    #[ts(type = "number | null")]
    pub last_event_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DiagnosticsSummary {
    pub logs_dir: String,
    pub latest_log_file: Option<String>,
    pub crash_reports: Vec<String>,
    pub recent_log_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct JobOverview {
    pub job: JobConfig,
    pub source_probe: ProbeStatus,
    pub target_probe: ProbeStatus,
    pub last_run: Option<RunRecord>,
    pub runtime: RuntimeJobSnapshot,
    pub open_conflicts: u32,
}
