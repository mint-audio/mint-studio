import { Knob, Slider } from "@mint-studio/ui";
import { useRef, type ComponentType } from "react";
import { STEM_NAMES, type DeckId, type EngineCommand, type FxSlot, type StemName } from "../../bridge/engine";
import { DECK_LETTER, gainDb, STEM_LABEL } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useServices, useStudio } from "../../services";
import { FX_SLOTS } from "../../state/fx";
import { atAutoGain, autoGainDb, control, faderText, filterShort, filterText, formatDb, numberOf, sideText, xfadeSide, type StripPage } from "./mixerModel";
import { MixerMeter } from "./MixerMeter";
import { useScrollEdges } from "./useScrollEdges";

const BANDS = [
  { band: "high", name: "high", text: "Hi" },
  { band: "mid", name: "mid", text: "Mid" },
  { band: "low", name: "low", text: "Low" },
] as const;

const STEM_SHORT: Record<StemName, string> = { voice: "Vox", drums: "Drm", bass: "Bass", rest: "Mus" };

interface CellProps {
  readonly deck: DeckId;
  /** Why the strip's controls are off (no song), for the hint bar; null when they work. */
  readonly off: string | null;
}

function useSend() {
  const { studio } = useServices();
  return (command: EngineCommand) => void studio.command(command);
}

function useControl(path: string) {
  return useStudio((state) => state.controls[path]);
}

function EqPage({ deck, off }: CellProps) {
  const send = useSend();
  const letter = DECK_LETTER[deck];
  return (
    <>
      {BANDS.map(({ band, name, text }) => <EqRow key={band} deck={deck} off={off} band={band} name={name} text={text} letter={letter ?? ""} send={send} />)}
      <FilterRow deck={deck} off={off} />
    </>
  );
}

function EqRow({ deck, off, band, name, text, letter, send }: CellProps & { band: "high" | "mid" | "low"; name: string; text: string; letter: string; send: (command: EngineCommand) => void }) {
  const gain = numberOf(useControl(control(deck, `eq.${band}`)), 1);
  const killed = useControl(control(deck, `eq.${band}.kill`)) === true;
  return (
    <div className="mx-row" data-hint-disabled={off ?? undefined}>
      <Knob
        label={`EQ ${name}, deck ${letter}`}
        value={gain}
        min={0}
        max={1.5}
        defaultValue={1}
        step={0.01}
        bipolar
        killed={killed}
        disabled={off !== null}
        size="sm"
        valueText={`${text}, ${killed ? "killed" : gainDb(gain)}`}
        onChange={(value) => send({ cmd: "deck.eq", deck, band, gain: value })}
      />
      <span className="mx-caption mx-value" aria-hidden="true"><span className="mx-key-value">{killed ? "Killed" : gainDb(gain)}</span></span>
      <button
        type="button"
        className="mx-key mx-kill"
        aria-pressed={killed}
        aria-label={`Kill ${name}, deck ${letter}`}
        disabled={off !== null}
        data-hint={`Kill the ${name} band of deck ${letter}`}
        onClick={() => send({ cmd: "deck.eq.kill", deck, band, on: !killed })}
      >
        {killed ? <Icon name="x" size={12} /> : null}
        <span className="mx-key-label">{text}</span>
      </button>
    </div>
  );
}

function FilterRow({ deck, off }: CellProps) {
  const send = useSend();
  const letter = DECK_LETTER[deck] ?? "";
  const filter = numberOf(useControl(control(deck, "filter")), 0);
  return (
    <div className="mx-row mx-row-filter" data-hint-disabled={off ?? undefined}>
      <Knob
        label={`Filter, deck ${letter}`}
        value={filter}
        min={-1}
        max={1}
        defaultValue={0}
        step={0.01}
        bipolar
        color="--studio-accent"
        disabled={off !== null}
        size="sm"
        valueText={filterText(filter)}
        onChange={(value) => send({ cmd: "deck.filter", deck, value })}
      />
      <span className="mx-caption" aria-hidden="true"><span className="mx-key-name">Filter</span><span className="mx-key-value">{filterShort(filter)}</span></span>
    </div>
  );
}

