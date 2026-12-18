import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { ColourSwatch, ColourSwatchPicker, Kbd, ProgressBar, ProgressRing, Rating, SegmentedControl, splitKeys, Tabs, Toggle, type TrackColour } from "@mint-studio/ui";

describe("SegmentedControl", () => {
  function Quantize() {
    const [value, setValue] = useState("beat");
    return (
      <SegmentedControl label="Quantize" value={value} onChange={setValue} command="grid.quantize"
        options={[{ value: "off", label: "Off" }, { value: "beat", label: "Beat" }, { value: "bar", label: "Bar", disabled: true, disabledReason: "Needs a grid" }, { value: "2bars", label: "2 bars" }]} />
    );
  }

  it("is a radio group with one tab stop whose arrows select and skip disabled options", async () => {
    const user = userEvent.setup();
    render(<Quantize />);
    const group = screen.getByRole("radiogroup", { name: "Quantize" });
    expect(group).toBeInTheDocument();
    const beat = screen.getByRole("radio", { name: "Beat" });
    expect(beat).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: "Off" })).toHaveAttribute("tabindex", "-1");
    beat.focus();
    await user.keyboard("{ArrowRight}");
    const twoBars = screen.getByRole("radio", { name: "2 bars" });
    expect(twoBars).toHaveAttribute("aria-checked", "true");
    expect(twoBars).toHaveFocus();
    await user.keyboard("{Home}");
    expect(screen.getByRole("radio", { name: "Off" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: "Bar" })).toBeDisabled();
    expect(screen.getByRole("radio", { name: "Bar" })).toHaveAttribute("data-hint-disabled", "Needs a grid");
    expect(twoBars).toHaveAttribute("data-command", "grid.quantize");
  });

  it("keeps a tab stop with nothing chosen, names icon-only segments and disables as a whole", () => {
    const onChange = vi.fn();
    const { rerender } = render(<SegmentedControl label="Deck" size="compact" value={null} onChange={onChange}
      options={[{ value: 1, label: "A", ariaLabel: "Deck A, is empty" }, { value: 2, label: "B" }]} />);
    const group = screen.getByRole("radiogroup", { name: "Deck" });
    expect(group).toHaveAttribute("data-size", "compact");
    expect(screen.getByRole("radio", { name: "Deck A, is empty" })).toHaveAttribute("tabindex", "0");
    expect(screen.getByRole("radio", { name: "B" })).toHaveAttribute("tabindex", "-1");
    expect(screen.queryAllByRole("radio", { checked: true })).toHaveLength(0);
    fireEvent.click(screen.getByRole("radio", { name: "B" }));
    expect(onChange).toHaveBeenCalledWith(2);
    rerender(<SegmentedControl label="Deck" size="booth" disabled value={2} onChange={onChange}
      options={[{ value: 1, label: "A" }, { value: 2, label: "B" }]} />);
    expect(group).toHaveAttribute("aria-disabled", "true");
    for (const radio of screen.getAllByRole("radio")) expect(radio).toBeDisabled();
  });
});

describe("Toggle", () => {
  it("is a switch that says On or Off, or a latching button", async () => {
    const user = userEvent.setup();
    const changes: boolean[] = [];
    const { rerender } = render(<Toggle label="Auto-gain" checked={false} onChange={(next) => changes.push(next)} />);
    const toggle = screen.getByRole("switch", { name: /Auto-gain/ });
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(toggle).toHaveTextContent("Off");
    await user.click(toggle);
    expect(changes).toEqual([true]);
    rerender(<Toggle variant="button" label="Keylock" checked onChange={(next) => changes.push(next)} />);
    const button = screen.getByRole("button", { name: "Keylock" });
    expect(button).toHaveAttribute("aria-pressed", "true");
    await user.click(button);
    expect(changes).toEqual([true, false]);
  });
});

describe("Tabs", () => {
  function Export() {
    const [tab, setTab] = useState<"club" | "xml" | "reports">("club");
    return (
      <Tabs label="Export" value={tab} onChange={setTab} tabs={[{ id: "club", label: "Club" }, { id: "xml", label: "rekordbox XML", disabled: true }, { id: "reports", label: "Reports", badge: "3" }]}>
        {(id) => <p>Panel {id}</p>}
      </Tabs>
    );
  }

  it("moves and selects with the arrows, skipping disabled tabs, and labels its panel", async () => {
    const user = userEvent.setup();
    render(<Export />);
    expect(screen.getByRole("tabpanel", { name: "Club" })).toHaveTextContent("Panel club");
    screen.getByRole("tab", { name: "Club" }).focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: /Reports/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: /Reports/ })).toHaveFocus();
    expect(screen.getByRole("tabpanel")).toHaveTextContent("Panel reports");
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Club" })).toHaveAttribute("aria-selected", "true");
  });
});

