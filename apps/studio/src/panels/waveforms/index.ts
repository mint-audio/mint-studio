import type { PanelDescriptor } from "../types";
import { WaveformsPanel } from "./WaveformsPanel";
import "./waveforms.css";

export const panel: PanelDescriptor = {
  id: "waveforms",
  title: "Waveforms",
  component: WaveformsPanel,
  workspaces: ["studio", "booth"],
  placement: { studio: { region: "waveforms", order: 0 }, booth: { region: "waveforms", order: 0 } },
};
