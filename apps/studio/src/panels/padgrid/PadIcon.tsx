/** Pad grid glyphs (24 × 24 line icons in the app's style): launch modes and pad states, so no state is told by colour alone. */
const PATHS = {
  loop: "M17 3l3 3-3 3M4 11V9a3 3 0 0 1 3-3h13M7 21l-3-3 3-3M20 13v2a3 3 0 0 1-3 3H4",
  retrigger: "M4 12a8 8 0 1 0 2.3-5.7M4 4v5h5",
  oneshot: "M4 12h12M12 6l6 6-6 6M20 5v14",
  gate: "M3 18h4V6h10v12h4",
  queued: "M4 12h11M11 6l6 6-6 6M20 5v14",
  playing: "M7 4.5v15l12-7.5z",
  stop: "M6 6h12v12H6z",
  stopping: "M6 6h12v12H6z",
  failed: "M12 4L2.5 20h19zM12 10v4.5M12 17.5h.01",
  plus: "M12 6v12M6 12h12",
  loading: "M12 4v3M12 17v3M4 12h3M17 12h3M6.3 6.3l2.1 2.1M15.6 15.6l2.1 2.1M6.3 17.7l2.1-2.1M15.6 8.4l2.1-2.1",
  capture: "M12 12m-3.5 0a3.5 3.5 0 1 0 7 0a3.5 3.5 0 1 0-7 0M4 8V5.5A1.5 1.5 0 0 1 5.5 4H8M16 4h2.5A1.5 1.5 0 0 1 20 5.5V8M20 16v2.5a1.5 1.5 0 0 1-1.5 1.5H16M8 20H5.5A1.5 1.5 0 0 1 4 18.5V16",
  column: "M7 4.5v15l12-7.5z",
  mute: "M4 9h4l5-4v14l-5-4H4zM17 9l4 6M21 9l-4 6",
  cue: "M4 16v-3a8 8 0 0 1 16 0v3M4 15h3.5v6H4zM16.5 15H20v6h-3.5z",
  clips: "M4 6h16M4 12h16M4 18h10M18 16v4M16 18h4",
  presets: "M5 4h14v16l-7-4-7 4z",
  keys: "M3 7h18v10H3zM6 10h.01M9 10h.01M12 10h.01M15 10h.01M18 10h.01M7 14h10",
  more: "M6 12h.01M12 12h.01M18 12h.01",
  close: "M6 6l12 12M18 6L6 18",
} as const;

export type PadIconName = keyof typeof PATHS;

const FILLED: ReadonlySet<PadIconName> = new Set(["playing", "stop", "stopping", "column"]);

export function PadIcon({ name, size = 16, className }: { readonly name: PadIconName; readonly size?: number; readonly className?: string }) {
  const filled = FILLED.has(name);
  return (
    <svg
      className={`icon pad-icon${className ? ` ${className}` : ""}`}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      aria-hidden="true"
      focusable="false"
      fill={filled ? "currentColor" : "none"}
      stroke={filled ? "none" : "currentColor"}
      style={filled ? undefined : { strokeWidth: "var(--studio-icon-weight)" }}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d={PATHS[name]} />
    </svg>
  );
}
