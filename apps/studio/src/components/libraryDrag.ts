import type { Uid } from "../bridge/library";

/**
 * Drag types the library panel puts on a drag (DESIGN.md, Library: Drag). A track row also carries `TRACK_MIME` (trackDrag.ts) for
 * deck panels and waveform lanes; drop targets that take library tracks or clips read these.
 */
export const LIBRARY_TRACKS_MIME = "application/x-mint-studio-library-tracks";
/** A clip of the clip store, for pads (`clip.load`). */
export const CLIP_MIME = "application/x-mint-studio-clip";
/** A crate-tree node being moved inside the tree. */
export const CRATE_NODE_MIME = "application/x-mint-studio-crate-node";

export interface DraggedLibraryTracks {
  /** Library uids in list order. */
  readonly tracks: readonly Uid[];
}

export interface DraggedClip {
  readonly clip: Uid;
}

export function readDrag<T>(transfer: DataTransfer, type: string): T | null {
  const raw = transfer.getData(type);
  if (!raw) return null;
  try {
    return JSON.parse(raw) as T;
  } catch {
    return null;
  }
}
