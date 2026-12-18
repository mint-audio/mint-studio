import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MenuButton } from "@mint-studio/ui";
import type { ControlResponse } from "../bridge/control";
import { testServices } from "../testServices";
import { commandItem } from "./commandMenu";

describe("commandItem", () => {
  it("takes the label, the key bound to its params and the Booth hold rule from the registry", () => {
    const services = testServices();
    try {
      const onResult = () => undefined;
      const deckB = commandItem(services.commands, "deck.play_pause", { workspace: "studio", audible: true, params: { deck: 2 }, onResult });
      expect(deckB.label).toBe("Play / pause");
      expect(deckB.shortcut).toBe(",");
      expect(deckB.command).toBe("deck.play_pause");
      expect(deckB.hold).toBe(false);
      expect(commandItem(services.commands, "deck.play_pause", { workspace: "booth", audible: true, params: { deck: 1 }, onResult }).hold).toBe(true);
      expect(commandItem(services.commands, "deck.play_pause", { workspace: "booth", audible: false, params: { deck: 1 }, onResult }).hold).toBe(false);
      const settings = commandItem(services.commands, "library.scan", { workspace: "booth", audible: false, onResult });
      expect(settings.disabled).toBe(true);
      expect(settings.disabledReason).toBe("Not available in Booth");
      expect(() => commandItem(services.commands, "no.such", { workspace: "studio", audible: false, onResult })).toThrow(/no.such/);
    } finally {
      services.dispose();
    }
  });

  it("runs the command through the executor and reports the registry's answer", async () => {
    const services = testServices();
    try {
      const answers: [string, ControlResponse][] = [];
      const items = [commandItem(services.commands, "deck.play_pause", { workspace: "studio", audible: false, params: { deck: 1 }, onResult: (label, response) => answers.push([label, response]) })];
      render(<MenuButton label="Deck A actions" items={items}>Deck A</MenuButton>);
      fireEvent.click(screen.getByRole("button", { name: "Deck A actions" }));
      const item = screen.getByRole("menuitem", { name: /Play \/ pause/ });
      expect(item).toHaveAttribute("data-command", "deck.play_pause");
      fireEvent.click(item);
      await waitFor(() => expect(answers).toHaveLength(1));
      expect(answers[0]![0]).toBe("Play / pause");
      expect(answers[0]![1].command).toBe("deck.play_pause");
    } finally {
      services.dispose();
    }
  });
});
