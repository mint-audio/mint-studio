import { lazySheet } from "../lazySheet";
import type { PanelDescriptor } from "../types";
import "./settings.css";

export const panel: PanelDescriptor = { id: "settings", title: "Settings", component: lazySheet("Settings", () => import("./SettingsPanel").then((module) => module.SettingsPanel)), workspaces: ["studio"], sheet: true };
