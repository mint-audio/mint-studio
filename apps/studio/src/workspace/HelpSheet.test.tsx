import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { KEY_BINDINGS } from "../commands/keymap";
import { defaultId, effectiveBindings } from "../panels/settings/keys";
import { HELP_TRIGGER, HelpSheet } from "./HelpSheet";
import { helpRows } from "./helpRows";

function Host({ workspace = "studio" as const }: { workspace?: "studio" | "booth" }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" {...{ [HELP_TRIGGER]: "" }} onClick={() => setOpen((was) => !was)}>Keyboard shortcuts</button>
      <button type="button">Elsewhere</button>
      {open ? <HelpSheet workspace={workspace} onClose={() => setOpen(false)} /> : null}
    </>
  );
}

describe("help rows", () => {
  it("folds a run of keys that counts one param up into one line", () => {
    const rows = helpRows(KEY_BINDINGS.filter((binding) => binding.spec.id === "deck.hotcue" || binding.spec.id === "track.rate"), false);
    expect(rows.map((row) => [row.keys, row.label])).toEqual([
      ["1–4", "Hot cue (sets it when empty) · Deck A · 1–4"],
      ["7–0", "Hot cue (sets it when empty) · Deck B · 1–4"],
      ["Shift 1–4", "Hot cue (sets it when empty) · Deck C · 1–4"],
      ["Shift 7–0", "Hot cue (sets it when empty) · Deck D · 1–4"],
      ["Ctrl 0–5", "Rate · clear, 1–5 ★"],
    ]);
  });

  it("keeps keys that do different things on their own lines", () => {
    const rows = helpRows(KEY_BINDINGS.filter((binding) => binding.spec.id === "deck.beat_jump"), false);
    expect(rows).toHaveLength(8);
    expect(rows[0]).toMatchObject({ keys: "A", label: "Beat jump · Deck A · −4 beats" });
    expect(rows[4]).toMatchObject({ keys: "Shift A", label: "Beat jump · Deck C · −4 beats" });
  });
});

describe("HelpSheet", () => {
  it("lists the keys in use: a profile's changed key, not the registry's", () => {
    const bindings = effectiveBindings({ [defaultId(KEY_BINDINGS.find((binding) => binding.spec.id === "deck.beat_jump")!.spec, 0)]: { code: "KeyY", key: "Y", mods: [] } });
    render(<HelpSheet workspace="studio" bindings={bindings} onClose={() => undefined} />);
    const list = screen.getByRole("region", { name: "Shortcut list" });
    expect(within(list).getByText("Y").closest(".keymap-row")).toHaveTextContent("Beat jump · Deck A · −4 beats");
    expect(within(list).queryByText("A", { selector: "kbd" })).toBeNull();
  });

  it("is a popover, not a modal: nothing behind it is blocked, and its key list takes focus to scroll", async () => {
    render(<Host />);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Keyboard shortcuts" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    const list = screen.getByRole("region", { name: "Shortcut list" });
    expect(list).toHaveFocus();
    expect(within(list).getByText("Hot cue (sets it when empty) · Deck A · 1–4")).toBeInTheDocument();
    expect(within(list).getByRole("heading", { name: "Decks" })).toBeInTheDocument();
  });

  it("closes on a click outside and returns focus to its trigger on Escape", async () => {
    render(<Host />);
    const user = userEvent.setup();
    const trigger = screen.getByRole("button", { name: "Keyboard shortcuts" });
    await user.click(trigger);
    await user.click(screen.getByRole("button", { name: "Elsewhere" }));
    expect(screen.queryByRole("region", { name: "Shortcut list" })).toBeNull();
    await user.click(trigger);
    expect(screen.getByRole("region", { name: "Shortcut list" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("region", { name: "Shortcut list" })).toBeNull();
    expect(trigger).toHaveFocus();
  });

  it("toggles from its trigger rather than closing and reopening", async () => {
    render(<Host />);
    const user = userEvent.setup();
    const trigger = screen.getByRole("button", { name: "Keyboard shortcuts" });
    await user.click(trigger);
    await user.click(trigger);
    expect(screen.queryByRole("region", { name: "Shortcut list" })).toBeNull();
  });

  it("lists only Booth's keys in Booth", async () => {
    render(<Host workspace="booth" />);
    await userEvent.setup().click(screen.getByRole("button", { name: "Keyboard shortcuts" }));
    expect(screen.getByRole("heading", { name: "Keyboard shortcuts · Booth" })).toBeInTheDocument();
  });
});
