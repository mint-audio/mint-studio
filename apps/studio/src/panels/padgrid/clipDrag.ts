import { useMemo } from "react";
import type { Uid } from "../../bridge/library";
import { useServices } from "../../services";
import { useHint } from "../../shell/hints";
import { PadActions } from "./padActions";

/** The drag type of a library clip (clip drawer, the library's Clips node): its uid. */
export const CLIP_MIME = "application/x-mint-studio-clip";
/** The drag type of a pad moved within the grid (Studio): `row.column`. */
export const PAD_MIME = "application/x-mint-studio-pad";

export const setClipDrag = (data: DataTransfer, clip: Uid, name: string): void => {
  data.setData(CLIP_MIME, clip);
  data.setData("text/plain", name);
  data.effectAllowed = "copy";
};

/** The pad grid's actions, speaking refusals in the hint bar. */
export function usePadActions(): PadActions {
  const services = useServices();
  const say = useHint();
  return useMemo(() => new PadActions(services, say), [services, say]);
}
