import { useState } from "react";
import { AlertCircle, Sparkles, X } from "lucide-react";
import { AnimatedCheck } from "./AnimatedCheck";

export interface ToastItem {
  id: number;
  kind: "success" | "error" | "info";
  message: string;
}

interface Props {
  toasts: ToastItem[];
  onDismiss: (id: number) => void;
}

export function ToastStack({ toasts, onDismiss }: Props) {
  const [expanded, setExpanded] = useState(false);

  if (toasts.length === 0) return null;

  // Newest toast at depth 0 (front); older toasts peek out slightly behind it like a deck.
  const ordered = [...toasts].reverse().slice(0, 4);

  return (
    <div
      aria-live="polite"
      onMouseEnter={() => setExpanded(true)}
      onMouseLeave={() => setExpanded(false)}
      style={{
        height: expanded ? `${ordered.length * 76}px` : `${64 + Math.min(ordered.length - 1, 2) * 14}px`,
      }}
      className="pointer-events-auto fixed right-5 bottom-5 z-50 w-84 max-w-[calc(100vw-2.5rem)] transition-[height] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)]"
    >
      {ordered.map((toast, depth) => {
        const isErr = toast.kind === "error";
        const isInfo = toast.kind === "info";

        const collapsedY = -depth * 14;
        const collapsedScale = Math.max(0.88, 1 - depth * 0.045);
        const collapsedOpacity = depth === 0 ? 1 : depth === 1 ? 0.9 : depth === 2 ? 0.72 : 0;

        const translateY = expanded ? -depth * 74 : collapsedY;
        const scale = expanded ? 1 : collapsedScale;
        const opacity = expanded ? 1 : collapsedOpacity;

        return (
          <div
            key={toast.id}
            style={{
              transform: `translateY(${translateY}px) scale(${scale})`,
              opacity,
              zIndex: 40 - depth * 10,
              transformOrigin: "bottom center",
            }}
            className="absolute right-0 bottom-0 w-full transition-[transform,opacity] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)]"
          >
            <div
              className={`animate-toast-in flex w-full items-start gap-2.5 rounded-2xl border px-3.5 py-3 text-xs shadow-lg backdrop-blur-xl ${
                isErr
                  ? "border-rose-200/90 bg-rose-50/95 text-rose-800 dark:border-rose-500/30 dark:bg-rose-950/92 dark:text-rose-200"
                  : isInfo
                    ? "border-sky-200/90 bg-sky-50/95 text-sky-900 dark:border-sky-400/30 dark:bg-slate-900/94 dark:text-sky-200"
                    : "border-emerald-200/90 bg-white/95 text-slate-800 dark:border-emerald-500/30 dark:bg-slate-900/94 dark:text-slate-100"
              }`}
            >
              {isErr ? (
                <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-500" />
              ) : isInfo ? (
                <Sparkles className="mt-0.5 h-4 w-4 shrink-0 text-sky-500" />
              ) : (
                <AnimatedCheck className="mt-0.5 h-4 w-4 shrink-0 text-emerald-500" />
              )}
              <span className="min-w-0 flex-1 leading-relaxed break-words">{toast.message}</span>
              <button
                type="button"
                onClick={() => onDismiss(toast.id)}
                className="flex h-6 w-6 shrink-0 items-center justify-center rounded-lg text-slate-400 transition-colors duration-250 ease-out hover:bg-slate-900/10 hover:text-slate-700 dark:hover:bg-white/10 dark:hover:text-white"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        );
      })}
    </div>
  );
}
