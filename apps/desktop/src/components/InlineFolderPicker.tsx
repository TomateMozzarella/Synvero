import { useEffect, useState } from "react";
import { ArrowUp, FileText, Folder, FolderOpen, HardDrive, Home, Network } from "lucide-react";
import type { DirectoryEntry, QuickFolderEntry } from "../lib/ipc.generated";
import { api } from "../lib/api";

interface Props {
  value: string;
  onChange: (path: string) => void;
  placeholder: string;
  browseLabel: string;
  pickFileLabel?: string;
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
  pickFileLabel,
  emptyDirLabel,
}: Props) {
  const [quickFolders, setQuickFolders] = useState<QuickFolderEntry[]>([]);
  const [subdirs, setSubdirs] = useState<DirectoryEntry[]>([]);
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
      setSubdirs([]);
      setLoadError(null);
      return;
    }
    let cancelled = false;
    setLoadError(null);
    void api
      .listSubdirectories(trimmed)
      .then((list) => {
        if (!cancelled) setSubdirs(list);
      })
      .catch((err) => {
        if (!cancelled) {
          setSubdirs([]);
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

  const handlePickFile = async () => {
    const picked = await api.pickFile();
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
          className="h-10 flex-1 rounded-xl border border-slate-300 bg-white px-3.5 font-mono text-sm outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950"
        />
        {up && (
          <button
            type="button"
            onClick={() => onChange(up)}
            title="Parent folder"
            className="inline-flex h-10 w-10 items-center justify-center rounded-xl border border-slate-200 text-slate-600 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            <ArrowUp className="h-4 w-4" />
          </button>
        )}
        <button
          type="button"
          onClick={() => void handleSystemBrowse()}
          className="inline-flex h-10 shrink-0 items-center gap-2 whitespace-nowrap rounded-xl border border-slate-200 bg-white px-3.5 text-sm font-medium hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-900 dark:hover:bg-slate-800"
        >
          <FolderOpen className="h-4 w-4 text-sky-500" />
          {browseLabel}
        </button>
        {pickFileLabel && (
          <button
            type="button"
            onClick={() => void handlePickFile()}
            className="inline-flex h-10 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-xl border border-slate-200 bg-white px-3 text-sm font-medium hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-900 dark:hover:bg-slate-800"
          >
            <FileText className="h-4 w-4 text-sky-500" />
            {pickFileLabel}
          </button>
        )}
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
                  ? "border-sky-500 bg-sky-50 text-sky-700 dark:bg-sky-950/50 dark:text-sky-300"
                  : "border-slate-200 bg-slate-50/80 text-slate-700 hover:border-slate-300 dark:border-slate-800 dark:bg-slate-900 dark:text-slate-300"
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

      <div className="thin-scroll h-36 overflow-y-auto rounded-xl border border-slate-200 bg-slate-50/70 p-2 dark:border-slate-800 dark:bg-slate-950/60">
        {loadError ? (
          <div className="flex h-full items-center justify-center px-3 text-center text-xs text-slate-500">
            {loadError}
          </div>
        ) : subdirs.length === 0 ? (
          <div className="flex h-full items-center justify-center text-sm text-slate-400">
            {emptyDirLabel}
          </div>
        ) : (
          <div className="grid grid-cols-2 gap-1.5">
            {subdirs.map((d) => (
              <button
                key={d.path}
                type="button"
                onClick={() => onChange(d.path)}
                className="flex items-center gap-2 rounded-lg px-3 py-2 text-left text-sm text-slate-700 hover:bg-white hover:shadow-2xs dark:text-slate-200 dark:hover:bg-slate-800"
              >
                <Folder className="h-4 w-4 shrink-0 text-sky-500" />
                <span className="truncate">{d.name}</span>
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
