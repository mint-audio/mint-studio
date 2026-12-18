import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { lazySheet } from "./lazySheet";

const Content = () => <p>Sheet content</p>;

describe("lazy sheets", () => {
  it("shows a skeleton while the code loads, then the sheet, and opens at once the next time", async () => {
    let resolve: (component: typeof Content) => void = () => undefined;
    let loads = 0;
    const Sheet = lazySheet("Settings", () => { loads += 1; return new Promise((done) => { resolve = done; }); });
    const first = render(<Sheet />);
    expect(screen.getByRole("status", { name: "Opening Settings" })).toBeInTheDocument();
    resolve(Content);
    expect(await screen.findByText("Sheet content")).toBeInTheDocument();
    first.unmount();
    render(<Sheet />);
    expect(screen.getByText("Sheet content")).toBeInTheDocument();
    expect(screen.queryByRole("status", { name: "Opening Settings" })).toBeNull();
    expect(loads).toBe(1);
  });

  it("names a failed load and loads again on Try again", async () => {
    let fail = true;
    const Sheet = lazySheet("Export", async () => {
      if (fail) throw new Error("The chunk is missing.");
      return Content;
    });
    render(<Sheet />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Export could not open");
    expect(alert).toHaveTextContent("The chunk is missing.");
    fail = false;
    await userEvent.setup().click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Sheet content")).toBeInTheDocument();
  });
});
