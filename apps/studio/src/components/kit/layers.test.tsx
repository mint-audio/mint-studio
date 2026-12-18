import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRef, useState } from "react";
import { ContextMenu, Dialog, HOLD_MS, MenuButton, Popover, Tooltip, TOOLTIP_DELAY_MS, Truncate, type MenuEntry } from "@mint-studio/ui";

function items(log: string[]): MenuEntry[] {
  return [
    { kind: "heading", id: "h", label: "Deck A" },
    { id: "play", label: "Play", shortcut: "X", command: "deck.play_pause", onSelect: () => log.push("play") },
    { id: "sync", label: "Sync", disabled: true, disabledReason: "Load a track first", onSelect: () => log.push("sync") },
    { kind: "separator", id: "s" },
    { id: "send", label: "Send to", items: [{ id: "crate", label: "Warm-up", onSelect: () => log.push("crate") }] },
    { id: "eject", label: "Eject", hold: true, danger: true, onSelect: () => log.push("eject") },
  ];
}

describe("MenuButton", () => {
  it("opens on ↓, moves past disabled items with their reason, and runs a choice", async () => {
    const user = userEvent.setup();
    const log: string[] = [];
    render(<MenuButton label="Deck A actions" items={items(log)}>Deck A</MenuButton>);
    const button = screen.getByRole("button", { name: "Deck A actions" });
    button.focus();
    await user.keyboard("{ArrowDown}");
    const menu = screen.getByRole("menu", { name: "Deck A actions" });
    expect(menu).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: /Play/ })).toHaveFocus();
    expect(screen.getByRole("menuitem", { name: /Play/ })).toHaveAttribute("data-command", "deck.play_pause");
    expect(screen.getByLabelText("X")).toBeInTheDocument();
    await user.keyboard("{ArrowDown}");
    const sync = screen.getByRole("menuitem", { name: /Sync/ });
    expect(sync).toHaveFocus();
    expect(sync).toHaveAttribute("aria-disabled", "true");
    expect(sync).toHaveAccessibleDescription("Load a track first");
    await user.keyboard("{Enter}");
    expect(log).toEqual([]);
    await user.keyboard("{ArrowUp}{Enter}");
    expect(log).toEqual(["play"]);
    expect(screen.queryByRole("menu")).toBeNull();
    expect(button).toHaveFocus();
  });

  it("opens a submenu with → and closes it with ←", async () => {
    const user = userEvent.setup();
    const log: string[] = [];
    render(<MenuButton label="Deck A actions" items={items(log)}>Deck A</MenuButton>);
    await user.click(screen.getByRole("button", { name: "Deck A actions" }));
    await user.keyboard("s");
    expect(screen.getByRole("menuitem", { name: /Sync/ })).toHaveFocus();
    await user.keyboard("{ArrowDown}{ArrowRight}");
    expect(screen.getByRole("menu", { name: "Send to" })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Warm-up" })).toHaveFocus();
    await user.keyboard("{ArrowLeft}");
    expect(screen.queryByRole("menu", { name: "Send to" })).toBeNull();
    expect(screen.getByRole("menuitem", { name: /Send to/ })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("focuses its first item once the menu is placed, as a browser ignores focus on a layer still hidden", async () => {
    const focus = HTMLElement.prototype.focus;
    const spy = vi.spyOn(HTMLElement.prototype, "focus").mockImplementation(function (this: HTMLElement, options?: FocusOptions) {
      if (this.closest<HTMLElement>(".studio-popover")?.style.visibility === "hidden") return;
      focus.call(this, options);
    });
    try {
      const user = userEvent.setup();
      render(<MenuButton label="Mixer page" placement="top-start" items={items([])}>EQ</MenuButton>);
      screen.getByRole("button", { name: "Mixer page" }).focus();
      await user.keyboard("{Enter}");
      expect(screen.getByRole("menuitem", { name: /Play/ })).toHaveFocus();
      await user.keyboard("{End}");
      expect(screen.getByRole("menuitem", { name: /Eject/ })).toHaveFocus();
    } finally {
      spy.mockRestore();
    }
  });

  it("reports exclusive choices as radio items and toggles as checkbox items", async () => {
    const user = userEvent.setup();
    const pages: MenuEntry[] = [
      { id: "eq", label: "EQ", radio: true, checked: true },
      { id: "trim", label: "Trim", radio: true, checked: false },
      { kind: "separator", id: "s" },
      { id: "meters", label: "Meters", checked: false },
    ];
    render(<MenuButton label="Mixer page" items={pages}>EQ</MenuButton>);
    await user.click(screen.getByRole("button", { name: "Mixer page" }));
    expect(screen.getByRole("menuitemradio", { name: "EQ" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("menuitemradio", { name: "Trim" })).toHaveAttribute("aria-checked", "false");
    expect(screen.getByRole("menuitemcheckbox", { name: "Meters" })).toHaveAttribute("aria-checked", "false");
  });

  it("closes on Tab and moves on to what follows its button", async () => {
    const user = userEvent.setup();
    render(<><MenuButton label="Deck A actions" items={items([])}>Deck A</MenuButton><button type="button">Crossfader</button></>);
    screen.getByRole("button", { name: "Deck A actions" }).focus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("menuitem", { name: /Play/ })).toHaveFocus();
    await user.tab();
    expect(screen.queryByRole("menu")).toBeNull();
    expect(screen.getByRole("button", { name: "Crossfader" })).toHaveFocus();
  });

  it("runs a hold item only after the hold", () => {
    vi.useFakeTimers();
    try {
      const log: string[] = [];
      render(<MenuButton label="Deck A actions" items={items(log)}>Deck A</MenuButton>);
      fireEvent.click(screen.getByRole("button", { name: "Deck A actions" }));
      const eject = screen.getByRole("menuitem", { name: /Eject/ });
      expect(eject).toHaveAccessibleDescription("Hold to confirm");
      fireEvent.keyDown(eject, { key: "Enter", code: "Enter" });
      act(() => { vi.advanceTimersByTime(HOLD_MS / 2); });
      fireEvent.keyUp(eject, { key: "Enter", code: "Enter" });
      expect(log).toEqual([]);
      fireEvent.keyDown(eject, { key: "Enter", code: "Enter" });
      act(() => { vi.advanceTimersByTime(HOLD_MS); });
      expect(log).toEqual(["eject"]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("ContextMenu", () => {
  it("opens from the keyboard with Shift+F10 and returns focus on Escape", async () => {
    const user = userEvent.setup();
    const log: string[] = [];
    render(<ContextMenu label="Track actions" items={items(log)}><div tabIndex={0}>Night Drive</div></ContextMenu>);
    const row = screen.getByText("Night Drive");
    row.focus();
    await user.keyboard("{Shift>}{F10}{/Shift}");
    expect(screen.getByRole("menu", { name: "Track actions" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(row).toHaveFocus();
    fireEvent.contextMenu(row, { clientX: 40, clientY: 40 });
    expect(screen.getByRole("menu", { name: "Track actions" })).toBeInTheDocument();
  });
});

describe("Popover", () => {
  function Picker() {
    const [open, setOpen] = useState(false);
    const anchor = useRef<HTMLButtonElement>(null);
    return (
      <>
        <button ref={anchor} type="button" onClick={() => setOpen(true)}>Colour</button>
        <button type="button">Elsewhere</button>
        <Popover open={open} anchor={anchor.current} onClose={() => setOpen(false)} label="Track colour"><button type="button">Red</button></Popover>
      </>
    );
  }

  it("focuses its first control, closes on Escape back to the anchor, and on a press outside", async () => {
    const user = userEvent.setup();
    render(<Picker />);
    await user.click(screen.getByRole("button", { name: "Colour" }));
    expect(screen.getByRole("dialog", { name: "Track colour" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Red" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Colour" })).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Colour" }));
    await user.click(screen.getByRole("button", { name: "Elsewhere" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("closes when Tab leaves either end: forward to what follows the anchor, back to the anchor", async () => {
    const user = userEvent.setup();
    render(<Picker />);
    await user.click(screen.getByRole("button", { name: "Colour" }));
    expect(screen.getByRole("button", { name: "Red" })).toHaveFocus();
    await user.tab();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Elsewhere" })).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Colour" }));
    await user.tab({ shift: true });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Colour" })).toHaveFocus();
  });

  it("closes when focus moves elsewhere without a press, or is lost to the page", async () => {
    const user = userEvent.setup();
    render(<Picker />);
    await user.click(screen.getByRole("button", { name: "Colour" }));
    act(() => screen.getByRole("button", { name: "Elsewhere" }).focus());
    expect(screen.queryByRole("dialog")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Colour" }));
    act(() => screen.getByRole("button", { name: "Red" }).blur());
    await act(async () => { await new Promise((done) => setTimeout(done, 0)); });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Colour" })).toHaveFocus();
  });
});

describe("Tooltip", () => {
  it("gives the trigger its hint and shows on keyboard focus, described by the tooltip", async () => {
    const user = userEvent.setup();
    render(<><button type="button">Before</button><Tooltip text="Tap the master tempo"><button type="button" aria-label="Tap" /></Tooltip></>);
    const tap = screen.getByRole("button", { name: "Tap" });
    expect(tap).toHaveAttribute("data-hint", "Tap the master tempo");
    screen.getByRole("button", { name: "Before" }).focus();
    await user.tab();
    expect(screen.getByRole("tooltip")).toHaveTextContent("Tap the master tempo");
    expect(tap).toHaveAccessibleDescription("Tap the master tempo");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("waits for the pointer to rest", () => {
    vi.useFakeTimers();
    try {
      render(<Tooltip text="Lock the layout"><button type="button">Lock</button></Tooltip>);
      fireEvent.pointerEnter(screen.getByRole("button", { name: "Lock" }));
      expect(screen.queryByRole("tooltip")).toBeNull();
      act(() => { vi.advanceTimersByTime(TOOLTIP_DELAY_MS); });
      expect(screen.getByRole("tooltip")).toHaveTextContent("Lock the layout");
      fireEvent.pointerLeave(screen.getByRole("button", { name: "Lock" }));
      expect(screen.queryByRole("tooltip")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("Truncate keeps the full text in the hint", () => {
    render(<Truncate text="Endless Corridors of Light (Extended Mix)" />);
    expect(screen.getByText("Endless Corridors of Light (Extended Mix)")).toHaveAttribute("data-hint", "Endless Corridors of Light (Extended Mix)");
  });
});

describe("Dialog", () => {
  function Settings() {
    const [open, setOpen] = useState(false);
    return (
      <>
        <button type="button" onClick={() => setOpen(true)}>Open settings</button>
        <Dialog open={open} onClose={() => setOpen(false)} title="Settings" description="Audio and stems"
          footer={<button type="button" onClick={() => setOpen(false)}>Done</button>}>
          <label>Name <input /></label>
        </Dialog>
      </>
    );
  }

  it("is modal: the rest is inert, Tab cycles inside, Escape closes and focus returns", async () => {
    const user = userEvent.setup();
    const { container } = render(<Settings />);
    await user.click(screen.getByRole("button", { name: "Open settings" }));
    const dialog = screen.getByRole("dialog", { name: "Settings" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveAccessibleDescription("Audio and stems");
    expect(container).toHaveAttribute("inert");
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Done" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Close Settings" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(container).not.toHaveAttribute("inert");
    expect(screen.getByRole("button", { name: "Open settings" })).toHaveFocus();
  });
});
