import type { PanelDescriptor } from "../types";
import { ExportPanel } from "./ExportPanel";
import "./export.css";

export const panel: PanelDescriptor = { id: "export", title: "Export", component: ExportPanel, workspaces: ["studio"], sheet: true };
