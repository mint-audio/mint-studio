import { lazySheet } from "../lazySheet";
import type { PanelDescriptor } from "../types";
import "./plugins.css";

export const panel: PanelDescriptor = { id: "plugins", title: "Plugins", component: lazySheet("Plugins", () => import("./PluginsPanel").then((module) => module.PluginsPanel)), workspaces: ["studio"], sheet: true };
