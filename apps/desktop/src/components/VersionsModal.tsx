import { useEffect, useState } from "react";
import { History, RotateCcw, X } from "lucide-react";
import type { ArchivedVersionEntry, LanguagePreference } from "../lib/ipc.generated";
import { api, formatBytes } from "../lib/api";
import { getTranslations } from "../i18n/translations";

interface Props {
  language: LanguagePreference;
  jobId: string;
  jobName: string;
  onClose: () => void;
}

export function VersionsModal({ language, jobId, jobName, onClose }: Props) {
  const t = getTranslations(language);
  const [versions, setVersions] = useState<ArchivedVersionEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [restoring, setRestoring] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    setLoading(true);
    void api
      .listArchivedVersions(jobId)
      .then(setVersions)
      .finally(() => setLoading(false));
  }, [jobId]);

  const handleRestore = async (v: ArchivedVersionEntry) => {
    setRestoring(v.archived_relative_path);
    setMessage(null);
    try {
      await api.restoreArchivedVersion(jobId, v.archived_relative_path, v.relative_path);
      setMessage(`${t.restoredMsg} (${v.relative_path})`);
    } catch (err) {
      setMessage(String(err));
    } finally {
      setRestoring(null);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/50 p-4 backdrop-blur-xs">
      <div className="flex max-h-[82vh] w-full max-w-2xl flex-col rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center justify-between border-b border-slate-200 px-6 py-4 dark:border-slate-800">
          <div className="flex items-center gap-2.5">
            <History className="h-5 w-5 text-sky-500" />
            <div>
              <h2 className="text-base font-semibold">{t.versionsTitle}</h2>
              <p className="text-xs text-slate-500">{jobName}</p>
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

        {message && (
          <div className="mx-6 mt-4 rounded-xl border border-sky-200 bg-sky-50 px-3.5 py-2 text-xs text-sky-800 dark:border-sky-900/60 dark:bg-sky-950/40 dark:text-sky-200">
            {message}
          </div>
        )}

        <div className="thin-scroll flex-1 overflow-y-auto px-6 py-4">
          {loading ? (
            <div className="space-y-2.5">
              {[0, 1, 2].map((i) => (
                <div
                  key={i}
                  className="flex items-center justify-between rounded-xl border border-slate-200 p-3.5 dark:border-slate-800"
                >
                  <div className="space-y-2">
                    <div className="h-3.5 w-52 animate-pulse rounded bg-slate-200 dark:bg-slate-800" />
                    <div className="h-2.5 w-32 animate-pulse rounded bg-slate-100 dark:bg-slate-800/70" />
                  </div>
                  <div className="h-7 w-20 animate-pulse rounded-lg bg-slate-200 dark:bg-slate-800" />
                </div>
              ))}
            </div>
          ) : versions.length === 0 ? (
            <div className="py-12 text-center text-sm text-slate-500">{t.versionsEmpty}</div>
          ) : (
            <div className="divide-y divide-slate-100 rounded-xl border border-slate-200 dark:divide-slate-800 dark:border-slate-800">
              {versions.map((v) => (
                <div
                  key={v.archived_relative_path}
                  className="flex items-center justify-between gap-3 px-4 py-3 text-xs"
                >
                  <div className="min-w-0">
                    <div className="truncate font-mono font-medium">{v.relative_path}</div>
                    <div className="text-[11px] text-slate-500">
                      {formatBytes(v.size)} · {new Date(v.archived_at_ms).toLocaleString()}
                    </div>
                  </div>
                  <button
                    type="button"
                    disabled={restoring === v.archived_relative_path}
                    onClick={() => void handleRestore(v)}
                    className="inline-flex shrink-0 items-center gap-1.5 rounded-lg bg-sky-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-500 disabled:opacity-40"
                  >
                    <RotateCcw className="h-3.5 w-3.5" />
                    {t.restoreBtn}
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="flex justify-end border-t border-slate-200 px-6 py-3.5 dark:border-slate-800">
          <button
            type="button"
            onClick={onClose}
            className="rounded-xl px-4 py-2 text-sm font-medium text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {t.close}
          </button>
        </div>
      </div>
    </div>
  );
}
