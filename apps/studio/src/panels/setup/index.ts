import { lazySheet } from "../lazySheet";
import type { PanelDescriptor } from "../types";
import "./setup.css";

export const panel: PanelDescriptor = { id: "setup", title: "Setup", component: lazySheet("Setup", () => import("./SetupPanel").then((module) => module.SetupPanel)), workspaces: ["studio"], sheet: true };
