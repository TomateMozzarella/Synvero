import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { LucideIcon } from "lucide-react";

export interface SegmentedTabItem<T extends string> {
  value: T;
  label: string;
  icon?: LucideIcon;
}

interface Props<T extends string> {
  items: SegmentedTabItem<T>[];
  value: T;
  onChange: (value: T) => void;
  variant?: "surface" | "subtle";
}

export function SegmentedTabs<T extends string>({
  items,
  value,
  onChange,
  variant = "surface",
}: Props<T>) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const btnRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const [pill, setPill] = useState<{ left: number; width: number } | null>(null);

  const measure = () => {
    const activeBtn = btnRefs.current[value];
    if (!activeBtn) return;
    setPill({
      left: activeBtn.offsetLeft,
      width: activeBtn.offsetWidth,
    });
  };

  useLayoutEffect(() => {
    measure();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value, items.map((i) => i.label).join("|")]);

  useEffect(() => {
    const onResize = () => measure();
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value]);

  const wrapperClass =
    variant === "surface"
      ? "glass-surface relative inline-flex h-9 items-center rounded-xl p-1"
      : "relative inline-flex h-9 items-center rounded-xl bg-slate-200/60 p-1 dark:bg-white/[0.06]";

  const pillClass =
    variant === "surface"
      ? "bg-slate-900 dark:bg-sky-500/85 dark:shadow-[inset_0_1px_0_rgba(255,255,255,0.28)]"
      : "bg-white shadow-2xs dark:bg-white/[0.12]";

  return (
    <div ref={containerRef} className={wrapperClass}>
      {pill && (
        <span
          aria-hidden="true"
          style={{
            transform: `translateX(${pill.left - 4}px)`,
            width: pill.width,
          }}
          className={`pointer-events-none absolute bottom-1 top-1 left-1 rounded-lg transition-[transform,width] duration-250 ease-[cubic-bezier(0.22,1,0.36,1)] ${pillClass}`}
        />
      )}
      {items.map((item) => {
        const Icon = item.icon;
        const active = item.value === value;
        return (
          <button
            key={item.value}
            ref={(el) => {
              btnRefs.current[item.value] = el;
            }}
            type="button"
            onClick={() => onChange(item.value)}
            className={`relative z-10 inline-flex h-7 items-center gap-1.5 whitespace-nowrap rounded-lg px-3 text-xs font-medium transition-colors duration-150 ${
              active
                ? variant === "surface"
                  ? "text-white"
                  : "text-slate-900 dark:text-white"
                : "text-slate-600 hover:text-slate-900 dark:text-slate-300 dark:hover:text-white"
            }`}
          >
            {Icon && <Icon className="h-3.5 w-3.5 shrink-0" />}
            {item.label}
          </button>
        );
      })}
    </div>
  );
}
