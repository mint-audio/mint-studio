import { createContext, useContext } from "react";
import type { Workspace } from "../bridge/control";
import type { DeckId } from "../bridge/engine";
import { useServices, useStore } from "../services";
import { deckOrder, laneOrder, type DeckCount } from "../state/decks";
import type { ProfileSettings } from "./profiles";

/** The active profile's deck count, workspace, dimmer and Booth lock. */
export function useProfileSettings(): ProfileSettings {
  return useStore(useServices().profiles.state, (state) => state.settings);
}

/**
 * The workspace a dock belongs to. Both workspaces' docks stay mounted (the hidden one paused), so a panel takes its variant from its
 * dock, not from the workspace on screen.
 */
export const DockWorkspaceContext = createContext<Workspace | null>(null);

/** The workspace a panel is in: panels render their `studio` or `booth` variant by it (DESIGN.md, Workspaces). Outside a dock, the one on screen. */
export function useWorkspaceMode(): Workspace {
  const dock = useContext(DockWorkspaceContext);
  const shown = useStore(useServices().profiles.state, (state) => state.settings.workspace);
  return dock ?? shown;
}

export function useDeckCount(): DeckCount {
  return useStore(useServices().profiles.state, (state) => state.settings.decks);
}

/** The shown decks left to right (`A B` or `C A B D`): deck panels, mixer strips, deck chips. */
export function useVisibleDecks(): readonly DeckId[] {
  return deckOrder(useDeckCount());
}

/** The shown decks top to bottom for waveform lanes (`A B` or `A B C D`). */
export function useLaneDecks(): readonly DeckId[] {
  return laneOrder(useDeckCount());
}
