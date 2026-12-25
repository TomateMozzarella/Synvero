import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AppInfo,
  AppPreferences,
  ConflictRecord,
  ConflictResolution,
  DiagnosticsSummary,
  ExecutionResult,
  JobConfig,
  JobOverview,
  RunRecord,
  SyncPlan,
} from "./ipc.generated";

export const api = {
  getAppInfo: () => invoke<AppInfo>("get_app_info"),
  getPreferences: () => invoke<AppPreferences>("get_preferences"),
  updatePreferences: (prefs: AppPreferences) =>
    invoke<AppPreferences>("update_preferences", { prefs }),
  listJobOverviews: () => invoke<JobOverview[]>("list_job_overviews"),
  upsertJob: (job: JobConfig) => invoke<JobConfig>("upsert_job", { job }),
  deleteJob: (jobId: string) => invoke<void>("delete_job", { jobId }),
  initTargetMarker: (targetPath: string, markerId?: string | null) =>
    invoke<string>("init_target_marker", {
      targetPath,
      markerId: markerId ?? null,
    }),
  previewJob: (jobId: string) => invoke<SyncPlan>("preview_job", { jobId }),
  executeJob: (jobId: string, allowGuardedDeletions: boolean) =>
    invoke<ExecutionResult>("execute_job", { jobId, allowGuardedDeletions }),
  listRuns: (jobId?: string | null, limit = 50) =>
    invoke<RunRecord[]>("list_runs", { jobId: jobId ?? null, limit }),
  exportConfigToml: () => invoke<string>("export_config_toml"),
  importConfigToml: (rawToml: string) =>
    invoke<number>("import_config_toml", { rawToml }),
  getRuntimePaused: () => invoke<boolean>("get_runtime_paused"),
  setRuntimePaused: (paused: boolean) =>
    invoke<boolean>("set_runtime_paused", { paused }),
  getDiagnostics: () => invoke<DiagnosticsSummary>("get_diagnostics"),
  testNtfy: () => invoke<void>("test_ntfy"),
  listConflicts: (jobId?: string | null) =>
    invoke<ConflictRecord[]>("list_conflicts", { jobId: jobId ?? null }),
  resolveConflict: (conflictId: string, resolution: ConflictResolution) =>
    invoke<void>("resolve_conflict", { conflictId, resolution }),
  pickDirectory: async (): Promise<string | null> => {
    const selected = await open({ directory: true, multiple: false });
    return typeof selected === "string" ? selected : null;
  },
};

export function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / Math.pow(1024, idx);
  return `${value >= 10 || idx === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[idx]}`;
}
