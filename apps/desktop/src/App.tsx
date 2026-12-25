import { useCallback, useEffect, useRef, useState } from "react";
import {
  Activity,
  Download,
  Eye,
  FolderSync,
  LayoutDashboard,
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
  JobConfig,
  JobOverview,
  ProbeStatus,
  RunErrorItem,
  RunRecord,
  SyncPlan,
} from "./lib/ipc.generated";
import { api, formatBytes } from "./lib/api";
import { getTranslations } from "./i18n/translations";
import { JobWizardModal } from "./components/JobWizardModal";
import { PreviewDrawer } from "./components/PreviewDrawer";

type NavTab = "overview" | "activity" | "settings";

export default function App() {
  const [tab, setTab] = useState<NavTab>("overview");
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [prefs, setPrefs] = useState<AppPreferences>({ language: "en", theme: "system" });
  const [overviews, setOverviews] = useState<JobOverview[]>([]);
  const [runs, setRuns] = useState<RunRecord[]>([]);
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
      const [info, loadedPrefs, jobs, history] = await Promise.all([
        api.getAppInfo(),
        api.getPreferences(),
        api.listJobOverviews(),
        api.listRuns(null, 50),
      ]);
      setAppInfo(info);
      setPrefs(loadedPrefs);
      setOverviews(jobs);
      setRuns(history);
    } catch (err) {
      setBannerError(String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void reloadAll();
  }, [reloadAll]);

  const handleUpdatePrefs = async (next: AppPreferences) => {
    setPrefs(next);
    try {
      await api.updatePreferences(next);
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
              ["activity", t.navActivity, Activity],
              ["settings", t.navSettings, Settings],
            ] as const
          ).map(([key, label, Icon]) => (
            <button
              key={key}
              type="button"
              onClick={() => setTab(key)}
              className={`flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-sm font-medium transition ${
                tab === key
                  ? "bg-blue-50 text-blue-700 dark:bg-blue-950/50 dark:text-blue-300"
                  : "text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
              }`}
            >
              <Icon className="h-4 w-4" />
              {label}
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
            <div className="flex items-center justify-between">
              <h1 className="text-2xl font-semibold tracking-tight">{t.navOverview}</h1>
              <div className="flex gap-2">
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
                {overviews.map(({ job, target_probe, last_run }) => (
                  <div
                    key={job.id}
                    className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs transition hover:border-slate-300 dark:border-slate-800 dark:bg-slate-900 dark:hover:border-slate-700"
                  >
                    <div className="flex flex-wrap items-start justify-between gap-4">
                      <div className="min-w-0">
                        <div className="flex items-center gap-2.5">
                          <h3 className="text-base font-semibold">{job.name}</h3>
                          <span className="rounded-md bg-slate-100 px-2 py-0.5 text-[11px] font-medium uppercase tracking-wide text-slate-600 dark:bg-slate-800 dark:text-slate-300">
                            {job.mode}
                          </span>
                          <span className="rounded-md bg-slate-100 px-2 py-0.5 text-[11px] text-slate-500 dark:bg-slate-800 dark:text-slate-400">
                            {job.deletion_policy.policy}
                          </span>
                          {renderProbeBadge(target_probe)}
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
          <div className="max-w-2xl space-y-6">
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
