import { useEffect, useRef, useState } from "react";
import { FolderOpen, History, MoreHorizontal, Pencil, Trash2 } from "lucide-react";
import { HoldToConfirmButton } from "./HoldToConfirmButton";

interface Props {
  versionsLabel: string;
  openFolderLabel: string;
  editLabel: string;
  deleteLabel: string;
  holdDeleteLabel: string;
  onVersions: () => void;
  onOpenFolder: () => void;
  onEdit: () => void;
  onDelete: () => void;
}

export function JobActionMenu({
  versionsLabel,
  openFolderLabel,
  editLabel,
  deleteLabel,
  holdDeleteLabel,
  onVersions,
  onOpenFolder,
  onEdit,
  onDelete,
}: Props) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const onDocClick = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDocClick);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDocClick);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  return (
    <div ref={rootRef} className="relative">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-slate-200 text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:border-slate-700 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-white"
      >
        <MoreHorizontal className="h-4 w-4" />
      </button>

      {open && (
        <div className="animate-pop-origin absolute right-0 z-30 mt-1.5 w-48 rounded-xl border border-slate-200 bg-white p-1.5 shadow-xl dark:border-slate-800 dark:bg-slate-900">
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              onVersions();
            }}
            className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-xs font-medium text-slate-700 hover:bg-slate-100 dark:text-slate-200 dark:hover:bg-slate-800"
          >
            <History className="h-3.5 w-3.5 text-sky-500" />
            {versionsLabel}
          </button>
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              onOpenFolder();
            }}
            className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-xs font-medium text-slate-700 hover:bg-slate-100 dark:text-slate-200 dark:hover:bg-slate-800"
          >
            <FolderOpen className="h-3.5 w-3.5 text-sky-500" />
            {openFolderLabel}
          </button>
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              onEdit();
            }}
            className="flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-xs font-medium text-slate-700 hover:bg-slate-100 dark:text-slate-200 dark:hover:bg-slate-800"
          >
            <Pencil className="h-3.5 w-3.5 text-slate-500" />
            {editLabel}
          </button>
          <div className="my-1 border-t border-slate-100 dark:border-slate-800" />
          <HoldToConfirmButton
            label={deleteLabel}
            holdingLabel={holdDeleteLabel}
            icon={<Trash2 className="h-3.5 w-3.5" />}
            onConfirm={() => {
              setOpen(false);
              onDelete();
            }}
            className="flex w-full items-center rounded-lg px-2.5 py-2 text-left text-xs font-medium text-rose-600 hover:bg-rose-50 dark:text-rose-400 dark:hover:bg-rose-950/40"
          />
        </div>
      )}
    </div>
  );
}
