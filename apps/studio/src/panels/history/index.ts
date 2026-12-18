import type { PanelDescriptor } from "../types";
import { HistoryPanel } from "./HistoryPanel";
import "./history.css";

export const panel: PanelDescriptor = {
  id: "history",
  title: "History",
  component: HistoryPanel,
  workspaces: ["studio"],
  placement: { studio: { region: "side", order: 40 } },
};
