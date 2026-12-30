import { useState } from "react";
import {
  ArrowLeftRight,
  ArrowRight,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Cloud,
  CopyPlus,
  HardDrive,
  KeyRound,
  RefreshCw,
  RotateCcw,
  Server,
  ShieldCheck,
  Sliders,
  X,
} from "lucide-react";
import type {
  CompareMethod,
  ConflictPolicy,
  CustomAction,
  CustomSyncRules,
  DeletionPolicy,
  JobConfig,
  LanguagePreference,
  SymlinkPolicy,
  SyncMode,
  TriggerConfig,
} from "../lib/ipc.generated";
import { api } from "../lib/api";
import { getTranslations } from "../i18n/translations";
import { InlineFolderPicker } from "./InlineFolderPicker";
import { Toggle } from "./Toggle";
import { AnimatedCheck } from "./AnimatedCheck";

interface Props {
  language: LanguagePreference;
  initialJob: JobConfig | null;
  onClose: () => void;
  onSaved: () => Promise<void>;
}

const DEFAULT_EXCLUDES = ["Thumbs.db", "desktop.ini", ".DS_Store", "~$*", ".~lock.*#"];
const DEFAULT_CUSTOM_RULES: CustomSyncRules = {
  source_only: "copy_to_target",
  target_only: "none",
  source_newer: "copy_to_target",
  target_newer: "none",
  deleted_on_source: "none",
  deleted_on_target: "none",
};

const FIELD_CLS =
  "h-10 w-full rounded-xl border border-slate-300/80 bg-white/80 px-3.5 text-sm outline-none focus:border-sky-500 dark:border-white/[0.1] dark:bg-white/[0.04]";
const TEXTAREA_CLS =
  "w-full rounded-xl border border-slate-300/80 bg-white/80 p-3 font-mono text-sm outline-none focus:border-sky-500 dark:border-white/[0.1] dark:bg-white/[0.04]";

function pathBasename(raw: string): string {
  const cleaned = raw.trim().replace(/[\\/]+$/, "");
  if (!cleaned) return "";
  const parts = cleaned.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? cleaned;
}

function suggestJobName(src: string, dst: string): string {
  const s = pathBasename(src);
  const d = pathBasename(dst);
  if (s && d) return `${s} → ${d}`;
  return s || d;
}

