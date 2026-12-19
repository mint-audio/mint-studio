import { SegmentedControl } from "@mint-studio/ui";
import { useRef, useState, type CSSProperties, type ReactNode } from "react";
import type { Workspace } from "../../bridge/control";
import { STEM_NAMES, type DeckId, type FxSlot, type StemName } from "../../bridge/engine";
import type { StoredCue } from "../../bridge/library";
import { DECK_LETTER, STEM_LABEL, formatSigned, formatTime } from "../../components/format";
import { useServices, useStudio } from "../../services";
import { FX_SLOTS } from "../../state/fx";
import type { DeckSlot } from "../../state/studio";
import { useStemSetup } from "../set/stemSetup";
import { JUMP_PADS, KEY_SHIFTS, ROLL_SIZES, beatsLabel, cueColourPaint, stemsState } from "./deckModel";
import { PAD_MODES, PAD_MODE_LABEL, PAD_MODE_SHORT, useDeckView, type PadMode } from "./deckView";
import { useDeckRun, useKeyMatch, usePress, type DeckAnalysis } from "./useDeckData";

interface PadProps {
  readonly label: string;
  readonly main: string;
  readonly sub?: string | undefined;
  /** Small text in the top corners: the slot number (left) and a time or size (right). */
  readonly top?: string | undefined;
  readonly corner?: string | undefined;
  /** Lit: the pad holds something (a cue, a saved loop, a playing effect, the active roll). */
  readonly lit: boolean;
  /** An empty slot that a press fills: a dashed outline and a "+", no colour. */
  readonly empty?: boolean;
  /** 1–8: the cue colour token, used only while lit. */
  readonly tone?: number | undefined;
  /** A CSS colour (a stored cue colour or a stem colour property), replacing the tone. */
  readonly colour?: string | null | undefined;
  readonly reason?: string | null | undefined;
  readonly command?: string;
  /** The command's params as this pad runs it, so the hint bar names only its own key. */
  readonly params?: Readonly<Record<string, unknown>>;
  readonly hold?: { readonly press: (event: { readonly shiftKey: boolean }) => void; readonly release: () => void };
  readonly onClick?: () => void;
  readonly onSecondary?: () => void;
}

/** One performance pad: name, state in words (never colour alone), and a reason when it cannot act. */
function Pad({ label, main, sub, top, corner, lit, empty, tone, colour, reason, command, params, hold, onClick, onSecondary }: PadProps) {
  const off = Boolean(reason);
  const pressHandlers = usePress((event) => hold?.press(event), () => hold?.release(), off || !hold);
  return (
    <button
      type="button"
      className="deck-pad"
      data-lit={lit || undefined}
      data-empty={empty || undefined}
      data-tone={tone}
      style={colour ? ({ "--pad": colour } as CSSProperties) : undefined}
      aria-label={label}
      aria-pressed={lit}
      aria-disabled={off || undefined}
      aria-description={reason ?? undefined}
      data-hint={label}
      data-hint-disabled={reason ?? undefined}
      data-command={command}
      data-command-params={command && params ? JSON.stringify(params) : undefined}
      {...(hold ? pressHandlers : {})}
      onClick={() => { if (!off) onClick?.(); }}
      onContextMenu={onSecondary ? (event) => { event.preventDefault(); if (!off) onSecondary(); } : undefined}
    >
      {top !== undefined || corner !== undefined ? (
        <span className="deck-pad-top" aria-hidden="true"><span>{top}</span><span>{corner}</span></span>
      ) : null}
      <span className="deck-pad-main">{main}</span>
      {sub !== undefined ? <span className="deck-pad-sub">{sub}</span> : null}
    </button>
  );
}

const named = (stored: readonly StoredCue[], kind: "hot" | "loop", index: number) => stored.find((cue) => cue.kind === kind && cue.index === index);

