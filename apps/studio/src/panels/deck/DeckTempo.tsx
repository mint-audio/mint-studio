import { Slider } from "@mint-studio/ui";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER, formatSigned, formatTempo } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useStudio } from "../../services";
import { masterDeck, type DeckSlot } from "../../state/studio";
import { DeckButton } from "./DeckButton";
import { TEMPO_RANGES, dbText, deckKey, heardKey, keyMatchShift } from "./deckModel";
import { useDeckView } from "./deckView";
import type { DeckAnalysis } from "./useDeckData";
import { useDeckRun } from "./useDeckData";

/** The tempo fader with its range, the tempo in percent, and key lock. */
export function DeckTempo({ deck, slot, orientation }: { deck: DeckId; slot: DeckSlot; orientation: "horizontal" | "vertical" }) {
  const run = useDeckRun(deck);
  const [view, setView] = useDeckView(deck);
  const { transport } = slot;
  const range = view.tempoRange;
  const letter = DECK_LETTER[deck];
  const shown = Math.max(1 - range, Math.min(1 + range, transport.tempoRatio));
  const nextRange = TEMPO_RANGES[(TEMPO_RANGES.indexOf(range) + 1) % TEMPO_RANGES.length]!;
  return (
    <div className="deck-tempo" data-orientation={orientation} role="group" aria-label={`Tempo, deck ${letter}`}>
      <DeckButton className="deck-tempo-range" label={`Tempo range ±${range * 100}%, deck ${letter}: change to ±${nextRange * 100}%`} onClick={() => setView({ tempoRange: nextRange })}>
        ±{range * 100}
      </DeckButton>
      <Slider
        label={`Tempo, deck ${letter}`}
        value={shown}
        min={1 - range}
        max={1 + range}
        step={range / 800}
        defaultValue={1}
        variant="fader"
        orientation={orientation}
        inverted={orientation === "vertical"}
        className="deck-tempo-fader"
        valueText={`Tempo ${formatTempo(transport.tempoRatio)}${transport.bpm === null ? ", no grid" : `, ${transport.bpm.toFixed(2)} BPM`}`}
        onChange={(ratio) => void run("deck.tempo", { deck, ratio })}
      />
      <span className="deck-tempo-value deck-num">{formatTempo(transport.tempoRatio)}</span>
      <DeckButton
        label={`Key lock, deck ${letter}: ${transport.keylock ? "on" : "off"}`}
        command="deck.keylock"
        pressed={transport.keylock}
        onClick={() => void run("deck.keylock", { deck, on: !transport.keylock })}
      >
        <Icon name="keylock" size={16} />
      </DeckButton>
    </div>
  );
}

/** Key shift by semitones and key match to the master deck (DESIGN.md, Deck: Key match). */
export function DeckKey({ deck, slot, analysis }: { deck: DeckId; slot: DeckSlot; analysis: DeckAnalysis }) {
  const run = useDeckRun(deck);
  const master = useStudio(masterDeck);
  const masterSlot = useStudio((state) => (master === null ? null : state.decks[master]));
  const letter = DECK_LETTER[deck];
  const pitch = slot.transport.pitchSemitones;
  const own = deckKey(slot, analysis.state === "ready" ? analysis.result : null);
  const target = masterSlot && master !== deck && masterSlot.stage === "ready" ? heardKey(masterSlot, deckKey(masterSlot, masterSlot.analysis)) : null;
  const shift = keyMatchShift(own, target);
  const matchReason = master === null || master === deck ? "Key match needs another deck as master" : !own ? "This deck's key is unknown" : !target ? `The key of deck ${DECK_LETTER[master]} is unknown` : null;
  const set = (semitones: number) => void run("deck.pitch", { deck, semitones: Math.max(-12, Math.min(12, semitones)) });
  const matched = shift !== null && slot.transport.keylock && Math.round(pitch) === shift;
  return (
    <div className="deck-cluster deck-keys" role="group" aria-label={`Key, deck ${letter}`}>
      <DeckButton label={`Key down a semitone, deck ${letter}`} command="deck.pitch" onClick={() => set(Math.round(pitch) - 1)}><Icon name="minus" size={14} /></DeckButton>
      <DeckButton className="deck-key-value" label={`Key shift ${formatSigned(pitch, 0)} semitones, deck ${letter}: reset`} command="deck.pitch" onClick={() => set(0)}>
        <span className="deck-two-line">
          <span className="deck-num">{formatSigned(pitch, 0)}</span>
          <span className="deck-button-sub">Key</span>
        </span>
      </DeckButton>
      <DeckButton label={`Key up a semitone, deck ${letter}`} command="deck.pitch" onClick={() => set(Math.round(pitch) + 1)}><Icon name="plus" size={14} /></DeckButton>
      <DeckButton
        className="deck-match"
        label={shift === null ? `Key match, deck ${letter}` : `Key match deck ${letter} to deck ${DECK_LETTER[master!]}: shift ${formatSigned(shift, 0)}`}
        pressed={matched}
        reason={matchReason}
        onClick={() => {
          if (shift === null) return;
          void run("deck.keylock", { deck, on: true }).then((response) => { if (response.ok) void run("deck.pitch", { deck, semitones: shift }); });
        }}
      >
        <span className="deck-two-line">
          <span>Match</span>
          <span className="deck-button-sub">{shift === null ? "—" : formatSigned(shift, 0)}</span>
        </span>
      </DeckButton>
    </div>
  );
}

/** Trim in dB and the analysis' auto-gain, as a header box: pressing applies auto-gain (the registry's `deck.trim.auto`). */
export function DeckTrim({ deck, slot, analysis }: { deck: DeckId; slot: DeckSlot; analysis: DeckAnalysis }) {
  const run = useDeckRun(deck);
  const letter = DECK_LETTER[deck];
  const auto = analysis.state === "ready" ? analysis.result.loudness.gain_db : null;
  const trim = slot.transport.trimDb;
  const isAuto = auto !== null && Math.abs(Math.max(-24, Math.min(24, auto)) - trim) < 0.05;
  const reason = analysis.state === "pending" ? "Measuring loudness…" : auto === null ? "No loudness measured for this track" : null;
  return (
    <DeckButton
      className="deck-box deck-trim"
      label={`Gain ${dbText(trim)}, deck ${letter}${isAuto ? ", auto-gain" : auto === null ? "" : `: apply auto-gain ${dbText(auto)}`}`}
      command="deck.trim.auto"
      reason={isAuto ? null : reason}
      onClick={() => { if (!isAuto) void run("deck.trim.auto", { deck }); }}
    >
      <span className="deck-label">Gain</span>
      <span className="deck-value deck-num">{dbText(trim).replace(" dB", "")}</span>
      <span className="deck-sub">{isAuto ? <><Icon name="check" size={12} /> auto</> : auto === null ? "dB" : `auto ${dbText(auto).replace(" dB", "")}`}</span>
    </DeckButton>
  );
}
