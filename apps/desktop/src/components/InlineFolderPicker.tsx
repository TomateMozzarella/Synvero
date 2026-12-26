import { useEffect, useState } from "react";
import { ArrowUp, FileText, Folder, FolderOpen, HardDrive, Home, Network } from "lucide-react";
import type { DirectoryEntry, QuickFolderEntry } from "../lib/ipc.generated";
import { api } from "../lib/api";

interface Props {
  value: string;
  onChange: (path: string) => void;
  placeholder: string;
  browseLabel: string;
  emptyDirLabel: string;
}

function parentPath(raw: string): string | null {
  const trimmed = raw.trim().replace(/[\\/]+$/, "");
  if (!trimmed) return null;
  // Windows drive root like C:
  if (/^[A-Za-z]:$/.test(trimmed)) return null;
  const sepIdx = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  if (sepIdx <= 0) return trimmed.startsWith("/") ? "/" : null;
  const up = trimmed.slice(0, sepIdx);
  if (/^[A-Za-z]:$/.test(up)) return `${up}\\`;
  return up;
}

export function InlineFolderPicker({
  value,
  onChange,
  placeholder,
  browseLabel,
  emptyDirLabel,
}: Props) {
  const [quickFolders, setQuickFolders] = useState<QuickFolderEntry[]>([]);
  const [entries, setEntries] = useState<DirectoryEntry[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    void api
      .getQuickFolders()
      .then(setQuickFolders)
      .catch(() => {});
  }, []);

  useEffect(() => {
    const trimmed = value.trim();
    if (!trimmed) {
      setEntries([]);
      setLoadError(null);
      return;
    }
    let cancelled = false;
    setLoadError(null);
    void api
      .listSubdirectories(trimmed)
      .then((list) => {
        if (!cancelled) setEntries(list);
      })
      .catch((err) => {
        if (!cancelled) {
          setEntries([]);
          setLoadError(String(err));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [value]);

  const handleSystemBrowse = async () => {
    const picked = await api.pickDirectory();
    if (picked) onChange(picked);
  };

  const up = parentPath(value);

  return (
    <div className="space-y-3">
      <div className="flex gap-2">
        <input
          value={value}
          onChange={(e) => onChange(e.target.value)}
          placeholder={placeholder}
          className="h-10 flex-1 rounded-xl border border-slate-300/80 bg-white/80 px-3.5 font-mono text-sm outline-none focus:border-sky-500 dark:border-white/[0.1] dark:bg-white/[0.04]"
        />
        {up && (
          <button
            type="button"
            onClick={() => onChange(up)}
            title="Parent folder"
            className="inline-flex h-10 w-10 items-center justify-center rounded-xl border border-slate-200/80 bg-white/70 text-slate-600 hover:bg-slate-100 dark:border-white/[0.08] dark:bg-white/[0.04] dark:text-slate-300 dark:hover:bg-white/[0.08]"
          >
            <ArrowUp className="h-4 w-4" />
          </button>
        )}
        <button
          type="button"
          onClick={() => void handleSystemBrowse()}
          className="inline-flex h-10 shrink-0 items-center gap-2 whitespace-nowrap rounded-xl border border-slate-200/80 bg-white/80 px-3.5 text-sm font-medium hover:bg-slate-50 dark:border-white/[0.08] dark:bg-white/[0.05] dark:hover:bg-white/[0.1]"
        >
          <FolderOpen className="h-4 w-4 text-sky-500" />
          {browseLabel}
        </button>
      </div>

      {quickFolders.length > 0 && (
        <div className="flex flex-wrap gap-2">
          {quickFolders.slice(0, 10).map((qf) => (
            <button
              key={qf.path}
              type="button"
              onClick={() => onChange(qf.path)}
              className={`inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs font-medium transition ${
                value === qf.path
                  ? "border-sky-500 bg-sky-50 text-sky-700 dark:bg-sky-500/15 dark:text-sky-300"
                  : "border-slate-200/80 bg-slate-50/80 text-slate-700 hover:border-slate-300 dark:border-white/[0.08] dark:bg-white/[0.04] dark:text-slate-300"
              }`}
            >
              {qf.kind === "drive" ? (
                <HardDrive className="h-3.5 w-3.5 text-sky-500" />
              ) : qf.kind === "recent" ? (
                <Network className="h-3.5 w-3.5 text-slate-400" />
              ) : (
                <Home className="h-3.5 w-3.5 text-slate-400" />
              )}
              <span className="max-w-36 truncate">{qf.label}</span>
            </button>
          ))}
        </div>
      )}

      <div className="thin-scroll h-40 overflow-y-auto rounded-xl border border-slate-200/80 bg-slate-50/70 p-2 dark:border-white/[0.08] dark:bg-white/[0.02]">
        {loadError ? (
          <div className="flex h-full items-center justify-center px-3 text-center text-xs text-slate-500">
            {loadError}
          </div>
        ) : entries.length === 0 ? (
          <div className="flex h-full items-center justify-center text-sm text-slate-400">
            {emptyDirLabel}
          </div>
        ) : (
          <div className="grid grid-cols-2 gap-1.5">
            {entries.map((d) => {
              const selected = value === d.path;
              return (
                <button
                  key={d.path}
                  type="button"
                  onClick={() => onChange(d.path)}
                  className={`flex items-center gap-2 rounded-lg px-3 py-2 text-left text-sm transition ${
                    selected
                      ? "bg-sky-500/15 font-medium text-sky-700 ring-1 ring-sky-500/50 dark:text-sky-300"
                      : "text-slate-700 hover:bg-white hover:shadow-2xs dark:text-slate-200 dark:hover:bg-white/[0.06]"
                  }`}
                >
                  {d.is_dir ? (
                    <Folder className="h-4 w-4 shrink-0 text-sky-500" />
                  ) : (
                    <FileText className="h-4 w-4 shrink-0 text-slate-400 dark:text-slate-400" />
                  )}
                  <span className="truncate">{d.name}</span>
                </button>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