describe("Rating", () => {
  function Rated() {
    const [value, setValue] = useState(2);
    return <Rating value={value} onChange={setValue} label="Rating of Night Drive" />;
  }

  it("sets by click, clears by clicking the same star, and takes keys", async () => {
    const user = userEvent.setup();
    render(<Rated />);
    const group = screen.getByRole("radiogroup", { name: "Rating of Night Drive" });
    expect(screen.getByRole("radio", { name: "2 stars" })).toHaveAttribute("aria-checked", "true");
    await user.click(screen.getByRole("radio", { name: "4 stars" }));
    expect(screen.getByRole("radio", { name: "4 stars" })).toHaveAttribute("aria-checked", "true");
    await user.click(screen.getByRole("radio", { name: "4 stars" }));
    expect(group.querySelector("[aria-checked=true]")).toBeNull();
    screen.getByRole("radio", { name: "1 star" }).focus();
    await user.keyboard("5");
    expect(screen.getByRole("radio", { name: "5 stars" })).toHaveAttribute("aria-checked", "true");
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole("radio", { name: "4 stars" })).toHaveAttribute("aria-checked", "true");
    await user.keyboard("{Home}");
    expect(group.querySelector("[aria-checked=true]")).toBeNull();
  });

  it("reads as an image when read-only", () => {
    render(<Rating value={3} label="Rating" />);
    expect(screen.getByRole("img", { name: "Rating: 3 stars of 5" })).toBeInTheDocument();
  });
});

describe("ColourSwatchPicker", () => {
  function Picker() {
    const [colour, setColour] = useState<TrackColour | null>(null);
    return <><ColourSwatchPicker value={colour} onChange={setColour} /><output>{colour ?? "none"}</output></>;
  }

  it("names every colour, starts at No colour and moves with the arrows", async () => {
    const user = userEvent.setup();
    render(<Picker />);
    expect(screen.getAllByRole("radio")).toHaveLength(9);
    const none = screen.getByRole("radio", { name: "No colour" });
    expect(none).toHaveAttribute("aria-checked", "true");
    none.focus();
    await user.keyboard("{ArrowRight}{ArrowRight}");
    expect(screen.getByRole("radio", { name: "Red" })).toHaveAttribute("aria-checked", "true");
    await user.click(screen.getByRole("radio", { name: "Purple" }));
    expect(screen.getByText("purple")).toBeInTheDocument();
  });

  it("draws a swatch with its name, or names it for assistive tech when compact", () => {
    render(<><ColourSwatch colour="aqua" /><ColourSwatch colour={null} showName={false} /></>);
    expect(screen.getByText("Aqua")).toBeInTheDocument();
    expect(screen.getByRole("img", { name: "No colour" })).toBeInTheDocument();
  });
});

describe("Kbd, progress and empty states", () => {
  it("splits shortcuts into caps and speaks them once", () => {
    expect(splitKeys("Ctrl+Shift+K")).toEqual(["Ctrl", "Shift", "K"]);
    expect(splitKeys("Ctrl++")).toEqual(["Ctrl", "+"]);
    render(<Kbd keys="Ctrl+K" />);
    expect(screen.getByLabelText("Ctrl+K")).toBeInTheDocument();
  });

  it("reports determinate and indeterminate progress", () => {
    render(<><ProgressBar label="Splitting stems" value={0.42} /><ProgressBar label="Scanning" value={null} /><ProgressRing label="Download" value={0.9} valueText="72 of 80 MB" /></>);
    expect(screen.getByRole("progressbar", { name: "Splitting stems" })).toHaveAttribute("aria-valuenow", "42");
    const scanning = screen.getByRole("progressbar", { name: "Scanning" });
    expect(scanning).not.toHaveAttribute("aria-valuenow");
    expect(scanning).toHaveAttribute("aria-valuetext", "In progress");
    expect(screen.getByRole("progressbar", { name: "Download" })).toHaveAttribute("aria-valuetext", "72 of 80 MB");
  });
});

describe("keyboard on the radio groups", () => {
  it("does not select on Tab", () => {
    render(<SegmentedControl label="Decks" value={2} onChange={() => { throw new Error("changed"); }} options={[{ value: 2, label: "2" }, { value: 4, label: "4" }]} />);
    fireEvent.keyDown(screen.getByRole("radio", { name: "2" }), { key: "Tab" });
    expect(screen.getByRole("radio", { name: "2" })).toHaveAttribute("aria-checked", "true");
  });
});
