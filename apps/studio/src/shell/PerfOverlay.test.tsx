import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FrameScheduler, type FrameHost } from "../frame/scheduler";
import { PerfOverlay, perfOverlayWanted } from "./PerfOverlay";

afterEach(() => vi.useRealTimers());

/** A scheduler on a hand-cranked frame loop whose draws take `cost` milliseconds. */
function crankedScheduler(cost: number) {
  let next: ((now: number) => void) | null = null;
  let clock = 0;
  const host: FrameHost = { request: (tick) => { next = tick; return 1; }, cancel: () => { next = null; }, hidden: () => false, clock: () => clock };
  const scheduler = new FrameScheduler(host);
  scheduler.add({ draw: () => { clock += cost; }, element: null });
  return { scheduler, run: (count: number) => { for (let at = 0; at < count; at += 1) next?.(at * 16.7); } };
}

describe("dev performance overlay", () => {
  it("is on with ?perf or the stored switch, and off otherwise", () => {
    const storage = (value: string | null) => ({ getItem: () => value });
    expect(perfOverlayWanted({ search: "?perf" }, null)).toBe(true);
    expect(perfOverlayWanted({ search: "" }, storage("1"))).toBe(true);
    expect(perfOverlayWanted({ search: "?gallery" }, storage(null))).toBe(false);
  });

  it("shows the frame loop's work against the 4 ms budget in words, and says when it is over", () => {
    vi.useFakeTimers();
    const calm = crankedScheduler(1.5);
    calm.run(60);
    const { unmount } = render(<PerfOverlay scheduler={calm.scheduler} />);
    act(() => vi.advanceTimersByTime(500));
    const overlay = screen.getByRole("complementary", { name: "Performance" });
    expect(overlay).toHaveTextContent("Within 4 ms");
    expect(overlay).toHaveTextContent("60 fps");
    expect(overlay).toHaveAttribute("data-work-p95", "1.50");
    expect(overlay).not.toHaveAttribute("data-over");
    unmount();

    const busy = crankedScheduler(6);
    busy.run(30);
    render(<PerfOverlay scheduler={busy.scheduler} />);
    act(() => vi.advanceTimersByTime(500));
    expect(screen.getByRole("complementary", { name: "Performance" })).toHaveTextContent("Over the 4 ms budget");
  });
});
