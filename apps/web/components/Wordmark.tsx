/** Original 4Eve Library mark: an open book on a deep-teal tile with an amber ribbon. */
export function Mark({ size = 32, className = "" }: { size?: number; className?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 32 32" aria-hidden="true" focusable="false" className={className}>
      <rect x="2" y="2" width="28" height="28" rx="7" fill="var(--accent)" />
      <path d="M8 10.2c2.9-1.4 5.6-1.3 7.6.5v13.1c-2-1.6-4.7-1.8-7.6-.5z" fill="var(--paper)" />
      <path d="M24 10.2c-2.9-1.4-5.6-1.3-7.6.5v13.1c2-1.6 4.7-1.8 7.6-.5z" fill="var(--paper)" opacity="0.82" />
      <path d="M20.2 2h3.6v9.6l-1.8-1.5-1.8 1.5z" fill="var(--amber)" />
    </svg>
  );
}

export function Wordmark() {
  return (
    <span className="inline-flex items-center gap-2.5">
      <Mark />
      <span className="font-serif text-[1.35rem] font-semibold tracking-tight text-ink">4Eve Library</span>
    </span>
  );
}
