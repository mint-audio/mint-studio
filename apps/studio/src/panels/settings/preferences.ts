import type { ShortcutMod } from "../../bridge/control";
import { QUANTIZE_VALUES, type Quantize } from "../../bridge/engine";
import { Store } from "../../state/store";
import type { DocumentStore } from "../../storage/documentStore";
import type { ProfileController } from "../../workspace/profiles";
import { COLOUR_MODES, type ColourMode } from "../../components/laneModel";
import type { KeyChord } from "./keys";
import { UI_SCALES, type UiScale } from "../../shell/uiScale";

/** `auto`: three-band until stems exist, then stems (DESIGN.md, Waveforms). */
export type WaveformColourDefault = "auto" | ColourMode;
export const WAVEFORM_COLOUR_DEFAULTS: readonly WaveformColourDefault[] = ["auto", ...COLOUR_MODES];

/** The auto-gain target range and default of docs/analysis.md (`target_lufs`). */
export const TARGET_LUFS = { min: -30, max: -5, default: -10 } as const;

/** What a profile remembers about playing besides its layouts. */
export interface Preferences {
  /** Key overrides by binding id (`<command>#<n>` for the registry's n-th default key, `<command>#+` for an added one); null unbinds. */
  readonly keys: Readonly<Record<string, KeyChord | null>>;
  readonly waveformColour: WaveformColourDefault;
  readonly autoGain: { readonly on: boolean; readonly targetLufs: number };
  /** Quantize for decks as they load, and the pad grid's launch quantize at start. */
  readonly quantize: { readonly deck: boolean; readonly launch: Quantize };
  /** The interface size: automatic by window size, or a fixed zoom in percent. */
  readonly uiScale: UiScale;
}

export const DEFAULT_PREFERENCES: Preferences = {
  keys: {},
  waveformColour: "auto",
  autoGain: { on: true, targetLufs: TARGET_LUFS.default },
  quantize: { deck: true, launch: "bar" },
  uiScale: "auto",
};

export interface PreferencesState {
  readonly profile: string;
  readonly preferences: Preferences;
  readonly loaded: boolean;
  /** A read or write that failed, said in words; the defaults (or the last good values) stay in use. */
  readonly problem: string | null;
}

const MODS: readonly ShortcutMod[] = ["primary", "shift", "alt"];
const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

function readChord(value: unknown): KeyChord | null | undefined {
  if (value === null) return null;
  if (!isRecord(value) || typeof value.code !== "string" || typeof value.key !== "string" || !Array.isArray(value.mods)) return undefined;
  const mods = value.mods.filter((mod): mod is ShortcutMod => MODS.includes(mod as ShortcutMod));
  return { code: value.code, key: value.key, mods };
}

/** Reads a stored preferences document leniently: each field that is missing or wrong falls back to its default (like themes). */
export function readPreferences(text: string): Preferences {
  const raw: unknown = JSON.parse(text);
  if (!isRecord(raw) || raw.v !== 1) throw new Error("not a Studio preferences document");
  const keys: Record<string, KeyChord | null> = {};
  if (isRecord(raw.keys)) {
    for (const [id, value] of Object.entries(raw.keys)) {
      const chord = readChord(value);
      if (chord !== undefined) keys[id] = chord;
    }
  }
  const colour = WAVEFORM_COLOUR_DEFAULTS.includes(raw.waveform_colour as WaveformColourDefault) ? (raw.waveform_colour as WaveformColourDefault) : DEFAULT_PREFERENCES.waveformColour;
  const gain = isRecord(raw.auto_gain) ? raw.auto_gain : {};
  const target = typeof gain.target_lufs === "number" && gain.target_lufs >= TARGET_LUFS.min && gain.target_lufs <= TARGET_LUFS.max ? gain.target_lufs : TARGET_LUFS.default;
  const quantize = isRecord(raw.quantize) ? raw.quantize : {};
  return {
    keys,
    waveformColour: colour,
    autoGain: { on: typeof gain.on === "boolean" ? gain.on : DEFAULT_PREFERENCES.autoGain.on, targetLufs: target },
    quantize: {
      deck: typeof quantize.deck === "boolean" ? quantize.deck : DEFAULT_PREFERENCES.quantize.deck,
      launch: QUANTIZE_VALUES.includes(quantize.launch as Quantize) ? (quantize.launch as Quantize) : DEFAULT_PREFERENCES.quantize.launch,
    },
    uiScale: UI_SCALES.includes(raw.ui_scale as UiScale) ? (raw.ui_scale as UiScale) : DEFAULT_PREFERENCES.uiScale,
  };
}

