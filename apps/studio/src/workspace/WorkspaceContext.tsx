import { createContext, useContext } from "react";
import type { PanelId } from "./layout";

/** What panels (Settings) may ask of the docking workspace. */
export interface WorkspaceActions {
  openPanel(id: PanelId): void;
  resetLayout(): void;
  saveProfile(name: string): Promise<void>;
  switchProfile(name: string): Promise<void>;
  deleteProfile(name: string): Promise<void>;
}

export const WorkspaceContext = createContext<WorkspaceActions | null>(null);

export function useWorkspace(): WorkspaceActions {
  const actions = useContext(WorkspaceContext);
  if (!actions) throw new Error("useWorkspace outside Workspace");
  return actions;
}
