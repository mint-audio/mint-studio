import { Knob, Slider } from "@mint-studio/ui";
import type { CrossfaderCurve, DeckId } from "../bridge/engine";
import { DECK_LETTER, gainDb } from "../components/format";
import { Icon } from "../components/Icon";
import { LevelMeter } from "../components/LevelMeter";
import { PanelBody } from "../components/PanelBody";
import { useServices, useStudio } from "../services";
import { EngineGate } from "./EngineGate";

const EQ_BANDS = [
  { band: "high", caption: "Hi" },
  { band: "mid", caption: "Mid" },
  { band: "low", caption: "Low" },
] as const;
const CURVES: readonly { readonly curve: CrossfaderCurve; readonly label: string }[] = [
  { curve: "constant_power", label: "Blend" },
  { curve: "smooth", label: "Linear" },
  { curve: "sharp", label: "Sharp" },
  { curve: "cut", label: "Cut" },
];

const control = (deck: DeckId, name: string) => `deck.${deck}.${name}`;

function filterText(value: number): string {
  if (Math.abs(value) < 0.005) return "Filter off";
  return `${value < 0 ? "Low-pass" : "High-pass"} ${Math.round(Math.abs(value) * 100)}%`;
}

function EqBand({ deck, band, caption, disabled }: { deck: DeckId; band: "high" | "mid" | "low"; caption: string; disabled: boolean }) {
  const { studio } = useServices();
  const value = useStudio((state) => Number(state.controls[control(deck, `eq.${band}`)] ?? 1));
  const killed = useStudio((state) => state.controls[control(deck, `eq.${band}.kill`)] === true);
  const letter = DECK_LETTER[deck];
  return (
    <div className="eq-band">
      <Knob
        label={`EQ ${caption}, deck ${letter}`}
        value={value}
        min={0}
        max={1.5}
        defaultValue={1}
        step={0.01}
        bipolar
        killed={killed}
        disabled={disabled}
        size="sm"
        valueText={`${caption}, ${killed ? "killed" : gainDb(value)}`}
        onChange={(gain) => void studio.command({ cmd: "deck.eq", deck, band, gain })}
      />
      <button type="button" className="eq-kill" aria-pressed={killed} disabled={disabled} aria-label={`Kill ${caption}, deck ${letter}`} onClick={() => void studio.command({ cmd: "deck.eq.kill", deck, band, on: !killed })}>
        {caption}
      </button>
    </div>
  );
}

function Strip({ deck }: { deck: DeckId }) {
  const { studio } = useServices();
  const loaded = useStudio((state) => state.decks[deck].stage === "ready");
  const trim = useStudio((state) => Number(state.controls[control(deck, "gain")] ?? 1));
  const fader = useStudio((state) => Number(state.controls[control(deck, "fader")] ?? 1));
  const filter = useStudio((state) => Number(state.controls[control(deck, "filter")] ?? 0));
  const pfl = useStudio((state) => state.controls[control(deck, "pfl")] === true);
  const side = useStudio((state) => String(state.controls[control(deck, "xfade")] ?? "center"));
  const letter = DECK_LETTER[deck]!;
  const disabled = !loaded;
  return (
    <section className="strip" data-deck={deck} aria-label={`Channel ${letter}${loaded ? "" : " (no song)"}`}>
      <div className="strip-main">
        <div className="strip-knobs">
          <Knob label={`Trim, deck ${letter}`} caption="Trim" value={trim} min={0} max={1.5} defaultValue={1} step={0.01} bipolar size="sm" disabled={disabled} valueText={`Trim, ${gainDb(trim)}`} onChange={(gain) => void studio.command({ cmd: "mixer.deck.gain", deck, gain })} />
          {EQ_BANDS.map(({ band, caption }) => <EqBand key={band} deck={deck} band={band} caption={caption} disabled={disabled} />)}
          <Knob
            label={`Filter, deck ${letter}`}
            caption="Filter"
            value={filter}
            min={-1}
            max={1}
            defaultValue={0}
            step={0.01}
            bipolar
            size="sm"
            color="--studio-accent"
            disabled={disabled}
            valueText={filterText(filter)}
            onChange={(value) => void studio.command({ cmd: "deck.filter", deck, value })}
          />
        </div>
        <div className="strip-fader">
          <span className="deck-chip" data-deck={deck}>{letter}</span>
          <div className="strip-fader-body">
            <Slider
              label={`Channel fader, deck ${letter}`}
              value={fader}
              min={0}
              max={1}
              step={0.005}
              defaultValue={1}
              variant="fader"
              orientation="vertical"
              disabled={disabled}
              valueText={`Channel ${letter}, ${Math.round(fader * 100)}%`}
              onChange={(value) => void studio.command({ cmd: "mixer.deck.fader", deck, value })}
            />
            <LevelMeter pick={(frame) => frame?.decks[deck]?.peak} />
          </div>
          <button type="button" className="studio-button pfl" aria-pressed={pfl} aria-label={`Headphone cue, deck ${letter}`} title="Send to headphones (cue)" onClick={() => void studio.command({ cmd: "mixer.cue.route", deck, on: !pfl })}>
            <Icon name="headphones" size={15} />
          </button>
        </div>
      </div>
      <div className="xfade-assign" role="radiogroup" aria-label={`Crossfader side, deck ${letter}`}>
        {(["left", "center", "right"] as const).map((one) => (
          <button key={one} type="button" role="radio" aria-checked={side === one} aria-label={one === "center" ? "Through (not on the crossfader)" : `Crossfader side ${one === "left" ? "A" : "B"}`} onClick={() => void studio.command({ cmd: "mixer.deck.xfade", deck, side: one })}>
            {one === "left" ? "A" : one === "right" ? "B" : "THRU"}
          </button>
        ))}
      </div>
    </section>
  );
}