function HotCuePads({ deck, slot, stored, page, studio }: { deck: DeckId; slot: DeckSlot; stored: readonly StoredCue[]; page: 1 | 2; studio: boolean }) {
  const run = useDeckRun(deck);
  const controls = useStudio((state) => state.controls);
  /** Cues that were set when pressed: only those get a release (an empty pad's press sets the cue and nothing is held). */
  const held = useRef(new Set<number>());
  const letter = DECK_LETTER[deck];
  return (
    <>
      {Array.from({ length: 8 }, (_, at) => {
        const index = (page - 1) * 8 + at + 1;
        const lit = controls[`deck.${deck}.hotcue.${index}.active`] === true || slot.cues[index] !== undefined;
        const saved = named(stored, "hot", index);
        const seconds = slot.cues[index];
        const name = saved?.name ?? "";
        const label = lit
          ? `Hot cue ${index}${name ? ` "${name}"` : ""}, deck ${letter}.${studio ? " Shift+click clears it" : " Hold to preview"}`
          : `Hot cue ${index}, deck ${letter}, empty: sets it here`;
        const clear = () => void run("deck.hotcue.clear", { deck, index });
        return (
          <Pad
            key={index}
            label={label}
            top={`${index}`}
            corner={lit && name && seconds !== undefined ? formatTime(seconds) : undefined}
            main={lit ? (name || (seconds !== undefined ? formatTime(seconds) : `Cue ${index}`)) : "+"}
            lit={lit}
            empty={!lit}
            tone={((index - 1) % 8) + 1}
            colour={cueColourPaint(saved?.colour)}
            command="deck.hotcue"
            params={{ deck, index }}
            hold={{
              press: (event) => {
                if (event.shiftKey && studio) { if (lit) clear(); return; }
                if (lit) held.current.add(index);
                void run("deck.hotcue", { deck, index, action: "press" });
              },
              release: () => { if (held.current.delete(index)) void run("deck.hotcue", { deck, index, action: "release" }); },
            }}
            {...(studio && lit ? { onSecondary: clear } : {})}
          />
        );
      })}
    </>
  );
}

function SavedLoopPads({ deck, slot, stored, gridless }: { deck: DeckId; slot: DeckSlot; stored: readonly StoredCue[]; gridless: string | null }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const feature = studio.has("saved_loops") ? null : "This engine does not support saved loops";
  const letter = DECK_LETTER[deck];
  return (
    <>
      {Array.from({ length: 8 }, (_, at) => {
        const index = at + 1;
        const loop = slot.savedLoops[index];
        const saved = named(stored, "loop", index);
        const name = saved?.name ?? "";
        const reason = feature ?? gridless ?? (!loop && !slot.transport.loop ? "Set a loop first, then press an empty pad to save it" : null);
        return (
          <Pad
            key={index}
            label={loop ? `Saved loop ${index}${name ? ` "${name}"` : ""}, ${beatsLabel(loop.beats)} beats, deck ${letter}: recall` : `Saved loop ${index}, deck ${letter}, empty: saves the current loop`}
            top={`${index}`}
            corner={loop ? `${beatsLabel(loop.beats)} beats` : undefined}
            main={loop ? (name || `Loop ${index}`) : "+"}
            lit={Boolean(loop)}
            empty={!loop}
            tone={index}
            colour={cueColourPaint(saved?.colour)}
            reason={reason}
            command={loop ? "deck.loop.recall" : "deck.loop.save"}
            params={{ deck, index }}
            onClick={() => void run(loop ? "deck.loop.recall" : "deck.loop.save", { deck, index })}
          />
        );
      })}
    </>
  );
}

function JumpPads({ deck, gridless }: { deck: DeckId; gridless: string | null }) {
  const run = useDeckRun(deck);
  const letter = DECK_LETTER[deck];
  return (
    <>
      {JUMP_PADS.map((beats) => (
        <Pad
          key={beats}
          label={`Jump ${beats < 0 ? "back" : "forward"} ${Math.abs(beats)} beats, deck ${letter}`}
          main={beats < 0 ? `◀ ${-beats}` : `${beats} ▶`}
          sub={beats < 0 ? "Back" : "Forward"}
          lit={false}
          reason={gridless}
          command="deck.beat_jump"
          params={{ deck, beats }}
          onClick={() => void run("deck.beat_jump", { deck, beats })}
        />
      ))}
    </>
  );
}

