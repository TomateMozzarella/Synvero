import { useState } from "react";
import { AlertTriangle, CheckCircle2, Play, X } from "lucide-react";
import type { LanguagePreference, SyncPlan } from "../lib/ipc.generated";
import { formatBytes } from "../lib/api";
import { getTranslations } from "../i18n/translations";

interface Props {
  language: LanguagePreference;
  jobName: string;
  plan: SyncPlan;
  executing: boolean;
  onClose: () => void;
  onExecute: (allowGuardedDeletions: boolean) => Promise<void>;
}

export function PreviewDrawer({
  language,
  jobName,
  plan,
  executing,
  onClose,
  onExecute,
}: Props) {
  const t = getTranslations(language);
  const [confirmSafety, setConfirmSafety] = useState(false);

  const canRun =
    plan.summary.total_actions > 0 && (!plan.safety.blocked || confirmSafety) && !executing;

  return (
    <div className="fixed inset-0 z-50 flex justify-end bg-slate-950/45 backdrop-blur-xs">
      <div className="flex h-full w-full max-w-2xl flex-col border-l border-slate-200 bg-white shadow-2xl dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center justify-between border-b border-slate-200 px-6 py-4 dark:border-slate-800">
          <div>
            <h2 className="text-base font-semibold">{t.previewTitle}</h2>
            <p className="text-xs text-slate-500 dark:text-slate-400">
              {jobName} · {formatBytes(plan.summary.bytes_to_transfer)}
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            <X className="h-5 w-5" />
          </button>
        </div>

        <div className="grid grid-cols-4 gap-3 border-b border-slate-200 px-6 py-4 dark:border-slate-800">
          <div className="rounded-xl bg-emerald-50 p-3 dark:bg-emerald-950/40">
            <div className="text-xs text-emerald-700 dark:text-emerald-300">{t.copyCount}</div>
            <div className="text-xl font-semibold">{plan.summary.files_to_copy}</div>
          </div>
          <div className="rounded-xl bg-blue-50 p-3 dark:bg-blue-950/40">
            <div className="text-xs text-blue-700 dark:text-blue-300">{t.updateCount}</div>
            <div className="text-xl font-semibold">{plan.summary.files_to_update}</div>
          </div>
          <div className="rounded-xl bg-rose-50 p-3 dark:bg-rose-950/40">
            <div className="text-xs text-rose-700 dark:text-rose-300">{t.deleteCount}</div>
            <div className="text-xl font-semibold">{plan.summary.files_to_delete}</div>
          </div>
          <div className="rounded-xl bg-slate-100 p-3 dark:bg-slate-800/70">
            <div className="text-xs text-slate-600 dark:text-slate-300">{t.unchangedCount}</div>
            <div className="text-xl font-semibold">{plan.summary.unchanged_files}</div>
          </div>
        </div>

        {plan.safety.blocked && (
          <div className="mx-6 mt-4 rounded-xl border border-amber-300 bg-amber-50 p-4 text-sm text-amber-900 dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-200">
            <div className="flex items-center gap-2 font-semibold">
              <AlertTriangle className="h-4 w-4" />
              {t.safetyBlockedTitle}
            </div>
            <ul className="mt-1.5 list-disc pl-5 text-xs">
              {plan.safety.reasons.map((r) => (
                <li key={r}>{r}</li>
              ))}
            </ul>
            <label className="mt-3 flex items-center gap-2 text-xs font-medium">
              <input
                type="checkbox"
                checked={confirmSafety}
                onChange={(e) => setConfirmSafety(e.target.checked)}
              />
              {t.safetyConfirmLabel}
            </label>
          </div>
        )}

        <div className="flex-1 overflow-y-auto px-6 py-4">
          {plan.items.length === 0 ? (
            <div className="flex h-48 flex-col items-center justify-center text-slate-500">
              <CheckCircle2 className="mb-2 h-8 w-8 text-emerald-500" />
              <span className="text-sm">{t.noChanges}</span>
            </div>
          ) : (
            <div className="divide-y divide-slate-100 rounded-xl border border-slate-200 dark:divide-slate-800 dark:border-slate-800">
              {plan.items.slice(0, 500).map((item) => (
                <div key={item.relative_path} className="flex items-center justify-between gap-3 px-3.5 py-2.5 text-xs">
                  <div className="min-w-0">
                    <div className="truncate font-mono text-slate-800 dark:text-slate-200">
                      {item.relative_path}
                    </div>
                    <div className="text-[11px] text-slate-500">{item.reason}</div>
                  </div>
                  <span
                    className={`shrink-0 rounded-full px-2.5 py-0.5 font-medium ${
                      item.action === "delete_from_target"
                        ? "bg-rose-100 text-rose-700 dark:bg-rose-950/60 dark:text-rose-300"
                        : item.action === "copy_to_target" || item.action === "copy_to_source"
                          ? "bg-emerald-100 text-emerald-700 dark:bg-emerald-950/60 dark:text-emerald-300"
                          : "bg-blue-100 text-blue-700 dark:bg-blue-950/60 dark:text-blue-300"
                    }`}
                  >
                    {item.action}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-200 px-6 py-4 dark:border-slate-800">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg px-4 py-2 text-sm font-medium text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {t.close}
          </button>
          <button
            type="button"
            disabled={!canRun}
            onClick={() => onExecute(confirmSafety)}
            className="inline-flex items-center gap-2 rounded-lg bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-700 disabled:opacity-40"
          >
            <Play className="h-4 w-4" />
            {executing ? t.executing : t.executePlan}
          </button>
        </div>
      </div>
    </div>
  );
}
