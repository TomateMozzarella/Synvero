import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  AlertTriangle,
  BarChart3,
  ExternalLink,
  Eye,
  HelpCircle,
  LayoutDashboard,
  Monitor,
  Moon,
  Pause,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Settings,
  Square,
  Sun,
} from "lucide-react";
import type {
  AppInfo,
  AppPreferences,
  ConflictRecord,
  ConflictResolution,
  DaemonStatus,
  DiagnosticsSummary,
  JobConfig,
  JobOverview,
  ProbeStatus,
  RunErrorItem,
  RunRecord,
  RuntimeJobPhase,
  SyncPlan,
  SyncProgressEvent,
  SyncStatistics,
  UpdateCheckResult,
} from "./lib/ipc.generated";
import { api, formatBytes, formatEta, type UpdateProgressEvent } from "./lib/api";
import { getTranslations } from "./i18n/translations";
import { JobWizardModal } from "./components/JobWizardModal";
import { PreviewDrawer } from "./components/PreviewDrawer";
import { SettingsView } from "./components/SettingsView";
import { StatisticsView } from "./components/StatisticsView";
import { VersionsModal } from "./components/VersionsModal";
import { OnboardingModal } from "./components/OnboardingModal";
import { HelpAboutModal } from "./components/HelpAboutModal";
import { JobActionMenu } from "./components/JobActionMenu";
import { SegmentedTabs } from "./components/SegmentedTabs";
import { ExpandableSearch } from "./components/ExpandableSearch";
import { AnimatedNumber } from "./components/AnimatedNumber";
import { ToastStack, type ToastItem } from "./components/ToastStack";

type NavTab = "overview" | "conflicts" | "activity" | "statistics" | "settings";
type ActivityFilter = "all" | "succeeded" | "issues";

const DEFAULT_PREFS: AppPreferences = {
  language: "en",
  theme: "system",
  reduce_motion: false,
  onboarding_completed: true,
  check_updates_on_startup: true,
  start_on_boot: true,
  start_minimized_to_tray: false,
  close_to_tray: true,
  use_background_daemon: true,
  desktop_toasts: true,
  notification_events: {
    on_error: true,
    on_target_offline: true,
    on_target_reconnected: true,
    on_conflict: true,
    on_safety_blocked: true,
    on_sync_completed: false,
    on_update_available: true,
  },
  ntfy: {
    enabled: false,
    server_url: "https://ntfy.sh",
    topic: "",
    notify_on_error: true,
    notify_on_success: false,
  },
  gotify: {
    enabled: false,
    server_url: "",
    priority: 5,
    token_configured: false,
  },
  webhook: {
    enabled: false,
    url: "",
    format: "generic_json",
  },
  email: {
    enabled: false,
    smtp_host: "",
    smtp_port: 587,
    username: "",
    from_address: "",
    to_address: "",
    use_starttls: true,
    password_configured: false,
  },
};