/** Rolls (held), then reverse (latched) and censor (held): the momentary play modes in one place. */
function RollPads({ deck, slot, gridless }: { deck: DeckId; slot: DeckSlot; gridless: string | null }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const rolling = useStudio((state) => Number(state.controls[`deck.${deck}.loop.roll`] ?? 0));
  // `deck.{deck}.censor` is write-only: the held state is the pad's own while it is held.
  const [censorOn, setCensorOn] = useState(false);
  const letter = DECK_LETTER[deck];
  const active = slot.transport.loop?.active ? slot.transport.loop.endBeat - slot.transport.loop.startBeat : null;
  const reverseReason = studio.has("reverse") ? null : "This engine does not play backwards";
  const { reverse } = slot.transport;
  return (
    <>
      {ROLL_SIZES.map((beats) => {
        const on = rolling === beats || (rolling > 0 && active !== null && Math.abs(active - beats) < 1e-3);
        return (
          <Pad
            key={beats}
            label={`Hold to roll ${beatsLabel(beats)} beat, deck ${letter}`}
            main={beatsLabel(beats)}
            sub={on ? "Rolling" : "Roll"}
            lit={on}
            reason={gridless}
            command="deck.loop.roll"
            params={{ deck, beats }}
            hold={{
              press: () => void run("deck.loop.roll", { deck, beats, action: "press" }),
              release: () => void run("deck.loop.roll", { deck, beats, action: "release" }),
            }}
          />
        );
      })}
      <Pad
        label={`Reverse, deck ${letter}: ${reverse ? "on" : "off"}`}
        main="Rev"
        sub={reverse ? "On" : "Off"}
        lit={reverse}
        tone={4}
        reason={reverseReason}
        command="deck.reverse"
        params={{ deck }}
        onClick={() => void run("deck.reverse", { deck, on: !reverse })}
      />
      <Pad
        label={`Censor, deck ${letter}: hold to play backwards`}
        main="Censor"
        sub={censorOn ? "On" : "Hold"}
        lit={censorOn}
        tone={4}
        reason={reverseReason}
        command="deck.censor"
        params={{ deck }}
        hold={{
          press: () => { setCensorOn(true); void run("deck.censor", { deck, on: true }); },
          release: () => { setCensorOn(false); void run("deck.censor", { deck, on: false }); },
        }}
      />
    </>
  );
}

/** Key shift −3…+3 (0 resets) and key match to the master deck. */
function KeyPads({ deck, slot, analysis }: { deck: DeckId; slot: DeckSlot; analysis: DeckAnalysis }) {
  const run = useDeckRun(deck);
  const match = useKeyMatch(deck, slot, analysis);
  const letter = DECK_LETTER[deck];
  const pitch = Math.round(slot.transport.pitchSemitones);
  return (
    <>
      {KEY_SHIFTS.map((semitones) => (
        <Pad
          key={semitones}
          label={semitones === 0 ? `Reset key shift, deck ${letter}` : `Key shift ${formatSigned(semitones, 0)} semitones, deck ${letter}`}
          main={semitones === 0 ? "±0" : formatSigned(semitones, 0)}
          sub={semitones === 0 ? "Reset" : "Semitones"}
          lit={pitch === semitones}
          command="deck.pitch"
          params={{ deck, semitones }}
          onClick={() => void run("deck.pitch", { deck, semitones })}
        />
      ))}
      <Pad
        label={match.shift === null ? `Key match, deck ${letter}` : `Key match deck ${letter}: shift ${formatSigned(match.shift, 0)}`}
        main="Match"
        sub={match.shift === null ? "—" : formatSigned(match.shift, 0)}
        lit={match.matched}
        tone={1}
        reason={match.reason}
        command="deck.pitch"
        onClick={match.apply}
      />
    </>
  );
}

