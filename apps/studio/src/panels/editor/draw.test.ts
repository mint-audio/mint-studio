import { describe, expect, it } from "vitest";
import { drawBarLines } from "./draw";

/** Width of a label in the recorder's font: 7.5 px a character, as a 600-weight 12 px figure. */
const CHAR_PX = 7.5;

/**
 * A context that records the fonts and labels drawn (with their x), over a real canvas element (jsdom has no 2D context); text measures
 * `CHAR_PX` a character.
 */
function recorder(canvas: HTMLCanvasElement) {
  const fonts: string[] = [];
  const texts: string[] = [];
  const xs: number[] = [];
  const calls: Record<string, unknown> = {
    fillText: (text: string, x: number) => { texts.push(text); xs.push(x); },
    measureText: (text: string) => ({ width: text.length * CHAR_PX }),
  };
  const ctx = new Proxy({ canvas } as Record<string | symbol, unknown>, {
    get: (target, key) => (key in target ? target[key] : typeof key === "string" && key in calls ? calls[key] : () => undefined),
    set: (target, key, value) => {
      if (key === "font") fonts.push(value as string);
      target[key] = value;
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
  return { ctx, fonts, texts, xs };
}

describe("editor drawing", () => {
  it("writes canvas labels in the canvas's CSS font (the type scale's xs), not a literal size", () => {
    const canvas = document.createElement("canvas");
    canvas.style.font = "600 12px Inter";
    document.body.append(canvas);
    const { ctx, fonts, texts } = recorder(canvas);
    const box = { x: 0, y: 0, w: 400, h: 18 };
    drawBarLines(ctx, 8, { text: "#fff", muted: "#888", accent: "#0f0", line: "#333" } as never, box, box, (bar) => bar * 50);
    expect(fonts).toEqual(["600 12px Inter"]);
    expect(texts[0]).toBe("1");
    canvas.remove();
  });

  it("spaces bar numbers by their measured width so they never touch, and leaves out one the right edge would clip", () => {
    const canvas = document.createElement("canvas");
    const { ctx, texts, xs } = recorder(canvas);
    // 211 bars across 1600 px (the edit lane at 1680 px wide): 7.6 px a bar, so a number every 4 bars (30 px) left 7 px between them.
    const lane = { x: 0, y: 0, w: 1600, h: 18 };
    drawBarLines(ctx, 211, { text: "#fff", muted: "#888", accent: "#0f0", line: "#333" } as never, lane, lane, (bar) => (bar / 211) * 1600);
    expect(texts.length).toBeGreaterThan(10);
    for (let at = 1; at < xs.length; at += 1) expect(xs[at]! - xs[at - 1]!).toBeGreaterThanOrEqual(texts[at - 1]!.length * CHAR_PX + 12);
    for (const [at, text] of texts.entries()) expect(xs[at]! + text.length * CHAR_PX).toBeLessThanOrEqual(1600);
    // 209 bars in 900 px: a number every 16 bars, and bar 209 would start 4 px from the edge, so it is not written.
    const { ctx: narrow, texts: written, xs: placed } = recorder(canvas);
    const source = { x: 0, y: 0, w: 900, h: 18 };
    drawBarLines(narrow, 209, { text: "#fff", muted: "#888", accent: "#0f0", line: "#333" } as never, source, source, (bar) => (bar / 209) * 900);
    for (const [at, text] of written.entries()) expect(placed[at]! + text.length * CHAR_PX).toBeLessThanOrEqual(900);
    expect(written).not.toContain("209");
    expect(written.at(-1)).toBe("193");
  });
});