export default function App() {
  const [tab, setTab] = useState<NavTab>("overview");
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [prefs, setPrefs] = useState<AppPreferences>(DEFAULT_PREFS);
  const [prefsLoaded, setPrefsLoaded] = useState(false);
  const [overviews, setOverviews] = useState<JobOverview[]>([]);
  const [conflicts, setConflicts] = useState<ConflictRecord[]>([]);
  const [resolvingId, setResolvingId] = useState<string | null>(null);
  const [runs, setRuns] = useState<RunRecord[]>([]);
  const [stats, setStats] = useState<SyncStatistics | null>(null);
  const [runtimePaused, setRuntimePaused] = useState(false);
  const [diagnostics, setDiagnostics] = useState<DiagnosticsSummary | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);
  const [daemonStatus, setDaemonStatus] = useState<DaemonStatus | null>(null);
  const navBtnRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const [navPill, setNavPill] = useState<{ top: number; height: number } | null>(null);

  const [loading, setLoading] = useState(true);
  const [bannerError, setBannerError] = useState<string | null>(null);
  const [bannerInfo, setBannerInfo] = useState<string | null>(null);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastIdRef = useRef(1);
  const notifiedUpdateRef = useRef<string | null>(null);

  const pushToast = useCallback((kind: "success" | "error" | "info", message: string) => {
    const id = toastIdRef.current++;
    setToasts((prev) => [...prev.slice(-4), { id, kind, message }]);
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((item) => item.id !== id));
    }, 5200);
  }, []);

  const dismissToast = useCallback((id: number) => {
    setToasts((prev) => prev.filter((item) => item.id !== id));
  }, []);

  useEffect(() => {
    if (bannerInfo) {
      pushToast("success", bannerInfo);
      setBannerInfo(null);
    }
  }, [bannerInfo, pushToast]);

  useEffect(() => {
    if (bannerError) {
      pushToast("error", bannerError);
      setBannerError(null);
    }
  }, [bannerError, pushToast]);
  const [lastTransferErrors, setLastTransferErrors] = useState<RunErrorItem[]>([]);

  const [wizardOpen, setWizardOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [undoingJobId, setUndoingJobId] = useState<string | null>(null);
  const [editingJob, setEditingJob] = useState<JobConfig | null>(null);
  const [activePreview, setActivePreview] = useState<{ job: JobConfig; plan: SyncPlan } | null>(
    null
  );
  const [versionsJob, setVersionsJob] = useState<{ id: string; name: string } | null>(null);
  const [executingJobId, setExecutingJobId] = useState<string | null>(null);
  const [liveProgress, setLiveProgress] = useState<Record<string, SyncProgressEvent>>({});

  const [activitySearch, setActivitySearch] = useState("");
  const [activityFilter, setActivityFilter] = useState<ActivityFilter>("all");

  const t = getTranslations(prefs.language);

  useEffect(() => {
    document.documentElement.classList.toggle("reduce-motion", Boolean(prefs.reduce_motion));
  }, [prefs.reduce_motion]);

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
      const [info, loadedPrefs, jobs, history, paused, diag, openConflicts, loadedStats] =
        await Promise.all([
          api.getAppInfo(),
          api.getPreferences(),
          api.listJobOverviews(),
          api.listRuns(null, 80),
          api.getRuntimePaused(),
          api.getDiagnostics(),
          api.listConflicts(null),
          api.getStatistics(),
        ]);
      setAppInfo(info);
      setPrefs(loadedPrefs);
      setPrefsLoaded(true);
      setOverviews(jobs);
      setRuns(history);
      setRuntimePaused(paused);
      setDiagnostics(diag);
      setConflicts(openConflicts);
      setStats(loadedStats);
    } catch (err) {
      setBannerError(String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  const handleCheckUpdate = useCallback(async () => {
    setCheckingUpdate(true);
    try {
      const res = await api.checkForUpdates();
      setUpdateInfo(res);
      if (res.update_available && notifiedUpdateRef.current !== res.latest_version) {
        notifiedUpdateRef.current = res.latest_version;
        pushToast("info", `${t.updateAvailable}: Synvero v${res.latest_version}`);
      }
    } catch {
      // Non-fatal if offline
    } finally {
      setCheckingUpdate(false);
    }
  }, [pushToast, t.updateAvailable]);

  const handleInstallUpdate = useCallback(async () => {
    setInstallingUpdate(true);
    setUpdateProgress({
      phase: "downloading",
      downloaded_bytes: 0,
      total_bytes: null,
      percent: 0,
    });
    setBannerError(null);
    setBannerInfo(null);
    try {
      const msg = await api.installUpdate();
      // Keep installer progress inside the single update banner without spawning a second green toast.
      if (msg && !msg.startsWith("Installing ")) {
        setBannerInfo(msg);
      }
    } catch (err) {
      setBannerError(String(err));
      setUpdateProgress(null);
    } finally {
      setInstallingUpdate(false);
    }
  }, []);

  useEffect(() => {
    void reloadAll();
  }, [reloadAll]);

  useEffect(() => {
    if (prefsLoaded && prefs.check_updates_on_startup) {
      void handleCheckUpdate();
    }
  }, [prefsLoaded, prefs.check_updates_on_startup, handleCheckUpdate]);

  useEffect(() => {
    let unlistenSync: (() => void) | null = null;
    let unlistenUpdate: (() => void) | null = null;
    void api
      .onSyncProgress((evt) => {
        setLiveProgress((prev) => ({ ...prev, [evt.job_id]: evt }));
      })
      .then((fn) => {
        unlistenSync = fn;
      });
    void api
      .onUpdateProgress((evt) => {
        setUpdateProgress(evt);
      })
      .then((fn) => {
        unlistenUpdate = fn;
      });
    return () => {
      if (unlistenSync) unlistenSync();
      if (unlistenUpdate) unlistenUpdate();
    };
  }, []);

  useEffect(() => {
    let active = true;
    const poll = () => {
      void api
        .getDaemonStatus()
        .then((s) => {
          if (active) setDaemonStatus(s);
        })
        .catch(() => {});
    };
    poll();
    const timer = window.setInterval(poll, 10000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  const measureNavPill = useCallback(() => {
    const activeBtn = navBtnRefs.current[tab];
    if (!activeBtn) return;
    setNavPill({ top: activeBtn.offsetTop, height: activeBtn.offsetHeight });
  }, [tab]);

  useLayoutEffect(() => {
    measureNavPill();
  }, [measureNavPill, prefs.language, conflicts.length]);

  useEffect(() => {
    window.addEventListener("resize", measureNavPill);
    return () => window.removeEventListener("resize", measureNavPill);
  }, [measureNavPill]);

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
      const saved = await api.updatePreferences(next);
      setPrefs(saved);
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

  const handleExecute = async (
    job: JobConfig,
    allowGuardedDeletions: boolean,
    skipPaths?: string[],
    expectedPlanFingerprint?: string | null
  ) => {
    setExecutingJobId(job.id);
    setBannerError(null);
    setBannerInfo(null);
    setLastTransferErrors([]);
    try {
      const res = await api.executeJob(
        job.id,
        allowGuardedDeletions,
        skipPaths,
        expectedPlanFingerprint
      );
      if (res.errors.length > 0) {
        setLastTransferErrors(res.errors);
      }
      setActivePreview(null);
      await reloadAll();
    } catch (err) {
      setBannerError(String(err));
    } finally {
      setExecutingJobId(null);
      setLiveProgress((prev) => {
        const copy = { ...prev };
        delete copy[job.id];
        return copy;
      });
    }
  };

  const handleUndoLastRun = async (jobId: string) => {
    setUndoingJobId(jobId);
    setBannerError(null);
    setBannerInfo(null);
    try {
      const restored = await api.undoLastRun(jobId);
      setBannerInfo(`${t.undoSuccess} (${restored})`);
      await reloadAll();
    } catch (err) {
      setBannerError(String(err));
    } finally {
      setUndoingJobId(null);
    }
  };

  const handleDeleteJob = async (jobId: string) => {
    try {
      await api.deleteJob(jobId);
      await reloadAll();
    } catch (err) {
      setBannerError(String(err));
    }
  };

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

  const filteredRuns = useMemo(() => {
    const q = activitySearch.trim().toLowerCase();
    return runs.filter((r) => {
      if (activityFilter === "succeeded" && r.status !== "succeeded") return false;
      if (activityFilter === "issues" && r.status === "succeeded") return false;
      if (q && !r.job_name.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [runs, activitySearch, activityFilter]);

  const readyCount = overviews.filter(
    (o) => o.source_probe.status === "ready" && o.target_probe.status === "ready"
  ).length;

  const renderProbeBadge = (probe: ProbeStatus) => {
    if (probe.status === "ready") {
      return (
        <span className="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full bg-emerald-100 px-2.5 py-0.5 text-xs font-medium text-emerald-700 dark:bg-emerald-950/60 dark:text-emerald-300">
          <span className="h-1.5 w-1.5 rounded-full bg-emerald-500" />
          {t.statusReady}
        </span>
      );
    }
    if (probe.status === "target_identity_mismatch") {
      return (
        <span className="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full bg-rose-100 px-2.5 py-0.5 text-xs font-medium text-rose-700 dark:bg-rose-950/60 dark:text-rose-300">
          <span className="h-1.5 w-1.5 rounded-full bg-rose-500" />
          {t.statusMismatch}
        </span>
      );
    }
    return (
      <span className="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-full bg-amber-100 px-2.5 py-0.5 text-xs font-medium text-amber-800 dark:bg-amber-950/60 dark:text-amber-300">
        <span className="h-1.5 w-1.5 rounded-full bg-amber-500" />
        {t.statusOffline}
      </span>
    );
  };

  const renderRuntimeBadge = (phase: RuntimeJobPhase) => {
    if (phase.phase === "manual_only") return null;
    if (phase.phase === "watching") {
      return (
        <span className="shrink-0 whitespace-nowrap rounded-full bg-sky-100 px-2.5 py-0.5 text-xs font-medium text-sky-700 dark:bg-sky-950/60 dark:text-sky-300">
          {t.runtimeWatching}
        </span>
      );
    }
    if (phase.phase === "syncing") {
      return (
        <span className="shrink-0 whitespace-nowrap rounded-full bg-sky-600 px-2.5 py-0.5 text-xs font-medium text-white">
          {t.runtimeSyncing}
        </span>
      );
    }
    if (phase.phase === "paused") {
      return (
        <span className="shrink-0 whitespace-nowrap rounded-full bg-slate-200 px-2.5 py-0.5 text-xs font-medium text-slate-700 dark:bg-slate-800 dark:text-slate-300">
          {t.runtimePaused}
        </span>
      );
    }
    if (phase.phase === "waiting_for_target") {
      return (
        <span className="shrink-0 whitespace-nowrap rounded-full bg-amber-100 px-2.5 py-0.5 text-xs font-medium text-amber-800 dark:bg-amber-950/60 dark:text-amber-300">
          {t.runtimeWaiting} ({phase.retry_in_secs}s · #{phase.attempt})
        </span>
      );
    }
    return (
      <span className="max-w-52 truncate rounded-full bg-rose-100 px-2.5 py-0.5 text-xs font-medium text-rose-700 dark:bg-rose-950/60 dark:text-rose-300">
        {phase.message}
      </span>
    );
  };

  return (
    <div className="synvero-canvas flex h-full overflow-hidden text-slate-900 dark:text-slate-100">
      <aside className="glass-sidebar flex w-60 shrink-0 flex-col px-4 py-5">
        <div className="mb-6 flex items-center gap-3 px-1.5">
          <img
            src="/synvero-logo.png"
            alt="Synvero"
            className="h-9 w-9 shrink-0 object-contain"
          />
          <div className="min-w-0">
            <div className="truncate text-sm font-bold tracking-tight">Synvero</div>
            <div className="truncate whitespace-nowrap text-[11px] text-slate-500 dark:text-slate-400">
              {t.appTagline}
            </div>
          </div>
        </div>

        <nav className="relative flex-1 space-y-1">
          {navPill && (
            <span
              aria-hidden="true"
              style={{
                transform: `translateY(${navPill.top}px)`,
                height: navPill.height,
              }}
              className="pointer-events-none absolute right-0 left-0 top-0 rounded-xl bg-sky-600 shadow-xs transition-[transform,height] duration-250 ease-[cubic-bezier(0.22,1,0.36,1)]"
            />
          )}
          {(
            [
              ["overview", t.navOverview, LayoutDashboard],
              ["conflicts", t.navConflicts, AlertTriangle],
              ["activity", t.navActivity, Activity],
              ["statistics", t.navStatistics, BarChart3],
              ["settings", t.navSettings, Settings],
            ] as const
          ).map(([key, label, Icon]) => (
            <button
              key={key}
              ref={(el) => {
                navBtnRefs.current[key] = el;
              }}
              type="button"
              onClick={() => setTab(key)}
              className={`relative z-10 flex h-10 w-full items-center justify-between whitespace-nowrap rounded-xl px-3.5 text-sm font-medium transition-colors duration-150 ${
                tab === key
                  ? "text-white"
                  : "text-slate-600 hover:bg-slate-900/5 hover:text-slate-900 dark:text-slate-300 dark:hover:bg-white/[0.06] dark:hover:text-white"
              }`}
            >
              <span className="flex items-center gap-2.5">
                <Icon className="h-4 w-4 shrink-0" />
                <span>{label}</span>
              </span>
              {key === "conflicts" && conflicts.length > 0 && (
                <span
                  key={conflicts.length}
                  className={`animate-badge-pop rounded-full px-2 py-0.5 text-[11px] font-semibold ${
                    tab === key
                      ? "bg-white/25 text-white"
                      : "bg-rose-600 text-white"
                  }`}
                >
                  {conflicts.length}
                </span>
              )}
            </button>
          ))}
        </nav>

        <div className="space-y-2 border-t border-slate-200/80 pt-3.5 dark:border-white/[0.08]">
          <button
            type="button"
            onClick={() => setTab("settings")}
            title={appInfo ? `Synvero v${appInfo.version}` : "Synvero Daemon"}
            className="flex h-10 w-full items-center justify-between rounded-xl border border-slate-200/90 bg-white/75 px-3.5 text-xs transition hover:border-sky-400/60 hover:bg-white dark:border-white/[0.08] dark:bg-white/[0.04] dark:hover:bg-white/[0.08]"
          >
            <span className="flex items-center gap-2 font-medium text-slate-800 dark:text-slate-100">
              <span
                className={`h-2.5 w-2.5 rounded-full ${
                  daemonStatus?.running ? "bg-emerald-500" : "bg-slate-400"
                }`}
              />
              <span>Daemon</span>
            </span>
            <span className="font-mono text-[11px] text-slate-500 dark:text-slate-400">
              {daemonStatus?.running
                ? daemonStatus.memory_bytes
                  ? `${(daemonStatus.memory_bytes / (1024 * 1024)).toFixed(1)} MiB`
                  : "On"
                : prefs.language === "de"
                  ? "Aus"
                  : "Off"}
            </span>
          </button>

          <div className="flex gap-1.5">
            <button
              type="button"
              onClick={() =>
                void handleUpdatePrefs({
                  ...prefs,
                  language: prefs.language === "de" ? "en" : "de",
                })
              }
              title={t.language}
              className="flex h-10 flex-1 items-center justify-center rounded-xl border border-slate-200/90 bg-white/75 text-xs font-semibold text-slate-700 transition hover:border-sky-400/60 hover:bg-white dark:border-white/[0.08] dark:bg-white/[0.04] dark:text-slate-200 dark:hover:bg-white/[0.08]"
            >
              {prefs.language.toUpperCase()}
            </button>
            <button
              type="button"
              onClick={(e) => {
                const nextTheme =
                  prefs.theme === "light"
                    ? "dark"
                    : prefs.theme === "dark"
                      ? "system"
                      : "light";
                const rect = e.currentTarget.getBoundingClientRect();
                const x = rect.left + rect.width / 2;
                const y = rect.top + rect.height / 2;
                const doc = document as Document & {
                  startViewTransition?: (cb: () => void) => { ready: Promise<void> };
                };
                if (
                  !doc.startViewTransition ||
                  prefs.reduce_motion ||
                  window.matchMedia("(prefers-reduced-motion: reduce)").matches
                ) {
                  void handleUpdatePrefs({ ...prefs, theme: nextTheme });
                  return;
                }
                const endRadius = Math.hypot(
                  Math.max(x, window.innerWidth - x),
                  Math.max(y, window.innerHeight - y)
                );
                const transition = doc.startViewTransition(() => {
                  void handleUpdatePrefs({ ...prefs, theme: nextTheme });
                });
                void transition.ready.then(() => {
                  document.documentElement.animate(
                    {
                      clipPath: [
                        `circle(0px at ${x}px ${y}px)`,
                        `circle(${endRadius}px at ${x}px ${y}px)`,
                      ],
                    },
                    {
                      duration: 580,
                      easing: "cubic-bezier(0.25, 0.8, 0.25, 1)",
                      pseudoElement: "::view-transition-new(root)",
                    }
                  );
                });
              }}
              title={`${t.theme}: ${
                prefs.theme === "light"
                  ? t.themeLight
                  : prefs.theme === "dark"
                    ? t.themeDark
                    : t.themeSystem
              }`}
              className="flex h-10 flex-1 items-center justify-center rounded-xl border border-slate-200/90 bg-white/75 text-slate-600 transition hover:border-sky-400/60 hover:bg-white dark:border-white/[0.08] dark:bg-white/[0.04] dark:text-slate-300 dark:hover:bg-white/[0.08]"
            >
              {prefs.theme === "light" ? (
                <Sun className="h-4 w-4" />
              ) : prefs.theme === "dark" ? (
                <Moon className="h-4 w-4" />
              ) : (
                <Monitor className="h-4 w-4" />
              )}
            </button>
            <button
              type="button"
              onClick={() => setHelpOpen(true)}
              title={t.navHelp}
              className="flex h-10 flex-1 items-center justify-center rounded-xl border border-slate-200/90 bg-white/75 text-slate-600 transition hover:border-sky-400/60 hover:bg-white dark:border-white/[0.08] dark:bg-white/[0.04] dark:text-slate-300 dark:hover:bg-white/[0.08]"
            >
              <HelpCircle className="h-4 w-4" />
            </button>
          </div>
        </div>
      </aside>

      <main className="no-scrollbar flex-1 overflow-y-auto px-8 py-6">
        {updateInfo?.update_available && (
          <div className="mb-5 space-y-3 rounded-2xl border border-sky-200/80 bg-sky-50/85 px-5 py-4 text-sm text-sky-900 backdrop-blur-md dark:border-sky-400/20 dark:bg-sky-500/10 dark:text-sky-200">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <span>
                <strong>{t.updateAvailable}:</strong> Synvero v{updateInfo.latest_version}
              </span>
              <div className="flex items-center gap-3">
                <button
                  type="button"
                  disabled={installingUpdate}
                  onClick={() => void handleInstallUpdate()}
                  className="inline-flex h-10 shrink-0 items-center gap-1.5 rounded-xl bg-sky-600 px-4 text-sm font-semibold text-white transition hover:bg-sky-500 disabled:opacity-50"
                >
                  {installingUpdate ? t.updatingNow : t.updateNow}
                </button>
                <button
                  type="button"
                  onClick={() => void api.openExternalUrl(updateInfo.release_url)}
                  className="inline-flex h-10 shrink-0 items-center gap-1.5 px-2 text-sm font-semibold text-sky-700 hover:underline dark:text-sky-300"
                >
                  {t.downloadUpdate}
                  <ExternalLink className="h-4 w-4" />
                </button>
              </div>
            </div>
            {updateProgress && (
              <div className="space-y-1">
                <div className="flex items-center justify-between text-[11px] font-medium">
                  <span>
                    {updateProgress.phase === "verifying"
                      ? t.updatePhaseVerifying
                      : updateProgress.phase === "installing"
                        ? t.updatePhaseInstalling
                        : `${t.updatePhaseDownloading}${
                            updateProgress.total_bytes
                              ? ` (${formatBytes(updateProgress.downloaded_bytes)} / ${formatBytes(updateProgress.total_bytes)})`
                              : updateProgress.downloaded_bytes > 0
                                ? ` (${formatBytes(updateProgress.downloaded_bytes)})`
                                : "..."
                          }`}
                  </span>
                  <span>{updateProgress.percent}%</span>
                </div>
                <div className="h-2 w-full overflow-hidden rounded-full bg-sky-200/70 dark:bg-sky-950/70">
                  <div
                    className="h-full rounded-full bg-sky-600 transition-all duration-150 dark:bg-sky-400"
                    style={{ width: `${Math.max(4, updateProgress.percent)}%` }}
                  />
                </div>
              </div>
            )}
          </div>
        )}

        {bannerError && (
          <div className="mb-4 rounded-xl border border-rose-200 bg-rose-50/90 px-4 py-2.5 text-xs text-rose-700 backdrop-blur-md dark:border-rose-500/25 dark:bg-rose-500/12 dark:text-rose-300">
            {bannerError}
          </div>
        )}

        {bannerInfo && (
          <div className="mb-4 rounded-xl border border-emerald-200 bg-emerald-50/90 px-4 py-2.5 text-xs text-emerald-700 backdrop-blur-md dark:border-emerald-500/25 dark:bg-emerald-500/12 dark:text-emerald-300">
            {bannerInfo}
          </div>
        )}

        {lastTransferErrors.length > 0 && (
          <div className="mb-4 rounded-xl border border-amber-300 bg-amber-50/90 p-4 text-xs text-amber-900 backdrop-blur-md dark:border-amber-500/25 dark:bg-amber-500/10 dark:text-amber-200">
            <div className="font-semibold">
              {t.partialErrorsTitle} ({lastTransferErrors.length})
            </div>
            <ul className="thin-scroll mt-2 max-h-32 space-y-1 overflow-y-auto font-mono">
              {lastTransferErrors.slice(0, 20).map((e) => (
                <li key={e.relative_path}>
                  {e.relative_path}: {e.message}
                </li>
              ))}
            </ul>
          </div>
        )}

        {tab === "overview" && (
          <div className="space-y-5">
            <div className="flex min-h-11 flex-wrap items-center justify-between gap-3">
              <h1 className="text-2xl font-semibold tracking-tight">{t.navOverview}</h1>
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => void handleToggleRuntimePause()}
                  className={`inline-flex h-10 items-center gap-2 whitespace-nowrap rounded-xl px-4 text-sm font-medium transition ${
                    runtimePaused
                      ? "border border-amber-400/50 bg-amber-500/15 text-amber-800 dark:text-amber-200"
                      : "glass-surface text-slate-700 hover:bg-white/90 dark:text-slate-200 dark:hover:bg-white/[0.1]"
                  }`}
                >
                  {runtimePaused ? <Play className="h-4 w-4" /> : <Pause className="h-4 w-4" />}
                  {runtimePaused ? t.resumeBackground : t.pauseBackground}
                </button>
                <button
                  type="button"
                  onClick={() => void reloadAll()}
                  className="glass-surface inline-flex h-10 items-center gap-2 whitespace-nowrap rounded-xl px-4 text-sm font-medium text-slate-700 transition hover:bg-white/90 dark:text-slate-200 dark:hover:bg-white/[0.1]"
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
                  className="inline-flex h-10 items-center gap-2 whitespace-nowrap rounded-xl bg-sky-600 px-4 text-sm font-semibold text-white transition hover:bg-sky-500"
                >
                  <Plus className="h-4 w-4" />
                  {t.newJob}
                </button>
              </div>
            </div>

            <div className="grid grid-cols-3 gap-4">
              <div className="glass-card rounded-2xl p-4">
                <div className="text-xs text-slate-500 dark:text-slate-400">{t.totalJobs}</div>
                <div className="mt-1 text-2xl font-semibold">
                  <AnimatedNumber value={overviews.length} />
                </div>
              </div>
              <div className="glass-card rounded-2xl p-4">
                <div className="text-xs text-slate-500 dark:text-slate-400">{t.readyTargets}</div>
                <div className="mt-1 text-2xl font-semibold">
                  <AnimatedNumber value={readyCount} /> /{" "}
                  <AnimatedNumber value={overviews.length} />
                </div>
              </div>
              <div className="glass-card rounded-2xl p-4">
                <div className="text-xs text-slate-500 dark:text-slate-400">{t.lastRuns}</div>
                <div className="mt-1 text-2xl font-semibold">
                  <AnimatedNumber value={runs.length} />
                </div>
              </div>
            </div>

            {loading && overviews.length === 0 ? (
              <div className="space-y-3">
                {[0, 1].map((idx) => (
                  <div key={idx} className="glass-card rounded-2xl p-5">
                    <div className="flex items-start justify-between gap-4">
                      <div className="flex-1 space-y-2.5">
                        <div className="flex items-center gap-2">
                          <div className="h-5 w-40 animate-pulse rounded-md bg-slate-200 dark:bg-white/10" />
                          <div className="h-5 w-16 animate-pulse rounded-full bg-slate-100 dark:bg-white/[0.06]" />
                        </div>
                        <div className="h-3.5 w-72 animate-pulse rounded bg-slate-100 dark:bg-white/[0.06]" />
                        <div className="h-3 w-48 animate-pulse rounded bg-slate-100 dark:bg-white/[0.05]" />
                      </div>
                      <div className="flex items-center gap-2">
                        <div className="h-8 w-20 animate-pulse rounded-lg bg-slate-100 dark:bg-white/[0.07]" />
                        <div className="h-8 w-24 animate-pulse rounded-lg bg-slate-200 dark:bg-white/10" />
                        <div className="h-8 w-8 animate-pulse rounded-lg bg-slate-100 dark:bg-white/[0.07]" />
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            ) : overviews.length === 0 ? (
              <div className="glass-card animate-handoff flex flex-col items-center justify-center rounded-2xl border-dashed px-6 py-16 text-center">
                <img
                  src="/synvero-logo.png"
                  alt="Synvero"
                  className="mb-3 h-14 w-14 object-contain opacity-90"
                />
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
                  className="mt-5 inline-flex h-10 items-center gap-2 rounded-xl bg-sky-600 px-5 text-sm font-medium text-white transition hover:bg-sky-500"
                >
                  <Plus className="h-4 w-4" />
                  {t.createFirstJob}
                </button>
              </div>
            ) : (
              <div className="animate-handoff space-y-3">
                {overviews.map(({ job, target_probe, last_run, runtime }) => {
                  const prog = liveProgress[job.id];
                  const isRunning = executingJobId === job.id;
                  const pct =
                    prog && prog.total_files > 0
                      ? Math.min(100, Math.round((prog.completed_files / prog.total_files) * 100))
                      : 0;
                  return (
                    <div
                      key={job.id}
                      className="glass-card rounded-2xl p-5 transition hover:border-sky-400/35"
                    >
                      <div className="flex flex-wrap items-start justify-between gap-4">
                        <div className="min-w-0 flex-1">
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
                          <div className="mt-1.5 text-xs text-slate-500 dark:text-slate-400">
                            {t.lastSync}:{" "}
                            {last_run
                              ? `${new Date(last_run.finished_at_ms).toLocaleString()} (${last_run.status})`
                              : t.neverSynced}
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() => void handlePreview(job)}
                            className="inline-flex h-8 items-center gap-1.5 whitespace-nowrap rounded-lg border border-slate-200 px-3 text-xs font-medium transition hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                          >
                            <Eye className="h-3.5 w-3.5" />
                            {t.preview}
                          </button>

                          <button
                            type="button"
                            disabled={!isRunning && target_probe.status !== "ready"}
                            onClick={() =>
                              isRunning ? void api.cancelJob(job.id) : void handleExecute(job, false)
                            }
                            title={isRunning ? t.cancelSync : t.syncNow}
                            className={`group relative inline-flex h-8 items-center justify-center overflow-hidden whitespace-nowrap rounded-lg text-xs font-medium transition-all duration-250 ease-[cubic-bezier(0.22,1,0.36,1)] disabled:opacity-40 ${
                              isRunning
                                ? "w-36 border border-sky-500/40 bg-sky-50 text-sky-900 hover:border-rose-400 hover:bg-rose-50 hover:text-rose-700 dark:border-sky-500/30 dark:bg-sky-950/50 dark:text-sky-100 dark:hover:border-rose-500/50 dark:hover:bg-rose-950/60 dark:hover:text-rose-200"
                                : "w-auto bg-sky-600 px-3 text-white hover:bg-sky-500"
                            }`}
                          >
                            {isRunning && (
                              <span
                                aria-hidden="true"
                                style={{ width: `${Math.max(pct, 6)}%` }}
                                className="pointer-events-none absolute inset-y-0 left-0 bg-sky-500/20 transition-[width] duration-200 group-hover:bg-rose-500/15 dark:bg-sky-400/25"
                              />
                            )}
                            <span className="relative z-10 inline-flex items-center gap-1.5 px-2.5">
                              {isRunning ? (
                                <>
                                  <Square className="h-3 w-3 shrink-0 fill-current text-sky-600 transition-colors group-hover:text-rose-600 dark:text-sky-400 dark:group-hover:text-rose-400" />
                                  <span className="group-hover:hidden">
                                    {prog && prog.total_files > 0 ? `${pct}%` : t.executing}
                                  </span>
                                  <span className="hidden group-hover:inline">{t.cancelSync}</span>
                                </>
                              ) : (
                                <>
                                  <Play className="h-3.5 w-3.5 shrink-0" />
                                  {t.syncNow}
                                </>
                              )}
                            </span>
                          </button>

                          <JobActionMenu
                            versionsLabel={t.versions}
                            openFolderLabel={t.openFolder}
                            editLabel={t.edit}
                            deleteLabel={t.delete}
                            holdDeleteLabel={t.holdToDelete}
                            onVersions={() => setVersionsJob({ id: job.id, name: job.name })}
                            onOpenFolder={() => void api.openInExplorer(job.target.path)}
                            onEdit={() => {
                              setEditingJob(job);
                              setWizardOpen(true);
                            }}
                            onDelete={() => void handleDeleteJob(job.id)}
                          />
                        </div>
                      </div>

                      {isRunning && prog && (
                        <div className="mt-4 space-y-1.5 rounded-xl bg-slate-50 p-3 dark:bg-slate-950/60">
                          <div className="flex items-center justify-between text-[11px] text-slate-600 dark:text-slate-300">
                            <span className="truncate font-mono">
                              {prog.current_file ?? t.executing}
                            </span>
                            <span className="shrink-0 whitespace-nowrap font-medium">
                              {prog.completed_files}/{prog.total_files} ·{" "}
                              {formatBytes(prog.bytes_per_sec)}/s
                              {prog.eta_secs ? ` · ETA ${formatEta(prog.eta_secs)}` : ""}
                            </span>
                          </div>
                          <div className="h-2 overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800">
                            <div
                              className="h-full rounded-full bg-sky-500 transition-all duration-200"
                              style={{ width: `${pct}%` }}
                            />
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}

        {tab === "conflicts" && (
          <div className="space-y-5">
            <div className="flex min-h-11 items-center justify-between gap-3">
              <h1 className="text-2xl font-semibold tracking-tight">{t.conflictsTitle}</h1>
            </div>
            {conflicts.length === 0 ? (
              <div className="glass-card rounded-2xl p-8 text-center text-sm text-slate-500 dark:text-slate-400">
                {t.conflictsEmpty}
              </div>
            ) : (
              <div className="space-y-3">
                {conflicts.map((c) => (
                  <div
                    key={c.id}
                    className="glass-card rounded-2xl !border-amber-400/35 p-5"
                  >
                    <div className="flex flex-wrap items-start justify-between gap-4">
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="text-xs font-semibold text-sky-600 dark:text-sky-400">
                            {c.job_name}
                          </span>
                          <span className="rounded-full bg-amber-100 px-2 py-0.5 text-[11px] font-medium text-amber-800 dark:bg-amber-500/15 dark:text-amber-300">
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
                          className="glass-surface rounded-lg px-3 py-1.5 text-xs font-medium hover:bg-white/90 disabled:opacity-40 dark:hover:bg-white/[0.1]"
                        >
                          {t.keepSourceBtn}
                        </button>
                        <button
                          type="button"
                          disabled={resolvingId === c.id}
                          onClick={() => void handleResolveConflict(c.id, "keep_target")}
                          className="glass-surface rounded-lg px-3 py-1.5 text-xs font-medium hover:bg-white/90 disabled:opacity-40 dark:hover:bg-white/[0.1]"
                        >
                          {t.keepTargetBtn}
                        </button>
                        <button
                          type="button"
                          disabled={resolvingId === c.id}
                          onClick={() => void handleResolveConflict(c.id, "keep_both")}
                          className="rounded-lg bg-sky-600 px-3 py-1.5 text-xs font-medium text-white transition hover:bg-sky-500 disabled:opacity-40"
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
          <div className="space-y-5">
            <div className="flex min-h-11 flex-wrap items-center justify-between gap-3">
              <h1 className="text-2xl font-semibold tracking-tight">{t.activityTitle}</h1>
              <div className="flex items-center gap-2">
                <ExpandableSearch
                  value={activitySearch}
                  onChange={setActivitySearch}
                  placeholder={t.searchActivity}
                />
                <SegmentedTabs<ActivityFilter>
                  size="lg"
                  variant="surface"
                  value={activityFilter}
                  onChange={setActivityFilter}
                  items={[
                    { value: "all", label: t.filterAll },
                    { value: "succeeded", label: t.filterSucceeded },
                    { value: "issues", label: t.filterIssues },
                  ]}
                />
              </div>
            </div>

            {filteredRuns.length === 0 ? (
              <div className="glass-card rounded-2xl p-8 text-center text-sm text-slate-500 dark:text-slate-400">
                {t.activityEmpty}
              </div>
            ) : (
              <div className="glass-card overflow-hidden rounded-2xl">
                <table className="w-full text-left text-xs">
                  <thead className="border-b border-slate-200/70 bg-slate-100/50 text-slate-500 dark:border-white/[0.07] dark:bg-white/[0.03] dark:text-slate-400">
                    <tr>
                      <th className="px-4 py-3 font-medium">Job</th>
                      <th className="px-4 py-3 font-medium">Status</th>
                      <th className="px-4 py-3 font-medium">+ / ↻ / 🗑</th>
                      <th className="px-4 py-3 font-medium">Data</th>
                      <th className="px-4 py-3 font-medium">Time</th>
                      <th className="px-4 py-3 text-right font-medium" />
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-slate-200/60 dark:divide-white/[0.06]">
                    {filteredRuns.map((run) => (
                      <tr key={run.id} className="transition-colors hover:bg-slate-900/[0.02] dark:hover:bg-white/[0.03]">
                        <td className="px-4 py-3 font-medium">{run.job_name}</td>
                        <td className="px-4 py-3">{run.status}</td>
                        <td className="px-4 py-3 font-mono">
                          {run.files_copied} / {run.files_updated} / {run.files_deleted}
                        </td>
                        <td className="px-4 py-3">{formatBytes(run.bytes_transferred)}</td>
                        <td className="px-4 py-3 text-slate-500 dark:text-slate-400">
                          {new Date(run.finished_at_ms).toLocaleString()}
                        </td>
                        <td className="px-4 py-3 text-right">
                          <button
                            type="button"
                            disabled={undoingJobId === run.job_id}
                            onClick={() => void handleUndoLastRun(run.job_id)}
                            className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1 text-[11px] font-medium text-slate-600 transition hover:bg-slate-100 disabled:opacity-40 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
                          >
                            <RotateCcw className="h-3 w-3" />
                            {t.undoLastRun}
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        )}

        {tab === "statistics" && <StatisticsView language={prefs.language} stats={stats} />}

        {tab === "settings" && (
          <SettingsView
            prefs={prefs}
            appInfo={appInfo}
            diagnostics={diagnostics}
            updateInfo={updateInfo}
            checkingUpdate={checkingUpdate}
            installingUpdate={installingUpdate}
            updateProgress={updateProgress}
            onUpdatePrefs={handleUpdatePrefs}
            onCheckUpdate={handleCheckUpdate}
            onInstallUpdate={handleInstallUpdate}
            onReloadAll={reloadAll}
            onBanner={(info, err) => {
              setBannerInfo(info);
              setBannerError(err);
            }}
          />
        )}
      </main>

      {prefsLoaded && !prefs.onboarding_completed && (
        <OnboardingModal
          prefs={prefs}
          onChange={handleUpdatePrefs}
          onComplete={() => handleUpdatePrefs({ ...prefs, onboarding_completed: true })}
        />
      )}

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
          onExecute={(allowGuarded, skipPaths) =>
            handleExecute(
              activePreview.job,
              allowGuarded,
              skipPaths,
              activePreview.plan.fingerprint
            )
          }
        />
      )}

      {versionsJob && (
        <VersionsModal
          language={prefs.language}
          jobId={versionsJob.id}
          jobName={versionsJob.name}
          onClose={() => setVersionsJob(null)}
        />
      )}

      {helpOpen && (
        <HelpAboutModal
          language={prefs.language}
          version={appInfo?.version ?? "0.9.6"}
          onClose={() => setHelpOpen(false)}
        />
      )}

      <ToastStack toasts={toasts} onDismiss={dismissToast} />
    </div>
  );
}
