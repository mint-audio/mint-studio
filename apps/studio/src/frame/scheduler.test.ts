import { describe, expect, it } from "vitest";
import { FrameScheduler, LINGER_MS, type FrameHost } from "./scheduler";

function fakeHost() {
  let next: ((now: number) => void) | null = null;
  let clock = 0;
  let hidden = false;
  let notify: Parameters<NonNullable<FrameHost["observe"]>>[0] = () => undefined;
  const host: FrameHost = {
    request: (tick) => { next = tick; return 1; },
    cancel: () => { next = null; },
    hidden: () => hidden,
    clock: () => clock,
    observe: (callback) => { notify = callback; return { observe: () => undefined, unobserve: () => undefined }; },
  };
  return {
    host,
    frame: (now: number) => { const tick = next; next = null; tick?.(now); },
    pending: () => next !== null,
    hide: (value: boolean) => { hidden = value; },
    visible: (target: Element, visible: boolean) => notify([{ target, visible }]),
    /** Advances the clock the loop times its work with (a draw that takes `ms`). */
    spend: (ms: number) => { clock += ms; },
  };
}

describe("FrameScheduler", () => {
  it("runs every draw from one loop and stops the loop when nothing is registered", () => {
    const fake = fakeHost();
    const scheduler = new FrameScheduler(fake.host);
    const drawn: string[] = [];
    const stopA = scheduler.add({ draw: () => drawn.push("a"), element: null });
    const stopB = scheduler.add({ draw: () => drawn.push("b"), element: null });
    fake.frame(16);
    expect(drawn).toEqual(["a", "b"]);
    stopA();
    stopB();
    expect(fake.pending()).toBe(false);
  });

  it("skips draws of off-screen elements and everything while the page is hidden", () => {
    const fake = fakeHost();
    const scheduler = new FrameScheduler(fake.host);
    const element = document.createElement("canvas");
    document.body.append(element);
    let count = 0;
    scheduler.add({ draw: () => { count += 1; }, element });
    fake.frame(16);
    fake.visible(element, false);
    fake.frame(32);
    expect(count).toBe(1);
    fake.visible(element, true);
    fake.hide(true);
    fake.frame(48);
    expect(count).toBe(1);
    fake.hide(false);
    fake.frame(64);
    expect(count).toBe(2);
    element.remove();
    fake.frame(80);
    expect(count).toBe(2);
  });

  it("times its own work per frame and the gaps between frames, forgetting the gap across an idle loop", () => {
    const fake = fakeHost();
    const scheduler = new FrameScheduler(fake.host);
    expect(scheduler.stats()).toMatchObject({ frames: 0, late: 0, work: { p95: 0 } });
    const costs = [1, 1, 2, 3, 9];
    const stop = scheduler.add({ draw: () => fake.spend(costs.shift() ?? 0), element: null });
    [0, 16, 33, 50, 90].forEach((now) => fake.frame(now));
    const stats = scheduler.stats();
    expect(stats).toMatchObject({ frames: 5, draws: 1, late: 1, work: { p50: 2, max: 9 }, interval: { p50: 17, p95: 40 } });
    stop();
    scheduler.add({ draw: () => undefined, element: null });
    fake.frame(5000);
    expect(scheduler.stats().interval.p95).toBe(40);
  });

  it("stops the loop when nothing moves and nothing woke it, and runs again on a wake or while something moves", () => {
    const fake = fakeHost();
    const scheduler = new FrameScheduler(fake.host);
    let count = 0;
    scheduler.add({ draw: () => { count += 1; }, element: null });
    fake.frame(0);
    fake.frame(LINGER_MS - 1);
    expect(fake.pending()).toBe(true);
    fake.frame(LINGER_MS);
    expect(fake.pending()).toBe(false);
    expect(count).toBe(3);
    scheduler.wake();
    expect(fake.pending()).toBe(true);
    fake.frame(10_000);
    let playing = true;
    scheduler.keepRunningWhile(() => playing);
    fake.frame(10_000 + LINGER_MS * 2);
    expect(fake.pending()).toBe(true);
    playing = false;
    fake.frame(10_000 + LINGER_MS * 3);
    expect(fake.pending()).toBe(false);
  });
});
