import { useLayoutEffect, type RefObject } from "react";

/** Sub-pixel rounding and a row's last border are not "more rows". */
const SLACK_PX = 2;

/**
 * Marks the parent of a scroll container with `data-above` and `data-below` while rows wait out of sight above or below, so CSS can
 * draw an edge there (a short strip in Booth holds three of its four stem rows). Writes attributes, never React state, so scrolling
 * re-renders nothing. `content` names what the container shows; a change re-measures.
 */
export function useScrollEdges(ref: RefObject<HTMLElement | null>, content: string) {
  useLayoutEffect(() => {
    const page = ref.current;
    const cell = page?.parentElement;
    if (!page || !cell) return undefined;
    const update = () => {
      cell.dataset.above = String(page.scrollTop > SLACK_PX);
      cell.dataset.below = String(page.scrollTop + page.clientHeight < page.scrollHeight - SLACK_PX);
    };
    update();
    page.addEventListener("scroll", update, { passive: true });
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update);
    observer?.observe(page);
    return () => {
      page.removeEventListener("scroll", update);
      observer?.disconnect();
    };
  }, [ref, content]);
}