function MasterSection() {
  const { studio } = useServices();
  const master = useStudio((state) => Number(state.controls["mixer.master.gain"] ?? 1));
  const cueMix = useStudio((state) => Number(state.controls["mixer.cue.mix"] ?? 0.5));
  const cueGain = useStudio((state) => Number(state.controls["mixer.cue.gain"] ?? 1));
  return (
    <section className="master" aria-label="Master and headphones">
      <span className="section-label">Master</span>
      <Knob label="Master level" caption="Level" value={master} min={0} max={1.5} defaultValue={1} step={0.01} size="md" valueText={`Master, ${gainDb(master)}`} onChange={(gain) => void studio.command({ cmd: "mixer.master.gain", gain })} />
      <LevelMeter pick={(frame) => frame?.master} className="level-meter-master" />
      <span className="section-label"><Icon name="headphones" size={14} /> Cue</span>
      <Knob label="Headphone mix, cue to master" caption="Mix" value={cueMix} min={0} max={1} defaultValue={0.5} step={0.01} size="sm" valueText={`Headphones ${Math.round((1 - cueMix) * 100)}% cue, ${Math.round(cueMix * 100)}% master`} onChange={(value) => void studio.command({ cmd: "mixer.cue.mix", value })} />
      <Knob label="Headphone level" caption="Level" value={cueGain} min={0} max={1.5} defaultValue={1} step={0.01} size="sm" valueText={`Headphones, ${gainDb(cueGain)}`} onChange={(gain) => void studio.command({ cmd: "mixer.cue.gain", gain })} />
    </section>
  );
}

function Crossfader() {
  const { studio } = useServices();
  const value = useStudio((state) => Number(state.controls["mixer.crossfader"] ?? 0));
  const curve = useStudio((state) => String(state.controls["mixer.crossfader.curve"] ?? "constant_power"));
  const side = Math.abs(value) < 0.005 ? "centered" : `${Math.round(Math.abs(value) * 100)}% toward deck ${value < 0 ? "A" : "B"}`;
  return (
    <div className="crossfader">
      <span className="deck-chip" data-deck={1}>A</span>
      <Slider label="Crossfader" value={value} min={-1} max={1} step={0.01} defaultValue={0} variant="fader" valueText={`Crossfader ${side}`} onChange={(next) => void studio.command({ cmd: "mixer.crossfader", value: next })} />
      <span className="deck-chip" data-deck={2}>B</span>
      <label className="curve">
        <span className="visually-hidden">Crossfader curve</span>
        <select className="studio-input" value={curve} onChange={(event) => void studio.command({ cmd: "mixer.crossfader.curve", curve: event.target.value as CrossfaderCurve })}>
          {CURVES.map((one) => <option key={one.curve} value={one.curve}>{one.label}</option>)}
        </select>
      </label>
    </div>
  );
}

export function MixerPanel() {
  return (
    <PanelBody label="Mixer" className="mixer">
      <EngineGate what="The mixer">
        <div className="mixer-desk">
          <Strip deck={1} />
          <MasterSection />
          <Strip deck={2} />
        </div>
        <Crossfader />
      </EngineGate>
    </PanelBody>
  );
}
