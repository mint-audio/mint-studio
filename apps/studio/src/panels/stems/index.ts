import type { PanelDescriptor } from "../types";
import { StemRackPanel } from "./StemRackPanel";
import "./stems.css";

export const panel: PanelDescriptor = {
  id: "stems",
  title: "Stem rack",
  component: StemRackPanel,
  workspaces: ["studio"],
  placement: { studio: { region: "side", order: 30 } },
};
