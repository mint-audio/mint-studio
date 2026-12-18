import type { PanelDescriptor } from "../types";
import { EditorPanel } from "./EditorPanel";
import "./editor.css";

export const panel: PanelDescriptor = {
  id: "editor",
  title: "Track editor",
  component: EditorPanel,
  workspaces: ["studio"],
  placement: { studio: { region: "main", order: 10 } },
};
