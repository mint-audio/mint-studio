import { STEM_NAMES, type StemName } from "./engine";

/** Per-stem levels of a split track: one byte (linear level × 255) per bin, `binsPerSecond` bins per second of the track. */
export interface WaveformData {
  readonly bins: number;
  readonly binsPerSecond: number;
  readonly peak: Readonly<Record<StemName, Uint8Array>>;
  readonly rms: Readonly<Record<StemName, Uint8Array>>;
}

const FORMAT_VERSION = 1;
const HEADER = 12;

/** Reads the `track_waveform` bytes (`src-tauri/src/waveform.rs`): u32 version, u32 bins, f32 bins per second, then peak and RMS per stem. */
export function parseWaveform(buffer: ArrayBuffer): WaveformData {
  if (buffer.byteLength < HEADER) throw new Error("The waveform is truncated.");
  const view = new DataView(buffer);
  const version = view.getUint32(0, true);
  if (version !== FORMAT_VERSION) throw new Error(`Waveform format ${version} is not supported.`);
  const bins = view.getUint32(4, true);
  const binsPerSecond = view.getFloat32(8, true);
  if (buffer.byteLength !== HEADER + bins * STEM_NAMES.length * 2 || !(binsPerSecond > 0)) throw new Error("The waveform is malformed.");
  const peak = {} as Record<StemName, Uint8Array>;
  const rms = {} as Record<StemName, Uint8Array>;
  STEM_NAMES.forEach((stem, at) => {
    peak[stem] = new Uint8Array(buffer, HEADER + at * 2 * bins, bins);
    rms[stem] = new Uint8Array(buffer, HEADER + (at * 2 + 1) * bins, bins);
  });
  return { bins, binsPerSecond, peak, rms };
}

/** Writes the same format; the mock host uses it so the parser is exercised in the browser too. */
export function encodeWaveform(binsPerSecond: number, lanes: Readonly<Record<StemName, { peak: ArrayLike<number>; rms: ArrayLike<number> }>>): ArrayBuffer {
  const bins = lanes.voice.peak.length;
  const buffer = new ArrayBuffer(HEADER + bins * STEM_NAMES.length * 2);
  const view = new DataView(buffer);
  view.setUint32(0, FORMAT_VERSION, true);
  view.setUint32(4, bins, true);
  view.setFloat32(8, binsPerSecond, true);
  const bytes = new Uint8Array(buffer);
  STEM_NAMES.forEach((stem, at) => {
    bytes.set(Array.from(lanes[stem].peak, (v) => Math.round(Math.min(1, Math.max(0, v)) * 255)), HEADER + at * 2 * bins);
    bytes.set(Array.from(lanes[stem].rms, (v) => Math.round(Math.min(1, Math.max(0, v)) * 255)), HEADER + (at * 2 + 1) * bins);
  });
  return buffer;
}
