import { lazySheet } from "../lazySheet";
import type { PanelDescriptor } from "../types";
import "./theme.css";

export const panel: PanelDescriptor = { id: "theme", title: "Theme", component: lazySheet("Theme", () => import("./ThemePanel").then((module) => module.ThemePanel)), workspaces: ["studio"], sheet: true };
