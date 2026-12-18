/** Line glyphs on a 24-unit grid, stroked at the theme's icon weight (DESIGN.md, Other theme fields: iconWeight). */
export const GLYPHS = {
  check: "M5 12.5l4.5 4.5L19 7",
  close: "M6 6l12 12M18 6L6 18",
  plus: "M12 5v14M5 12h14",
  minus: "M5 12h14",
  "chevron-right": "M9 6l6 6-6 6",
  "chevron-down": "M6 9l6 6 6-6",
  "sort-up": "M12 19V5M6 11l6-6 6 6",
  "sort-down": "M12 5v14M6 13l6 6 6-6",
  warning: "M12 4L2.5 20h19zM12 10v4.5M12 17.5h.01",
  error: "M12 3a9 9 0 100 18 9 9 0 000-18zM9 9l6 6M15 9l-6 6",
  info: "M12 3a9 9 0 100 18 9 9 0 000-18zM12 11v5.5M12 7.5h.01",
  loop: "M17 3l3 3-3 3M20 6H8a4 4 0 00-4 4v1M7 21l-3-3 3-3M4 18h12a4 4 0 004-4v-1",
  retrigger: "M4 12a8 8 0 1 0 2.4-5.7M4 4v4.5h4.5",
  oneshot: "M5 12h11M12 7l5 5-5 5M20 5v14",
  gate: "M3 17h4V7h10v10h4",
  queued: "M5 12h12M12 6l6 6-6 6",
  stop: "M7 7h10v10H7z",
  play: "M8 5.5v13l10.5-6.5z",
  folder: "M3 7.5A1.5 1.5 0 014.5 6H9l2 2h8.5A1.5 1.5 0 0121 9.5v8a1.5 1.5 0 01-1.5 1.5h-15A1.5 1.5 0 013 17.5z",
  crate: "M4 8h16v11H4zM3 5h18v3H3zM10 12h4",
  smart: "M4 8h16v11H4zM3 5h18v3H3zM14.5 11l-1 3.5 3 1.5-1 3",
  search: "M10.5 4a6.5 6.5 0 110 13 6.5 6.5 0 010-13zM15.5 15.5L20 20",
  tag: "M3 12V4h8l9 9-8 8zM7.5 8.5h.01",
  lock: "M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 017 0v3",
  history: "M4 12a8 8 0 1 0 2.4-5.7M4 4v4.5h4.5M12 8v4.5l3 2",
  clip: "M6 4h9l3 3v13H6zM9 13l2 2 4-4",
  plug: "M9 3v5M15 3v5M6 8h12v3a6 6 0 01-12 0zM12 17v4",
} as const;

export type GlyphName = keyof typeof GLYPHS;

export interface GlyphProps {
  readonly name: GlyphName;
  /** Edge length in CSS px. */
  readonly size?: number;
  readonly className?: string;
}

/** A decorative glyph: always `aria-hidden`; the control it sits in carries the words. */
export function Glyph({ name, size = 14, className }: GlyphProps) {
  return (
    <svg
      className={`studio-glyph${className ? ` ${className}` : ""}`}
      viewBox="0 0 24 24" width={size} height={size} fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round"
      aria-hidden="true" focusable="false"
    >
      <path d={GLYPHS[name]} />
    </svg>
  );
}
