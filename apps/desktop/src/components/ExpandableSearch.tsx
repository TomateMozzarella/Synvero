import { useRef, useState } from "react";
import { Search, X } from "lucide-react";

interface Props {
  value: string;
  onChange: (value: string) => void;
  placeholder: string;
}

export function ExpandableSearch({ value, onChange, placeholder }: Props) {
  const [focused, setFocused] = useState(false);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const expanded = focused || value.length > 0;

  return (
    <div
      className={`glass-surface relative flex h-10 items-center overflow-hidden rounded-xl transition-[width,border-color] duration-250 ease-[cubic-bezier(0.22,1,0.36,1)] ${
        expanded
          ? "w-64 !border-sky-500/70"
          : "w-10 hover:!border-sky-500/40"
      }`}
    >
      <button
        type="button"
        onClick={() => {
          setFocused(true);
          inputRef.current?.focus();
        }}
        title={placeholder}
        className="flex h-full w-10 shrink-0 items-center justify-center text-slate-500 transition-colors hover:text-sky-500 dark:text-slate-300 dark:hover:text-sky-400"
      >
        <Search className="h-4 w-4" />
      </button>
      <input
        ref={inputRef}
        value={value}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onChange={(e) => onChange(e.target.value)}
        placeholder={placeholder}
        className={`h-full bg-transparent pr-8 text-sm outline-none transition-opacity duration-150 ${
          expanded ? "w-full opacity-100" : "w-0 opacity-0"
        }`}
      />
      {value.length > 0 && (
        <button
          type="button"
          onClick={() => {
            onChange("");
            inputRef.current?.focus();
          }}
          className="absolute right-2.5 rounded p-0.5 text-slate-400 hover:text-slate-600 dark:hover:text-slate-200"
        >
          <X className="h-4 w-4" />
        </button>
      )}
    </div>
  );
}
