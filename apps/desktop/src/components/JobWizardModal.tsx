import { useState } from "react";
import { FolderOpen, ShieldCheck, X } from "lucide-react";
import type {
  CompareMethod,
  JobConfig,
  LanguagePreference,
  SyncMode,
} from "../lib/ipc.generated";
import { api } from "../lib/api";
import { getTranslations } from "../i18n/translations";

interface Props {
  language: LanguagePreference;
  initialJob: JobConfig | null;
  onClose: () => void;
  onSaved: () => Promise<void>;
}

const DEFAULT_EXCLUDES = ["Thumbs.db", "desktop.ini", ".DS_Store", "~$*"];

export function JobWizardModal({ language, initialJob, onClose, onSaved }: Props) {
  const t = getTranslations(language);
  const [step, setStep] = useState(0);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [name, setName] = useState(initialJob?.name ?? "");
  const [sourcePath, setSourcePath] = useState(initialJob?.source.path ?? "");
  const [targetPath, setTargetPath] = useState(initialJob?.target.path ?? "");
  const [requireMarker, setRequireMarker] = useState(initialJob?.target.require_marker ?? true);
  const [markerId, setMarkerId] = useState(initialJob?.target.expected_marker_id ?? "");
  const [mode, setMode] = useState<SyncMode>(initialJob?.mode ?? "update");
  const [compareMethod, setCompareMethod] = useState<CompareMethod>(
    initialJob?.compare_method ?? "size_and_time"
  );
  const [excludesText, setExcludesText] = useState(
    (initialJob?.filters.exclude_globs ?? DEFAULT_EXCLUDES).join("\n")
  );
  const [guardEnabled, setGuardEnabled] = useState(initialJob?.deletion_guard.enabled ?? true);
  const [maxDeleteCount, setMaxDeleteCount] = useState(
    initialJob?.deletion_guard.max_delete_count ?? 100
  );
  const [maxDeletePercent, setMaxDeletePercent] = useState(
    initialJob?.deletion_guard.max_delete_percent ?? 20
  );

  const steps = [t.stepFolders, t.stepMode, t.stepSafety, t.stepReview];

  const handleBrowse = async (setter: (v: string) => void) => {
    try {
      const picked = await api.pickDirectory();
      if (picked) setter(picked);
    } catch (err) {
      setError(String(err));
    }
  };

  const handleInitMarker = async () => {
    if (!targetPath.trim()) return;
    setError(null);
    try {
      const id = await api.initTargetMarker(targetPath.trim(), markerId.trim() || null);
      setMarkerId(id);
      setRequireMarker(true);
    } catch (err) {
      setError(String(err));
    }
  };

  const canAdvance =
    step !== 0 || (name.trim().length > 0 && sourcePath.trim().length > 0 && targetPath.trim().length > 0);

  const handleSave = async () => {
    setSaving(true);
    setError(null);
    try {
      const excludeGlobs = excludesText
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean);

      const job: JobConfig = {
        id: initialJob?.id ?? "",
        name: name.trim(),
        source: {
          path: sourcePath.trim(),
          expected_marker_id: null,
          require_marker: false,
        },
        target: {
          path: targetPath.trim(),
          expected_marker_id: markerId.trim() || null,
          require_marker: requireMarker,
        },
        mode,
        compare_method: compareMethod,
        filters: {
          include_globs: initialJob?.filters.include_globs ?? [],
          exclude_globs: excludeGlobs,
        },
        deletion_guard: {
          enabled: guardEnabled,
          max_delete_count: Number(maxDeleteCount) || 100,
          max_delete_percent: Math.min(100, Math.max(1, Number(maxDeletePercent) || 20)),
        },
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

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/50 p-4 backdrop-blur-xs">
      <div className="w-full max-w-2xl rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center justify-between border-b border-slate-200 px-6 py-4 dark:border-slate-800">
          <h2 className="text-lg font-semibold">
            {initialJob ? t.wizardTitleEdit : t.wizardTitleNew}
          </h2>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            <X className="h-5 w-5" />
          </button>
        </div>

        <div className="flex gap-2 border-b border-slate-100 px-6 py-3 dark:border-slate-800/70">
          {steps.map((label, idx) => (
            <button
              key={label}
              type="button"
              onClick={() => idx <= step && setStep(idx)}
              className={`rounded-full px-3 py-1 text-xs font-medium transition ${
                idx === step
                  ? "bg-blue-600 text-white"
                  : idx < step
                    ? "bg-blue-50 text-blue-700 dark:bg-blue-950/50 dark:text-blue-300"
                    : "bg-slate-100 text-slate-500 dark:bg-slate-800 dark:text-slate-400"
              }`}
            >
              {idx + 1}. {label}
            </button>
          ))}
        </div>

        <div className="space-y-4 px-6 py-5">
          {error && (
            <div className="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700 dark:border-red-900/60 dark:bg-red-950/40 dark:text-red-300">
              {error}
            </div>
          )}

          {step === 0 && (
            <div className="space-y-4">
              <div>
                <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  {t.jobName}
                </label>
                <input
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder="Documents → NAS"
                  className="w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-sm outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-950"
                />
              </div>

              <div>
                <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  {t.source}
                </label>
                <div className="flex gap-2">
                  <input
                    value={sourcePath}
                    onChange={(e) => setSourcePath(e.target.value)}
                    placeholder="C:\Users\Name\Documents"
                    className="flex-1 rounded-lg border border-slate-300 bg-white px-3 py-2 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-950"
                  />
                  <button
                    type="button"
                    onClick={() => handleBrowse(setSourcePath)}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-slate-300 px-3 py-2 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                  >
                    <FolderOpen className="h-4 w-4" />
                    {t.browse}
                  </button>
                </div>
              </div>

              <div>
                <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  {t.target}
                </label>
                <div className="flex gap-2">
                  <input
                    value={targetPath}
                    onChange={(e) => setTargetPath(e.target.value)}
                    placeholder="\\NAS\Backup\Documents"
                    className="flex-1 rounded-lg border border-slate-300 bg-white px-3 py-2 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-950"
                  />
                  <button
                    type="button"
                    onClick={() => handleBrowse(setTargetPath)}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-slate-300 px-3 py-2 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                  >
                    <FolderOpen className="h-4 w-4" />
                    {t.browse}
                  </button>
                </div>
              </div>

              <div className="rounded-xl border border-slate-200 bg-slate-50 p-3.5 dark:border-slate-800 dark:bg-slate-950/60">
                <label className="flex items-start gap-2.5 text-sm">
                  <input
                    type="checkbox"
                    checked={requireMarker}
                    onChange={(e) => setRequireMarker(e.target.checked)}
                    className="mt-1 rounded border-slate-300"
                  />
                  <span>
                    <span className="font-medium">{t.requireMarker}</span>
                    <span className="mt-0.5 block text-xs text-slate-500 dark:text-slate-400">
                      {t.requireMarkerHint}
                    </span>
                  </span>
                </label>
                {requireMarker && (
                  <div className="mt-3 flex items-center gap-2">
                    <input
                      value={markerId}
                      onChange={(e) => setMarkerId(e.target.value)}
                      placeholder="target-marker-id"
                      className="flex-1 rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
                    />
                    <button
                      type="button"
                      disabled={!targetPath.trim()}
                      onClick={handleInitMarker}
                      className="inline-flex items-center gap-1.5 rounded-lg bg-slate-900 px-3 py-1.5 text-xs font-medium text-white hover:bg-slate-800 disabled:opacity-40 dark:bg-slate-100 dark:text-slate-900"
                    >
                      <ShieldCheck className="h-3.5 w-3.5" />
                      {t.initMarker}
                    </button>
                  </div>
                )}
              </div>
            </div>
          )}

          {step === 1 && (
            <div className="space-y-4">
              <div className="grid grid-cols-2 gap-3">
                {(
                  [
                    ["update", t.modeUpdate],
                    ["mirror", t.modeMirror],
                    ["add_only", t.modeAddOnly],
                    ["restore", t.modeRestore],
                  ] as [SyncMode, string][]
                ).map(([value, label]) => (
                  <button
                    key={value}
                    type="button"
                    onClick={() => setMode(value)}
                    className={`rounded-xl border p-4 text-left transition ${
                      mode === value
                        ? "border-blue-600 bg-blue-50/70 dark:bg-blue-950/30"
                        : "border-slate-200 hover:border-slate-300 dark:border-slate-800"
                    }`}
                  >
                    <div className="text-sm font-semibold">{label}</div>
                    <div className="mt-1 font-mono text-[11px] text-slate-500">{value}</div>
                  </button>
                ))}
              </div>

              <div>
                <label className="mb-1.5 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  {t.compareMethod}
                </label>
                <div className="flex gap-3">
                  <button
                    type="button"
                    onClick={() => setCompareMethod("size_and_time")}
                    className={`flex-1 rounded-lg border px-3 py-2 text-xs font-medium ${
                      compareMethod === "size_and_time"
                        ? "border-blue-600 bg-blue-50/70 text-blue-700 dark:bg-blue-950/40 dark:text-blue-300"
                        : "border-slate-200 dark:border-slate-800"
                    }`}
                  >
                    {t.compareSizeTime}
                  </button>
                  <button
                    type="button"
                    onClick={() => setCompareMethod("content_hash")}
                    className={`flex-1 rounded-lg border px-3 py-2 text-xs font-medium ${
                      compareMethod === "content_hash"
                        ? "border-blue-600 bg-blue-50/70 text-blue-700 dark:bg-blue-950/40 dark:text-blue-300"
                        : "border-slate-200 dark:border-slate-800"
                    }`}
                  >
                    {t.compareHash}
                  </button>
                </div>
              </div>
            </div>
          )}

          {step === 2 && (
            <div className="space-y-4">
              <div>
                <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">
                  {t.excludeGlobs}
                </label>
                <textarea
                  rows={4}
                  value={excludesText}
                  onChange={(e) => setExcludesText(e.target.value)}
                  className="w-full rounded-lg border border-slate-300 bg-white p-2.5 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-950"
                />
              </div>

              <div className="rounded-xl border border-slate-200 p-4 dark:border-slate-800">
                <label className="flex items-center gap-2 text-sm font-medium">
                  <input
                    type="checkbox"
                    checked={guardEnabled}
                    onChange={(e) => setGuardEnabled(e.target.checked)}
                  />
                  {t.deletionGuard}
                </label>
                {guardEnabled && (
                  <div className="mt-3 grid grid-cols-2 gap-3">
                    <div>
                      <label className="mb-1 block text-xs text-slate-500">{t.maxDeleteCount}</label>
                      <input
                        type="number"
                        min={1}
                        value={maxDeleteCount}
                        onChange={(e) => setMaxDeleteCount(Number(e.target.value))}
                        className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-sm dark:border-slate-700 dark:bg-slate-950"
                      />
                    </div>
                    <div>
                      <label className="mb-1 block text-xs text-slate-500">
                        {t.maxDeletePercent}
                      </label>
                      <input
                        type="number"
                        min={1}
                        max={100}
                        value={maxDeletePercent}
                        onChange={(e) => setMaxDeletePercent(Number(e.target.value))}
                        className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-sm dark:border-slate-700 dark:bg-slate-950"
                      />
                    </div>
                  </div>
                )}
              </div>
            </div>
          )}

          {step === 3 && (
            <div className="space-y-2 rounded-xl border border-slate-200 bg-slate-50 p-4 text-sm dark:border-slate-800 dark:bg-slate-950/50">
              <div className="font-semibold">{name}</div>
              <div className="font-mono text-xs text-slate-600 dark:text-slate-400">
                {sourcePath} → {targetPath}
              </div>
              <div className="pt-2 text-xs text-slate-600 dark:text-slate-300">
                Mode: <strong>{mode}</strong> · Compare: <strong>{compareMethod}</strong> · Marker:{" "}
                <strong>{requireMarker ? markerId || "required" : "off"}</strong>
              </div>
            </div>
          )}
        </div>

        <div className="flex items-center justify-between border-t border-slate-200 px-6 py-4 dark:border-slate-800">
          <button
            type="button"
            onClick={step === 0 ? onClose : () => setStep(step - 1)}
            className="rounded-lg px-3.5 py-2 text-sm font-medium text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {step === 0 ? t.cancel : t.back}
          </button>
          {step < steps.length - 1 ? (
            <button
              type="button"
              disabled={!canAdvance}
              onClick={() => setStep(step + 1)}
              className="rounded-lg bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-700 disabled:opacity-40"
            >
              {t.next}
            </button>
          ) : (
            <button
              type="button"
              disabled={saving}
              onClick={handleSave}
              className="rounded-lg bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-700 disabled:opacity-50"
            >
              {t.saveJob}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
