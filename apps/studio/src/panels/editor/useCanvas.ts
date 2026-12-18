import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { fitCanvas } from "../../components/waveDraw";

/** The CSS width of an element, kept current with a ResizeObserver. */
export function useWidth(ref: RefObject<HTMLElement | null>): number {
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    setWidth(element.clientWidth);
    const observer = new ResizeObserver(() => setWidth(element.clientWidth));
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref]);
  return width;
}

/**
 * Paints a canvas once per change of what it shows (not per frame): `paint` runs after a render whose `inputs` changed and after a resize.
 * Moving things (playheads) are separate elements on the frame loop.
 */
export function useCanvasPaint(paint: (ctx: CanvasRenderingContext2D, width: number, height: number) => void, inputs: readonly unknown[]): RefObject<HTMLCanvasElement | null> {
  const ref = useRef<HTMLCanvasElement | null>(null);
  const latest = useRef(paint);
  latest.current = paint;
  const [size, setSize] = useState(0);
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const observer = new ResizeObserver(() => setSize((at) => at + 1));
    observer.observe(canvas);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const { width, height, ctx } = fitCanvas(canvas);
    if (!ctx || width === 0 || height === 0) return;
    ctx.clearRect(0, 0, width, height);
    latest.current(ctx, width, height);
  }, [size, ...inputs]);
  return ref;
}
