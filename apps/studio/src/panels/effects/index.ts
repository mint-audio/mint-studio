import type { PanelDescriptor } from "../types";
import { EffectsPanel } from "./EffectsPanel";
import "./effects.css";

export const panel: PanelDescriptor = {
  id: "effects",
  title: "Effects",
  component: EffectsPanel,
  workspaces: ["studio", "booth"],
  placement: { studio: { region: "side", order: 20 }, booth: { region: "side-bottom", order: 10 } },
};
