import { useCallback, useEffect, useRef, useState } from "react";
import {
  Activity,
  AlertTriangle,
  Bell,
  Download,
  Eye,
  FileWarning,
  FolderSync,
  LayoutDashboard,
  Pause,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Settings,
  Trash2,
  Upload,
} from "lucide-react";
import type {
  AppInfo,
  AppPreferences,
  ConflictRecord,
  ConflictResolution,
  DiagnosticsSummary,
  JobConfig,
  JobOverview,
  ProbeStatus,
  RunErrorItem,
  RunRecord,
  RuntimeJobPhase,
  SyncPlan,
} from "./lib/ipc.generated";
import { api, formatBytes } from "./lib/api";
import { getTranslations } from "./i18n/translations";
import { JobWizardModal } from "./components/JobWizardModal";
import { PreviewDrawer } from "./components/PreviewDrawer";

type NavTab = "overview" | "conflicts" | "activity" | "settings";

const DEFAULT_PREFS: AppPreferences = {
  language: "en",
  theme: "system",
  start_on_boot: false,
  start_minimized_to_tray: false,
  close_to_tray: true,
  ntfy: {
    enabled: false,
    server_url: "https://ntfy.sh",
    topic: "",
    notify_on_error: true,
    notify_on_success: false,
  },
};

