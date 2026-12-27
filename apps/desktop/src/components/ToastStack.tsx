import { useLayoutEffect, useRef, useState } from "react";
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

const EXPANDED_GAP = 8;
const COLLAPSED_OFFSET = 12;
const DEFAULT_TOAST_HEIGHT = 48;

export function ToastStack({ toasts, onDismiss }: Props) {
  const [expanded, setExpanded] = useState(false);
  const itemRefs = useRef<Record<number, HTMLDivElement | null>>({});
  const [heights, setHeights] = useState<Record<number, number>>({});

  // Newest toast at depth 0 (front); older toasts peek out slightly behind it like a deck.
  const ordered = [...toasts].reverse().slice(0, 4);

  useLayoutEffect(() => {
    const next: Record<number, number> = {};
    let changed = false;
    for (const toast of ordered) {
      const el = itemRefs.current[toast.id];
      const h = el ? el.offsetHeight : DEFAULT_TOAST_HEIGHT;
      next[toast.id] = h;
      if (heights[toast.id] !== h) changed = true;
    }
    if (changed || Object.keys(heights).length !== ordered.length) {
      setHeights(next);
    }
  }, [ordered.map((t) => `${t.id}:${t.message}`).join("|")]);

  if (ordered.length === 0) return null;

  // Compute cumulative upward offsets for exact 8px spacing when fanned out on hover.
  const expandedOffsets: number[] = [];
  let acc = 0;
  for (let i = 0; i < ordered.length; i++) {
    expandedOffsets.push(acc);
    acc += (heights[ordered[i].id] ?? DEFAULT_TOAST_HEIGHT) + EXPANDED_GAP;
  }
  const expandedHeight = Math.max(DEFAULT_TOAST_HEIGHT, acc - EXPANDED_GAP);
  const frontHeight = heights[ordered[0].id] ?? DEFAULT_TOAST_HEIGHT;
  const collapsedHeight = frontHeight + Math.min(ordered.length - 1, 2) * COLLAPSED_OFFSET;

  return (
    <div
      aria-live="polite"
      onMouseEnter={() => setExpanded(true)}
      onMouseLeave={() => setExpanded(false)}
      style={{
        height: `${expanded ? expandedHeight : collapsedHeight}px`,
      }}
      className="pointer-events-auto fixed right-5 bottom-5 z-50 w-84 max-w-[calc(100vw-2.5rem)] transition-[height] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)]"
    >
      {ordered.map((toast, depth) => {
        const isErr = toast.kind === "error";
        const isInfo = toast.kind === "info";

        const collapsedY = -depth * COLLAPSED_OFFSET;
        const collapsedScale = Math.max(0.88, 1 - depth * 0.045);
        const collapsedOpacity = depth === 0 ? 1 : depth === 1 ? 0.9 : depth === 2 ? 0.72 : 0;

        const translateY = expanded ? -expandedOffsets[depth] : collapsedY;
        const scale = expanded ? 1 : collapsedScale;
        const opacity = expanded ? 1 : collapsedOpacity;

        return (
          <div
            key={toast.id}
            ref={(el) => {
              itemRefs.current[toast.id] = el;
            }}
            style={{
              transform: `translateY(${translateY}px) scale(${scale})`,
              opacity,
              zIndex: 40 - depth * 10,
              transformOrigin: "bottom center",
            }}
            className="absolute right-0 bottom-0 w-full transition-[transform,opacity] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)]"
          >
            <div
              className={`animate-toast-in flex w-full items-center gap-2.5 rounded-2xl border px-3.5 py-2.5 text-[13px] font-medium shadow-[0_8px_24px_rgba(15,23,42,0.12)] backdrop-blur-xl dark:shadow-[0_10px_28px_rgba(0,0,0,0.45)] ${
                isErr
                  ? "border-rose-300/80 bg-rose-50/96 text-rose-900 dark:border-rose-500/40 dark:bg-rose-950/95 dark:text-rose-100"
                  : isInfo
                    ? "border-sky-300/70 bg-slate-50/96 text-slate-800 dark:border-sky-500/35 dark:bg-slate-900/96 dark:text-slate-100"
                    : "border-slate-300/80 bg-slate-50/96 text-slate-800 dark:border-slate-700/85 dark:bg-slate-900/96 dark:text-slate-100"
              }`}
            >
              {isErr ? (
                <AlertCircle className="h-4 w-4 shrink-0 text-rose-600 dark:text-rose-400" />
              ) : isInfo ? (
                <Sparkles className="h-4 w-4 shrink-0 text-sky-600 dark:text-sky-400" />
              ) : (
                <AnimatedCheck className="h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400" />
              )}
              <span className="min-w-0 flex-1 leading-snug break-words">{toast.message}</span>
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
