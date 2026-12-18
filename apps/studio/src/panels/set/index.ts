import type { PanelDescriptor } from "../types";
import { SetPanel } from "./SetPanel";
import "./set.css";

/** The set timeline (DESIGN.md, Set timeline): Studio only; a playing set shows in Booth as the top bar's `SetChip`. */
export const panel: PanelDescriptor = {
  id: "timeline",
  title: "Set",
  component: SetPanel,
  workspaces: ["studio"],
  placement: { studio: { region: "main", order: 20 } },
};
