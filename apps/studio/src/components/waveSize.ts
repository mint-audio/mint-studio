import { useLayoutEffect, useRef, type RefObject } from "react";

/** An element's CSS size in pixels. */
export interface CssSize {
  width: number;
  height: number;
}

/**
 * The CSS size of an element, kept current by a ResizeObserver in a stable object, so a frame callback reads it without forcing layout
 * (DESIGN.md, Canvas performance: nothing reads layout inside the frame loop). Reading it never re-renders.
 */
export function useCssSize(ref: RefObject<HTMLElement | null>): CssSize {
  const size = useRef<CssSize>({ width: 0, height: 0 });
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    size.current.width = element.clientWidth;
    size.current.height = element.clientHeight;
    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        size.current.width = entry.contentRect.width;
        size.current.height = entry.contentRect.height;
      }
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref]);
  return size.current;
}
