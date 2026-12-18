// Waveform data v2 (docs/analysis.md, Waveform data v2): one layout for the mix file (5 lanes) and the stems file (8 lanes).
import { STEM_NAMES, type StemName } from "./engine";

const MAGIC = 0x4657534d; // "MSWF" read as a little-endian u32
const VERSION = 2;
const HEADER = 32;

/** One byte per bin: round(clamp(level, 0, 1) × 255) of the linear level. */
export type Lane = Uint8Array;

export interface MixLanes {
  readonly peak: Lane;
  readonly rms: Lane;
  /** Below 200 Hz. */
  readonly low: Lane;
  /** 200–2000 Hz. */
  readonly mid: Lane;
  /** Above 2000 Hz. */
  readonly high: Lane;
}

export type StemLanes = Readonly<Record<StemName, { readonly peak: Lane; readonly rms: Lane }>>;

interface WaveformBase {
  /** Detail bins per second of audio (100). */
  readonly binsPerSecond: number;
  readonly detailBins: number;
  /** min(detail bins, 1024); each covers a whole number range of detail bins. */
  readonly overviewBins: number;
  readonly sampleRate: number;
  readonly frames: number;
}

export interface MixWaveform extends WaveformBase {
  readonly kind: "mix";
  readonly detail: MixLanes;
  readonly overview: MixLanes;
}

export interface StemsWaveform extends WaveformBase {
  readonly kind: "stems";
  readonly detail: StemLanes;
  readonly overview: StemLanes;
}

export type WaveformV2 = MixWaveform | StemsWaveform;

const MIX_LANES = ["peak", "rms", "low", "mid", "high"] as const;

/** Parses a `waveform-mix.v2.bin` or `waveform-stems.<model>.v2.bin` file; throws with the reason when it is not one. */
export function parseWaveformV2(buffer: ArrayBuffer): WaveformV2 {
  if (buffer.byteLength < HEADER) throw new Error("The waveform file is truncated.");
  const view = new DataView(buffer);
  if (view.getUint32(0, true) !== MAGIC) throw new Error("This is not a Mint Studio waveform file.");
  const version = view.getUint16(4, true);
  if (version !== VERSION) throw new Error(`Waveform version ${version} is not supported.`);
  const kind = view.getUint8(6);
  const lanes = view.getUint8(7);
  if (!((kind === 0 && lanes === 5) || (kind === 1 && lanes === 8))) throw new Error("The waveform file has an unknown kind.");
  const detailBins = view.getUint32(8, true);
  const binsPerSecond = view.getFloat32(12, true);
  const overviewBins = view.getUint32(16, true);
  const sampleRate = view.getUint32(20, true);
  const frames = Number(view.getBigUint64(24, true));
  if (buffer.byteLength !== HEADER + lanes * (detailBins + overviewBins) || !(binsPerSecond > 0) || overviewBins > detailBins) {
    throw new Error("The waveform file is malformed.");
  }
  const lane = (at: number, overview: boolean) =>
    new Uint8Array(buffer, overview ? HEADER + lanes * detailBins + at * overviewBins : HEADER + at * detailBins, overview ? overviewBins : detailBins);
  const base = { binsPerSecond, detailBins, overviewBins, sampleRate, frames };
  if (kind === 0) {
    const read = (overview: boolean) => Object.fromEntries(MIX_LANES.map((name, at) => [name, lane(at, overview)])) as unknown as MixLanes;
    return { kind: "mix", ...base, detail: read(false), overview: read(true) };
  }
  const read = (overview: boolean) =>
    Object.fromEntries(STEM_NAMES.map((stem, at) => [stem, { peak: lane(at * 2, overview), rms: lane(at * 2 + 1, overview) }])) as unknown as StemLanes;
  return { kind: "stems", ...base, detail: read(false), overview: read(true) };
}

/** Levels (0–1) for each lane, one value per detail bin, in lane order: mix `peak rms low mid high`, stems `voice_peak voice_rms …`. */
export type LaneValues = readonly ArrayLike<number>[];

/**
 * Writes the v2 layout from per-bin levels, computing the overview as the contract says (peak lanes take the max, rms lanes the root mean
 * square). The mock bridges use it so the parser is exercised in the browser too.
 */
export function encodeWaveformV2(kind: "mix" | "stems", lanes: LaneValues, sampleRate: number, frames: number, binsPerSecond = 100): ArrayBuffer {
  const count = kind === "mix" ? 5 : 8;
  if (lanes.length !== count) throw new Error(`A ${kind} waveform has ${count} lanes.`);
  const detailBins = lanes[0]!.length;
  const overviewBins = Math.min(detailBins, 1024);
  const buffer = new ArrayBuffer(HEADER + count * (detailBins + overviewBins));
  const view = new DataView(buffer);
  view.setUint32(0, MAGIC, true);
  view.setUint16(4, VERSION, true);
  view.setUint8(6, kind === "mix" ? 0 : 1);
  view.setUint8(7, count);
  view.setUint32(8, detailBins, true);
  view.setFloat32(12, binsPerSecond, true);
  view.setUint32(16, overviewBins, true);
  view.setUint32(20, sampleRate, true);
  view.setBigUint64(24, BigInt(frames), true);
  const bytes = new Uint8Array(buffer);
  const byte = (level: number) => Math.round(Math.min(1, Math.max(0, level)) * 255);
  lanes.forEach((values, at) => {
    const isRms = kind === "mix" ? at === 1 : at % 2 === 1;
    for (let bin = 0; bin < detailBins; bin += 1) bytes[HEADER + at * detailBins + bin] = byte(values[bin] ?? 0);
    for (let bin = 0; bin < overviewBins; bin += 1) {
      const from = Math.floor((bin * detailBins) / overviewBins);
      const to = Math.max(from + 1, Math.floor(((bin + 1) * detailBins) / overviewBins));
      let peak = 0;
      let squares = 0;
      for (let at2 = from; at2 < to; at2 += 1) {
        const level = values[at2] ?? 0;
        peak = Math.max(peak, level);
        squares += level * level;
      }
      bytes[HEADER + count * detailBins + at * overviewBins + bin] = byte(isRms ? Math.sqrt(squares / (to - from)) : peak);
    }
  });
  return buffer;
}
