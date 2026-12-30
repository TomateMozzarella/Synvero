import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AppInfo,
  AppPreferences,
  ArchivedVersionEntry,
  ConfigExportScope,
  ConflictRecord,
  ConflictResolution,
  DaemonStatus,
  DiagnosticsSummary,
  DirectoryEntry,
  ExecutionResult,
  JobConfig,
  JobOverview,
  QuickFolderEntry,
  RunRecord,
  SyncPlan,
  SyncProgressEvent,
  SyncStatistics,
  UpdateCheckResult,
} from "./ipc.generated";

export const api = {
  getAppInfo: () => invoke<AppInfo>("get_app_info"),
  getPreferences: () => invoke<AppPreferences>("get_preferences"),
  updatePreferences: (prefs: AppPreferences) =>
    invoke<AppPreferences>("update_preferences", { prefs }),
  setNotificationSecret: (key: string, value: string) =>
    invoke<void>("set_notification_secret", { key, value }),
  testNotificationProvider: (provider: string) =>
    invoke<void>("test_notification_provider", { provider }),
  listJobOverviews: () => invoke<JobOverview[]>("list_job_overviews"),
  upsertJob: (job: JobConfig) => invoke<JobConfig>("upsert_job", { job }),
  deleteJob: (jobId: string) => invoke<void>("delete_job", { jobId }),
  initTargetMarker: (targetPath: string, markerId?: string | null) =>
    invoke<string>("init_target_marker", {
      targetPath,
      markerId: markerId ?? null,
    }),
  previewJob: (jobId: string) => invoke<SyncPlan>("preview_job", { jobId }),
  executeJob: (
    jobId: string,
    allowGuardedDeletions: boolean,
    skipPaths?: string[],
    expectedPlanFingerprint?: string | null
  ) =>
    invoke<ExecutionResult>("execute_job", {
      jobId,
      allowGuardedDeletions,
      skipPaths: skipPaths && skipPaths.length > 0 ? skipPaths : null,
      expectedPlanFingerprint: expectedPlanFingerprint ?? null,
    }),
  cancelJob: (jobId: string) => invoke<boolean>("cancel_job", { jobId }),
  listRuns: (jobId?: string | null, limit = 50) =>
    invoke<RunRecord[]>("list_runs", { jobId: jobId ?? null, limit }),
  exportConfigToml: (scope: ConfigExportScope = "all", password?: string) =>
    invoke<string>("export_config_toml", {
      scope,
      password: password && password.length > 0 ? password : null,
    }),
  importConfigToml: (rawToml: string, scope: ConfigExportScope = "all", password?: string) =>
    invoke<number>("import_config_toml", {
      rawToml,
      scope,
      password: password && password.length > 0 ? password : null,
    }),
  getRuntimePaused: () => invoke<boolean>("get_runtime_paused"),
  setRuntimePaused: (paused: boolean) =>
    invoke<boolean>("set_runtime_paused", { paused }),
  getDiagnostics: () => invoke<DiagnosticsSummary>("get_diagnostics"),
  checkForUpdates: () => invoke<UpdateCheckResult>("check_for_updates"),
  installUpdate: () => invoke<string>("install_update"),
  getQuickFolders: () => invoke<QuickFolderEntry[]>("get_quick_folders"),
  listSubdirectories: (path: string) =>
    invoke<DirectoryEntry[]>("list_subdirectories", { path }),
  listArchivedVersions: (jobId: string) =>
    invoke<ArchivedVersionEntry[]>("list_archived_versions", { jobId }),
  restoreArchivedVersion: (
    jobId: string,
    archivedRelativePath: string,
    originalRelativePath: string
  ) =>
    invoke<void>("restore_archived_version", {
      jobId,
      archivedRelativePath,
      originalRelativePath,
    }),
  undoLastRun: (jobId: string) => invoke<number>("undo_last_run", { jobId }),
  getStatistics: () => invoke<SyncStatistics>("get_statistics"),
  getDaemonStatus: () => invoke<DaemonStatus>("get_daemon_status"),
  startDaemon: () => invoke<DaemonStatus>("start_daemon"),
  stopDaemon: () => invoke<void>("stop_daemon"),
  openExternalUrl: (url: string) => invoke<void>("open_external_url", { url }),
  openInExplorer: (path: string) => invoke<void>("open_in_explorer", { path }),
  listConflicts: (jobId?: string | null) =>
    invoke<ConflictRecord[]>("list_conflicts", { jobId: jobId ?? null }),
  resolveConflict: (conflictId: string, resolution: ConflictResolution) =>
    invoke<void>("resolve_conflict", { conflictId, resolution }),
  saveRemoteEndpointSecret: (uri: string, password: string) =>
    invoke<void>("save_remote_endpoint_secret", { uri, password }),
  testRemoteEndpoint: (uri: string, password?: string | null) =>
    invoke<string>("test_remote_endpoint", { uri, password: password ?? null }),
  pickDirectory: async (): Promise<string | null> => {
    const selected = await open({ directory: true, multiple: false });
    return typeof selected === "string" ? selected : null;
  },
  pickFile: async (): Promise<string | null> => {
    const selected = await open({ directory: false, multiple: false });
    return typeof selected === "string" ? selected : null;
  },
  onSyncProgress: (cb: (event: SyncProgressEvent) => void): Promise<UnlistenFn> =>
    listen<SyncProgressEvent>("synvero://sync-progress", (e) => cb(e.payload)),
  onUpdateProgress: (cb: (event: UpdateProgressEvent) => void): Promise<UnlistenFn> =>
    listen<UpdateProgressEvent>("synvero://update-progress", (e) => cb(e.payload)),
};

export interface UpdateProgressEvent {
  phase: "downloading" | "verifying" | "installing" | string;
  downloaded_bytes: number;
  total_bytes: number | null;
  percent: number;
}

export function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / Math.pow(1024, idx);
  return `${value >= 10 || idx === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[idx]}`;
}

export function formatEta(secs: number | null): string {
  if (secs === null || secs <= 0) return "";
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  const rem = secs % 60;
  return `${mins}m ${rem}s`;
}