function GainPage({ deck, off }: CellProps) {
  const send = useSend();
  const letter = DECK_LETTER[deck] ?? "";
  const hasTrim = useStudio((state) => state.features.includes("trim"));
  const trim = useStudio((state) => numberOf(state.controls[control(deck, "trim")], state.decks[deck].transport.trimDb));
  const auto = useStudio((state) => autoGainDb(state.decks[deck].analysis?.loudness.gain_db));
  const gain = numberOf(useControl(control(deck, "gain")), 1);
  const isAuto = atAutoGain(trim, auto);
  const trimOff = off ?? (hasTrim ? null : "This engine has no trim stage");
  const autoOff = trimOff ?? (auto === null ? "No loudness analysis for this song, so there is no auto-gain" : null);
  return (
    <>
      <div className="mx-row" data-hint-disabled={trimOff ?? undefined}>
        <Knob
          label={`Trim, deck ${letter}`}
          value={trim}
          min={-24}
          max={24}
          defaultValue={auto ?? 0}
          step={0.1}
          bipolar
          disabled={trimOff !== null}
          size="sm"
          valueText={`Trim, ${formatDb(trim)}${isAuto ? ", auto-gain" : ""}`}
          onChange={(value) => send({ cmd: "deck.trim", deck, gain_db: Math.round(value * 10) / 10 })}
        />
        <span className="mx-caption" aria-hidden="true"><span className="mx-key-name">Trim</span><span className="mx-key-value">{formatDb(trim)}</span></span>
        <button
          type="button"
          className="mx-key mx-auto"
          aria-pressed={isAuto}
          aria-label={`Auto-gain, deck ${letter}`}
          disabled={autoOff !== null}
          data-hint={auto === null ? "Set trim to the auto-gain" : `Set trim to the auto-gain from loudness analysis, ${formatDb(auto)}`}
          data-hint-disabled={autoOff ?? undefined}
          onClick={() => auto !== null && send({ cmd: "deck.trim", deck, gain_db: auto })}
        >
          Auto
        </button>
      </div>
      <div className="mx-row" data-hint-disabled={off ?? undefined}>
        <Knob
          label={`Gain, deck ${letter}`}
          value={gain}
          min={0}
          max={1.5}
          defaultValue={1}
          step={0.01}
          bipolar
          disabled={off !== null}
          size="sm"
          valueText={`Gain, ${gainDb(gain)}`}
          onChange={(value) => send({ cmd: "mixer.deck.gain", deck, gain: value })}
        />
        <span className="mx-caption" aria-hidden="true"><span className="mx-key-name">Gain</span><span className="mx-key-value">{gainDb(gain)}</span></span>
      </div>
    </>
  );
}

function FxSend({ deck, slot, off, send }: CellProps & { slot: FxSlot; send: (command: EngineCommand) => void }) {
  const letter = DECK_LETTER[deck] ?? "";
  const on = useControl(control(deck, `fx.${slot}.on`)) === true;
  const unit = useStudio((state) => state.fx.decks[deck][slot].unit);
  const name = useStudio((state) => (unit === null ? null : state.fx.catalog?.find((one) => one.id === unit)?.name ?? unit));
  const why = off ?? (name === null ? `Effect slot ${slot} of deck ${letter} is empty: choose an effect in the Effects panel` : null);
  return (
    <button
      type="button"
      className="mx-key mx-send"
      aria-pressed={on}
      aria-label={`Effect ${slot}${name ? ` (${name})` : ", empty"}, deck ${letter}`}
      disabled={why !== null}
      data-hint={name ? `Send deck ${letter} through effect slot ${slot}: ${name}` : undefined}
      data-hint-disabled={why ?? undefined}
      onClick={() => send({ cmd: "deck.fx.on", deck, slot, on: !on })}
    >
      <span className="mx-key-name">FX{slot}</span>
      <span className="mx-key-value">{name ?? "Empty"}</span>
    </button>
  );
}

function RoutePage({ deck, off }: CellProps) {
  const send = useSend();
  const letter = DECK_LETTER[deck] ?? "";
  const side = xfadeSide(useControl(control(deck, "xfade")));
  return (
    <>
      <div className="mx-row mx-row-sends" role="group" aria-label={`Effect sends, deck ${letter}`}>
        {FX_SLOTS.map((slot) => <FxSend key={slot} deck={deck} slot={slot} off={off} send={send} />)}
      </div>
      <div className="mx-row mx-xfade" role="group" aria-label={`Crossfader assign, deck ${letter}`} data-hint-disabled={off ?? undefined}>
        {(["left", "right"] as const).map((one) => {
          const name = one === "left" ? "A" : "B";
          return (
            <button
              key={one}
              type="button"
              className="mx-key"
              aria-pressed={side === one}
              aria-label={`Crossfader side ${name}, deck ${letter}`}
              disabled={off !== null}
              data-hint={side === one ? `Take deck ${letter} off the crossfader (through)` : `Put deck ${letter} on crossfader side ${name}`}
              onClick={() => send({ cmd: "mixer.deck.xfade", deck, side: side === one ? "center" : one })}
            >
              XF {name}
            </button>
          );
        })}
      </div>
    </>
  );
}

