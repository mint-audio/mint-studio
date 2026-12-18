import { useEffect, useRef } from "react";
import type { AppWindow } from "./appWindow";

/** The interface size a profile asks for (Settings, Appearance): automatic by window size, or a fixed zoom. */
export type UiScale = "auto" | 100 | 125 | 150;
export const UI_SCALES: readonly UiScale[] = ["auto", 100, 125, 150];

/**
 * The automatic size for a window of `width` × `height` CSS px at 100 %: 150 % from 3200 × 1800 (a 5K screen), 125 % from 2400 × 1300
 * (a 2560 × 1440 screen), else 100 %. Scaled, the window still has at least 1920 × 1040 CSS px, so every default layout keeps its room.
 */
export function autoScale(width: number, height: number): number {
  if (width >= 3200 && height >= 1800) return 1.5;
  if (width >= 2400 && height >= 1300) return 1.25;
  return 1;
}

/** The zoom a setting gives a window of `width` × `height` CSS px at 100 %. */
export const scaleFactor = (setting: UiScale, width: number, height: number): number =>
  setting === "auto" ? autoScale(width, height) : setting / 100;

/**
 * Keeps the page's zoom at what `setting` asks for the window's size (DESIGN.md, Interface size). The window's size at 100 % is its CSS
 * size times the zoom applied, so a zoom never changes the size it was chosen for. Where the page cannot zoom itself, nothing happens.
 */
export function useUiScale(appWindow: AppWindow, setting: UiScale, onError: (message: string) => void, target: Window = window): void {
  const applied = useRef(1);
  useEffect(() => {
    const zoom = appWindow.zoom;
    if (!zoom) return;
    const fit = () => {
      const factor = scaleFactor(setting, target.innerWidth * applied.current, target.innerHeight * applied.current);
      if (factor === applied.current) return;
      const before = applied.current;
      applied.current = factor;
      zoom(factor).catch((error: unknown) => {
        applied.current = before;
        onError(`The interface could not be set to ${Math.round(factor * 100)} %: ${error instanceof Error ? error.message : String(error)}`);
      });
    };
    fit();
    target.addEventListener("resize", fit);
    return () => target.removeEventListener("resize", fit);
  }, [appWindow, onError, setting, target]);
}
