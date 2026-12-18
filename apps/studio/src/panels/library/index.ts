import type { PanelDescriptor } from "../types";
import { LibraryPanel } from "./LibraryPanel";
import "./library.css";

export const panel: PanelDescriptor = {
  id: "library",
  title: "Library",
  component: LibraryPanel,
  workspaces: ["studio", "booth"],
  placement: { studio: { region: "main", order: 0, active: true }, booth: { region: "main", order: 0 } },
};
