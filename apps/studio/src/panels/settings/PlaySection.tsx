import { SegmentedControl, Slider } from "@mint-studio/ui";
import type { Quantize } from "../../bridge/engine";
import { QUANTIZE_VALUES } from "../../bridge/engine";
import { useServices, useStore } from "../../services";
import { useProfileSettings } from "../../workspace/useProfile";
import { useWorkspace } from "../../workspace/WorkspaceContext";
import { COLOUR_LABEL } from "../../components/laneModel";
import { preferencesFor, TARGET_LUFS, WAVEFORM_COLOUR_DEFAULTS, type WaveformColourDefault } from "./preferences";

const QUANTIZE_LABEL: Readonly<Record<Quantize, string>> = { off: "Off", beat: "Beat", bar: "Bar", "2bars": "2 bars", "4bars": "4 bars" };
const COLOUR_TEXT = (mode: WaveformColourDefault) => (mode === "auto" ? "Automatic" : COLOUR_LABEL[mode]);
const COLOUR_HINT: Readonly<Record<WaveformColourDefault, string>> = {
  auto: "Three-band until a song's stems are split, then stems.",
  "three-band": "Lows, mids and highs of the mix in the bass, drums and text colours.",
  stems: "Vocals, drums, bass and music stacked in their stem colours (three-band until split).",
  mono: "One colour, peak and body.",
};

/** Decks and playing: deck count, waveform colour, auto-gain target, quantize defaults. Kept per profile. */
export function PlaySection() {
  const services = useServices();
  const workspace = useWorkspace();
  const settings = useProfileSettings();
  const preferences = preferencesFor(services);
  const prefs = useStore(preferences.state, (state) => state.preferences);
  const problem = useStore(preferences.state, (state) => state.problem);
  const set = (change: (current: typeof prefs) => typeof prefs) => void preferences.update(change);
  return (
    <div className="settings-stack">
      {problem ? <p className="settings-line" role="alert"><span className="settings-error">{problem}</span></p> : null}
      <div className="settings-pair">
        <div>
          <p className="settings-label" id="set-decks">Decks</p>
          <p className="settings-help">Which decks show. The engine always has four; hidden decks keep playing.</p>
        </div>
        <SegmentedControl label="Decks" value={settings.decks} options={[{ value: 2, label: "2 decks" }, { value: 4, label: "4 decks" }]} onChange={(decks) => workspace.setDecks(decks)} />
      </div>
      <div className="settings-pair">
        <div>
          <p className="settings-label">Waveform colours</p>
          <p className="settings-help">{COLOUR_HINT[prefs.waveformColour]} Each lane can still switch in its menu.</p>
        </div>
        <label className="field">
          <span className="visually-hidden">Waveform colours</span>
          <select className="studio-input" value={prefs.waveformColour} onChange={(event) => set((current) => ({ ...current, waveformColour: event.target.value as WaveformColourDefault }))}>
            {WAVEFORM_COLOUR_DEFAULTS.map((mode) => <option key={mode} value={mode}>{COLOUR_TEXT(mode)}</option>)}
          </select>
        </label>
      </div>
      <div className="settings-pair">
        <div>
          <p className="settings-label">Auto-gain</p>
          <p className="settings-help">Sets each deck's trim on load so songs play at the same loudness, never pushing peaks over −1 dBTP.</p>
        </div>
        <SegmentedControl label="Auto-gain" value={prefs.autoGain.on ? "on" : "off"} options={[{ value: "on", label: "On" }, { value: "off", label: "Off" }]} onChange={(on) => set((current) => ({ ...current, autoGain: { ...current.autoGain, on: on === "on" } }))} />
      </div>
      <div className="settings-pair" data-disabled={!prefs.autoGain.on || undefined}>
        <div>
          <p className="settings-label">Loudness target</p>
          <p className="settings-help settings-num">{prefs.autoGain.targetLufs} LUFS{prefs.autoGain.targetLufs === TARGET_LUFS.default ? " (default)" : ""}</p>
        </div>
        <Slider
          label="Loudness target" value={prefs.autoGain.targetLufs} min={TARGET_LUFS.min} max={TARGET_LUFS.max} step={1} defaultValue={TARGET_LUFS.default}
          valueText={`${prefs.autoGain.targetLufs} LUFS`} disabled={!prefs.autoGain.on}
          onChange={(targetLufs) => set((current) => ({ ...current, autoGain: { ...current.autoGain, targetLufs: Math.round(targetLufs) } }))}
        />
      </div>
      <div className="settings-pair">
        <div>
          <p className="settings-label">Deck quantize</p>
          <p className="settings-help">Whether a deck starts with quantize on: cues, loops and beat jumps land on the beat.</p>
        </div>
        <SegmentedControl label="Deck quantize" value={prefs.quantize.deck ? "on" : "off"} options={[{ value: "on", label: "On" }, { value: "off", label: "Off" }]} onChange={(on) => set((current) => ({ ...current, quantize: { ...current.quantize, deck: on === "on" } }))} />
      </div>
      <div className="settings-pair">
        <div>
          <p className="settings-label">Pad launch quantize</p>
          <p className="settings-help">Where pads start when launched, until changed above the pad grid.</p>
        </div>
        <SegmentedControl label="Pad launch quantize" value={prefs.quantize.launch} options={QUANTIZE_VALUES.map((value) => ({ value, label: QUANTIZE_LABEL[value] }))} onChange={(launch) => set((current) => ({ ...current, quantize: { ...current.quantize, launch } }))} />
      </div>
    </div>
  );
}