function StemRow({ deck, stem, off, send }: CellProps & { stem: StemName; send: (command: EngineCommand) => void }) {
  const letter = DECK_LETTER[deck] ?? "";
  const gain = numberOf(useControl(control(deck, `stem.${stem}.gain`)), 1);
  const killed = useControl(control(deck, `stem.${stem}.kill`)) === true;
  return (
    <div className="mx-row" data-stem={stem} data-hint-disabled={off ?? undefined}>
      <Knob
        label={`${STEM_LABEL[stem]} level, deck ${letter}`}
        value={gain}
        min={0}
        max={1.5}
        defaultValue={1}
        step={0.01}
        killed={killed}
        disabled={off !== null}
        color={`--studio-stem-${stem}`}
        size="sm"
        valueText={`${STEM_LABEL[stem]}, ${killed ? "killed" : gainDb(gain)}`}
        onChange={(value) => send({ cmd: "deck.stem.gain", deck, stem, gain: value })}
      />
      <span className="mx-caption mx-value" aria-hidden="true"><span className="mx-key-value">{killed ? "Killed" : gainDb(gain)}</span></span>
      <button
        type="button"
        className="mx-key mx-kill mx-stem-kill"
        aria-pressed={killed}
        aria-label={`Kill ${STEM_LABEL[stem]}, deck ${letter}`}
        disabled={off !== null}
        data-hint={`Kill the ${STEM_LABEL[stem].toLowerCase()} of deck ${letter}`}
        onClick={() => send({ cmd: "deck.stem.kill", deck, stem, on: !killed })}
      >
        {killed ? <Icon name="x" size={12} /> : <i className="mx-stem-dot" aria-hidden="true" />}
        <span className="mx-key-label">{STEM_SHORT[stem]}</span>
      </button>
    </div>
  );
}

function StemsPage({ deck, off }: CellProps) {
  const send = useSend();
  const mixOnly = useStudio((state) => state.decks[deck].stage === "ready" && state.decks[deck].transport.stems === null);
  const why = off ?? (mixOnly ? `Deck ${DECK_LETTER[deck]} plays the mix only: split its stems to control them` : null);
  return <>{STEM_NAMES.map((stem) => <StemRow key={stem} deck={deck} stem={stem} off={why} send={send} />)}</>;
}

const PAGE_VIEW: Record<StripPage, ComponentType<CellProps>> = { eq: EqPage, gain: GainPage, route: RoutePage, stems: StemsPage };
const PAGE_NAME: Record<StripPage, string> = { eq: "EQ and filter", gain: "Trim and gain", route: "Routing", stems: "Stems" };

/**
 * One channel, laid out like a hardware strip turned on its side: the head (deck and crossfader side) over the page's controls on
 * the left, and on the right the channel fader with its meter filling the strip's full height. In Booth the headphone cue carries
 * the deck letter and tops the fader column, so the fader gets every other pixel of the strip's height; a Booth strip too narrow
 * for the page beside the fader stacks them, fader last, so every channel fader stays on screen.
 */
export function Strip({ deck, page }: { deck: DeckId; page: StripPage }) {
  const { studio } = useServices();
  const letter = DECK_LETTER[deck] ?? "";
  const loaded = useStudio((state) => state.decks[deck].stage === "ready");
  const fader = numberOf(useControl(control(deck, "fader")), 1);
  const pfl = useControl(control(deck, "pfl")) === true;
  const side = xfadeSide(useControl(control(deck, "xfade")));
  const off = loaded ? null : `Deck ${letter} has no song`;
  const Page = PAGE_VIEW[page];
  const pageRef = useRef<HTMLDivElement>(null);
  useScrollEdges(pageRef, page);
  return (
    <section className="mx-strip" data-deck={deck} data-off={off ? "" : undefined} aria-label={`Channel ${letter}${loaded ? "" : " (no song)"}`}>
      <div className="mx-strip-body">
        <div className="mx-head" aria-hidden="true">
          <span className="deck-chip" data-deck={deck}>{letter}</span>
          <span className="mx-side" data-side={side} title={side === "center" ? "Not on the crossfader (through)" : `On crossfader side ${side === "left" ? "A" : "B"}`}>{sideText(side)}</span>
        </div>
        <div className="mx-page-cell">
          <div ref={pageRef} className="mx-page" role="group" aria-label={`${PAGE_NAME[page]}, deck ${letter}`} data-page={page}>
            <Page deck={deck} off={off} />
          </div>
        </div>
        <div className="mx-channel" data-hint-disabled={off ?? undefined}>
          <div className="mx-fader-body">
            <MixerMeter pick={(frame) => frame?.decks[deck]?.peak} />
            <Slider
              label={`Channel fader, deck ${letter}`}
              value={fader}
              min={0}
              max={1}
              step={0.01}
              defaultValue={1}
              variant="fader"
              orientation="vertical"
              disabled={off !== null}
              valueText={faderText(letter, fader)}
              onChange={(value) => void studio.command({ cmd: "mixer.deck.fader", deck, value })}
            />
          </div>
          <button
            type="button"
            className="mx-key mx-pfl"
            aria-pressed={pfl}
            aria-label={`Headphone cue, deck ${letter}`}
            disabled={off !== null}
            data-hint={`Send deck ${letter} to the headphones (PFL)`}
            onClick={() => void studio.command({ cmd: "mixer.cue.route", deck, on: !pfl })}
          >
            <span className="deck-chip mx-pfl-chip" data-deck={deck} aria-hidden="true">{letter}</span>
            <Icon name="headphones" size={15} />
          </button>
        </div>
      </div>
    </section>
  );
}
