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
      className={`relative flex items-center overflow-hidden rounded-xl border bg-white transition-[width,border-color] duration-250 ease-[cubic-bezier(0.22,1,0.36,1)] dark:bg-[#161b22] ${
        expanded
          ? "w-56 border-sky-500/70"
          : "w-9 border-slate-200 hover:border-slate-300 dark:border-slate-800 dark:hover:border-slate-700"
      }`}
    >
      <button
        type="button"
        onClick={() => {
          setFocused(true);
          inputRef.current?.focus();
        }}
        title={placeholder}
        className="flex h-8 w-9 shrink-0 items-center justify-center text-slate-400 hover:text-sky-500"
      >
        <Search className="h-3.5 w-3.5" />
      </button>
      <input
        ref={inputRef}
        value={value}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onChange={(e) => onChange(e.target.value)}
        placeholder={placeholder}
        className={`h-8 bg-transparent pr-7 text-xs outline-none transition-opacity duration-150 ${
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
          className="absolute right-2 rounded p-0.5 text-slate-400 hover:text-slate-600 dark:hover:text-slate-200"
        >
          <X className="h-3 w-3" />
        </button>
      )}
    </div>
  );
}
