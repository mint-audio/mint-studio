import { lazySheet } from "../lazySheet";
import type { PanelDescriptor } from "../types";
import "./export.css";

export const panel: PanelDescriptor = { id: "export", title: "Export", component: lazySheet("Export", () => import("./ExportPanel").then((module) => module.ExportPanel)), workspaces: ["studio"], sheet: true };
