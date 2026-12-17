import { useEffect, useRef } from "react";

/** Calls `draw` on every animation frame while mounted. The latest `draw` is used without restarting the loop. */
export function useFrame(draw: (now: number) => void): void {
  const latest = useRef(draw);
  latest.current = draw;
  useEffect(() => {
    let id = requestAnimationFrame(function tick(now) {
      latest.current(now);
      id = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(id);
  }, []);
}
