import { useMemo, useState } from "react";
import { AlertTriangle, CheckCircle2, Play, ShieldAlert, X } from "lucide-react";
import type { ActionKind, LanguagePreference, PlanItem, SyncPlan } from "../lib/ipc.generated";
import { formatBytes } from "../lib/api";
import { getTranslations } from "../i18n/translations";
import { ExpandableSearch } from "./ExpandableSearch";
import { HoldToConfirmButton } from "./HoldToConfirmButton";
import { SegmentedTabs } from "./SegmentedTabs";

function getItemKey(item: PlanItem): string {
  return item.action_id || `${item.target_id ?? "primary"}|${item.action}|${item.relative_path}`;
}

interface Props {
  language: LanguagePreference;
  jobName: string;
  plan: SyncPlan;
  executing: boolean;
  onClose: () => void;
  onExecute: (allowGuardedDeletions: boolean, skipPaths: string[]) => Promise<void>;
}

type ActionFilter = "all" | "copy" | "update" | "delete";

const ROW_HEIGHT = 52;
const VIEWPORT_HEIGHT = 420;
const OVERSCAN = 8;

function matchesFilter(action: ActionKind, filter: ActionFilter): boolean {
  if (filter === "all") return true;
  if (filter === "copy") return action === "copy_to_target" || action === "copy_to_source";
  if (filter === "update") {
    return (
      action === "update_target" ||
      action === "update_source" ||
      action === "keep_both" ||
      action === "rename_on_target"
    );
  }
  return action === "delete_from_target" || action === "delete_from_source";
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
  const [actionFilter, setActionFilter] = useState<ActionFilter>("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [scrollTop, setScrollTop] = useState(0);
  const [skippedPaths, setSkippedPaths] = useState<Set<string>>(() => new Set());

  const filteredItems = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return plan.items.filter((item) => {
      if (!matchesFilter(item.action, actionFilter)) return false;
      if (q && !item.relative_path.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [plan.items, actionFilter, searchQuery]);

  const toggleSkip = (itemKey: string) => {
    setSkippedPaths((prev) => {
      const next = new Set(prev);
      if (next.has(itemKey)) next.delete(itemKey);
      else next.add(itemKey);
      return next;
    });
  };

  const selectedCount = Math.max(0, plan.items.length - skippedPaths.size);
  const totalHeight = filteredItems.length * ROW_HEIGHT;
  const startIdx = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN);
  const endIdx = Math.min(
    filteredItems.length,
    Math.ceil((scrollTop + VIEWPORT_HEIGHT) / ROW_HEIGHT) + OVERSCAN
  );
  const visibleSlice = filteredItems.slice(startIdx, endIdx);

  const canRun = selectedCount > 0 && !executing;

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
            className="flex h-8 w-8 items-center justify-center rounded-xl text-slate-500 transition-all duration-250 ease-out hover:bg-slate-200/80 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-white/[0.1] dark:hover:text-white"
          >
            <X className="h-4.5 w-4.5" />
          </button>
        </div>

        <div className="grid grid-cols-4 gap-3 border-b border-slate-200 px-6 py-4 dark:border-slate-800">
          <div className="rounded-xl bg-emerald-50 p-3 dark:bg-emerald-950/40">
            <div className="text-xs text-emerald-700 dark:text-emerald-300">{t.copyCount}</div>
            <div className="text-xl font-semibold">{plan.summary.files_to_copy}</div>
          </div>
          <div className="rounded-xl bg-sky-50 p-3 dark:bg-sky-950/40">
            <div className="text-xs text-sky-700 dark:text-sky-300">{t.updateCount}</div>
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
          <div className="mx-6 mt-4 space-y-1.5 rounded-xl border border-amber-300 bg-amber-50 p-4 text-sm text-amber-900 dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-200">
            <div className="flex items-center gap-2 font-semibold">
              <AlertTriangle className="h-4 w-4" />
              {t.safetyBlockedTitle}
            </div>
            <ul className="list-disc pl-5 text-xs">
              {plan.safety.reasons.map((r) => (
                <li key={r}>{r}</li>
              ))}
            </ul>
          </div>
        )}

        {plan.items.length > 0 && (
          <div className="flex flex-wrap items-center justify-between gap-2 px-6 pt-4">
            <SegmentedTabs
              variant="subtle"
              value={actionFilter}
              onChange={(val) => {
                setActionFilter(val);
                setScrollTop(0);
              }}
              items={[
                { value: "all", label: t.filterAll },
                { value: "copy", label: t.copyCount },
                { value: "update", label: t.updateCount },
                { value: "delete", label: t.deleteCount },
              ]}
            />
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={() => setSkippedPaths(new Set())}
                className="rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
              >
                {t.selectAll}
              </button>
              <button
                type="button"
                onClick={() => setSkippedPaths(new Set(plan.items.map((i) => getItemKey(i))))}
                className="rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
              >
                {t.selectNone}
              </button>
              <ExpandableSearch
                value={searchQuery}
                onChange={(v) => {
                  setSearchQuery(v);
                  setScrollTop(0);
                }}
                placeholder={t.searchFiles}
              />
            </div>
          </div>
        )}

        <div className="flex-1 overflow-hidden px-6 py-4">
          {plan.items.length === 0 ? (
            <div className="flex h-48 flex-col items-center justify-center text-slate-500">
              <CheckCircle2 className="mb-2 h-8 w-8 text-emerald-500" />
              <span className="text-sm">{t.noChanges}</span>
            </div>
          ) : filteredItems.length === 0 ? (
            <div className="flex h-40 items-center justify-center text-xs text-slate-500">
              {t.noFilterMatches}
            </div>
          ) : (
            <div
              onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
              className="thin-scroll h-full overflow-y-auto rounded-xl border border-slate-200 dark:border-slate-800"
            >
              <div style={{ height: totalHeight, position: "relative" }}>
                {visibleSlice.map((item, offset) => {
                  const idx = startIdx + offset;
                  const itemKey = getItemKey(item);
                  const skipped = skippedPaths.has(itemKey);
                  return (
                    <div
                      key={itemKey}
                      style={{
                        position: "absolute",
                        top: idx * ROW_HEIGHT,
                        left: 0,
                        right: 0,
                        height: ROW_HEIGHT,
                      }}
                      className={`flex items-center justify-between gap-3 border-b border-slate-100 px-3.5 text-xs dark:border-slate-800 ${
                        skipped ? "opacity-45" : ""
                      }`}
                    >
                      <label className="flex min-w-0 flex-1 cursor-pointer items-center gap-3">
                        <input
                          type="checkbox"
                          checked={!skipped}
                          onChange={() => toggleSkip(itemKey)}
                          className="h-4 w-4 shrink-0 rounded border-slate-300 accent-sky-600 dark:border-slate-700"
                        />
                        <div className="min-w-0">
                          <div className="truncate font-mono text-slate-800 dark:text-slate-200">
                            {item.relative_path}
                          </div>
                          <div className="truncate text-[11px] text-slate-500">{item.reason}</div>
                        </div>
                      </label>
                      <span
                        className={`shrink-0 rounded-full px-2.5 py-0.5 font-medium ${
                          item.action === "delete_from_target" || item.action === "delete_from_source"
                            ? "bg-rose-100 text-rose-700 dark:bg-rose-950/60 dark:text-rose-300"
                            : item.action === "conflict"
                              ? "bg-amber-100 text-amber-800 dark:bg-amber-950/60 dark:text-amber-300"
                              : item.action === "copy_to_target" || item.action === "copy_to_source"
                                ? "bg-emerald-100 text-emerald-700 dark:bg-emerald-950/60 dark:text-emerald-300"
                                : "bg-sky-100 text-sky-700 dark:bg-sky-950/60 dark:text-sky-300"
                        }`}
                      >
                        {item.action}
                      </span>
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </div>

        <div className="flex items-center justify-between gap-2 border-t border-slate-200 px-6 py-4 dark:border-slate-800">
          <div className="text-xs text-slate-500 dark:text-slate-400">
            {plan.items.length > 0 && `${selectedCount} / ${plan.items.length} ${t.selectedCount}`}
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              className="rounded-xl px-4 py-2 text-sm font-medium text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
            >
              {t.close}
            </button>
            {plan.safety.blocked ? (
              <HoldToConfirmButton
                disabled={!canRun}
                label={t.holdToExecute}
                holdingLabel={t.holdToExecute}
                durationMs={1100}
                icon={<ShieldAlert className="h-4 w-4" />}
                onConfirm={() => void onExecute(true, Array.from(skippedPaths))}
                className="inline-flex items-center rounded-xl border border-rose-500/40 bg-rose-600/10 px-4 py-2 text-sm font-semibold text-rose-700 hover:bg-rose-600/15 dark:text-rose-300"
              />
            ) : (
              <button
                type="button"
                disabled={!canRun}
                onClick={() => void onExecute(false, Array.from(skippedPaths))}
                className="inline-flex items-center gap-2 rounded-xl bg-sky-600 px-4 py-2 text-sm font-medium text-white hover:bg-sky-500 disabled:opacity-40"
              >
                <Play className="h-4 w-4" />
                {executing ? t.executing : t.executePlan}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
