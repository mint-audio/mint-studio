import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { Pad, TagChip, TagInput, TOAST_MS, ToastQueue, Toasts, nextTagMode, padDescription, type TagFilterMode, type TagOption } from "@mint-studio/ui";

describe("TagChip", () => {
  it("cycles a filter chip off → any → all → none and speaks the mode", async () => {
    const user = userEvent.setup();
    function Chip() {
      const [mode, setMode] = useState<TagFilterMode>("off");
      return <TagChip label="Dark" category="Mood" mode={mode} onModeChange={setMode} />;
    }
    render(<Chip />);
    const chip = screen.getByRole("button", { name: "Mood: Dark, filter: not filtering" });
    await user.click(chip);
    expect(chip).toHaveAccessibleName("Mood: Dark, filter: any of");
    expect(chip).toHaveTextContent("Any");
    await user.click(chip);
    expect(chip).toHaveAccessibleName("Mood: Dark, filter: all of");
    await user.click(chip);
    expect(chip).toHaveAccessibleName("Mood: Dark, filter: none of");
    expect(chip).toHaveTextContent("Not");
    expect(nextTagMode("none")).toBe("off");
  });
});

describe("TagInput", () => {
  const OPTIONS: TagOption[] = [{ id: "a", label: "Acid" }, { id: "d", label: "Dark", category: "Mood" }, { id: "r", label: "Dreamy", category: "Mood" }];
  function Field() {
    const [tags, setTags] = useState<readonly TagOption[]>([OPTIONS[0]!]);
    return (
      <TagInput label="Tags" value={tags} options={OPTIONS} onAdd={(tag) => setTags((now) => [...now, tag])}
        onRemove={(tag) => setTags((now) => now.filter((one) => one.id !== tag.id))} onCreate={(label) => setTags((now) => [...now, { id: label, label }])} />
    );
  }

  it("suggests, adds with Enter, creates new tags and removes the last with Backspace", async () => {
    const user = userEvent.setup();
    render(<Field />);
    const field = screen.getByRole("combobox", { name: "Tags" });
    await user.click(field);
    await user.keyboard("dr");
    const list = screen.getByRole("listbox", { name: "Tags suggestions" });
    expect(list).toBeInTheDocument();
    expect(screen.getByRole("option", { name: /Dreamy/ })).toHaveAttribute("aria-selected", "true");
    expect(field).toHaveAttribute("aria-activedescendant", screen.getByRole("option", { name: /Dreamy/ }).id);
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "Remove Dreamy" })).toBeInTheDocument();
    await user.keyboard("Peak{ArrowDown}{Enter}");
    expect(screen.getByRole("button", { name: "Remove Peak" })).toBeInTheDocument();
    await user.keyboard("{Backspace}");
    expect(screen.queryByRole("button", { name: "Remove Peak" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Remove Acid" }));
    expect(screen.getByRole("list", { name: "Tags: Dreamy" })).toBeInTheDocument();
  });
});

