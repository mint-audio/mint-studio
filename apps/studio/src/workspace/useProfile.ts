import type { Workspace } from "../bridge/control";
import type { DeckId } from "../bridge/engine";
import { useServices, useStore } from "../services";
import { deckOrder, laneOrder, type DeckCount } from "../state/decks";
import type { ProfileSettings } from "./profiles";

/** The active profile's deck count, workspace, dimmer and Booth lock. */
export function useProfileSettings(): ProfileSettings {
  return useStore(useServices().profiles.state, (state) => state.settings);
}

/** The workspace on screen: panels render their `studio` or `booth` variant by it (DESIGN.md, Workspaces). */
export function useWorkspaceMode(): Workspace {
  return useStore(useServices().profiles.state, (state) => state.settings.workspace);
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
