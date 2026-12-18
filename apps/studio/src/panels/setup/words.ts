import type { Asset, ProviderId } from "../../bridge/setup";

/** Bytes in words: "168 MB", "1.2 GB" (decimal units, as downloads are sized). */
export function bytesText(bytes: number): string {
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
  if (bytes >= 1e6) return `${Math.round(bytes / 1e6)} MB`;
  if (bytes >= 1e3) return `${Math.round(bytes / 1e3)} kB`;
  return `${bytes} B`;
}

export const PROVIDER_NAME: Readonly<Record<ProviderId, string>> = { cuda: "CUDA", directml: "DirectML", coreml: "Core ML", cpu: "CPU" };

/** The seconds a 4-minute song takes to split at a real-time factor, rounded to what a DJ cares about. */
export function splitSeconds(projectedRtf: number): number {
  const seconds = 240 / projectedRtf;
  return seconds < 10 ? Math.round(seconds * 10) / 10 : Math.round(seconds);
}

/** "This machine splits a 4-minute song in 11 s on GeForce RTX 3060." */
export const splitSentence = (projectedRtf: number, device: string): string =>
  `This machine splits a 4-minute song in ${splitSeconds(projectedRtf)} s on ${device}.`;

/** "about 22× faster than real time" (DESIGN.md, Setup: the real-time factor in words). */
export function speedWords(projectedRtf: number): string {
  if (projectedRtf < 1) return `about ${Math.round(1 / projectedRtf)}× slower than real time`;
  return `about ${projectedRtf >= 10 ? Math.round(projectedRtf) : projectedRtf.toFixed(1)}× faster than real time`;
}

/** What an asset is, for a step's heading. */
export const ASSET_KIND: Readonly<Record<Asset["kind"], string>> = { model: "Stem model", analysis_model: "Analysis model", runtime_pack: "Runtime" };

/** Provisioning error codes in words, for when the bridge sends no message of its own (the code itself goes under Details). */
export const PROVISION_WORDS: Readonly<Record<string, string>> = {
  source_missing: "No download source is configured for this file.",
  source_unreachable: "The download source could not be reached. Retry resumes the download.",
  source_failed: "The download source refused the file.",
  downloader_missing: "This build cannot download files.",
  checksum_mismatch: "The file does not match its pinned checksum, so it was not installed.",
  license_unverified: "The licence has not been accepted yet.",
  manifest_invalid: "The model list of this build is damaged.",
  install_busy: "Another install is running. Wait for it, then retry.",
  install_io_failed: "The file could not be written to disk.",
  pack_unconfirmed: "The runtime needs your confirmation first.",
};

/** A wait in words, rounded the way a DJ plans: "under a minute", "about 12 min", "about 1 h 40 min". */
export function durationWords(seconds: number): string {
  if (seconds < 60) return "under a minute";
  const minutes = Math.round(seconds / 60);
  if (minutes < 90) return `about ${minutes} min`;
  const hours = Math.floor(minutes / 60);
  const rest = Math.round((minutes - hours * 60) / 10) * 10;
  return rest === 0 ? `about ${hours} h` : `about ${hours} h ${rest} min`;
}
