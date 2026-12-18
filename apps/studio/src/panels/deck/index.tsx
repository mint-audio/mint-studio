import type { IDockviewPanelProps } from "dockview-react";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER } from "../../components/format";
import type { PanelDescriptor } from "../types";
import { DeckPanel } from "./DeckPanel";
import "./deck.css";

/** Order in the decks row: `C A mixer B D` (DESIGN.md, Decks); the mixer sits at 30. */
const ORDER: Readonly<Record<DeckId, number>> = { 1: 20, 2: 40, 3: 10, 4: 50 };

const deckPanel = (deck: DeckId): PanelDescriptor => ({
  id: `deck-${deck}`,
  title: `Deck ${DECK_LETTER[deck]}`,
  component: ({ api }: Partial<IDockviewPanelProps>) => <DeckPanel deck={deck} dock={api} />,
  workspaces: ["studio", "booth"],
  ...(deck > 2 ? { decks: [4] as const } : {}),
  placement: { studio: { region: "decks", order: ORDER[deck] }, booth: { region: "decks", order: ORDER[deck] } },
});

export const panels: readonly PanelDescriptor[] = [deckPanel(1), deckPanel(2), deckPanel(3), deckPanel(4)];
