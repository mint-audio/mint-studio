import type { PanelDescriptor } from "../types";
import { ThemePanel } from "./ThemePanel";
import "./theme.css";

export const panel: PanelDescriptor = { id: "theme", title: "Theme", component: ThemePanel, workspaces: ["studio"], sheet: true };
