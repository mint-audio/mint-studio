import type { PanelDescriptor } from "../types";
import { PluginsPanel } from "./PluginsPanel";
import "./plugins.css";

export const panel: PanelDescriptor = { id: "plugins", title: "Plugins", component: PluginsPanel, workspaces: ["studio"], sheet: true };
