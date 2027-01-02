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
    /// User-defined per-event action matrix (`JobConfig::custom_rules`).
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum CustomAction {
    #[default]
    None,
    CopyToTarget,
    CopyToSource,
    DeleteTarget,
    DeleteSource,
    KeepBoth,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CustomSyncRules {
    #[serde(default = "default_copy_to_target")]
    pub source_only: CustomAction,
    #[serde(default)]
    pub target_only: CustomAction,
    #[serde(default = "default_copy_to_target")]
    pub source_newer: CustomAction,
    #[serde(default)]
    pub target_newer: CustomAction,
    #[serde(default)]
    pub deleted_on_source: CustomAction,
    #[serde(default)]
    pub deleted_on_target: CustomAction,
}

fn default_copy_to_target() -> CustomAction {
    CustomAction::CopyToTarget
}

impl Default for CustomSyncRules {
    fn default() -> Self {
        Self {
            source_only: CustomAction::CopyToTarget,
            target_only: CustomAction::None,
            source_newer: CustomAction::CopyToTarget,
            target_newer: CustomAction::None,
            deleted_on_source: CustomAction::None,
            deleted_on_target: CustomAction::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum SymlinkPolicy {
    /// Ignore symbolic links during scan (safest default).
    #[default]
    Ignore,
    /// Follow symbolic links and copy their target file contents.
    Follow,
    /// Copy symbolic links as links where supported.
    CopyLink,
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
    /// Automatically skip transient Office/LibreOffice lock files (`~$*`, `.~lock.*#`,
    /// `~WRL*.tmp`) and active browser downloads (`*.crdownload`, `*.part`).
    #[serde(default = "default_true")]
    pub ignore_temp_lock_files: bool,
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
                ".~lock.*#".to_string(),
            ],
            ignore_temp_lock_files: true,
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
    /// Syncthing-inspired staggered versioning (fine-grained recent -> hourly -> daily -> weekly).
    StaggeredVersioning {
        folder_name: String,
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
    /// Calendar schedule (daily at HH:MM, specific weekdays 1=Mon..7=Sun, or days of month 1..31).
    Schedule {
        hour: u8,
        minute: u8,
        /// 1 = Monday .. 7 = Sunday; empty means every weekday.
        #[serde(default)]
        days_of_week: Vec<u8>,
        /// 1..=31; empty means every day of the month.
        #[serde(default)]
        days_of_month: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct HooksConfig {
    /// Optional MAC address (e.g. "AA:BB:CC:DD:EE:FF") to wake a sleeping NAS via Wake-on-LAN before syncing.
    #[serde(default)]
    pub wol_mac: Option<String>,
    /// Seconds to wait/probe after sending the Wake-on-LAN packet.
    #[serde(default = "default_wol_wait_secs")]
    pub wol_wait_secs: u32,
    /// Optional shell command executed before syncing starts.
    #[serde(default)]
    pub pre_sync_command: Option<String>,
    /// Optional shell command executed after a successful sync.
    #[serde(default)]
    pub post_sync_command: Option<String>,
    /// Optional shell command executed if a sync fails or encounters errors.
    #[serde(default)]
    pub on_error_command: Option<String>,
}

fn default_wol_wait_secs() -> u32 {
    15
}

impl Default for HooksConfig {
    fn default() -> Self {
        Self {
            wol_mac: None,
            wol_wait_secs: default_wol_wait_secs(),
            pre_sync_command: None,
            post_sync_command: None,
            on_error_command: None,
        }
    }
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
    /// Optional additional target endpoints (1 source -> multiple targets in a single job).
    #[serde(default)]
    pub extra_targets: Vec<EndpointConfig>,
    pub mode: SyncMode,
    /// Optional custom per-event rules used when `mode == SyncMode::Custom`.
    #[serde(default)]
    pub custom_rules: Option<CustomSyncRules>,
    #[serde(default)]
    pub compare_method: CompareMethod,
    #[serde(default)]
    pub symlink_policy: SymlinkPolicy,
    /// Preserve file permissions/read-only flags when copying.
    #[serde(default)]
    pub preserve_permissions: bool,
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
    #[serde(default)]
    pub hooks: HooksConfig,
    /// Minimum free disk space required on the target in MB (0 = disabled).
    #[serde(default = "default_min_free_space_mb")]
    #[ts(type = "number")]
    pub min_free_space_mb: u64,
    /// Detect renamed/moved files on target and rename in place instead of delete + re-copy.
    #[serde(default = "default_true")]
    pub detect_renames: bool,
    /// Optional process name (e.g. "thunderbird.exe") whose exit triggers a sync.
    #[serde(default)]
    pub app_exit_process: Option<String>,
    /// Trigger an automatic catch-up sync when the computer wakes from sleep/standby.
    #[serde(default)]
    pub trigger_on_resume: bool,
    /// Defer automatic background runs while running on battery power.
    #[serde(default)]
    pub pause_on_battery: bool,
    /// Timestamp comparison tolerance in seconds (default 2s for FAT32/exFAT/SMB).
    #[serde(default = "default_timestamp_tolerance_secs")]
    pub timestamp_tolerance_secs: u32,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_min_free_space_mb() -> u64 {
    100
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
    RenameOnTarget,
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
    #[serde(default)]
    pub source_hash: Option<String>,
    #[serde(default)]
    pub target_hash: Option<String>,
    #[ts(type = "number")]
    pub detected_at_ms: i64,
}

/// Generates a unique per-target action identifier for selective preview execution.
pub fn plan_item_action_id(target_scope: &str, action: ActionKind, relative_path: &str) -> String {
    format!("{target_scope}|{action:?}|{relative_path}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PlanItem {
    pub relative_path: String,
    /// Set for `RenameOnTarget` actions: original path on target to rename from.
    #[serde(default)]
    pub from_relative_path: Option<String>,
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
    /// Target scope identifier (`None` for primary target; extra target path for fan-out items).
    #[serde(default)]
    pub target_id: Option<String>,
    /// Unique per-target action identifier (`<target_scope>|<action>|<relative_path>`).
    #[serde(default)]
    pub action_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
pub struct PlanSummary {
    pub total_actions: u32,
    pub files_to_copy: u32,
    pub files_to_update: u32,
    pub files_to_delete: u32,
    #[serde(default)]
    pub files_to_rename: u32,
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
    #[serde(default)]
    pub fingerprint: String,
    pub items: Vec<PlanItem>,
    pub summary: PlanSummary,
    pub safety: SafetyCheck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Succeeded,
    PartialFailure,
    Cancelled,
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
pub struct NotificationEventsConfig {
    #[serde(default = "default_true")]
    pub on_error: bool,
    #[serde(default = "default_true")]
    pub on_target_offline: bool,
    #[serde(default = "default_true")]
    pub on_target_reconnected: bool,
    #[serde(default = "default_true")]
    pub on_conflict: bool,
    #[serde(default = "default_true")]
    pub on_safety_blocked: bool,
    #[serde(default)]
    pub on_sync_completed: bool,
    #[serde(default = "default_true")]
    pub on_update_available: bool,
}

impl Default for NotificationEventsConfig {
    fn default() -> Self {
        Self {
            on_error: true,
            on_target_offline: true,
            on_target_reconnected: true,
            on_conflict: true,
            on_safety_blocked: true,
            on_sync_completed: false,
            on_update_available: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct GotifyConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub server_url: String,
    #[serde(default = "default_gotify_priority")]
    pub priority: u32,
    /// Indicates whether the app token is stored securely in OS Credential Manager.
    #[serde(default)]
    pub token_configured: bool,
}

fn default_gotify_priority() -> u32 {
    5
}

impl Default for GotifyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            server_url: String::new(),
            priority: default_gotify_priority(),
            token_configured: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum WebhookFormat {
    #[default]
    GenericJson,
    Discord,
    Slack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
pub struct WebhookConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub format: WebhookFormat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct EmailConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub smtp_host: String,
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub from_address: String,
    #[serde(default)]
    pub to_address: String,
    #[serde(default = "default_true")]
    pub use_starttls: bool,
    /// Indicates whether the SMTP password is stored securely in OS Credential Manager.
    #[serde(default)]
    pub password_configured: bool,
}

fn default_smtp_port() -> u16 {
    587
}

impl Default for EmailConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            smtp_host: String::new(),
            smtp_port: default_smtp_port(),
            username: String::new(),
            from_address: String::new(),
            to_address: String::new(),
            use_starttls: true,
            password_configured: false,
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
    pub reduce_motion: bool,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default = "default_true")]
    pub check_updates_on_startup: bool,
    #[serde(default = "default_true")]
    pub start_on_boot: bool,
    #[serde(default)]
    pub start_minimized_to_tray: bool,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// Delegate background syncing to the standalone headless `synvero-daemon` process.
    #[serde(default = "default_true")]
    pub use_background_daemon: bool,
    #[serde(default = "default_true")]
    pub desktop_toasts: bool,
    #[serde(default)]
    pub notification_events: NotificationEventsConfig,
    #[serde(default)]
    pub ntfy: NtfyConfig,
    #[serde(default)]
    pub gotify: GotifyConfig,
    #[serde(default)]
    pub webhook: WebhookConfig,
    #[serde(default)]
    pub email: EmailConfig,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            language: LanguagePreference::En,
            theme: ThemePreference::System,
            reduce_motion: false,
            onboarding_completed: false,
            check_updates_on_startup: true,
            start_on_boot: true,
            start_minimized_to_tray: false,
            close_to_tray: true,
            use_background_daemon: true,
            desktop_toasts: true,
            notification_events: NotificationEventsConfig::default(),
            ntfy: NtfyConfig::default(),
            gotify: GotifyConfig::default(),
            webhook: WebhookConfig::default(),
            email: EmailConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AppInfo {
    pub version: String,
    pub platform: String,
    pub portable_mode: bool,
    pub config_path: String,
    pub data_dir: String,
    pub logs_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub release_notes: String,
    #[serde(default)]
    pub asset_name: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SyncProgressEvent {
    pub job_id: String,
    pub current_file: Option<String>,
    pub completed_files: u32,
    pub total_files: u32,
    #[ts(type = "number")]
    pub bytes_transferred: u64,
    #[ts(type = "number")]
    pub total_bytes: u64,
    #[ts(type = "number")]
    pub bytes_per_sec: u64,
    pub eta_secs: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct QuickFolderEntry {
    pub label: String,
    pub path: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DirectoryEntry {
    pub name: String,
    pub path: String,
    #[serde(default = "default_true")]
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ArchivedVersionEntry {
    pub relative_path: String,
    pub archived_relative_path: String,
    #[ts(type = "number")]
    pub size: u64,
    #[ts(type = "number")]
    pub archived_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ConfigExportScope {
    All,
    JobsOnly,
    PreferencesOnly,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
pub struct DaemonStatus {
    pub running: bool,
    pub pid: Option<u32>,
    #[ts(type = "number")]
    pub uptime_secs: u64,
    pub active_jobs: u32,
    pub paused: bool,
    #[serde(default)]
    #[ts(type = "number | null")]
    pub memory_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DailyTransferStat {
    pub date: String,
    pub runs: u32,
    pub files_synced: u32,
    #[ts(type = "number")]
    pub bytes_transferred: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct JobTransferStat {
    pub job_id: String,
    pub job_name: String,
    pub total_runs: u32,
    pub total_files: u32,
    #[ts(type = "number")]
    pub total_bytes: u64,
    pub error_runs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
pub struct SyncStatistics {
    pub total_runs: u32,
    pub succeeded_runs: u32,
    pub failed_runs: u32,
    pub total_files_copied: u32,
    pub total_files_updated: u32,
    pub total_files_deleted: u32,
    #[ts(type = "number")]
    pub total_bytes_transferred: u64,
    pub daily: Vec<DailyTransferStat>,
    pub by_job: Vec<JobTransferStat>,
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
