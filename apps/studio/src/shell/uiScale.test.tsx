import { render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { AppWindow } from "./appWindow";
import { autoScale, scaleFactor, useUiScale, type UiScale } from "./uiScale";

/** A window whose CSS size shrinks with the zoom, as a webview's does. */
function zoomingWindow(width: number, height: number) {
  const target = new EventTarget() as Window & EventTarget;
  let factor = 1;
  Object.defineProperties(target, { innerWidth: { get: () => width / factor }, innerHeight: { get: () => height / factor } });
  const zoom = vi.fn(async (next: number) => {
    factor = next;
    target.dispatchEvent(new Event("resize"));
  });
  const appWindow: AppWindow = { quit: async () => undefined, onCloseRequested: () => () => undefined, zoom };
  return { target, appWindow, zoom, resize: (w: number, h: number) => { width = w; height = h; target.dispatchEvent(new Event("resize")); } };
}

function Probe({ appWindow, setting, target, onError }: { appWindow: AppWindow; setting: UiScale; target: Window; onError: (message: string) => void }) {
  useUiScale(appWindow, setting, onError, target);
  return null;
}

describe("interface size", () => {
  it("steps up automatically on 2560 × 1440 and 5K windows only", () => {
    expect(autoScale(1920, 1080)).toBe(1);
    expect(autoScale(2560, 1080)).toBe(1);
    expect(autoScale(2560, 1440)).toBe(1.25);
    expect(autoScale(5120, 2880)).toBe(1.5);
    expect(scaleFactor(100, 2560, 1440)).toBe(1);
    expect(scaleFactor(150, 1920, 1080)).toBe(1.5);
  });

  it("zooms once for the window's size at 100 %, follows resizes and the setting, and never feeds its own zoom back", async () => {
    const window = zoomingWindow(2560, 1440);
    const onError = vi.fn();
    const view = render(<Probe appWindow={window.appWindow} setting="auto" target={window.target} onError={onError} />);
    expect(window.zoom).toHaveBeenCalledTimes(1);
    expect(window.zoom).toHaveBeenLastCalledWith(1.25);
    await Promise.resolve();
    expect(window.zoom).toHaveBeenCalledTimes(1);
    window.resize(1920, 1080);
    expect(window.zoom).toHaveBeenLastCalledWith(1);
    view.rerender(<Probe appWindow={window.appWindow} setting={150} target={window.target} onError={onError} />);
    expect(window.zoom).toHaveBeenLastCalledWith(1.5);
    expect(onError).not.toHaveBeenCalled();
  });

  it("says so when the window refuses the zoom", async () => {
    const window = zoomingWindow(2560, 1440);
    window.zoom.mockRejectedValueOnce(new Error("not allowed"));
    const onError = vi.fn();
    render(<Probe appWindow={window.appWindow} setting="auto" target={window.target} onError={onError} />);
    await vi.waitFor(() => expect(onError).toHaveBeenCalledWith("The interface could not be set to 125 %: not allowed"));
  });

  it("leaves a page that cannot zoom itself alone", () => {
    const window = zoomingWindow(2560, 1440);
    render(<Probe appWindow={{ ...window.appWindow, zoom: null }} setting="auto" target={window.target} onError={vi.fn()} />);
    expect(window.zoom).not.toHaveBeenCalled();
  });
});