export function JobWizardModal({ language, initialJob, onClose, onSaved }: Props) {
  const t = getTranslations(language);
  const [step, setStep] = useState(0);
  const [folderTab, setFolderTab] = useState<"source" | "target">("source");
  const [endpointKind, setEndpointKind] = useState<"local" | "webdav" | "sftp">("local");
  const [remoteUrl, setRemoteUrl] = useState("");
  const [remoteUser, setRemoteUser] = useState("");
  const [remotePassword, setRemotePassword] = useState("");
  const [sftpHost, setSftpHost] = useState("");
  const [sftpPort, setSftpPort] = useState("22");
  const [sftpPath, setSftpPath] = useState("/backup");
  const [remoteTesting, setRemoteTesting] = useState(false);
  const [remoteTestResult, setRemoteTestResult] = useState<{ ok: boolean; msg: string } | null>(
    null
  );
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [name, setName] = useState(initialJob?.name ?? "");
  const [nameManual, setNameManual] = useState(Boolean(initialJob?.name));
  const [sourcePath, setSourcePath] = useState(initialJob?.source.path ?? "");
  const [targetPath, setTargetPath] = useState(initialJob?.target.path ?? "");
  const [requireMarker, setRequireMarker] = useState(initialJob?.target.require_marker ?? true);
  const markerId = initialJob?.target.expected_marker_id ?? "";
  const [mode, setMode] = useState<SyncMode>(initialJob?.mode ?? "update");
  const [customRules, setCustomRules] = useState<CustomSyncRules>(
    initialJob?.custom_rules ?? DEFAULT_CUSTOM_RULES
  );
  const [compareMethod, setCompareMethod] = useState<CompareMethod>(
    initialJob?.compare_method ?? "size_and_time"
  );
  const [symlinkPolicy, setSymlinkPolicy] = useState<SymlinkPolicy>(
    initialJob?.symlink_policy ?? "ignore"
  );
  const [preservePermissions, setPreservePermissions] = useState(
    initialJob?.preserve_permissions ?? false
  );
  const [conflictPolicy, setConflictPolicy] = useState<ConflictPolicy>(
    initialJob?.conflict_policy ?? "manual"
  );

  const initialTrigger = initialJob?.trigger ?? {
    kind: "realtime" as const,
    debounce_secs: 4,
    fallback_scan_minutes: 15,
  };
  const [triggerKind, setTriggerKind] = useState<"manual" | "realtime" | "interval" | "schedule">(
    initialTrigger.kind
  );
  const [debounceSecs, setDebounceSecs] = useState(
    initialTrigger.kind === "realtime" ? initialTrigger.debounce_secs : 4
  );
  const [fallbackMinutes, setFallbackMinutes] = useState(
    initialTrigger.kind === "realtime" ? initialTrigger.fallback_scan_minutes : 15
  );
  const [everyMinutes, setEveryMinutes] = useState(
    initialTrigger.kind === "interval" ? initialTrigger.every_minutes : 30
  );
  const [scheduleTime, setScheduleTime] = useState(() => {
    if (initialTrigger.kind === "schedule") {
      return `${String(initialTrigger.hour).padStart(2, "0")}:${String(initialTrigger.minute).padStart(2, "0")}`;
    }
    return "21:00";
  });
  const [scheduleWeekdays, setScheduleWeekdays] = useState<number[]>(
    initialTrigger.kind === "schedule" ? initialTrigger.days_of_week : []
  );
  const [triggerOnResume, setTriggerOnResume] = useState(initialJob?.trigger_on_resume ?? false);
  const [pauseOnBattery, setPauseOnBattery] = useState(initialJob?.pause_on_battery ?? false);
  const [appExitProcess, setAppExitProcess] = useState(initialJob?.app_exit_process ?? "");
  const [detectRenames, setDetectRenames] = useState(initialJob?.detect_renames ?? true);
  const [minFreeSpaceMb, setMinFreeSpaceMb] = useState(initialJob?.min_free_space_mb ?? 100);
  const [wolMac, setWolMac] = useState(initialJob?.hooks?.wol_mac ?? "");
  const [preSyncCmd, setPreSyncCmd] = useState(initialJob?.hooks?.pre_sync_command ?? "");
  const [postSyncCmd, setPostSyncCmd] = useState(initialJob?.hooks?.post_sync_command ?? "");
  const [onErrorCmd, setOnErrorCmd] = useState(initialJob?.hooks?.on_error_command ?? "");

  const [excludesText, setExcludesText] = useState(
    (initialJob?.filters.exclude_globs ?? DEFAULT_EXCLUDES).join("\n")
  );
  const [ignoreTempLockFiles, setIgnoreTempLockFiles] = useState(
    initialJob?.filters.ignore_temp_lock_files ?? true
  );
  const [extraTargetsText, setExtraTargetsText] = useState(
    (initialJob?.extra_targets ?? []).map((e) => e.path).join("\n")
  );
  const [guardEnabled, setGuardEnabled] = useState(initialJob?.deletion_guard.enabled ?? true);
  const [maxDeleteCount, setMaxDeleteCount] = useState(
    initialJob?.deletion_guard.max_delete_count ?? 100
  );
  const [maxDeletePercent, setMaxDeletePercent] = useState(
    initialJob?.deletion_guard.max_delete_percent ?? 20
  );

  const initialPolicy = initialJob?.deletion_policy ?? {
    policy: "versioning" as const,
    folder_name: ".synvero-versions",
    max_versions: 5,
    max_age_days: 30,
  };
  const [policyType, setPolicyType] = useState<
    "versioning" | "staggered_versioning" | "recycle_bin" | "permanent"
  >(initialPolicy.policy);
  const [maxVersions, setMaxVersions] = useState(
    initialPolicy.policy === "versioning" ? initialPolicy.max_versions : 5
  );
  const [maxAgeDays, setMaxAgeDays] = useState(
    initialPolicy.policy === "versioning"
      ? initialPolicy.max_age_days
      : initialPolicy.policy === "staggered_versioning"
        ? initialPolicy.max_age_days
        : 30
  );

  const [concurrency, setConcurrency] = useState(initialJob?.transfer.concurrency ?? 4);
  const [bandwidthKbps, setBandwidthKbps] = useState(
    initialJob?.transfer.bandwidth_limit_kbps ?? 0
  );
  const [maxRetries, setMaxRetries] = useState(initialJob?.transfer.max_retries ?? 3);

  const steps = [t.stepFolders, t.stepMode, t.stepSafety];

  const handleSourceChange = (nextPath: string) => {
    setSourcePath(nextPath);
    if (!nameManual) {
      setName(suggestJobName(nextPath, targetPath));
    }
  };

  const handleTargetChange = (nextPath: string) => {
    setTargetPath(nextPath);
    if (!nameManual) {
      setName(suggestJobName(sourcePath, nextPath));
    }
  };

  const buildRemoteUri = (): string | null => {
    if (endpointKind === "webdav") {
      const raw = remoteUrl.trim().replace(/\/+$/, "");
      if (!raw) return null;
      const isPlainHttp = raw.startsWith("http://") || raw.startsWith("webdav://");
      const scheme = isPlainHttp ? "webdav://" : "webdavs://";
      const withoutScheme = raw.replace(/^(https?|webdavs?):\/\//i, "");
      const slashIdx = withoutScheme.indexOf("/");
      const authority = slashIdx >= 0 ? withoutScheme.slice(0, slashIdx) : withoutScheme;
      const path = slashIdx >= 0 ? withoutScheme.slice(slashIdx) : "";
      const cleanHost = authority.includes("@")
        ? authority.slice(authority.lastIndexOf("@") + 1)
        : authority;
      const user = remoteUser.trim();
      return user ? `${scheme}${user}@${cleanHost}${path}` : `${scheme}${cleanHost}${path}`;
    }
    if (endpointKind === "sftp") {
      const host = sftpHost.trim();
      if (!host) return null;
      const user = remoteUser.trim();
      const port = sftpPort.trim();
      const path = sftpPath.trim().startsWith("/") ? sftpPath.trim() : `/${sftpPath.trim()}`;
      const auth = user ? `${user}@` : "";
      const portPart = port && port !== "22" ? `:${port}` : "";
      return `sftp://${auth}${host}${portPart}${path}`;
    }
    return null;
  };

  const parseNonNegativeInt = (raw: string | number, fallback: number): number => {
    if (typeof raw === "number") {
      return Number.isFinite(raw) && raw >= 0 ? Math.floor(raw) : fallback;
    }
    const trimmed = raw.trim();
    if (trimmed === "") return fallback;
    const n = Number(trimmed);
    if (!Number.isFinite(n) || n < 0) return fallback;
    return Math.floor(n);
  };

  const normalizeForCompare = (raw: string): string =>
    raw.trim().replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();

  const effectiveName = name.trim() || suggestJobName(sourcePath, targetPath);
  const pathsIdentical =
    sourcePath.trim().length > 0 &&
    targetPath.trim().length > 0 &&
    normalizeForCompare(sourcePath) === normalizeForCompare(targetPath);
  const canAdvance =
    step !== 0 ||
    (effectiveName.length > 0 &&
      sourcePath.trim().length > 0 &&
      targetPath.trim().length > 0 &&
      !pathsIdentical);

  const existingVersionsFolder =
    initialJob?.deletion_policy.policy === "versioning" ||
    initialJob?.deletion_policy.policy === "staggered_versioning"
      ? initialJob.deletion_policy.folder_name
      : ".synvero-versions";

  const buildDeletionPolicy = (): DeletionPolicy => {
    if (policyType === "recycle_bin") return { policy: "recycle_bin" };
    if (policyType === "permanent") return { policy: "permanent" };
    if (policyType === "staggered_versioning") {
      return {
        policy: "staggered_versioning",
        folder_name: existingVersionsFolder || ".synvero-versions",
        max_age_days: parseNonNegativeInt(maxAgeDays, 365),
      };
    }
    return {
      policy: "versioning",
      folder_name: existingVersionsFolder || ".synvero-versions",
      max_versions: Math.max(1, parseNonNegativeInt(maxVersions, 5)),
      max_age_days: parseNonNegativeInt(maxAgeDays, 30),
    };
  };

  const applyFilterPreset = (patterns: string[]) => {
    const existing = excludesText
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean);
    const merged = Array.from(new Set([...existing, ...patterns]));
    setExcludesText(merged.join("\n"));
  };

  const buildTrigger = (): TriggerConfig => {
    if (triggerKind === "realtime") {
      return {
        kind: "realtime",
        debounce_secs: Math.max(1, parseNonNegativeInt(debounceSecs, 4)),
        fallback_scan_minutes: parseNonNegativeInt(fallbackMinutes, 0),
      };
    }
    if (triggerKind === "interval") {
      return {
        kind: "interval",
        every_minutes: Math.max(1, parseNonNegativeInt(everyMinutes, 30)),
      };
    }
    if (triggerKind === "schedule") {
      const [hStr, mStr] = scheduleTime.split(":");
      const preservedDaysOfMonth =
        initialJob?.trigger.kind === "schedule" ? initialJob.trigger.days_of_month : [];
      return {
        kind: "schedule",
        hour: Math.min(23, parseNonNegativeInt(hStr ?? "0", 0)),
        minute: Math.min(59, parseNonNegativeInt(mStr ?? "0", 0)),
        days_of_week: scheduleWeekdays,
        days_of_month: preservedDaysOfMonth,
      };
    }
    return { kind: "manual" };
  };

  const handleSave = async () => {
    setSaving(true);
    setError(null);
    try {
      const targetPathChanged =
        initialJob != null &&
        normalizeForCompare(targetPath) !== normalizeForCompare(initialJob.target.path);
      const sourcePathChanged =
        initialJob != null &&
        normalizeForCompare(sourcePath) !== normalizeForCompare(initialJob.source.path);

      let resolvedMarkerId = targetPathChanged ? null : markerId.trim() || null;
      if (requireMarker && !resolvedMarkerId) {
        try {
          resolvedMarkerId = await api.initTargetMarker(targetPath.trim(), null);
        } catch {
          // If target is currently offline, backend upsert_job will pause the job until verified.
        }
      }

      const excludeGlobs = excludesText
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean);

      const extraTargets = extraTargetsText
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean)
        .map((path) => {
          const existing = initialJob?.extra_targets.find((et) => et.path === path);
          return (
            existing ?? {
              path,
              expected_marker_id: null,
              require_marker: false,
            }
          );
        });

      const bw = Number(bandwidthKbps) || 0;
      const job: JobConfig = {
        id: initialJob?.id ?? "",
        name: effectiveName,
        source: {
          path: sourcePath.trim(),
          expected_marker_id: sourcePathChanged
            ? null
            : (initialJob?.source.expected_marker_id ?? null),
          require_marker: initialJob?.source.require_marker ?? false,
        },
        target: {
          path: targetPath.trim(),
          expected_marker_id: resolvedMarkerId,
          require_marker: requireMarker,
        },
        extra_targets: extraTargets,
        mode,
        custom_rules: mode === "custom" ? customRules : null,
        compare_method: compareMethod,
        symlink_policy: symlinkPolicy,
        preserve_permissions: preservePermissions,
        filters: {
          include_globs: initialJob?.filters.include_globs ?? [],
          exclude_globs: excludeGlobs,
          ignore_temp_lock_files: ignoreTempLockFiles,
        },
        deletion_guard: {
          enabled: guardEnabled,
          max_delete_count: parseNonNegativeInt(maxDeleteCount, 100),
          max_delete_percent: Math.min(100, Math.max(1, parseNonNegativeInt(maxDeletePercent, 20))),
        },
        deletion_policy: buildDeletionPolicy(),
        transfer: {
          concurrency: Math.min(16, Math.max(1, Number(concurrency) || 4)),
          bandwidth_limit_kbps: bw > 0 ? bw : null,
          max_retries: Math.min(10, Math.max(0, Number(maxRetries) || 0)),
          retry_delay_ms: initialJob?.transfer.retry_delay_ms ?? 400,
        },
        trigger: buildTrigger(),
        conflict_policy: conflictPolicy,
        hooks: {
          wol_mac: wolMac.trim() || null,
          wol_wait_secs: initialJob?.hooks?.wol_wait_secs ?? 15,
          pre_sync_command: preSyncCmd.trim() || null,
          post_sync_command: postSyncCmd.trim() || null,
          on_error_command: onErrorCmd.trim() || null,
        },
        min_free_space_mb: Math.max(0, Number(minFreeSpaceMb) || 0),
        detect_renames: detectRenames,
        app_exit_process: appExitProcess.trim() || null,
        trigger_on_resume: triggerOnResume,
        pause_on_battery: pauseOnBattery,
        timestamp_tolerance_secs: initialJob?.timestamp_tolerance_secs ?? 2,
        enabled: initialJob?.enabled ?? true,
      };

      await api.upsertJob(job);
      await onSaved();
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const modeCards: [SyncMode, string, string, typeof ArrowRight][] = [
    ["update", t.modeUpdate, t.modeUpdateDesc, ArrowRight],
    ["mirror", t.modeMirror, t.modeMirrorDesc, RefreshCw],
    ["two_way", t.modeTwoWay, t.modeTwoWayDesc, ArrowLeftRight],
    ["add_only", t.modeAddOnly, t.modeAddOnlyDesc, CopyPlus],
    ["restore", t.modeRestore, t.modeRestoreDesc, RotateCcw],
    ["custom", t.modeCustom, t.modeCustomDesc, Sliders],
  ];

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/55 p-4 backdrop-blur-xs">
      <div className="flex max-h-[92vh] w-full max-w-3xl flex-col rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center justify-between border-b border-slate-200 px-6 py-4 dark:border-slate-800">
          <div>
            <h2 className="text-lg font-semibold">
              {initialJob ? t.wizardTitleEdit : t.wizardTitleNew}
            </h2>
            <div className="mt-2.5 flex flex-wrap gap-2">
              {steps.map((label, idx) => (
                <button
                  key={label}
                  type="button"
                  onClick={() => idx <= step && setStep(idx)}
                  className={`whitespace-nowrap rounded-full px-3.5 py-1.5 text-sm font-medium transition ${
                    idx === step
                      ? "bg-sky-600 text-white"
                      : idx < step
                        ? "bg-sky-50 text-sky-700 dark:bg-sky-950/60 dark:text-sky-300"
                        : "bg-slate-100 text-slate-500 dark:bg-slate-800 dark:text-slate-400"
                  }`}
                >
                  {idx + 1}. {label}
                </button>
              ))}
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="flex h-8 w-8 items-center justify-center rounded-xl text-slate-500 transition-all duration-250 ease-out hover:bg-slate-200/80 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-white/[0.1] dark:hover:text-white"
          >
            <X className="h-4.5 w-4.5" />
          </button>
        </div>

        <div className="thin-scroll flex-1 space-y-5 overflow-y-auto px-6 py-5">
          {error && (
            <div className="rounded-xl border border-rose-200 bg-rose-50 px-4 py-2.5 text-sm text-rose-700 dark:border-rose-900/60 dark:bg-rose-950/40 dark:text-rose-300">
              {error}
            </div>
          )}

          {step === 0 && (
            <div className="space-y-4">
              <div>
                <label className="mb-1.5 block text-sm font-medium text-slate-700 dark:text-slate-200">
                  {t.jobName}
                </label>
                <input
                  value={name}
                  onChange={(e) => {
                    setName(e.target.value);
                    setNameManual(e.target.value.trim().length > 0);
                  }}
                  placeholder="Documents → NAS"
                  className={FIELD_CLS}
                />
              </div>

              <div className="rounded-2xl border border-slate-200/80 p-4 dark:border-white/[0.08]">
                <div className="mb-3 grid grid-cols-2 gap-2.5">
                  <button
                    type="button"
                    onClick={() => setFolderTab("source")}
                    className={`rounded-xl border px-3.5 py-2.5 text-left transition ${
                      folderTab === "source"
                        ? "border-sky-500 bg-sky-50/70 dark:bg-sky-500/15"
                        : "border-slate-200/80 dark:border-white/[0.08]"
                    }`}
                  >
                    <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                      1. {t.source}
                    </div>
                    <div className="mt-0.5 truncate font-mono text-sm">
                      {sourcePath || "—"}
                    </div>
                  </button>
                  <button
                    type="button"
                    onClick={() => setFolderTab("target")}
                    className={`rounded-xl border px-3.5 py-2.5 text-left transition ${
                      folderTab === "target"
                        ? "border-sky-500 bg-sky-50/70 dark:bg-sky-500/15"
                        : "border-slate-200/80 dark:border-white/[0.08]"
                    }`}
                  >
                    <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                      2. {t.target}
                    </div>
                    <div className="mt-0.5 truncate font-mono text-sm">
                      {targetPath || "—"}
                    </div>
                  </button>
                </div>

                <div className="mb-3 flex flex-wrap items-center gap-1.5">
                  {(
                    [
                      ["local", t.endpointLocal, HardDrive],
                      ["webdav", t.endpointWebdav, Cloud],
                      ["sftp", t.endpointSftp, Server],
                    ] as const
                  ).map(([kind, label, Icon]) => (
                    <button
                      key={kind}
                      type="button"
                      onClick={() => {
                        setEndpointKind(kind);
                        setRemoteTestResult(null);
                      }}
                      className={`inline-flex h-8 items-center gap-1.5 rounded-lg px-3 text-xs font-medium transition ${
                        endpointKind === kind
                          ? "bg-sky-600 text-white shadow-xs"
                          : "border border-slate-200/80 text-slate-600 hover:bg-slate-100 dark:border-white/[0.1] dark:text-slate-300 dark:hover:bg-white/[0.06]"
                      }`}
                    >
                      <Icon className="h-3.5 w-3.5" />
                      {label}
                    </button>
                  ))}
                </div>

                {endpointKind === "local" ? (
                  folderTab === "source" ? (
                    <InlineFolderPicker
                      value={sourcePath}
                      onChange={handleSourceChange}
                      placeholder="C:\Users\Name\Documents"
                      browseLabel={t.browse}
                      emptyDirLabel={t.emptyDir}
                    />
                  ) : (
                    <InlineFolderPicker
                      value={targetPath}
                      onChange={handleTargetChange}
                      placeholder="\\NAS\Backup\Documents"
                      browseLabel={t.browse}
                      emptyDirLabel={t.emptyDir}
                    />
                  )
                ) : (
                  <div className="space-y-3 rounded-xl border border-slate-200/70 bg-slate-50/60 p-3.5 dark:border-white/[0.08] dark:bg-white/[0.02]">
                    {endpointKind === "webdav" ? (
                      <>
                        <div>
                          <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                            {t.remoteUrl}
                          </label>
                          <input
                            value={remoteUrl}
                            onChange={(e) => setRemoteUrl(e.target.value)}
                            placeholder="https://cloud.example.com/remote.php/dav/files/user/Backup"
                            className={`${FIELD_CLS} font-mono`}
                          />
                        </div>
                        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                          <div>
                            <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                              {t.remoteUser}
                            </label>
                            <input
                              value={remoteUser}
                              onChange={(e) => setRemoteUser(e.target.value)}
                              placeholder="alice"
                              className={FIELD_CLS}
                            />
                          </div>
                          <div>
                            <label className="mb-1 flex items-center gap-1.5 text-xs font-medium text-slate-600 dark:text-slate-300">
                              <KeyRound className="h-3.5 w-3.5 text-sky-500" />
                              {t.remotePassVault}
                            </label>
                            <input
                              type="password"
                              value={remotePassword}
                              onChange={(e) => setRemotePassword(e.target.value)}
                              placeholder="••••••••"
                              className={FIELD_CLS}
                            />
                          </div>
                        </div>
                        <p className="text-xs text-slate-500 dark:text-slate-400">
                          {t.remoteVaultHint}
                        </p>
                      </>
                    ) : (
                      <>
                        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                          <div className="sm:col-span-2">
                            <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                              {t.remoteHost}
                            </label>
                            <input
                              value={sftpHost}
                              onChange={(e) => setSftpHost(e.target.value)}
                              placeholder="nas.local"
                              className={`${FIELD_CLS} font-mono`}
                            />
                          </div>
                          <div>
                            <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                              {t.remotePort}
                            </label>
                            <input
                              value={sftpPort}
                              onChange={(e) => setSftpPort(e.target.value)}
                              placeholder="22"
                              className={`${FIELD_CLS} font-mono`}
                            />
                          </div>
                        </div>
                        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                          <div>
                            <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                              {t.remoteUser}
                            </label>
                            <input
                              value={remoteUser}
                              onChange={(e) => setRemoteUser(e.target.value)}
                              placeholder="backup"
                              className={FIELD_CLS}
                            />
                          </div>
                          <div>
                            <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                              {t.remotePath}
                            </label>
                            <input
                              value={sftpPath}
                              onChange={(e) => setSftpPath(e.target.value)}
                              placeholder="/volume1/backup"
                              className={`${FIELD_CLS} font-mono`}
                            />
                          </div>
                        </div>
                        <p className="text-xs text-slate-500 dark:text-slate-400">
                          {t.remoteSftpHint}
                        </p>
                      </>
                    )}

                    <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          disabled={remoteTesting}
                          onClick={async () => {
                            const uri = buildRemoteUri();
                            if (!uri) return;
                            setRemoteTesting(true);
                            setRemoteTestResult(null);
                            try {
                              await api.testRemoteEndpoint(
                                uri,
                                endpointKind === "webdav" ? remotePassword : null
                              );
                              setRemoteTestResult({ ok: true, msg: t.connectionOk });
                            } catch (err) {
                              setRemoteTestResult({ ok: false, msg: String(err) });
                            } finally {
                              setRemoteTesting(false);
                            }
                          }}
                          className="h-9 rounded-xl border border-slate-300/80 bg-white px-3.5 text-xs font-medium text-slate-700 hover:bg-slate-50 disabled:opacity-50 dark:border-white/[0.12] dark:bg-white/[0.06] dark:text-slate-200"
                        >
                          {remoteTesting ? t.testingConnection : t.testConnection}
                        </button>
                        <button
                          type="button"
                          onClick={async () => {
                            const uri = buildRemoteUri();
                            if (!uri) return;
                            try {
                              if (endpointKind === "webdav" && remotePassword.trim()) {
                                await api.saveRemoteEndpointSecret(uri, remotePassword);
                              }
                              if (folderTab === "source") {
                                handleSourceChange(uri);
                              } else {
                                handleTargetChange(uri);
                              }
                              setRemotePassword("");
                              setRemoteTestResult({ ok: true, msg: t.secretSaved });
                            } catch (err) {
                              setRemoteTestResult({ ok: false, msg: String(err) });
                            }
                          }}
                          className="h-9 rounded-xl bg-sky-600 px-3.5 text-xs font-medium text-white hover:bg-sky-500"
                        >
                          {t.applyRemote}
                        </button>
                      </div>
                      {remoteTestResult && (
                        <span
                          className={`inline-flex items-center gap-1.5 text-xs font-medium ${
                            remoteTestResult.ok
                              ? "text-emerald-600 dark:text-emerald-400"
                              : "text-rose-600 dark:text-rose-400"
                          }`}
                        >
                          {remoteTestResult.ok && <AnimatedCheck className="h-4 w-4 shrink-0" />}
                          <span className="max-w-xs truncate">{remoteTestResult.msg}</span>
                        </span>
                      )}
                    </div>
                  </div>
                )}
                <p className="mt-2 text-xs text-slate-500 dark:text-slate-400">{t.macrosHint}</p>
              </div>

              <div className="rounded-xl border border-slate-200/80 bg-slate-50/70 p-4 dark:border-white/[0.08] dark:bg-white/[0.03]">
                <div className="flex items-start gap-3">
                  <ShieldCheck className="mt-0.5 h-5 w-5 shrink-0 text-sky-500" />
                  <div className="flex-1">
                    <Toggle
                      checked={requireMarker}
                      onChange={setRequireMarker}
                      label={t.targetProtection}
                      description={t.targetProtectionHint}
                    />
                  </div>
                </div>
              </div>
            </div>
          )}

          {step === 1 && (
            <div className="space-y-5">
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
                {modeCards.map(([value, label, desc, Icon]) => (
                  <button
                    key={value}
                    type="button"
                    onClick={() => setMode(value)}
                    className={`rounded-xl border p-4 text-left transition ${
                      mode === value
                        ? "border-sky-500 bg-sky-50/70 dark:bg-sky-500/15"
                        : "border-slate-200/80 hover:border-slate-300 dark:border-white/[0.08]"
                    }`}
                  >
                    <Icon className="mb-2 h-5 w-5 text-sky-500" />
                    <div className="text-sm font-semibold">{label}</div>
                    <div className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                      {desc}
                    </div>
                  </button>
                ))}
              </div>

              {mode === "custom" && (
                <div className="rounded-xl border border-slate-200/80 p-4 dark:border-white/[0.08]">
                  <div className="mb-3 text-sm font-semibold text-slate-700 dark:text-slate-200">
                    {t.customRulesTitle}
                  </div>
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                    {(
                      [
                        ["source_only", t.ruleSourceOnly],
                        ["target_only", t.ruleTargetOnly],
                        ["source_newer", t.ruleSourceNewer],
                        ["target_newer", t.ruleTargetNewer],
                        ["deleted_on_source", t.ruleDeletedSource],
                        ["deleted_on_target", t.ruleDeletedTarget],
                      ] as [keyof CustomSyncRules, string][]
                    ).map(([field, label]) => (
                      <div key={field}>
                        <label className="mb-1.5 block text-xs font-medium text-slate-500 dark:text-slate-400">
                          {label}
                        </label>
                        <select
                          value={customRules[field]}
                          onChange={(e) =>
                            setCustomRules((prev) => ({
                              ...prev,
                              [field]: e.target.value as CustomAction,
                            }))
                          }
                          className={FIELD_CLS}
                        >
                          <option value="none">{t.actNone}</option>
                          <option value="copy_to_target">{t.actCopyTarget}</option>
                          <option value="copy_to_source">{t.actCopySource}</option>
                          <option value="delete_target">{t.actDeleteTarget}</option>
                          <option value="delete_source">{t.actDeleteSource}</option>
                          <option value="keep_both">{t.actKeepBoth}</option>
                          <option value="conflict">{t.actConflict}</option>
                        </select>
                      </div>
                    ))}
                  </div>
                </div>
              )}

              {mode === "two_way" && (
                <div className="rounded-xl border border-slate-200/80 p-4 dark:border-white/[0.08]">
                  <div className="mb-2.5 text-sm font-semibold text-slate-700 dark:text-slate-200">
                    {t.conflictPolicyLabel}
                  </div>
                  <div className="flex flex-wrap gap-2">
                    {(
                      [
                        ["manual", t.conflictManual],
                        ["keep_newest", t.conflictKeepNewest],
                        ["keep_source", t.conflictKeepSource],
                        ["keep_target", t.conflictKeepTarget],
                        ["keep_both", t.conflictKeepBoth],
                      ] as [ConflictPolicy, string][]
                    ).map(([val, label]) => (
                      <button
                        key={val}
                        type="button"
                        onClick={() => setConflictPolicy(val)}
                        className={`rounded-xl border px-3.5 py-2 text-sm font-medium ${
                          conflictPolicy === val
                            ? "border-sky-500 bg-sky-50 text-sky-700 dark:bg-sky-500/15 dark:text-sky-300"
                            : "border-slate-200/80 dark:border-white/[0.08]"
                        }`}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                </div>
              )}

              <div className="rounded-xl border border-slate-200/80 p-4 dark:border-white/[0.08]">
                <div className="mb-2.5 text-sm font-semibold text-slate-700 dark:text-slate-200">
                  {t.triggerLabel}
                </div>
                <div className="grid grid-cols-4 gap-2">
                  {(
                    [
                      ["realtime", t.triggerRealtime],
                      ["interval", t.triggerInterval],
                      ["schedule", t.triggerSchedule],
                      ["manual", t.triggerManual],
                    ] as const
                  ).map(([val, label]) => (
                    <button
                      key={val}
                      type="button"
                      onClick={() => setTriggerKind(val)}
                      className={`rounded-xl border px-3 py-2.5 text-sm font-medium ${
                        triggerKind === val
                          ? "border-sky-500 bg-sky-50 text-sky-700 dark:bg-sky-500/15 dark:text-sky-300"
                          : "border-slate-200/80 dark:border-white/[0.08]"
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
                {triggerKind === "realtime" && (
                  <div className="mt-4 grid grid-cols-2 gap-3">
                    <div>
                      <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                        {t.debounceSecs}
                      </label>
                      <input
                        type="number"
                        min={1}
                        max={300}
                        value={debounceSecs}
                        onChange={(e) => setDebounceSecs(Number(e.target.value))}
                        className={FIELD_CLS}
                      />
                    </div>
                    <div>
                      <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                        {t.fallbackMinutes}
                      </label>
                      <input
                        type="number"
                        min={0}
                        max={1440}
                        value={fallbackMinutes}
                        onChange={(e) => setFallbackMinutes(Number(e.target.value))}
                        className={FIELD_CLS}
                      />
                    </div>
                  </div>
                )}
                {triggerKind === "interval" && (
                  <div className="mt-4">
                    <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                      {t.everyMinutes}
                    </label>
                    <input
                      type="number"
                      min={1}
                      max={10080}
                      value={everyMinutes}
                      onChange={(e) => setEveryMinutes(Number(e.target.value))}
                      className={`${FIELD_CLS} max-w-44`}
                    />
                  </div>
                )}
                {triggerKind === "schedule" && (
                  <div className="mt-4 space-y-3">
                    <div>
                      <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                        {t.scheduleTime}
                      </label>
                      <input
                        type="time"
                        value={scheduleTime}
                        onChange={(e) => setScheduleTime(e.target.value)}
                        className={`${FIELD_CLS} max-w-44`}
                      />
                    </div>
                    <div>
                      <div className="mb-1.5 text-sm text-slate-600 dark:text-slate-300">
                        {t.scheduleWeekdays}
                      </div>
                      <div className="flex flex-wrap gap-2">
                        {(language === "de"
                          ? ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"]
                          : ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
                        ).map((dayLabel, idx) => {
                          const dayNum = idx + 1;
                          const active = scheduleWeekdays.includes(dayNum);
                          return (
                            <button
                              key={dayNum}
                              type="button"
                              onClick={() =>
                                setScheduleWeekdays((prev) =>
                                  prev.includes(dayNum)
                                    ? prev.filter((d) => d !== dayNum)
                                    : [...prev, dayNum].sort()
                                )
                              }
                              className={`h-9 rounded-xl border px-3.5 text-sm font-medium transition ${
                                active
                                  ? "border-sky-500 bg-sky-600 text-white"
                                  : "border-slate-200/80 bg-white/60 text-slate-600 dark:border-white/[0.08] dark:bg-white/[0.04] dark:text-slate-300"
                              }`}
                            >
                              {dayLabel}
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  </div>
                )}
                <div className="mt-4 space-y-3 border-t border-slate-200/70 pt-4 dark:border-white/[0.08]">
                  {triggerKind !== "manual" && (
                    <>
                      <Toggle
                        checked={triggerOnResume}
                        onChange={setTriggerOnResume}
                        label={t.triggerOnResume}
                      />
                      <Toggle
                        checked={pauseOnBattery}
                        onChange={setPauseOnBattery}
                        label={t.pauseOnBattery}
                      />
                    </>
                  )}
                  <div>
                    <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                      {t.appExitProcess}
                    </label>
                    <input
                      value={appExitProcess}
                      onChange={(e) => setAppExitProcess(e.target.value)}
                      placeholder="KeePass.exe"
                      className={`${FIELD_CLS} font-mono`}
                    />
                  </div>
                </div>
              </div>
            </div>
          )}

          {step === 2 && (
            <div className="space-y-4">
              <div className="rounded-xl border border-slate-200/80 p-4 dark:border-white/[0.08]">
                <div className="mb-2.5 text-sm font-semibold text-slate-700 dark:text-slate-200">
                  {t.deletionPolicy}
                </div>
                <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
                  {(
                    [
                      ["versioning", t.policyVersioning],
                      ["staggered_versioning", t.policyStaggered],
                      ["recycle_bin", t.policyRecycleBin],
                      ["permanent", t.policyPermanent],
                    ] as const
                  ).map(([val, label]) => (
                    <button
                      key={val}
                      type="button"
                      onClick={() => setPolicyType(val)}
                      className={`h-10 rounded-xl border px-3 text-sm font-medium ${
                        policyType === val
                          ? "border-sky-500 bg-sky-50 text-sky-700 dark:bg-sky-500/15 dark:text-sky-300"
                          : "border-slate-200/80 dark:border-white/[0.08]"
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
                {policyType === "versioning" && (
                  <div className="mt-4 grid grid-cols-2 gap-3">
                    <div>
                      <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                        {t.maxVersions}
                      </label>
                      <input
                        type="number"
                        min={1}
                        max={100}
                        value={maxVersions}
                        onChange={(e) => setMaxVersions(Number(e.target.value))}
                        className={FIELD_CLS}
                      />
                    </div>
                    <div>
                      <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                        {t.maxAgeDays}
                      </label>
                      <input
                        type="number"
                        min={0}
                        max={3650}
                        value={maxAgeDays}
                        onChange={(e) => setMaxAgeDays(Number(e.target.value))}
                        className={FIELD_CLS}
                      />
                    </div>
                  </div>
                )}
                {policyType === "staggered_versioning" && (
                  <div className="mt-4">
                    <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                      {t.maxAgeDays}
                    </label>
                    <input
                      type="number"
                      min={0}
                      max={3650}
                      value={maxAgeDays}
                      onChange={(e) => setMaxAgeDays(Number(e.target.value))}
                      className={`${FIELD_CLS} max-w-44`}
                    />
                  </div>
                )}
              </div>

              <div className="rounded-xl border border-slate-200/80 p-4 dark:border-white/[0.08]">
                <Toggle
                  checked={guardEnabled}
                  onChange={setGuardEnabled}
                  label={t.deletionGuard}
                  description={t.deletionGuardHint}
                />
                {guardEnabled && (
                  <div className="mt-4 grid grid-cols-2 gap-3">
                    <div>
                      <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                        {t.maxDeleteCount}
                      </label>
                      <input
                        type="number"
                        min={1}
                        value={maxDeleteCount}
                        onChange={(e) => setMaxDeleteCount(Number(e.target.value))}
                        className={FIELD_CLS}
                      />
                    </div>
                    <div>
                      <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                        {t.maxDeletePercent}
                      </label>
                      <input
                        type="number"
                        min={1}
                        max={100}
                        value={maxDeletePercent}
                        onChange={(e) => setMaxDeletePercent(Number(e.target.value))}
                        className={FIELD_CLS}
                      />
                    </div>
                  </div>
                )}
              </div>

              <div className="rounded-xl border border-slate-200/80 dark:border-white/[0.08]">
                <button
                  type="button"
                  onClick={() => setShowAdvanced(!showAdvanced)}
                  className="flex w-full items-center justify-between px-4 py-3.5 text-sm font-semibold text-slate-700 dark:text-slate-200"
                >
                  <span>{t.advancedOptions}</span>
                  {showAdvanced ? (
                    <ChevronUp className="h-4 w-4" />
                  ) : (
                    <ChevronDown className="h-4 w-4" />
                  )}
                </button>
                {showAdvanced && (
                  <div className="space-y-4 border-t border-slate-200/70 p-4 dark:border-white/[0.08]">
                    <div className="flex gap-2">
                      <button
                        type="button"
                        onClick={() => setCompareMethod("size_and_time")}
                        className={`h-10 flex-1 rounded-xl border px-3 text-sm font-medium ${
                          compareMethod === "size_and_time"
                            ? "border-sky-500 bg-sky-50 text-sky-700 dark:bg-sky-500/15 dark:text-sky-300"
                            : "border-slate-200/80 dark:border-white/[0.08]"
                        }`}
                      >
                        {t.compareSizeTime}
                      </button>
                      <button
                        type="button"
                        onClick={() => setCompareMethod("content_hash")}
                        className={`h-10 flex-1 rounded-xl border px-3 text-sm font-medium ${
                          compareMethod === "content_hash"
                            ? "border-sky-500 bg-sky-50 text-sky-700 dark:bg-sky-500/15 dark:text-sky-300"
                            : "border-slate-200/80 dark:border-white/[0.08]"
                        }`}
                      >
                        {t.compareHash}
                      </button>
                    </div>

                    <div>
                      <div className="mb-1.5 text-sm text-slate-600 dark:text-slate-300">
                        {t.symlinkPolicy}
                      </div>
                      <div className="grid grid-cols-3 gap-2">
                        {(
                          [
                            ["ignore", t.symlinkIgnore],
                            ["follow", t.symlinkFollow],
                            ["copy_link", t.symlinkCopy],
                          ] as [SymlinkPolicy, string][]
                        ).map(([val, label]) => (
                          <button
                            key={val}
                            type="button"
                            onClick={() => setSymlinkPolicy(val)}
                            className={`h-10 rounded-xl border px-3 text-sm font-medium ${
                              symlinkPolicy === val
                                ? "border-sky-500 bg-sky-50 text-sky-700 dark:bg-sky-500/15 dark:text-sky-300"
                                : "border-slate-200/80 dark:border-white/[0.08]"
                            }`}
                          >
                            {label}
                          </button>
                        ))}
                      </div>
                    </div>

                    <div className="grid grid-cols-3 gap-3">
                      <div>
                        <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                          {t.concurrency}
                        </label>
                        <input
                          type="number"
                          min={1}
                          max={16}
                          value={concurrency}
                          onChange={(e) => setConcurrency(Number(e.target.value))}
                          className={FIELD_CLS}
                        />
                      </div>
                      <div>
                        <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                          {t.bandwidthLimit}
                        </label>
                        <input
                          type="number"
                          min={0}
                          value={bandwidthKbps}
                          onChange={(e) => setBandwidthKbps(Number(e.target.value))}
                          className={FIELD_CLS}
                        />
                      </div>
                      <div>
                        <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                          {t.maxRetries}
                        </label>
                        <input
                          type="number"
                          min={0}
                          max={10}
                          value={maxRetries}
                          onChange={(e) => setMaxRetries(Number(e.target.value))}
                          className={FIELD_CLS}
                        />
                      </div>
                    </div>

                    <Toggle
                      checked={detectRenames}
                      onChange={setDetectRenames}
                      label={t.detectRenames}
                    />
                    <Toggle
                      checked={preservePermissions}
                      onChange={setPreservePermissions}
                      label={t.preservePermissions}
                    />
                    <Toggle
                      checked={ignoreTempLockFiles}
                      onChange={setIgnoreTempLockFiles}
                      label={t.ignoreTempLockFiles}
                    />

                    <div className="grid grid-cols-2 gap-3">
                      <div>
                        <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                          {t.minFreeSpaceMb}
                        </label>
                        <input
                          type="number"
                          min={0}
                          value={minFreeSpaceMb}
                          onChange={(e) => setMinFreeSpaceMb(Number(e.target.value))}
                          className={FIELD_CLS}
                        />
                      </div>
                      <div>
                        <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                          {t.wolMac}
                        </label>
                        <input
                          value={wolMac}
                          onChange={(e) => setWolMac(e.target.value)}
                          placeholder="AA:BB:CC:DD:EE:FF"
                          className={`${FIELD_CLS} font-mono`}
                        />
                      </div>
                    </div>

                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                      <div>
                        <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                          {t.preSyncCmd}
                        </label>
                        <input
                          value={preSyncCmd}
                          onChange={(e) => setPreSyncCmd(e.target.value)}
                          className={`${FIELD_CLS} font-mono`}
                        />
                      </div>
                      <div>
                        <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                          {t.postSyncCmd}
                        </label>
                        <input
                          value={postSyncCmd}
                          onChange={(e) => setPostSyncCmd(e.target.value)}
                          className={`${FIELD_CLS} font-mono`}
                        />
                      </div>
                      <div>
                        <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                          {t.onErrorCmd}
                        </label>
                        <input
                          value={onErrorCmd}
                          onChange={(e) => setOnErrorCmd(e.target.value)}
                          className={`${FIELD_CLS} font-mono`}
                        />
                      </div>
                    </div>

                    <div>
                      <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2">
                        <label className="text-sm text-slate-600 dark:text-slate-300">
                          {t.excludeGlobs}
                        </label>
                        <div className="flex flex-wrap gap-1.5">
                          <button
                            type="button"
                            onClick={() =>
                              applyFilterPreset([
                                "node_modules/**",
                                "target/**",
                                ".git/**",
                                "dist/**",
                              ])
                            }
                            className="rounded-lg border border-slate-200/80 px-2.5 py-1 text-xs font-medium text-slate-600 hover:bg-slate-100 dark:border-white/[0.1] dark:text-slate-300 dark:hover:bg-white/[0.06]"
                          >
                            + {t.presetDev}
                          </button>
                          <button
                            type="button"
                            onClick={() =>
                              applyFilterPreset([
                                "Thumbs.db",
                                "desktop.ini",
                                "*.tmp",
                                "$RECYCLE.BIN/**",
                              ])
                            }
                            className="rounded-lg border border-slate-200/80 px-2.5 py-1 text-xs font-medium text-slate-600 hover:bg-slate-100 dark:border-white/[0.1] dark:text-slate-300 dark:hover:bg-white/[0.06]"
                          >
                            + {t.presetWindows}
                          </button>
                          <button
                            type="button"
                            onClick={() =>
                              applyFilterPreset(["~$*", ".~lock.*#", "~WRL*.tmp", "*.lck", "*.lock"])
                            }
                            className="rounded-lg border border-slate-200/80 px-2.5 py-1 text-xs font-medium text-slate-600 hover:bg-slate-100 dark:border-white/[0.1] dark:text-slate-300 dark:hover:bg-white/[0.06]"
                          >
                            + {t.presetOffice}
                          </button>
                        </div>
                      </div>
                      <textarea
                        rows={3}
                        value={excludesText}
                        onChange={(e) => setExcludesText(e.target.value)}
                        className={TEXTAREA_CLS}
                      />
                    </div>

                    <div>
                      <label className="mb-1.5 block text-sm text-slate-600 dark:text-slate-300">
                        {t.extraTargets}
                      </label>
                      <textarea
                        rows={2}
                        value={extraTargetsText}
                        onChange={(e) => setExtraTargetsText(e.target.value)}
                        placeholder="E:\SecondaryBackup\Documents"
                        className={TEXTAREA_CLS}
                      />
                    </div>
                  </div>
                )}
              </div>
            </div>
          )}
        </div>

        <div className="flex items-center justify-between border-t border-slate-200 px-6 py-4 dark:border-slate-800">
          <button
            type="button"
            onClick={step === 0 ? onClose : () => setStep(step - 1)}
            className="inline-flex h-10 items-center gap-1.5 rounded-xl border border-slate-200/90 bg-white/75 px-4 text-sm font-medium text-slate-700 transition hover:border-slate-300 hover:bg-slate-100 dark:border-white/[0.12] dark:bg-white/[0.04] dark:text-slate-200 dark:hover:bg-white/[0.08]"
          >
            {step > 0 && <ChevronLeft className="h-4 w-4" />}
            {step === 0 ? t.cancel : t.back}
          </button>
          {step < steps.length - 1 ? (
            <button
              type="button"
              disabled={!canAdvance}
              onClick={() => setStep(step + 1)}
              className="inline-flex h-10 items-center gap-1.5 rounded-xl bg-sky-600 px-5 text-sm font-medium text-white transition hover:bg-sky-500 disabled:opacity-40"
            >
              {t.next}
              <ChevronRight className="h-4 w-4" />
            </button>
          ) : (
            <button
              type="button"
              disabled={saving}
              onClick={handleSave}
              className="inline-flex h-10 items-center rounded-xl bg-sky-600 px-5 text-sm font-medium text-white transition hover:bg-sky-500 disabled:opacity-50"
            >
              {t.saveJob}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
