import { createContext, useContext } from "react";
import type { Workspace } from "../bridge/control";
import type { DeckCount } from "../state/decks";
import type { DimLevel } from "./profiles";

/** What the top bar and panels (Settings) may ask of the docking workspace. */
export interface WorkspaceActions {
  openPanel(id: string): void;
  resetLayout(): void;
  saveProfile(name: string): Promise<void>;
  switchProfile(name: string): Promise<void>;
  deleteProfile(name: string): Promise<void>;
  /** Shows the other workspace's layout; audio is untouched (DESIGN.md, Switching). */
  setWorkspace(workspace: Workspace): void;
  /** Shows two or four decks; refused while deck C or D plays. */
  setDecks(decks: DeckCount): void;
  setBoothLocked(locked: boolean): void;
  setDim(level: DimLevel): void;
}

export const WorkspaceContext = createContext<WorkspaceActions | null>(null);

export function useWorkspace(): WorkspaceActions {
  const actions = useContext(WorkspaceContext);
  if (!actions) throw new Error("useWorkspace outside Workspace");
  return actions;
}
