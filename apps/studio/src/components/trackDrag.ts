import type { Track } from "../bridge/host";

/** The drag type of a song dragged from a listing onto a deck. */
export const TRACK_MIME = "application/x-mint-studio-track";

export interface DraggedTrack {
  readonly pluginId: string;
  readonly track: Track;
}
