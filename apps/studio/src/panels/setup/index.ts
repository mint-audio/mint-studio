import type { PanelDescriptor } from "../types";
import { SetupPanel } from "./SetupPanel";
import "./setup.css";

export const panel: PanelDescriptor = { id: "setup", title: "Setup", component: SetupPanel, workspaces: ["studio"], sheet: true };
