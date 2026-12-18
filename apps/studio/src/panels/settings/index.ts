import type { PanelDescriptor } from "../types";
import { SettingsPanel } from "./SettingsPanel";
import "./settings.css";

export const panel: PanelDescriptor = { id: "settings", title: "Settings", component: SettingsPanel, workspaces: ["studio"], sheet: true };
