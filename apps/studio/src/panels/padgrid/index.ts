import type { PanelDescriptor } from "../types";
import { PadGridPanel } from "./PadGridPanel";
import "./padgrid.css";

export const panel: PanelDescriptor = {
  id: "pads",
  title: "Pad grid",
  component: PadGridPanel,
  workspaces: ["studio", "booth"],
  placement: { studio: { region: "side", order: 10, active: true }, booth: { region: "side", order: 10, active: true } },
};
