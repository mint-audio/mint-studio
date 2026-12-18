import { useEffect, useState } from "react";
import { STEM_NAMES, type StemName } from "../bridge/engine";
import { useServices } from "../services";

/** Concrete colors for canvas drawing, resolved from the `--studio-*` properties of the active theme. */
export interface Palette {
  readonly bg: string;
  readonly surface: string;
  readonly elevated: string;
  readonly line: string;
  readonly text: string;
  readonly muted: string;
  readonly accent: string;
  readonly danger: string;
  readonly stems: Readonly<Record<StemName, string>>;
  /** Hot cue colors, index 1 at position 0. */
  readonly cues: readonly string[];
  readonly reducedMotion: boolean;
}

export const HOT_CUE_COUNT = 8;

/** Reads a CSS color (which may use `var()` and `color-mix()`) as the browser computes it, so a canvas can use it. */
function withResolver<T>(parent: HTMLElement, use: (read: (expression: string) => string) => T): T {
  const probe = document.createElement("span");
  probe.style.display = "none";
  parent.appendChild(probe);
  try {
    return use((expression) => {
      probe.style.color = "";
      probe.style.color = expression;
      return getComputedStyle(probe).color || expression;
    });
  } finally {
    probe.remove();
  }
}

export function resolvePalette(root: HTMLElement = document.documentElement): Palette {
  return withResolver(document.body ?? root, (read) => {
  const token = (name: string) => read(`var(--studio-${name})`);
  return {
    bg: token("bg"), surface: token("surface"), elevated: token("elevated"), line: token("line"), text: token("text"), muted: token("muted"),
    accent: token("accent"), danger: token("danger"),
    stems: Object.fromEntries(STEM_NAMES.map((stem) => [stem, token(`stem-${stem}`)])) as Record<StemName, string>,
    cues: Array.from({ length: HOT_CUE_COUNT }, (_, at) => read(`var(--cue-${at + 1})`)),
    reducedMotion: root.dataset.reducedMotion === "true",
  };
  });
}

/** The palette, re-resolved whenever the theme or motion setting changes. */
export function usePalette(): Palette {
  const { theme } = useServices();
  const [palette, setPalette] = useState(() => resolvePalette());
  useEffect(() => {
    // A hidden workspace's panels keep their state but not their effects (React Activity), so a theme chosen meanwhile is picked up here.
    const refresh = () => setPalette((known) => {
      const next = resolvePalette();
      return JSON.stringify(next) === JSON.stringify(known) ? known : next;
    });
    refresh();
    return theme.state.subscribe(() => requestAnimationFrame(refresh));
  }, [theme]);
  return palette;
}

/** `color` at `alpha` (0–1), for canvas fills; works on the `rgb()`/`rgba()` strings `resolvePalette` returns. */
export function alpha(color: string, amount: number): string {
  const match = /rgba?\(([^)]+)\)/.exec(color);
  if (!match) return color;
  const [r, g, b] = match[1]!.split(/[\s,/]+/).filter(Boolean);
  return `rgba(${r}, ${g}, ${b}, ${amount})`;
}
