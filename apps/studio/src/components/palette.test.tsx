import { act, render, screen } from "@testing-library/react";
import { Activity, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ServicesProvider } from "../services";
import { testServices } from "../testServices";
import { usePalette } from "./palette";

let disposers: (() => void)[] = [];
afterEach(() => {
  disposers.forEach((dispose) => dispose());
  disposers = [];
  vi.restoreAllMocks();
});

/** Computed colours as the browser would give them: whatever `accent` is now, for every token. */
let accent = "rgb(1, 2, 3)";
function computeColours() {
  const real = window.getComputedStyle.bind(window);
  vi.spyOn(window, "getComputedStyle").mockImplementation((element) => {
    const style = real(element);
    return new Proxy(style, { get: (target, key) => (key === "color" ? accent : Reflect.get(target, key)) });
  });
}

function Accent() {
  return <output aria-label="accent">{usePalette().accent}</output>;
}

describe("usePalette", () => {
  it("picks up a theme chosen while its workspace was hidden (Activity keeps state, drops effects)", async () => {
    computeColours();
    const services = testServices();
    disposers.push(services.dispose);
    const shown = (visible: boolean): ReactNode => (
      <ServicesProvider services={services}><Activity mode={visible ? "visible" : "hidden"}><Accent /></Activity></ServicesProvider>
    );
    const { rerender } = render(shown(true));
    expect(screen.getByLabelText("accent", { selector: "output" })).toHaveTextContent("rgb(1, 2, 3)");
    rerender(shown(false));
    accent = "rgb(154, 59, 18)";
    await act(async () => services.theme.select("Hi-Fi"));
    rerender(shown(true));
    await act(async () => new Promise((done) => requestAnimationFrame(() => done(undefined))));
    expect(screen.getByLabelText("accent", { selector: "output" })).toHaveTextContent("rgb(154, 59, 18)");
  });
});