function StemPads({ deck, slot }: { deck: DeckId; slot: DeckSlot }) {
  const run = useDeckRun(deck);
  const controls = useStudio((state) => state.controls);
  const letter = DECK_LETTER[deck];
  // Why the pads cannot act shows on each pad's second line too (splitting and its percent, mix only), not only in the hint.
  const { reason, short } = stemsState(slot, useStemSetup().missing);
  const pad = (stem: StemName, field: "kill" | "solo") => {
    const on = controls[`deck.${deck}.stem.${stem}.${field}`] === true;
    return (
      <Pad
        key={`${field}-${stem}`}
        label={`${field === "kill" ? "Kill" : "Solo"} ${STEM_LABEL[stem]}, deck ${letter}: ${on ? "on" : "off"}`}
        main={STEM_LABEL[stem]}
        sub={short ?? (field === "kill" ? (on ? "Killed" : "Kill") : on ? "Solo on" : "Solo")}
        lit={on}
        colour={`var(--studio-stem-${stem})`}
        reason={reason}
        command={`deck.stem.${field}`}
        params={{ deck, stem }}
        onClick={() => void run(`deck.stem.${field}`, { deck, stem, on: !on })}
      />
    );
  };
  return (
    <>
      {STEM_NAMES.map((stem) => pad(stem, "kill"))}
      {STEM_NAMES.map((stem) => pad(stem, "solo"))}
    </>
  );
}

function FxPads({ deck }: { deck: DeckId }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const fx = useStudio((state) => state.fx);
  const controls = useStudio((state) => state.controls);
  const letter = DECK_LETTER[deck];
  const feature = studio.has("fx_catalog") ? null : "This engine does not support effects";
  const unitOf = (slot: FxSlot) => {
    const id = fx.decks[deck][slot].unit;
    return id ? fx.catalog?.find((unit) => unit.id === id) ?? null : null;
  };
  return (
    <>
      {FX_SLOTS.map((slot) => {
        const unit = unitOf(slot);
        const on = controls[`deck.${deck}.fx.${slot}.on`] === true;
        return (
          <Pad
            key={`on-${slot}`}
            label={unit ? `Hold ${unit.name} (effect slot ${slot}), deck ${letter}` : `Effect slot ${slot}, deck ${letter}, empty`}
            main={unit?.name ?? `FX ${slot}`}
            sub={unit ? (on ? "On" : "Hold") : "Empty"}
            lit={on}
            tone={slot}
            reason={feature ?? (unit ? null : "Choose an effect for this slot in the Effects panel")}
            command="fx.deck.on"
            params={{ deck, slot }}
            hold={{
              press: () => void run("fx.deck.on", { deck, slot, on: true }),
              release: () => void run("fx.deck.on", { deck, slot, on: false }),
            }}
          />
        );
      })}
      {FX_SLOTS.map((slot) => {
        const unit = unitOf(slot);
        const releases = studio.has("fx_release") && unit?.release === true;
        return (
          <Pad
            key={`release-${slot}`}
            label={unit ? `Echo out with ${unit.name} (slot ${slot}), deck ${letter}` : `Echo out, effect slot ${slot}, deck ${letter}, empty`}
            main={unit ? unit.name : `FX ${slot}`}
            sub="Echo out"
            lit={false}
            tone={slot + 4}
            reason={feature ?? (!unit ? "Choose an effect for this slot in the Effects panel" : releases ? null : `${unit.name} has no echo out`)}
            command="fx.deck.release"
            params={{ deck, slot }}
            onClick={() => void run("fx.deck.release", { deck, slot })}
          />
        );
      })}
    </>
  );
}

/**
 * The pad mode as one select (Studio, and Booth's narrow deck): Studio lists hot cues 1–8 and 9–16 as two entries, so the pads keep
 * their width; Booth's narrow deck uses the chips' short names so the choice reads in full. The select carries its own name, so the hint
 * bar and screen readers say what it is for.
 */
export function PadModeSelect({ deck, workspace }: { deck: DeckId; workspace: Workspace }) {
  const [view, setView] = useDeckView(deck);
  const letter = DECK_LETTER[deck];
  const studio = workspace === "studio";
  const value = view.padMode === "hotcue" && studio ? `hotcue:${view.cuePage}` : view.padMode;
  return (
    <select
      className="studio-input deck-select deck-mode-select"
      aria-label={`Pad mode, deck ${letter}`}
      data-hint={`Pad mode, deck ${letter}`}
      value={value}
      onChange={(event) => {
        const [next, page] = event.target.value.split(":") as [PadMode, string | undefined];
        setView({ padMode: next, cuePage: page === "2" ? 2 : 1 });
      }}
    >
      {studio ? (
        <>
          <option value="hotcue:1">Cues 1–8</option>
          <option value="hotcue:2">Cues 9–16</option>
        </>
      ) : <option value="hotcue">{PAD_MODE_SHORT.hotcue}</option>}
      {PAD_MODES.filter((one) => one !== "hotcue").map((one) => <option key={one} value={one}>{(studio ? PAD_MODE_LABEL : PAD_MODE_SHORT)[one]}</option>)}
    </select>
  );
}

