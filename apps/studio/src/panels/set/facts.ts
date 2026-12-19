// What the planner needs to know of each lineup song (docs/automix.md, Request `tracks[]`), read from the library and the analysis cache.
import type { AnalysisBridge } from "../../bridge/analysis";
import type { AutomixTrack } from "../../bridge/host";
import { camelot, primaryLocation, type LibraryTrack, type Uid } from "../../bridge/library";

/** One lineup song as the panel lists it. */
export interface LineupSong {
  readonly uid: Uid;
  readonly title: string;
  readonly artist: string;
  readonly bpm: number | null;
  readonly key: string | null;
  readonly seconds: number;
  readonly stems: boolean;
  readonly analysed: boolean;
  readonly missing: boolean;
  readonly plugin_id: string;
  readonly track_id: string;
}

export function lineupSong(track: LibraryTrack): LineupSong {
  const { plugin_id, track_id } = primaryLocation(track);
  return {
    uid: track.uid, title: track.meta.title, artist: track.meta.artist, bpm: track.meta.bpm, key: track.meta.key ? camelot(track.meta.key) : null,
    seconds: (track.meta.duration_ms ?? 0) / 1000, stems: track.flags.has_stems, analysed: track.analysis !== null && track.content_hash !== null,
    missing: track.flags.missing, plugin_id, track_id,
  };
}

/** Why a lineup song cannot be placed yet, in words; null when it can be. A song without stems is placed and plays its full mix. */
export function unusableReason(song: LineupSong): string | null {
  if (song.missing) return "File missing";
  if (!song.analysed) return "Not analysed";
  if (song.bpm === null) return "No beat grid";
  return null;
}

/** A placeable song whose stems are not split: it plays its full mix (cuts and fades only) until a split gives it stems. */
export const playsFullMix = (song: LineupSong): boolean => unusableReason(song) === null && !song.stems;

/**
 * The planner's facts for a library track: the analysis result's grid, energy and length; stems `ready` with `modelId` when the library
 * says they are split. Null when the track has no analysis with a grid (it cannot be placed on the mix clock).
 */
export async function trackFacts(track: LibraryTrack, analysis: AnalysisBridge, modelId: string): Promise<AutomixTrack | null> {
  if (!track.content_hash) return null;
  const result = await analysis.result(track.content_hash, { effective: true });
  if (!result?.grid || result.bpm === null) return null;
  const { plugin_id, track_id } = primaryLocation(track);
  return {
    track: { plugin_id, track_id }, title: track.meta.title, artist: track.meta.artist, track_hash: track.content_hash, duration_seconds: result.duration_seconds,
    bpm: result.bpm, beats: result.grid.beats, downbeat_index: result.grid.downbeat_index, beats_per_bar: result.grid.beats_per_bar, key: null,
    energy: result.energy, stems: track.flags.has_stems ? { state: "ready", model_id: modelId } : { state: "absent" }, sections: [],
  };
}