export function writePreferences(preferences: Preferences): string {
  return JSON.stringify({
    v: 1, keys: preferences.keys, waveform_colour: preferences.waveformColour,
    auto_gain: { on: preferences.autoGain.on, target_lufs: preferences.autoGain.targetLufs }, quantize: preferences.quantize,
    ui_scale: preferences.uiScale,
  }, null, 2);
}

/**
 * docs/analysis.md `loudness::gain_db` for another target: `d = target − integrated`; a boost never pushes peaks over −1 dBTP; clamped to
 * −24…+12; null without a loudness measurement.
 */
export function autoGainDb(integratedLufs: number | null, truePeakDb: number, targetLufs: number): number | null {
  if (integratedLufs === null || !Number.isFinite(integratedLufs)) return null;
  let gain = targetLufs - integratedLufs;
  if (gain > 0) gain = Math.min(gain, Math.max(0, -1 - truePeakDb));
  return Math.max(-24, Math.min(12, gain));
}

/** The stored document's name for a profile (`settings/prefs-<profile>.json`), kept inside the document store's name rules. */
export const preferencesName = (profile: string): string => `prefs-${profile}`.slice(0, 64).replace(/[ .]+$/, "");

/** Per-profile preferences: read when the active profile changes, written on every change. */
export class PreferencesController {
  readonly state: Store<PreferencesState>;
  private stopProfiles: (() => void) | null = null;
  private reading = 0;

  constructor(private readonly documents: DocumentStore, private readonly profiles: ProfileController) {
    this.state = new Store<PreferencesState>({ profile: profiles.state.get().active, preferences: DEFAULT_PREFERENCES, loaded: false, problem: null });
  }

  /** Reads the active profile's preferences and follows profile switches. Returns the stop. */
  start(): () => void {
    if (!this.stopProfiles) {
      let shown = this.profiles.state.get().active;
      void this.load(shown);
      const stop = this.profiles.state.subscribe(() => {
        const active = this.profiles.state.get().active;
        if (active === shown) return;
        shown = active;
        void this.load(active);
      });
      this.stopProfiles = () => {
        stop();
        this.stopProfiles = null;
      };
    }
    return this.stopProfiles;
  }

  async load(profile: string): Promise<void> {
    const ticket = (this.reading += 1);
    let preferences = DEFAULT_PREFERENCES;
    let problem: string | null = null;
    try {
      const text = await this.documents.read("settings", preferencesName(profile));
      if (text !== null) preferences = readPreferences(text);
    } catch (error) {
      problem = `Preferences of "${profile}" could not be read: ${message(error)}. Using the defaults.`;
    }
    if (ticket !== this.reading) return;
    this.state.set({ profile, preferences, loaded: true, problem });
  }

  /** Changes and saves the active profile's preferences. */
  async update(change: (preferences: Preferences) => Preferences): Promise<void> {
    const { profile } = this.state.get();
    const preferences = change(this.state.get().preferences);
    this.state.update((state) => ({ ...state, preferences, problem: null }));
    try {
      await this.documents.write("settings", preferencesName(profile), writePreferences(preferences));
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `Preferences of "${profile}" could not be saved: ${message(error)}` }));
    }
  }
}

const controllers = new WeakMap<ProfileController, PreferencesController>();

/** The one preferences controller of a window (keyed by its profile controller), started on first use. */
export function preferencesFor(services: { readonly documents: DocumentStore; readonly profiles: ProfileController }): PreferencesController {
  let controller = controllers.get(services.profiles);
  if (!controller) {
    controller = new PreferencesController(services.documents, services.profiles);
    controllers.set(services.profiles, controller);
    controller.start();
  }
  return controller;
}
