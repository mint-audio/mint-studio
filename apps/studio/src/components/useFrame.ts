import { useEffect, useRef, type RefObject } from "react";
import { frames } from "../frame/scheduler";

/**
 * Draws on the shared frame loop while mounted, using the latest `draw` without re-registering. With `target`, it pauses while that
 * element is off screen (a hidden dock tab, the other workspace).
 */
export function useFrame(draw: (now: number) => void, target?: RefObject<Element | null>): void {
  const latest = useRef(draw);
  latest.current = draw;
  useEffect(() => frames.add({ draw: (now) => latest.current(now), element: target?.current ?? null }), [target]);
}
