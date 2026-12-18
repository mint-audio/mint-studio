import { describe, expect, it } from "vitest";
import { FrameScheduler, type FrameHost } from "./scheduler";

function fakeHost() {
  let next: ((now: number) => void) | null = null;
  let hidden = false;
  let notify: Parameters<NonNullable<FrameHost["observe"]>>[0] = () => undefined;
  const host: FrameHost = {
    request: (tick) => { next = tick; return 1; },
    cancel: () => { next = null; },
    hidden: () => hidden,
    observe: (callback) => { notify = callback; return { observe: () => undefined, unobserve: () => undefined }; },
  };
  return {
    host,
    frame: (now: number) => { const tick = next; next = null; tick?.(now); },
    pending: () => next !== null,
    hide: (value: boolean) => { hidden = value; },
    visible: (target: Element, visible: boolean) => notify([{ target, visible }]),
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
});
