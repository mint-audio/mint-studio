import type { ExportSkipReason, ExportWarningCode, RekordboxLost, RekordboxWarningCode } from "../../bridge/library";

/** Club export warnings (library-export-report `warningCode`), as a DJ reads them. */
export const EXPORT_WARNING: Readonly<Record<ExportWarningCode, string>> = {
  format_unsupported_cdj: "Format most CDJs cannot play",
  format_limited_cdj: "FLAC or ALAC: only newer players read it",
  sample_rate_unsupported_cdj: "Sample rate CDJs may refuse",
  name_sanitized: "File name changed for the stick's file system",
  path_truncated: "Path shortened to fit",
  hot_cue_demoted: "Hot cues 9–16 became memory cues",
  cue_dropped_by_edit: "Cues in cut regions dropped",
  tags_not_exported: "Tags are not part of rekordbox XML",
  filesystem_fat32: "FAT32 drive: files over 4 GB are skipped",
  no_cues: "No saved cues: the player will analyse it",
  no_grid: "No beat grid: the player will analyse it",
  existing_xml_replaced: "The previous rekordbox.xml was replaced",
};

/** Club export skip reasons (library-export-report `skipReason`). */
export const SKIP_REASON: Readonly<Record<ExportSkipReason, string>> = {
  source_missing: "File not found",
  not_resolvable: "Source cannot give a file",
  source_unavailable: "Source offline or signed out",
  file_too_large_fat32: "Over 4 GB on a FAT32 drive",
  format_unsupported_cdj: "Format CDJs cannot play (skipped)",
  stems_missing: "Edit needs split stems first",
  render_failed: "Edit could not be rendered",
  io_failed: "Could not be written",
  cancelled: "Not copied: export cancelled",
};

/** What a rekordbox exchange could not carry over (rekordbox-report `lost`). */
export const REKORDBOX_LOST: Readonly<Record<RekordboxLost, string>> = {
  fade_marks: "Fade marks", load_marks: "Extra load marks", hot_cues_over_8: "Hot cues past 8", tags: "Tags", smart_crate_rules: "Smart crate rules",
  edit_lists: "Edit lists", clips: "Clips", pad_presets: "Pad presets", sets: "Sets", history: "History", active_loop: "Active loops", energy: "Energy",
  loudness: "Loudness", sections: "Sections", stems: "Stems", cue_beats: "Cue beat positions", grid_lock: "Grid locks", non_4_4_meter: "Meters other than 4/4",
  unresolved_playlist_entries: "Playlist entries with no track", remote_tracks: "Streaming tracks without a file",
};

/** rekordbox exchange warnings (rekordbox-report `warnings[].code`). */
export const REKORDBOX_WARNING: Readonly<Record<RekordboxWarningCode, string>> = {
  location_unparsable: "File location unreadable", file_missing: "File not found", duplicate_location: "Two tracks point at one file",
  grid_locked: "Locked grid kept", cue_out_of_range: "Cue past the track's end", rating_nonstandard: "Unusual rating", colour_nonstandard: "Custom colour",
  key_unparsable: "Key not understood", tempo_unordered: "Tempo markers out of order", playlist_entry_unknown: "Playlist names an unknown track",
  duplicate_name_renamed: "Playlist renamed to avoid a clash", hot_cue_index_conflict: "Two hot cues on one pad", hot_cue_demoted: "Hot cue became a memory cue",
  meter_unsupported: "Meter not supported", cue_point_conflict: "Two cue points",
};

/** What rekordbox XML never brings in, whatever the file holds (docs/library.md, Not carried: import). */
export const IMPORT_NEVER_CARRIED: readonly string[] = [
  "Fade marks", "Load marks after the first", "Meters after the first", "My Tag", "Hot cue banks", "Phrase analysis", "Artwork",
];

/** Library error codes a DJ can act on, with what to do. */
export const LIBRARY_ERROR_HINT: Readonly<Record<string, string>> = {
  target_invalid: "Choose a folder or drive that exists and can be written to.",
  no_space: "Free some space on the target or export fewer tracks.",
  busy: "Another export of this kind is running. Wait for it or cancel it.",
  xml_invalid: "Choose a rekordbox collection XML (File › Export Collection in xml format).",
  read_only: "Another Mint Studio has the library open for writing.",
  io_failed: "The file system refused a write. Check the drive and try again.",
  invalid_argument: "Nothing to export in that choice.",
};

const UNITS = ["B", "KB", "MB", "GB", "TB"] as const;
export function formatBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < UNITS.length - 1) { value /= 1000; unit += 1; }
  return `${unit === 0 ? value : value.toFixed(value < 10 ? 1 : 0)} ${UNITS[unit]}`;
}

/** The file or folder name of a path, Windows or POSIX. */
export const baseName = (path: string): string => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? path;

/** The folder holding a path; empty for a bare file name. */
export const folderOf = (path: string): string => {
  const trimmed = path.replace(/[\\/]+$/, "");
  const at = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  return at < 0 ? "" : at === 0 ? trimmed.slice(0, 1) : trimmed.slice(0, at);
};

/** `<target>/MintStudio`, with the target's own separator. */
export function exportFolder(target: string): string {
  const separator = /^[A-Za-z]:\\|^\\\\/.test(target) ? "\\" : "/";
  return `${target.replace(/[\\/]+$/, "")}${separator}MintStudio`;
}
