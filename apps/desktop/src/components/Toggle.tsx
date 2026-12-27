interface ToggleProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label?: string;
  description?: string;
  disabled?: boolean;
}

export function Toggle({ checked, onChange, label, description, disabled }: ToggleProps) {
  return (
    <div className="flex items-center justify-between gap-4">
      {(label || description) && (
        <div className="min-w-0">
          {label && <div className="text-sm font-medium leading-snug">{label}</div>}
          {description && (
            <div className="mt-0.5 text-xs text-slate-500 dark:text-slate-400">{description}</div>
          )}
        </div>
      )}
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        disabled={disabled}
        onClick={() => onChange(!checked)}
        className={`group relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border transition-colors duration-200 focus:outline-none focus-visible:ring-2 focus-visible:ring-sky-500/60 disabled:cursor-not-allowed disabled:opacity-40 ${
          checked
            ? "border-sky-600 bg-sky-600"
            : "border-slate-300 bg-slate-200 dark:border-slate-700 dark:bg-slate-800"
        }`}
      >
        <span
          className={`pointer-events-none inline-block h-4 rounded-full bg-white shadow-sm transition-all duration-200 ease-[cubic-bezier(0.34,1.56,0.64,1)] ${
            checked
              ? "w-4 translate-x-5.5 group-active:w-5 group-active:translate-x-4.5"
              : "w-4 translate-x-1 group-active:w-5"
          }`}
        />
      </button>
    </div>
  );
}
