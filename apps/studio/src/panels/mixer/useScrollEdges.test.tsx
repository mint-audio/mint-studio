import { fireEvent, render } from "@testing-library/react";
import { useRef } from "react";
import { describe, expect, it } from "vitest";
import { useScrollEdges } from "./useScrollEdges";

function Probe({ content }: { content: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useScrollEdges(ref, content);
  return (
    <div data-testid="cell">
      <div ref={ref} data-testid="page">{content}</div>
    </div>
  );
}

function size(element: HTMLElement, sizes: { scrollHeight: number; clientHeight: number }) {
  Object.defineProperty(element, "scrollHeight", { configurable: true, value: sizes.scrollHeight });
  Object.defineProperty(element, "clientHeight", { configurable: true, value: sizes.clientHeight });
}

describe("useScrollEdges", () => {
  it("marks rows waiting below, then above, as the page scrolls; a page that fits marks neither", () => {
    const view = render(<Probe content="eq" />);
    const cell = view.getByTestId("cell");
    const page = view.getByTestId("page");
    expect(cell).toHaveAttribute("data-below", "false");

    size(page, { scrollHeight: 188, clientHeight: 152 });
    fireEvent.scroll(page);
    expect(cell).toHaveAttribute("data-above", "false");
    expect(cell).toHaveAttribute("data-below", "true");

    page.scrollTop = 36;
    fireEvent.scroll(page);
    expect(cell).toHaveAttribute("data-above", "true");
    expect(cell).toHaveAttribute("data-below", "false");

    size(page, { scrollHeight: 140, clientHeight: 152 });
    page.scrollTop = 0;
    view.rerender(<Probe content="gain" />);
    expect(cell).toHaveAttribute("data-above", "false");
    expect(cell).toHaveAttribute("data-below", "false");
  });
});
