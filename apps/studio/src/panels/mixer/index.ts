import type { PanelDescriptor } from "../types";
import { MixerPanel } from "./MixerPanel";
import "./mixer.css";

export const panel: PanelDescriptor = {
  id: "mixer",
  title: "Mixer",
  component: MixerPanel,
  workspaces: ["studio", "booth"],
  placement: { studio: { region: "decks", order: 30 }, booth: { region: "decks", order: 30 } },
};
