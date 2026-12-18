import type { SectionKind } from "./analysis";
import { STEM_NAMES, type StemName } from "./engine";
import { encodeWaveform } from "./waveform";
import { encodeWaveformV2 } from "./waveformV2";

const BINS_PER_SECOND = 100;
/** Beats in one section of the fictional song: 16 bars of 4. */
export const MOCK_SECTION_BEATS = 64;

interface MockSection {
  readonly kind: SectionKind;
  readonly stems: readonly StemName[];
  /** Section energy, 0–1, as analysis would measure it. */
  readonly energy: number;
}

/** The fictional song's 16-bar sections, in order. After the sixth the song cycles chorus, break, chorus, verse; the last is the outro. */
const SECTIONS: readonly MockSection[] = [
  { kind: "intro", stems: ["drums", "rest"], energy: 0.42 },
  { kind: "build", stems: ["drums", "bass", "rest"], energy: 0.58 },
  { kind: "chorus", stems: ["drums", "bass", "voice", "rest"], energy: 0.86 },
  { kind: "break", stems: ["voice", "rest"], energy: 0.38 },
  { kind: "chorus", stems: ["drums", "bass", "voice", "rest"], energy: 0.9 },
  { kind: "verse", stems: ["drums", "bass", "rest"], energy: 0.7 },
];
const OUTRO: MockSection = { kind: "outro", stems: ["drums"], energy: 0.45 };

/** The section at `index` (0-based); with `count`, the last of `count` sections is the outro. */
export function mockSection(index: number, count?: number): MockSection {
  if (count !== undefined && count >= 3 && index === count - 1) return OUTRO;
  return index < SECTIONS.length ? SECTIONS[index]! : SECTIONS[2 + ((index - SECTIONS.length) % 4)]!;
}

/** The parts of the fictional song at `beat`, before the section mutes them. */
function parts(beat: number, swing: number) {
  const phase = beat - Math.floor(beat);
  const inBar = Math.floor(beat) % 4;
  const kick = Math.exp(-phase * 9);
  const snare = inBar % 2 === 1 ? 0.75 * Math.exp(-phase * 11) : 0;
  const hat = 0.3 * Math.exp(-((phase + 0.5) % 1) * 22);
  const bass = (0.55 + 0.15 * Math.sin((Math.PI * beat) / 2)) * (1 - 0.55 * kick);
  const phrase = Math.floor(beat / 8) % 2 === 0 && (phase < swing || inBar !== 3);
  const voice = phrase ? 0.35 + 0.35 * Math.abs(Math.sin(beat * Math.PI * 1.5)) : 0.04;
  const rest = 0.22 + 0.18 * ((beat % 64) / 64) + 0.05 * Math.sin(beat * 0.7);
  return { kick, snare, hat, bass, voice, rest };
}

const sectionOf = (beat: number, totalBeats?: number) =>
  mockSection(Math.floor(Math.max(0, beat) / MOCK_SECTION_BEATS), totalBeats === undefined ? undefined : Math.ceil(totalBeats / MOCK_SECTION_BEATS));

/** How loud a section plays: quieter intros and breaks, full choruses. */
const sectionGain = (section: MockSection) => 0.55 + 0.45 * section.energy;

/**
 * The fictional song's level of each stem at `beat` (0 to 1). The mock engine's meters use it too, so they move with the drawing.
 * `voiced: false` is an instrumental: its voice stem stays silent.
 */
export function mockStemLevels(beat: number, swing = 0.55, totalBeats?: number, voiced = true): Record<StemName, number> {
  const { kick, snare, hat, bass, voice, rest } = parts(beat, swing);
  const section = sectionOf(beat, totalBeats);
  const gain = sectionGain(section);
  const levels: Record<StemName, number> = { drums: Math.max(0.95 * kick, snare, hat, 0.06) * gain, bass: bass * gain, voice: voiced ? voice * gain : 0, rest: rest * gain };
  for (const stem of STEM_NAMES) if (!section.stems.includes(stem)) levels[stem] = 0;
  return levels;
}

/** Low (below 200 Hz), mid and high (above 2 kHz) band levels of the fictional song at `beat`, from the same parts as the stems. */
export function mockBandLevels(beat: number, swing = 0.55, totalBeats?: number, voiced = true): { low: number; mid: number; high: number } {
  const { kick, snare, hat, bass, voice, rest } = parts(beat, swing);
  const section = sectionOf(beat, totalBeats);
  const gain = sectionGain(section);
  const has = (stem: StemName) => (section.stems.includes(stem) && (stem !== "voice" || voiced) ? gain : 0);
  const low = Math.hypot(0.95 * kick * has("drums"), 0.85 * bass * has("bass"));
  const mid = Math.hypot(0.5 * snare * has("drums"), 0.75 * voice * has("voice"), 0.65 * rest * has("rest"), 0.25 * bass * has("bass"));
  const high = Math.hypot(1.1 * hat * has("drums"), 0.3 * snare * has("drums"), 0.15 * voice * has("voice"), 0.18 * rest * has("rest"));
  return { low: Math.min(1, low), mid: Math.min(1, mid), high: Math.min(1, high) };
}

function random(seed: number): () => number {
  let state = seed >>> 0 || 1;
  return () => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return (state >>> 0) / 4294967296;
  };
}

const RMS_SHARE: Readonly<Record<StemName, number>> = { voice: 0.7, drums: 0.55, bass: 0.8, rest: 0.75 };

