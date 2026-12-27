import { AlertCircle, X } from "lucide-react";
import { AnimatedCheck } from "./AnimatedCheck";

export interface ToastItem {
  id: number;
  kind: "success" | "error";
  message: string;
}

interface Props {
  toasts: ToastItem[];
  onDismiss: (id: number) => void;
}

export function ToastStack({ toasts, onDismiss }: Props) {
  if (toasts.length === 0) return null;

  return (
    <div
      aria-live="polite"
      className="pointer-events-none fixed right-5 bottom-5 z-50 flex w-80 max-w-[calc(100vw-2.5rem)] flex-col gap-2"
    >
      {toasts.map((toast) => {
        const isErr = toast.kind === "error";
        return (
          <div
            key={toast.id}
            className={`animate-toast-in pointer-events-auto flex items-start gap-2.5 rounded-xl border px-3.5 py-2.5 text-xs shadow-lg backdrop-blur-xl ${
              isErr
                ? "border-rose-200/90 bg-rose-50/95 text-rose-800 dark:border-rose-500/30 dark:bg-rose-950/90 dark:text-rose-200"
                : "border-emerald-200/90 bg-white/92 text-slate-800 dark:border-emerald-500/30 dark:bg-slate-900/92 dark:text-slate-100"
            }`}
          >
            {isErr ? (
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-500" />
            ) : (
              <AnimatedCheck className="mt-0.5 h-4 w-4 shrink-0 text-emerald-500" />
            )}
            <span className="min-w-0 flex-1 leading-relaxed break-words">{toast.message}</span>
            <button
              type="button"
              onClick={() => onDismiss(toast.id)}
              className="rounded-md p-0.5 opacity-60 transition hover:opacity-100"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
