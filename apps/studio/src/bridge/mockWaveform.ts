import { STEM_NAMES, type StemName } from "./engine";
import { encodeWaveform } from "./waveform";

const BINS_PER_SECOND = 100;

/** Which stems play in each 16-bar section of the fictional song, in order; the last entry repeats. */
const SECTIONS: readonly (readonly StemName[])[] = [
  ["drums", "rest"],
  ["drums", "bass", "rest"],
  ["drums", "bass", "voice", "rest"],
  ["voice", "rest"],
  ["drums", "bass", "voice", "rest"],
  ["drums", "bass", "rest"],
  ["drums"],
];

const RMS_SHARE: Readonly<Record<StemName, number>> = { voice: 0.7, drums: 0.55, bass: 0.8, rest: 0.75 };

/** The fictional song's level of each stem at `beat` (0 to 1). The mock engine's meters use it too, so they move with the drawing. */
export function mockStemLevels(beat: number, swing = 0.55): Record<StemName, number> {
  const phase = beat - Math.floor(beat);
  const inBar = Math.floor(beat) % 4;
  const section = SECTIONS[Math.min(SECTIONS.length - 1, Math.floor(Math.max(0, beat) / 64))]!;
  const kick = Math.exp(-phase * 9);
  const snare = inBar % 2 === 1 ? 0.75 * Math.exp(-phase * 11) : 0;
  const hat = 0.3 * Math.exp(-((phase + 0.5) % 1) * 22);
  const bass = (0.55 + 0.15 * Math.sin((Math.PI * beat) / 2)) * (1 - 0.55 * kick);
  const phrase = Math.floor(beat / 8) % 2 === 0 && (phase < swing || inBar !== 3);
  const levels: Record<StemName, number> = {
    drums: Math.max(0.95 * kick, snare, hat, 0.06),
    bass,
    voice: phrase ? 0.35 + 0.35 * Math.abs(Math.sin(beat * Math.PI * 1.5)) : 0.04,
    rest: 0.22 + 0.18 * ((beat % 64) / 64) + 0.05 * Math.sin(beat * 0.7),
  };
  for (const stem of STEM_NAMES) if (!section.includes(stem)) levels[stem] = 0;
  return levels;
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

/**
 * A plausible stem waveform for a fictional track: kicks, snares and hats on the grid, a ducked bass line, vocal phrases and a pad,
 * arranged in 16-bar sections. Generated, never real audio, so the browser build looks like a set without any library.
 */
export function mockWaveform(hash: string, seconds: number, bpm: number, firstBeat: number): ArrayBuffer {
  const bins = Math.max(1, Math.round(seconds * BINS_PER_SECOND));
  const next = random(Number.parseInt(hash.slice(0, 8), 16));
  const lanes = Object.fromEntries(STEM_NAMES.map((stem) => [stem, { peak: new Float32Array(bins), rms: new Float32Array(bins) }])) as Record<StemName, { peak: Float32Array; rms: Float32Array }>;
  const swing = 0.4 + next() * 0.3;
  for (let bin = 0; bin < bins; bin += 1) {
    const t = bin / BINS_PER_SECOND;
    const beat = ((t - firstBeat) * bpm) / 60;
    if (beat < 0) continue;
    const tail = Math.min(1, (seconds - t) / 8);
    const levels = mockStemLevels(beat, swing);
    for (const stem of STEM_NAMES) {
      const jitter = 0.9 + next() * 0.2;
      lanes[stem].peak[bin] = Math.min(1, levels[stem] * jitter * tail);
      lanes[stem].rms[bin] = Math.min(1, levels[stem] * RMS_SHARE[stem] * jitter * tail);
    }
  }
  return encodeWaveform(BINS_PER_SECOND, lanes);
}
