import { fxParamValue, type FxParam, type FxUnit } from "./engine";

/** The wire value (0–1) that selects step `index` of `count` (docs/engine-protocol.md, Effects: `steps[floor(v × n)]`). */
const stepWire = (index: number, count: number) => (index + 0.5) / count;
const synced = (index: number, name: string, steps: readonly number[], at: number): FxParam => ({
  index, name, unit: "beats", min: steps[0]!, max: steps.at(-1)!, default: stepWire(at, steps.length), scale: "steps", steps, beat_synced: true,
});
const linear = (index: number, name: string, max: number, wire: number, unit: FxParam["unit"] = ""): FxParam => ({
  index, name, unit, min: 0, max, default: wire, scale: "linear", beat_synced: false,
});

/** The eight built-in units of protocol 1.2 with their parameters, as `fx.catalog` lists them. */
export const MOCK_FX_CATALOG: readonly FxUnit[] = [
  { id: "echo", name: "Echo", release: true, params: [synced(1, "Time", [0.125, 0.25, 0.5, 0.75, 1, 2], 2), linear(2, "Feedback", 0.92, 0.5), linear(3, "Tone", 1, 0.5)] },
  { id: "delay", name: "Delay", release: true, params: [synced(1, "Time", [0.0625, 0.125, 0.25, 0.5, 0.75, 1, 2, 4], 3), linear(2, "Feedback", 0.95, 0.4), linear(3, "Ping-pong", 1, 0)] },
  { id: "reverb", name: "Reverb", release: true, params: [linear(1, "Size", 1, 0.6), linear(2, "Damping", 1, 0.4), linear(3, "Width", 1, 1)] },
  {
    id: "flanger", name: "Flanger", release: false,
    params: [{ index: 1, name: "Rate", unit: "hz", min: 0.05, max: 5, default: 0.5, scale: "log", beat_synced: false }, linear(2, "Depth", 1, 0.6), linear(3, "Feedback", 1, 0.4)],
  },
  { id: "phaser", name: "Phaser", release: false, params: [synced(1, "Rate", [0.5, 1, 2, 4, 8, 16], 3), linear(2, "Depth", 1, 0.6), linear(3, "Feedback", 0.9, 0.4)] },
  {
    id: "bitcrush", name: "Bitcrush", release: false,
    params: [{ index: 1, name: "Bits", unit: "bits", min: 2, max: 16, default: 0.5, scale: "linear", beat_synced: false }, { index: 2, name: "Downsample", unit: "x", min: 1, max: 32, default: 0.2, scale: "log", beat_synced: false }],
  },
  { id: "gate", name: "Gate", release: false, params: [synced(1, "Rate", [0.0625, 0.125, 0.25, 0.5, 1], 2), linear(2, "Duty", 1, 0.5), linear(3, "Depth", 1, 1)] },
  { id: "filter-sweep", name: "Filter sweep", release: false, params: [synced(1, "Rate", [1, 2, 4, 8, 16], 2), linear(2, "Depth", 1, 0.7), linear(3, "Resonance", 1, 0.3)] },
];

export const fxUnit = (id: string | null): FxUnit | undefined => (id === null ? undefined : MOCK_FX_CATALOG.find((unit) => unit.id === id));

/** One effect slot (deck or master) as the mock engine holds it. */
export interface MockFxSlot {
  unit: string | null;
  on: boolean;
  mix: number;
  /** Wire values (0–1) of parameters 1–8. */
  params: number[];
}

export const emptySlot = (): MockFxSlot => ({ unit: null, on: false, mix: 0, params: Array.from({ length: 8 }, () => 0.5) });

/** The slot's parameters at a new unit's defaults; parameters the unit does not have stay at 0.5. */
export function slotDefaults(unit: FxUnit | undefined): number[] {
  return Array.from({ length: 8 }, (_, at) => unit?.params.find((param) => param.index === at + 1)?.default ?? 0.5);
}

/**
 * How much a slot changes the level at `beat` (deck beats, or clock beats on the master bus; seconds for unsynced rates), so meters
 * move the way the effect sounds: echoes and reverbs swell, gates chop, sweeps breathe. 1 is unchanged.
 */
export function fxLevel(slot: MockFxSlot, beat: number, seconds: number): number {
  const unit = fxUnit(slot.unit);
  if (!unit || !slot.on || slot.mix <= 0) return 1;
  const value = (index: number) => {
    const param = unit.params.find((one) => one.index === index);
    return param ? fxParamValue(param, slot.params[index - 1] ?? param.default) : 0;
  };
  const wet = slot.mix;
  const cycle = (period: number) => (period > 0 ? (beat / period) % 1 : 0);
  switch (unit.id) {
    case "echo":
    case "delay":
      return 1 + 0.3 * wet * value(2) * (0.5 + 0.5 * Math.cos(2 * Math.PI * cycle(value(1))));
    case "reverb":
      return 1 + 0.25 * wet * value(1);
    case "flanger":
      return 1 + 0.18 * wet * value(2) * Math.sin(2 * Math.PI * seconds * value(1));
    case "phaser":
      return 1 + 0.15 * wet * value(2) * Math.sin(2 * Math.PI * cycle(value(1)));
    case "bitcrush":
      return 1 + 0.2 * wet * (1 - value(1) / 16);
    case "gate":
      return cycle(value(1)) < value(2) ? 1 : 1 - wet * value(3);
    case "filter-sweep":
      return 1 - 0.7 * wet * value(2) * (0.5 - 0.5 * Math.cos(2 * Math.PI * cycle(value(1))));
    default:
      return 1;
  }
}

/** Seconds an echo-out tail of the slot takes to fall by 60 dB. */
export function releaseSeconds(slot: MockFxSlot): number {
  const unit = fxUnit(slot.unit);
  const feedback = unit?.params.find((param) => param.index === (unit.id === "reverb" ? 1 : 2));
  const amount = feedback ? fxParamValue(feedback, slot.params[feedback.index - 1] ?? feedback.default) : 0.5;
  return 0.6 + 4 * amount;
}