describe("Pad", () => {
  it("names its state, launch mode and clip, and draws empty with a plus", () => {
    render(<><Pad state="playing" label="Vocal chop" mode="loop" progress={0.5} /><Pad state="empty" /><Pad state="pending" pendingLabel="Capturing" /></>);
    const playing = screen.getByRole("button", { name: "Vocal chop, loop, playing" });
    expect(playing.style.getPropertyValue("--pad-progress")).toBe("0.5");
    expect(screen.getByRole("button", { name: "empty" })).toHaveAttribute("data-state", "empty");
    expect(screen.getByRole("button", { name: "capturing" })).toHaveAttribute("aria-busy", "true");
    expect(padDescription("queued", "Kick", "gate")).toBe("Kick, gate, queued");
  });

  it("blinks with the phase while queued: lit in the first half of the beat", () => {
    const { rerender } = render(<Pad state="queued" label="Kick" phase={2.25} />);
    expect(screen.getByRole("button")).toHaveAttribute("data-blink", "on");
    rerender(<Pad state="queued" label="Kick" phase={2.75} />);
    expect(screen.getByRole("button")).toHaveAttribute("data-blink", "off");
    rerender(<Pad state="queued" label="Kick" />);
    expect(screen.getByRole("button")).toHaveAttribute("data-blink", "auto");
    rerender(<Pad state="loaded" label="Kick" phase={0.1} />);
    expect(screen.getByRole("button")).not.toHaveAttribute("data-blink");
  });

  it("presses on key down and releases on key up, ignoring repeats, so gate pads work from the keyboard", () => {
    const log: string[] = [];
    render(<Pad state="loaded" label="Riser" mode="gate" onPress={() => log.push("press")} onRelease={() => log.push("release")} />);
    const pad = screen.getByRole("button", { name: "Riser, gate, loaded" });
    fireEvent.keyDown(pad, { key: " ", code: "Space" });
    fireEvent.keyDown(pad, { key: " ", code: "Space", repeat: true });
    fireEvent.keyUp(pad, { key: " ", code: "Space" });
    fireEvent.pointerDown(pad, { button: 0 });
    fireEvent.pointerUp(pad, { button: 0 });
    expect(log).toEqual(["press", "release", "press", "release"]);
  });

  it("can be a grid cell with a roving tab stop", () => {
    render(<div role="grid"><div role="row"><Pad state="loaded" label="Bass" role="gridcell" tabIndex={-1} aria-label="Row 1, column 1, Bass, loaded" /></div></div>);
    expect(screen.getByRole("gridcell", { name: "Row 1, column 1, Bass, loaded" })).toHaveAttribute("tabindex", "-1");
  });
});

describe("Toasts", () => {
  it("shows three at once, times out notices, keeps failures until dismissed, and runs actions", async () => {
    vi.useFakeTimers();
    try {
      const queue = new ToastQueue();
      const retried: string[] = [];
      render(<Toasts queue={queue} />);
      act(() => {
        queue.push({ tone: "failed", title: "Stems", detail: "cuda_unavailable", action: { label: "Retry", run: () => retried.push("stems") } });
        queue.push({ tone: "info", title: "Analysis queued" });
        queue.push({ tone: "success", title: "Exported" });
        queue.push({ tone: "info", title: "Fourth" });
      });
      expect(screen.getByRole("region", { name: "Notifications" })).toBeInTheDocument();
      expect(screen.getByRole("alert")).toHaveTextContent("Stems failed");
      expect(screen.getAllByRole("status")).toHaveLength(2);
      expect(screen.getByText("1 more waiting")).toBeInTheDocument();
      act(() => { vi.advanceTimersByTime(TOAST_MS); });
      expect(screen.queryByText("Analysis queued")).toBeNull();
      expect(screen.getByText("Fourth")).toBeInTheDocument();
      act(() => { vi.advanceTimersByTime(TOAST_MS * 3); });
      expect(screen.getByRole("alert")).toHaveTextContent("Stems failed");
      fireEvent.click(screen.getByRole("button", { name: "Retry" }));
      expect(retried).toEqual(["stems"]);
      expect(screen.queryByRole("alert")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("pauses while the pointer is over the toasts", () => {
    vi.useFakeTimers();
    try {
      const queue = new ToastQueue();
      render(<Toasts queue={queue} />);
      act(() => { queue.push({ tone: "info", title: "Read me" }); });
      fireEvent.pointerEnter(screen.getByRole("region", { name: "Notifications" }));
      act(() => { vi.advanceTimersByTime(TOAST_MS * 2); });
      expect(screen.getByText("Read me")).toBeInTheDocument();
      fireEvent.pointerLeave(screen.getByRole("region", { name: "Notifications" }));
      fireEvent.click(screen.getByRole("button", { name: "Dismiss: Read me" }));
      expect(screen.queryByText("Read me")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});
