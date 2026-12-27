import { BarChart3, CheckCircle2, Files, HardDrive, Layers } from "lucide-react";
import type { LanguagePreference, SyncStatistics } from "../lib/ipc.generated";
import { formatBytes } from "../lib/api";
import { getTranslations } from "../i18n/translations";
import { AnimatedNumber } from "./AnimatedNumber";

interface Props {
  language: LanguagePreference;
  stats: SyncStatistics | null;
}

export function StatisticsView({ language, stats }: Props) {
  const t = getTranslations(language);

  if (!stats || stats.total_runs === 0) {
    return (
      <div className="space-y-5">
        <div className="flex min-h-10 items-center justify-between gap-3">
          <h1 className="text-2xl font-semibold tracking-tight">{t.statsTitle}</h1>
        </div>
        <div className="glass-card flex flex-col items-center justify-center rounded-2xl p-12 text-center text-sm text-slate-500 dark:text-slate-400">
          <BarChart3 className="mb-3 h-8 w-8 text-sky-500/70" />
          {t.statsEmpty}
        </div>
      </div>
    );
  }

  const successRate =
    stats.total_runs > 0 ? Math.round((stats.succeeded_runs / stats.total_runs) * 100) : 100;
  const totalFiles =
    stats.total_files_copied + stats.total_files_updated + stats.total_files_deleted;
  const maxDailyBytes = Math.max(1, ...stats.daily.map((d) => d.bytes_transferred));
  const maxJobBytes = Math.max(1, ...stats.by_job.map((j) => j.total_bytes));

  return (
    <div className="space-y-5">
      <div className="flex min-h-10 items-center justify-between gap-3">
        <h1 className="text-2xl font-semibold tracking-tight">{t.statsTitle}</h1>
      </div>

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <div className="glass-card rounded-2xl p-4">
          <div className="flex items-center gap-2 text-xs text-slate-500 dark:text-slate-400">
            <HardDrive className="h-3.5 w-3.5 text-sky-500" />
            {t.statsTotalTransferred}
          </div>
          <div className="mt-1.5 text-2xl font-semibold">
            {formatBytes(stats.total_bytes_transferred)}
          </div>
        </div>
        <div className="glass-card rounded-2xl p-4">
          <div className="flex items-center gap-2 text-xs text-slate-500 dark:text-slate-400">
            <Layers className="h-3.5 w-3.5 text-sky-500" />
            {t.lastRuns}
          </div>
          <div className="mt-1.5 text-2xl font-semibold">
            <AnimatedNumber value={stats.total_runs} />
          </div>
        </div>
        <div className="glass-card rounded-2xl p-4">
          <div className="flex items-center gap-2 text-xs text-slate-500 dark:text-slate-400">
            <CheckCircle2 className="h-3.5 w-3.5 text-emerald-500" />
            {t.statsSuccessRate}
          </div>
          <div className="mt-1.5 text-2xl font-semibold">
            <AnimatedNumber value={successRate} suffix="%" />
          </div>
        </div>
        <div className="glass-card rounded-2xl p-4">
          <div className="flex items-center gap-2 text-xs text-slate-500 dark:text-slate-400">
            <Files className="h-3.5 w-3.5 text-sky-500" />
            {t.statsFilesSynced}
          </div>
          <div className="mt-1.5 text-2xl font-semibold">
            <AnimatedNumber value={totalFiles} />
          </div>
        </div>
      </div>

      <div className="glass-card rounded-2xl p-5">
        <div className="mb-4 text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
          {t.statsDailyVolume}
        </div>
        <div className="flex h-44 items-end gap-2">
          {stats.daily.map((d) => {
            const pct = Math.max(6, Math.round((d.bytes_transferred / maxDailyBytes) * 100));
            return (
              <div key={d.date} className="group flex flex-1 flex-col items-center gap-1.5">
                <div className="text-[10px] font-medium text-slate-500 opacity-0 transition group-hover:opacity-100 dark:text-slate-300">
                  {formatBytes(d.bytes_transferred)}
                </div>
                <div className="flex h-32 w-full items-end">
                  <div
                    style={{ height: `${pct}%` }}
                    title={`${d.date}: ${formatBytes(d.bytes_transferred)} (${d.files_synced} files, ${d.runs} runs)`}
                    className="w-full rounded-t-lg bg-sky-500/80 transition hover:bg-sky-500"
                  />
                </div>
                <div className="truncate text-[10px] text-slate-500 dark:text-slate-400">
                  {d.date.slice(5)}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      <div className="glass-card rounded-2xl p-5">
        <div className="mb-4 text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
          {t.statsByJob}
        </div>
        <div className="space-y-3">
          {stats.by_job.map((j) => {
            const pct = Math.max(4, Math.round((j.total_bytes / maxJobBytes) * 100));
            return (
              <div key={j.job_id} className="space-y-1.5">
                <div className="flex items-center justify-between text-sm">
                  <span className="font-medium">{j.job_name}</span>
                  <span className="text-xs text-slate-500 dark:text-slate-400">
                    {formatBytes(j.total_bytes)} · {j.total_files.toLocaleString()} · {j.total_runs}×
                  </span>
                </div>
                <div className="h-2 overflow-hidden rounded-full bg-slate-200/70 dark:bg-white/[0.06]">
                  <div
                    style={{ width: `${pct}%` }}
                    className="h-full rounded-full bg-sky-500 transition-all"
                  />
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