/** The pad modes Booth's medium deck keeps as chips; the rest are under "More". */
const FIRST_MODES: readonly PadMode[] = ["hotcue", "loop", "jump", "roll"];

/**
 * Booth: the pad modes as a radio row of chips 4 px apart with a divider between each (arrow keys move along it). The wide deck shows
 * every mode one press away; the medium deck (`compact`) shows the first four and a "More" select for the others, so no chip drops
 * under its 44 px target, then `after` (its key lock).
 */
export function BoothModeSwitch({ deck, compact = false, after = null }: { deck: DeckId; compact?: boolean; after?: ReactNode }) {
  const [view, setView] = useDeckView(deck);
  const letter = DECK_LETTER[deck];
  const chips = compact ? FIRST_MODES : PAD_MODES;
  const more = PAD_MODES.filter((one) => !chips.includes(one));
  const switcher = (
    <SegmentedControl
      label={`Pad mode, deck ${letter}`}
      className="deck-modes"
      size="booth"
      block
      value={view.padMode}
      onChange={(padMode) => setView({ padMode })}
      options={chips.map((one) => ({ value: one, label: PAD_MODE_SHORT[one], ariaLabel: PAD_MODE_LABEL[one], hint: `${PAD_MODE_LABEL[one]} pads, deck ${letter}` }))}
    />
  );
  if (more.length === 0) return switcher;
  const inMore = more.includes(view.padMode);
  return (
    <div className="deck-modes-row">
      {switcher}
      <select
        className="studio-input deck-select deck-modes-more"
        aria-label={`More pad modes, deck ${letter}`}
        data-hint={`More pad modes, deck ${letter}: ${more.map((one) => PAD_MODE_LABEL[one]).join(", ")}`}
        data-on={inMore || undefined}
        value={inMore ? view.padMode : ""}
        onChange={(event) => { if (event.target.value) setView({ padMode: event.target.value as PadMode }); }}
      >
        <option value="" disabled>More</option>
        {more.map((one) => <option key={one} value={one}>{PAD_MODE_SHORT[one]}</option>)}
      </select>
      {after}
    </div>
  );
}

/** Eight performance pads per deck (DESIGN.md, Deck: Pad modes); the mode switch is placed by the deck's layout. */
export function DeckPads({ deck, slot, stored, analysis, workspace, gridless }: {
  deck: DeckId; slot: DeckSlot; stored: readonly StoredCue[]; analysis: DeckAnalysis; workspace: Workspace; gridless: string | null;
}) {
  const [view] = useDeckView(deck);
  const studio = workspace === "studio";
  const page = studio ? view.cuePage : 1;
  const letter = DECK_LETTER[deck];
  const pads = () => {
    switch (view.padMode) {
      case "hotcue": return <HotCuePads deck={deck} slot={slot} stored={stored} page={page} studio={studio} />;
      case "loop": return <SavedLoopPads deck={deck} slot={slot} stored={stored} gridless={gridless} />;
      case "jump": return <JumpPads deck={deck} gridless={gridless} />;
      case "roll": return <RollPads deck={deck} slot={slot} gridless={gridless} />;
      case "key": return <KeyPads deck={deck} slot={slot} analysis={analysis} />;
      case "stems": return <StemPads deck={deck} slot={slot} />;
      case "fx": return <FxPads deck={deck} />;
    }
  };
  const title = view.padMode === "hotcue" && studio ? `Hot cue ${page === 1 ? "1 to 8" : "9 to 16"}` : PAD_MODE_LABEL[view.padMode];
  return (
    <div className="deck-pads" role="group" aria-label={`${title} pads, deck ${letter}`} data-mode={view.padMode}>
      {pads()}
    </div>
  );
}
