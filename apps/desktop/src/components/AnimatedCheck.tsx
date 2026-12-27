export function AnimatedCheck({ className = "h-4 w-4" }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      aria-hidden="true"
    >
      <circle cx="12" cy="12" r="9.5" className="opacity-25" />
      <path d="M8 12.5l2.7 2.7L16.5 9.2" className="animate-check-draw" />
    </svg>
  );
}