/** Where one fictional track's waveform comes from: its hash seeds the jitter; `bpm` null is a beatless track (a slow pad, no drums). */
export interface MockTrackShape {
  readonly hash: string;
  readonly seconds: number;
  readonly bpm: number | null;
  readonly firstBeat: number;
  /** Mix loudness, 0–1: louder masters fill more of the lane. */
  readonly level?: number;
  /** False for an instrumental (no voice stem); true when absent. */
  readonly sung?: boolean;
}

/** Calls `visit` for every bin with the beat there (null when beatless), the fade-out factor and a jitter source. */
function eachBin(shape: MockTrackShape, visit: (bin: number, beat: number | null, tail: number, jitter: () => number, swing: number) => void): void {
  const bins = Math.max(1, Math.round(shape.seconds * BINS_PER_SECOND));
  const next = random(Number.parseInt(shape.hash.slice(0, 8), 16));
  const swing = 0.4 + next() * 0.3;
  const jitter = () => 0.9 + next() * 0.2;
  for (let bin = 0; bin < bins; bin += 1) {
    const t = bin / BINS_PER_SECOND;
    const tail = Math.min(1, (shape.seconds - t) / 8, shape.bpm === null ? t / 12 : 1);
    if (shape.bpm === null) visit(bin, null, tail, jitter, swing);
    else {
      const beat = ((t - shape.firstBeat) * shape.bpm) / 60;
      if (beat >= 0) visit(bin, beat, tail, jitter, swing);
    }
  }
}

/** A beatless track's slow swell: one pad that breathes over 20 s. */
const ambient = (bin: number) => 0.3 + 0.18 * Math.sin(bin / 310) + 0.08 * Math.sin(bin / 47);

/**
 * A plausible stem waveform (v1 file) for a fictional track: kicks, snares and hats on the grid, a ducked bass line, vocal phrases and a
 * pad, arranged in 16-bar sections. Generated, never real audio, so the browser build looks like a set without any library.
 */
export function mockWaveform(hash: string, seconds: number, bpm: number | null, firstBeat: number, sung = true): ArrayBuffer {
  const bins = Math.max(1, Math.round(seconds * BINS_PER_SECOND));
  const lanes = Object.fromEntries(STEM_NAMES.map((stem) => [stem, { peak: new Float32Array(bins), rms: new Float32Array(bins) }])) as Record<StemName, { peak: Float32Array; rms: Float32Array }>;
  fillStems({ hash, seconds, bpm, firstBeat, sung }, (stem, bin, peak, rms) => {
    lanes[stem].peak[bin] = peak;
    lanes[stem].rms[bin] = rms;
  });
  return encodeWaveform(BINS_PER_SECOND, lanes);
}

function fillStems(shape: MockTrackShape, write: (stem: StemName, bin: number, peak: number, rms: number) => void): void {
  const totalBeats = shape.bpm === null ? undefined : ((shape.seconds - shape.firstBeat) * shape.bpm) / 60;
  eachBin(shape, (bin, beat, tail, jitter, swing) => {
    const levels = beat === null ? { voice: 0, drums: 0, bass: 0.25 * ambient(bin + 900), rest: ambient(bin) } : mockStemLevels(beat, swing, totalBeats, shape.sung ?? true);
    for (const stem of STEM_NAMES) {
      const level = levels[stem] * jitter() * tail * (shape.level ?? 1);
      write(stem, bin, Math.min(1, level), Math.min(1, level * RMS_SHARE[stem]));
    }
  });
}

/** `waveform-mix.v2.bin` for a fictional track: peak, rms and the three bands, matching `mockStemLevels`' song (docs/analysis.md). */
export function mockMixWaveformV2(shape: MockTrackShape, sampleRate = 44100): ArrayBuffer {
  const bins = Math.max(1, Math.round(shape.seconds * BINS_PER_SECOND));
  const lanes = Array.from({ length: 5 }, () => new Float32Array(bins));
  const totalBeats = shape.bpm === null ? undefined : ((shape.seconds - shape.firstBeat) * shape.bpm) / 60;
  const level = shape.level ?? 1;
  eachBin(shape, (bin, beat, tail, jitter, swing) => {
    const bands = beat === null ? { low: 0.2 * ambient(bin + 900), mid: ambient(bin), high: 0.35 * ambient(bin + 400) } : mockBandLevels(beat, swing, totalBeats, shape.sung ?? true);
    const scale = tail * level;
    const low = Math.min(1, bands.low * jitter() * scale);
    const mid = Math.min(1, bands.mid * jitter() * scale);
    const high = Math.min(1, bands.high * jitter() * scale);
    const peak = Math.min(1, Math.max(low, mid, high) * 1.08);
    lanes[0]![bin] = peak;
    lanes[1]![bin] = Math.min(1, Math.hypot(low, mid, high) * 0.62);
    lanes[2]![bin] = low;
    lanes[3]![bin] = mid;
    lanes[4]![bin] = high;
  });
  return encodeWaveformV2("mix", lanes, sampleRate, Math.round(shape.seconds * sampleRate));
}

/** `waveform-stems.<model>.v2.bin` for a fictional track: peak and rms of voice, drums, bass and rest, in that lane order. */
export function mockStemsWaveformV2(shape: MockTrackShape, sampleRate = 44100): ArrayBuffer {
  const bins = Math.max(1, Math.round(shape.seconds * BINS_PER_SECOND));
  const lanes = Array.from({ length: 8 }, () => new Float32Array(bins));
  fillStems(shape, (stem, bin, peak, rms) => {
    const at = STEM_NAMES.indexOf(stem) * 2;
    lanes[at]![bin] = peak;
    lanes[at + 1]![bin] = rms;
  });
  return encodeWaveformV2("stems", lanes, sampleRate, Math.round(shape.seconds * sampleRate));
}
