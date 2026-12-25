import { useEffect, useRef, useState } from "react";

interface Props {
  label: string;
  holdingLabel?: string;
  durationMs?: number;
  disabled?: boolean;
  onConfirm: () => void;
  className?: string;
  icon?: React.ReactNode;
}

export function HoldToConfirmButton({
  label,
  holdingLabel,
  durationMs = 950,
  disabled,
  onConfirm,
  className = "",
  icon,
}: Props) {
  const [progress, setProgress] = useState(0);
  const [holding, setHolding] = useState(false);
  const rafRef = useRef<number | null>(null);
  const startRef = useRef<number>(0);
  const firedRef = useRef(false);

  const stop = () => {
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    setHolding(false);
    setProgress(0);
  };

  useEffect(() => stop, []);

  const start = () => {
    if (disabled) return;
    firedRef.current = false;
    setHolding(true);
    startRef.current = performance.now();

    const tick = (now: number) => {
      const pct = Math.min(1, (now - startRef.current) / durationMs);
      setProgress(pct);
      if (pct >= 1) {
        if (!firedRef.current) {
          firedRef.current = true;
          stop();
          onConfirm();
        }
        return;
      }
      rafRef.current = requestAnimationFrame(tick);
    };
    rafRef.current = requestAnimationFrame(tick);
  };

  return (
    <button
      type="button"
      disabled={disabled}
      onPointerDown={start}
      onPointerUp={stop}
      onPointerLeave={stop}
      onPointerCancel={stop}
      onKeyDown={(e) => {
        if ((e.key === " " || e.key === "Enter") && !e.repeat) {
          e.preventDefault();
          start();
        }
      }}
      onKeyUp={(e) => {
        if (e.key === " " || e.key === "Enter") {
          stop();
        }
      }}
      className={`relative select-none overflow-hidden transition active:scale-[0.98] disabled:opacity-40 ${className}`}
    >
      <span
        aria-hidden="true"
        style={{ width: `${Math.round(progress * 100)}%` }}
        className="pointer-events-none absolute inset-y-0 left-0 bg-rose-600/25 dark:bg-rose-500/35"
      />
      <span className="relative z-10 inline-flex items-center gap-1.5">
        {icon}
        <span>{holding && holdingLabel ? holdingLabel : label}</span>
      </span>
    </button>
  );
}