export default function App() {
  const [tab, setTab] = useState<NavTab>("overview");
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [prefs, setPrefs] = useState<AppPreferences>(DEFAULT_PREFS);
  const [overviews, setOverviews] = useState<JobOverview[]>([]);
  const [conflicts, setConflicts] = useState<ConflictRecord[]>([]);
  const [resolvingId, setResolvingId] = useState<string | null>(null);
  const [runs, setRuns] = useState<RunRecord[]>([]);
  const [runtimePaused, setRuntimePaused] = useState(false);
  const [diagnostics, setDiagnostics] = useState<DiagnosticsSummary | null>(null);
  const [loading, setLoading] = useState(true);
  const [bannerError, setBannerError] = useState<string | null>(null);
  const [bannerInfo, setBannerInfo] = useState<string | null>(null);
  const [lastTransferErrors, setLastTransferErrors] = useState<RunErrorItem[]>([]);

  const [wizardOpen, setWizardOpen] = useState(false);
  const [editingJob, setEditingJob] = useState<JobConfig | null>(null);
  const [activePreview, setActivePreview] = useState<{ job: JobConfig; plan: SyncPlan } | null>(
    null
  );
  const [executingJobId, setExecutingJobId] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const t = getTranslations(prefs.language);

  useEffect(() => {
    const root = document.documentElement;
    const apply = () => {
      const dark =
        prefs.theme === "dark" ||
        (prefs.theme === "system" && window.matchMedia("(prefers-color-scheme: dark)").matches);
      root.classList.toggle("dark", dark);
    };
    apply();
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [prefs.theme]);

  const reloadAll = useCallback(async () => {
    setLoading(true);
    setBannerError(null);
    try {
      const [info, loadedPrefs, jobs, history, paused, diag, openConflicts] = await Promise.all([
        api.getAppInfo(),
        api.getPreferences(),
        api.listJobOverviews(),
        api.listRuns(null, 50),
        api.getRuntimePaused(),
        api.getDiagnostics(),
        api.listConflicts(null),
      ]);
      setAppInfo(info);
      setPrefs(loadedPrefs);
      setOverviews(jobs);
      setRuns(history);
      setRuntimePaused(paused);
      setDiagnostics(diag);
      setConflicts(openConflicts);
    } catch (err) {
      setBannerError(String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  const handleResolveConflict = async (conflictId: string, resolution: ConflictResolution) => {
    setResolvingId(conflictId);
    setBannerError(null);
    try {
      await api.resolveConflict(conflictId, resolution);
      await reloadAll();
    } catch (err) {
      setBannerError(String(err));
    } finally {
      setResolvingId(null);
    }
  };

  useEffect(() => {
    void reloadAll();
  }, [reloadAll]);

  // Periodically refresh live runtime states (Watching / WaitingForTarget / Syncing) while on Overview.
  useEffect(() => {
    if (tab !== "overview") return;
    const timer = window.setInterval(async () => {
      try {
        const [jobs, paused] = await Promise.all([api.listJobOverviews(), api.getRuntimePaused()]);
        setOverviews(jobs);
        setRuntimePaused(paused);
      } catch {
        // Ignore transient poll errors
      }
    }, 4000);
    return () => window.clearInterval(timer);
  }, [tab]);

  const handleUpdatePrefs = async (next: AppPreferences) => {
    setPrefs(next);
    try {
      await api.updatePreferences(next);
    } catch (err) {
      setBannerError(String(err));
    }
  };

  const handleToggleRuntimePause = async () => {
    try {
      const next = await api.setRuntimePaused(!runtimePaused);
      setRuntimePaused(next);
      const jobs = await api.listJobOverviews();
      setOverviews(jobs);
    } catch (err) {
      setBannerError(String(err));
    }
  };

  const handlePreview = async (job: JobConfig) => {
    setBannerError(null);
    setBannerInfo(null);
    try {
      const plan = await api.previewJob(job.id);
      setActivePreview({ job, plan });
    } catch (err) {
      setBannerError(String(err));
    }
  };

  const handleExecute = async (job: JobConfig, allowGuardedDeletions: boolean) => {
    setExecutingJobId(job.id);
    setBannerError(null);
    setBannerInfo(null);
    setLastTransferErrors([]);
    try {
      const res = await api.executeJob(job.id, allowGuardedDeletions);
      if (res.errors.length > 0) {
        setLastTransferErrors(res.errors);
      }
      setActivePreview(null);
      await reloadAll();
    } catch (err) {
      setBannerError(String(err));
    } finally {
      setExecutingJobId(null);
    }
  };

  const handleDeleteJob = async (jobId: string) => {
    if (!window.confirm(t.confirmDeleteJob)) return;
    try {
      await api.deleteJob(jobId);
      await reloadAll();
    } catch (err) {
      setBannerError(String(err));
    }
  };

  const handleExportConfig = async () => {
    setBannerError(null);
    setBannerInfo(null);
    try {
      const toml = await api.exportConfigToml();
      const blob = new Blob([toml], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "synvero-config.toml";
      a.click();
      URL.revokeObjectURL(url);
    } catch (err) {
      setBannerError(String(err));
    }
  };

  const handleImportFileChange = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    setBannerError(null);
    setBannerInfo(null);
    try {
      const raw = await file.text();
      await api.importConfigToml(raw);
      await reloadAll();
      setBannerInfo(t.importSuccess);
    } catch (err) {
      setBannerError(String(err));
    }
  };

  const handleTestNtfy = async () => {
    setBannerError(null);
    setBannerInfo(null);
    try {
      await api.updatePreferences(prefs);
      await api.testNtfy();
      setBannerInfo(t.ntfyTestSent);
    } catch (err) {
      setBannerError(String(err));
    }
  };

  const readyCount = overviews.filter(
    (o) => o.source_probe.status === "ready" && o.target_probe.status === "ready"
  ).length;

  const renderProbeBadge = (probe: ProbeStatus) => {
    if (probe.status === "ready") {
      return (
        <span className="inline-flex items-center gap-1.5 rounded-full bg-emerald-100 px-2.5 py-0.5 text-xs font-medium text-emerald-700 dark:bg-emerald-950/60 dark:text-emerald-300">
          <span className="h-1.5 w-1.5 rounded-full bg-emerald-500" />
          {t.statusReady}
        </span>
      );
    }
    if (probe.status === "target_identity_mismatch") {
      return (
        <span className="inline-flex items-center gap-1.5 rounded-full bg-rose-100 px-2.5 py-0.5 text-xs font-medium text-rose-700 dark:bg-rose-950/60 dark:text-rose-300">
          <span className="h-1.5 w-1.5 rounded-full bg-rose-500" />
          {t.statusMismatch}
        </span>
      );
    }
    return (
      <span className="inline-flex items-center gap-1.5 rounded-full bg-amber-100 px-2.5 py-0.5 text-xs font-medium text-amber-800 dark:bg-amber-950/60 dark:text-amber-300">
        <span className="h-1.5 w-1.5 rounded-full bg-amber-500" />
        {t.statusOffline}
      </span>
    );
  };

  const renderRuntimeBadge = (phase: RuntimeJobPhase) => {
    if (phase.phase === "manual_only") return null;
    if (phase.phase === "watching") {
      return (
        <span className="rounded-full bg-blue-100 px-2.5 py-0.5 text-xs font-medium text-blue-700 dark:bg-blue-950/60 dark:text-blue-300">
          {t.runtimeWatching}
        </span>
      );
    }
    if (phase.phase === "syncing") {
      return (
        <span className="rounded-full bg-indigo-100 px-2.5 py-0.5 text-xs font-medium text-indigo-700 dark:bg-indigo-950/60 dark:text-indigo-300">
          {t.runtimeSyncing}
        </span>
      );
    }
    if (phase.phase === "paused") {
      return (
        <span className="rounded-full bg-slate-200 px-2.5 py-0.5 text-xs font-medium text-slate-700 dark:bg-slate-800 dark:text-slate-300">
          {t.runtimePaused}
        </span>
      );
    }
    if (phase.phase === "waiting_for_target") {
      return (
        <span className="rounded-full bg-amber-100 px-2.5 py-0.5 text-xs font-medium text-amber-800 dark:bg-amber-950/60 dark:text-amber-300">
          {t.runtimeWaiting} ({phase.retry_in_secs}s · #{phase.attempt})
        </span>
      );
    }
    return (
      <span className="rounded-full bg-rose-100 px-2.5 py-0.5 text-xs font-medium text-rose-700 dark:bg-rose-950/60 dark:text-rose-300">
        {phase.message}
      </span>
    );
  };

  return (
    <div className="flex h-full bg-slate-50 text-slate-900 dark:bg-slate-950 dark:text-slate-100">
      <aside className="flex w-60 flex-col border-r border-slate-200 bg-white px-4 py-5 dark:border-slate-800 dark:bg-slate-900">
        <div className="mb-6 flex items-center gap-2.5 px-2">
          <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-gradient-to-br from-blue-600 to-indigo-600 text-white shadow-sm">
            <FolderSync className="h-5 w-5" />
          </div>
          <div>
            <div className="text-sm font-bold tracking-tight">Synvero</div>
            <div className="text-[11px] text-slate-500 dark:text-slate-400">{t.appTagline}</div>
          </div>
        </div>

        <nav className="flex-1 space-y-1">
          {(
            [
              ["overview", t.navOverview, LayoutDashboard],
              ["conflicts", t.navConflicts, AlertTriangle],
              ["activity", t.navActivity, Activity],
              ["settings", t.navSettings, Settings],
            ] as const
          ).map(([key, label, Icon]) => (
            <button
              key={key}
              type="button"
              onClick={() => setTab(key)}
              className={`flex w-full items-center justify-between rounded-xl px-3 py-2 text-sm font-medium transition ${
                tab === key
                  ? "bg-blue-50 text-blue-700 dark:bg-blue-950/50 dark:text-blue-300"
                  : "text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
              }`}
            >
              <span className="flex items-center gap-2.5">
                <Icon className="h-4 w-4" />
                {label}
              </span>
              {key === "conflicts" && conflicts.length > 0 && (
                <span className="rounded-full bg-rose-600 px-2 py-0.5 text-[11px] font-semibold text-white">
                  {conflicts.length}
                </span>
              )}
            </button>
          ))}
        </nav>

        {appInfo && (
          <div className="rounded-xl bg-slate-100/80 px-3 py-2 text-[11px] text-slate-500 dark:bg-slate-800/60 dark:text-slate-400">
            v{appInfo.version} · {appInfo.portable_mode ? "Portable" : "Installed"}
          </div>
        )}
      </aside>

      <main className="flex-1 overflow-y-auto px-8 py-6">
        {bannerError && (
          <div className="mb-4 rounded-xl border border-rose-200 bg-rose-50 px-4 py-3 text-sm text-rose-700 dark:border-rose-900/60 dark:bg-rose-950/40 dark:text-rose-300">
            {bannerError}
          </div>
        )}

        {bannerInfo && (
          <div className="mb-4 rounded-xl border border-emerald-200 bg-emerald-50 px-4 py-3 text-sm text-emerald-700 dark:border-emerald-900/60 dark:bg-emerald-950/40 dark:text-emerald-300">
            {bannerInfo}
          </div>
        )}

        {lastTransferErrors.length > 0 && (
          <div className="mb-4 rounded-xl border border-amber-300 bg-amber-50 p-4 text-xs text-amber-900 dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-200">
            <div className="font-semibold">
              {t.partialErrorsTitle} ({lastTransferErrors.length})
            </div>
            <ul className="mt-2 max-h-36 space-y-1 overflow-y-auto font-mono">
              {lastTransferErrors.slice(0, 20).map((e) => (
                <li key={e.relative_path}>
                  {e.relative_path}: {e.message}
                </li>
              ))}
            </ul>
          </div>
        )}

        {tab === "overview" && (
          <div className="space-y-6">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h1 className="text-2xl font-semibold tracking-tight">{t.navOverview}</h1>
              <div className="flex flex-wrap gap-2">
                <button
                  type="button"
                  onClick={() => void handleToggleRuntimePause()}
                  className={`inline-flex items-center gap-1.5 rounded-xl border px-3.5 py-2 text-sm font-medium ${
                    runtimePaused
                      ? "border-amber-300 bg-amber-50 text-amber-800 dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-200"
                      : "border-slate-200 bg-white hover:bg-slate-50 dark:border-slate-800 dark:bg-slate-900 dark:hover:bg-slate-800"
                  }`}
                >
                  {runtimePaused ? <Play className="h-4 w-4" /> : <Pause className="h-4 w-4" />}
                  {runtimePaused ? t.resumeBackground : t.pauseBackground}
                </button>
                <button
                  type="button"
                  onClick={() => void reloadAll()}
                  className="inline-flex items-center gap-1.5 rounded-xl border border-slate-200 bg-white px-3.5 py-2 text-sm font-medium hover:bg-slate-50 dark:border-slate-800 dark:bg-slate-900 dark:hover:bg-slate-800"
                >
                  <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
                  {t.refresh}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setEditingJob(null);
                    setWizardOpen(true);
                  }}
                  className="inline-flex items-center gap-1.5 rounded-xl bg-blue-600 px-4 py-2 text-sm font-medium text-white shadow-xs hover:bg-blue-700"
                >
                  <Plus className="h-4 w-4" />
                  {t.newJob}
                </button>
              </div>
            </div>

            <div className="grid grid-cols-3 gap-4">
              <div className="rounded-2xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                <div className="text-xs text-slate-500">{t.totalJobs}</div>
                <div className="mt-1 text-2xl font-semibold">{overviews.length}</div>
              </div>
              <div className="rounded-2xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                <div className="text-xs text-slate-500">{t.readyTargets}</div>
                <div className="mt-1 text-2xl font-semibold">
                  {readyCount} / {overviews.length}
                </div>
              </div>
              <div className="rounded-2xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                <div className="text-xs text-slate-500">{t.lastRuns}</div>
                <div className="mt-1 text-2xl font-semibold">{runs.length}</div>
              </div>
            </div>

            {overviews.length === 0 ? (
              <div className="flex flex-col items-center justify-center rounded-2xl border border-dashed border-slate-300 bg-white/70 px-6 py-16 text-center dark:border-slate-800 dark:bg-slate-900/50">
                <FolderSync className="mb-3 h-10 w-10 text-blue-500" />
                <h2 className="text-base font-semibold">{t.emptyTitle}</h2>
                <p className="mt-1 max-w-md text-sm text-slate-500 dark:text-slate-400">
                  {t.emptySubtitle}
                </p>
                <button
                  type="button"
                  onClick={() => {
                    setEditingJob(null);
                    setWizardOpen(true);
                  }}
                  className="mt-5 inline-flex items-center gap-1.5 rounded-xl bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-700"
                >
                  <Plus className="h-4 w-4" />
                  {t.createFirstJob}
                </button>
              </div>
            ) : (
              <div className="space-y-3">
                {overviews.map(({ job, target_probe, last_run, runtime }) => (
                  <div
                    key={job.id}
                    className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs transition hover:border-slate-300 dark:border-slate-800 dark:bg-slate-900 dark:hover:border-slate-700"
                  >
                    <div className="flex flex-wrap items-start justify-between gap-4">
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-2">
                          <h3 className="text-base font-semibold">{job.name}</h3>
                          <span className="rounded-md bg-slate-100 px-2 py-0.5 text-[11px] font-medium uppercase tracking-wide text-slate-600 dark:bg-slate-800 dark:text-slate-300">
                            {job.mode}
                          </span>
                          {renderProbeBadge(target_probe)}
                          {renderRuntimeBadge(runtime.phase)}
                        </div>
                        <div className="mt-1.5 truncate font-mono text-xs text-slate-500 dark:text-slate-400">
                          {job.source.path} → {job.target.path}
                        </div>
                        <div className="mt-2 text-xs text-slate-500 dark:text-slate-400">
                          {t.lastSync}:{" "}
                          {last_run
                            ? `${new Date(last_run.finished_at_ms).toLocaleString()} (${last_run.status})`
                            : t.neverSynced}
                        </div>
                      </div>

                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          onClick={() => void handlePreview(job)}
                          className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 px-3 py-1.5 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                        >
                          <Eye className="h-3.5 w-3.5" />
                          {t.preview}
                        </button>
                        <button
                          type="button"
                          disabled={executingJobId === job.id || target_probe.status !== "ready"}
                          onClick={() => void handleExecute(job, false)}
                          className="inline-flex items-center gap-1.5 rounded-lg bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-40"
                        >
                          <Play className="h-3.5 w-3.5" />
                          {executingJobId === job.id ? t.executing : t.syncNow}
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            setEditingJob(job);
                            setWizardOpen(true);
                          }}
                          title={t.edit}
                          className="rounded-lg p-1.5 text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
                        >
                          <Pencil className="h-4 w-4" />
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleDeleteJob(job.id)}
                          title={t.delete}
                          className="rounded-lg p-1.5 text-slate-500 hover:bg-rose-50 hover:text-rose-600 dark:hover:bg-rose-950/40"
                        >
                          <Trash2 className="h-4 w-4" />
                        </button>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}

        {tab === "conflicts" && (
          <div className="space-y-4">
            <h1 className="text-2xl font-semibold tracking-tight">{t.conflictsTitle}</h1>
            {conflicts.length === 0 ? (
              <div className="rounded-2xl border border-slate-200 bg-white p-8 text-center text-sm text-slate-500 dark:border-slate-800 dark:bg-slate-900">
                {t.conflictsEmpty}
              </div>
            ) : (
              <div className="space-y-3">
                {conflicts.map((c) => (
                  <div
                    key={c.id}
                    className="rounded-2xl border border-amber-200 bg-white p-5 dark:border-amber-900/50 dark:bg-slate-900"
                  >
                    <div className="flex flex-wrap items-start justify-between gap-4">
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="text-xs font-semibold text-blue-600 dark:text-blue-400">
                            {c.job_name}
                          </span>
                          <span className="rounded-full bg-amber-100 px-2 py-0.5 text-[11px] font-medium text-amber-800 dark:bg-amber-950/60 dark:text-amber-300">
                            {c.kind}
                          </span>
                        </div>
                        <div className="mt-1 truncate font-mono text-sm font-medium">
                          {c.relative_path}
                        </div>
                        <div className="mt-2 grid grid-cols-2 gap-4 text-xs text-slate-500 dark:text-slate-400">
                          <div>
                            <strong>{t.source}:</strong>{" "}
                            {c.source_size !== null
                              ? `${formatBytes(c.source_size)} · ${
                                  c.source_modified_ms
                                    ? new Date(c.source_modified_ms).toLocaleString()
                                    : ""
                                }`
                              : t.missingSide}
                          </div>
                          <div>
                            <strong>{t.target}:</strong>{" "}
                            {c.target_size !== null
                              ? `${formatBytes(c.target_size)} · ${
                                  c.target_modified_ms
                                    ? new Date(c.target_modified_ms).toLocaleString()
                                    : ""
                                }`
                              : t.missingSide}
                          </div>
                        </div>
                      </div>

                      <div className="flex flex-wrap gap-2">
                        <button
                          type="button"
                          disabled={resolvingId === c.id}
                          onClick={() => void handleResolveConflict(c.id, "keep_source")}
                          className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs font-medium hover:bg-slate-50 disabled:opacity-40 dark:border-slate-700 dark:hover:bg-slate-800"
                        >
                          {t.keepSourceBtn}
                        </button>
                        <button
                          type="button"
                          disabled={resolvingId === c.id}
                          onClick={() => void handleResolveConflict(c.id, "keep_target")}
                          className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs font-medium hover:bg-slate-50 disabled:opacity-40 dark:border-slate-700 dark:hover:bg-slate-800"
                        >
                          {t.keepTargetBtn}
                        </button>
                        <button
                          type="button"
                          disabled={resolvingId === c.id}
                          onClick={() => void handleResolveConflict(c.id, "keep_both")}
                          className="rounded-lg bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-40"
                        >
                          {t.keepBothBtn}
                        </button>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}

        {tab === "activity" && (
          <div className="space-y-4">
            <h1 className="text-2xl font-semibold tracking-tight">{t.activityTitle}</h1>
            {runs.length === 0 ? (
              <div className="rounded-2xl border border-slate-200 bg-white p-8 text-center text-sm text-slate-500 dark:border-slate-800 dark:bg-slate-900">
                {t.activityEmpty}
              </div>
            ) : (
              <div className="overflow-hidden rounded-2xl border border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900">
                <table className="w-full text-left text-xs">
                  <thead className="border-b border-slate-200 bg-slate-50 text-slate-500 dark:border-slate-800 dark:bg-slate-950/50">
                    <tr>
                      <th className="px-4 py-3 font-medium">Job</th>
                      <th className="px-4 py-3 font-medium">Status</th>
                      <th className="px-4 py-3 font-medium">+ / ↻ / 🗑</th>
                      <th className="px-4 py-3 font-medium">Data</th>
                      <th className="px-4 py-3 font-medium">Time</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
                    {runs.map((run) => (
                      <tr key={run.id}>
                        <td className="px-4 py-3 font-medium">{run.job_name}</td>
                        <td className="px-4 py-3">{run.status}</td>
                        <td className="px-4 py-3 font-mono">
                          {run.files_copied} / {run.files_updated} / {run.files_deleted}
                        </td>
                        <td className="px-4 py-3">{formatBytes(run.bytes_transferred)}</td>
                        <td className="px-4 py-3 text-slate-500">
                          {new Date(run.finished_at_ms).toLocaleString()}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        )}

        {tab === "settings" && (
          <div className="max-w-3xl space-y-6">
            <h1 className="text-2xl font-semibold tracking-tight">{t.settingsTitle}</h1>

            <div className="space-y-4 rounded-2xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
              <div className="flex items-center justify-between">
                <span className="text-sm font-medium">{t.language}</span>
                <div className="flex gap-2">
                  {(["en", "de"] as const).map((lang) => (
                    <button
                      key={lang}
                      type="button"
                      onClick={() => void handleUpdatePrefs({ ...prefs, language: lang })}
                      className={`rounded-lg px-3 py-1.5 text-xs font-medium ${
                        prefs.language === lang
                          ? "bg-blue-600 text-white"
                          : "bg-slate-100 text-slate-700 dark:bg-slate-800 dark:text-slate-300"
                      }`}
                    >
                      {lang === "en" ? "English" : "Deutsch"}
                    </button>
                  ))}
                </div>
              </div>

              <div className="flex items-center justify-between">
                <span className="text-sm font-medium">{t.theme}</span>
                <div className="flex gap-2">
                  {(
                    [
                      ["system", t.themeSystem],
                      ["light", t.themeLight],
                      ["dark", t.themeDark],
                    ] as const
                  ).map(([value, label]) => (
                    <button
                      key={value}
                      type="button"
                      onClick={() => void handleUpdatePrefs({ ...prefs, theme: value })}
                      className={`rounded-lg px-3 py-1.5 text-xs font-medium ${
                        prefs.theme === value
                          ? "bg-blue-600 text-white"
                          : "bg-slate-100 text-slate-700 dark:bg-slate-800 dark:text-slate-300"
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </div>
            </div>

            <div className="space-y-3 rounded-2xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
              <div className="text-sm font-semibold">{t.autostartTitle}</div>
              <label className="flex items-center gap-2.5 text-sm">
                <input
                  type="checkbox"
                  checked={prefs.start_on_boot}
                  onChange={(e) =>
                    void handleUpdatePrefs({ ...prefs, start_on_boot: e.target.checked })
                  }
                />
                {t.startOnBoot}
              </label>
              <label className="flex items-center gap-2.5 text-sm">
                <input
                  type="checkbox"
                  checked={prefs.start_minimized_to_tray}
                  onChange={(e) =>
                    void handleUpdatePrefs({ ...prefs, start_minimized_to_tray: e.target.checked })
                  }
                />
                {t.startMinimized}
              </label>
              <label className="flex items-center gap-2.5 text-sm">
                <input
                  type="checkbox"
                  checked={prefs.close_to_tray}
                  onChange={(e) =>
                    void handleUpdatePrefs({ ...prefs, close_to_tray: e.target.checked })
                  }
                />
                {t.closeToTray}
              </label>
            </div>

            <div className="space-y-3 rounded-2xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-2 text-sm font-semibold">
                  <Bell className="h-4 w-4 text-blue-500" />
                  {t.ntfyTitle}
                </div>
                <button
                  type="button"
                  onClick={() => void handleTestNtfy()}
                  className="rounded-lg border border-slate-200 px-3 py-1 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                >
                  {t.ntfyTest}
                </button>
              </div>

              <label className="flex items-center gap-2 text-sm">
                <input
                  type="checkbox"
                  checked={prefs.ntfy.enabled}
                  onChange={(e) =>
                    void handleUpdatePrefs({
                      ...prefs,
                      ntfy: { ...prefs.ntfy, enabled: e.target.checked },
                    })
                  }
                />
                {t.ntfyEnable}
              </label>

              <div className="grid grid-cols-2 gap-3">
                <div>
                  <label className="mb-1 block text-xs text-slate-500">{t.ntfyServer}</label>
                  <input
                    value={prefs.ntfy.server_url}
                    onChange={(e) =>
                      setPrefs({ ...prefs, ntfy: { ...prefs.ntfy, server_url: e.target.value } })
                    }
                    onBlur={() => void handleUpdatePrefs(prefs)}
                    className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-xs text-slate-500">{t.ntfyTopic}</label>
                  <input
                    value={prefs.ntfy.topic}
                    onChange={(e) =>
                      setPrefs({ ...prefs, ntfy: { ...prefs.ntfy, topic: e.target.value } })
                    }
                    onBlur={() => void handleUpdatePrefs(prefs)}
                    placeholder="synvero-homelab"
                    className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
                  />
                </div>
              </div>

              <div className="flex flex-wrap gap-4 pt-1 text-xs">
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={prefs.ntfy.notify_on_error}
                    onChange={(e) =>
                      void handleUpdatePrefs({
                        ...prefs,
                        ntfy: { ...prefs.ntfy, notify_on_error: e.target.checked },
                      })
                    }
                  />
                  {t.ntfyOnError}
                </label>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={prefs.ntfy.notify_on_success}
                    onChange={(e) =>
                      void handleUpdatePrefs({
                        ...prefs,
                        ntfy: { ...prefs.ntfy, notify_on_success: e.target.checked },
                      })
                    }
                  />
                  {t.ntfyOnSuccess}
                </label>
              </div>
            </div>

            <div className="space-y-3 rounded-2xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
              <div className="text-sm font-semibold">{t.configBackupTitle}</div>
              <div className="flex flex-wrap gap-2">
                <button
                  type="button"
                  onClick={() => void handleExportConfig()}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 px-3.5 py-2 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                >
                  <Download className="h-3.5 w-3.5" />
                  {t.exportConfig}
                </button>
                <button
                  type="button"
                  onClick={() => fileInputRef.current?.click()}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 px-3.5 py-2 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                >
                  <Upload className="h-3.5 w-3.5" />
                  {t.importConfig}
                </button>
                <input
                  ref={fileInputRef}
                  type="file"
                  accept=".toml,text/plain"
                  className="hidden"
                  onChange={(e) => void handleImportFileChange(e)}
                />
              </div>
            </div>

            {diagnostics && (
              <div className="space-y-3 rounded-2xl border border-slate-200 bg-white p-5 text-xs dark:border-slate-800 dark:bg-slate-900">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2 text-sm font-semibold">
                    <FileWarning className="h-4 w-4 text-slate-500" />
                    {t.diagnosticsTitle}
                  </div>
                  <button
                    type="button"
                    onClick={() => void reloadAll()}
                    className="rounded-lg border border-slate-200 px-2.5 py-1 text-xs hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                  >
                    {t.refresh}
                  </button>
                </div>
                <div>
                  <span className="text-slate-500">{t.crashReports}: </span>
                  <span className="font-mono">
                    {diagnostics.crash_reports.length > 0
                      ? diagnostics.crash_reports.join(", ")
                      : t.noCrashReports}
                  </span>
                </div>
                <div>
                  <div className="mb-1 text-slate-500">{t.recentLogs}</div>
                  <pre className="max-h-44 overflow-auto rounded-lg bg-slate-950 p-3 font-mono text-[11px] text-slate-200">
                    {diagnostics.recent_log_lines.length > 0
                      ? diagnostics.recent_log_lines.join("\n")
                      : "(no log lines yet)"}
                  </pre>
                </div>
              </div>
            )}

            {appInfo && (
              <div className="space-y-2 rounded-2xl border border-slate-200 bg-white p-5 text-xs dark:border-slate-800 dark:bg-slate-900">
                <div className="text-sm font-semibold">{t.storageInfo}</div>
                <div>
                  <span className="text-slate-500">{t.modeLabel}: </span>
                  <span className="font-medium">
                    {appInfo.portable_mode ? t.modePortable : t.modeInstalled}
                  </span>
                </div>
                <div className="break-all">
                  <span className="text-slate-500">{t.configPath}: </span>
                  <span className="font-mono">{appInfo.config_path}</span>
                </div>
                <div className="break-all">
                  <span className="text-slate-500">{t.dataDir}: </span>
                  <span className="font-mono">{appInfo.data_dir}</span>
                </div>
              </div>
            )}
          </div>
        )}
      </main>

      {wizardOpen && (
        <JobWizardModal
          language={prefs.language}
          initialJob={editingJob}
          onClose={() => setWizardOpen(false)}
          onSaved={reloadAll}
        />
      )}

      {activePreview && (
        <PreviewDrawer
          language={prefs.language}
          jobName={activePreview.job.name}
          plan={activePreview.plan}
          executing={executingJobId === activePreview.job.id}
          onClose={() => setActivePreview(null)}
          onExecute={(allowGuarded) => handleExecute(activePreview.job, allowGuarded)}
        />
      )}
    </div>
  );
}
