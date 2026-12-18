import { useRef, type CSSProperties, type KeyboardEvent } from "react";
import type { Workspace } from "../../bridge/control";
import { STEM_NAMES, type DeckId, type FxSlot, type StemName } from "../../bridge/engine";
import type { StoredCue } from "../../bridge/library";
import { DECK_LETTER, STEM_LABEL, formatClock } from "../../components/format";
import { useServices, useStudio } from "../../services";
import { FX_SLOTS } from "../../state/fx";
import type { DeckSlot } from "../../state/studio";
import { JUMP_PADS, ROLL_SIZES, beatsLabel } from "./deckModel";
import { PAD_MODES, PAD_MODE_LABEL, PAD_MODE_SHORT, useDeckView, type PadMode } from "./deckView";
import { useDeckRun, usePress } from "./useDeckData";

interface PadProps {
  readonly label: string;
  readonly main: string;
  readonly sub?: string | undefined;
  /** Lit: the pad holds something (a cue, a saved loop, a playing effect). */
  readonly lit: boolean;
  /** 1–8: the cue colour token; or a stored `#rrggbb`. */
  readonly tone?: number | undefined;
  readonly colour?: string | null | undefined;
  readonly reason?: string | null | undefined;
  readonly command?: string;
  readonly hold?: { readonly press: (event: { readonly shiftKey: boolean }) => void; readonly release: () => void };
  readonly onClick?: () => void;
  readonly onSecondary?: () => void;
}

/** One performance pad: name, state in words and a mark (never colour alone), a reason when it cannot act. */
function Pad({ label, main, sub, lit, tone, colour, reason, command, hold, onClick, onSecondary }: PadProps) {
  const off = Boolean(reason);
  const pressHandlers = usePress((event) => hold?.press(event), () => hold?.release(), off || !hold);
  return (
    <button
      type="button"
      className="deck-pad"
      data-lit={lit || undefined}
      data-tone={tone}
      style={colour ? ({ "--pad": colour } as CSSProperties) : undefined}
      aria-label={label}
      aria-pressed={lit}
      aria-disabled={off || undefined}
      aria-description={reason ?? undefined}
      data-hint={label}
      data-hint-disabled={reason ?? undefined}
      data-command={command}
      {...(hold ? pressHandlers : {})}
      onClick={() => { if (!off) onClick?.(); }}
      onContextMenu={onSecondary ? (event) => { event.preventDefault(); if (!off) onSecondary(); } : undefined}
    >
      <span className="deck-pad-main">{main}</span>
      <span className="deck-pad-sub">{sub ?? "\u00a0"}</span>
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
            main={lit ? (name || `Cue ${index}`) : `${index}`}
            sub={lit ? (seconds === undefined ? undefined : formatClock(seconds)) : "Set"}
            lit={lit}
            tone={((index - 1) % 8) + 1}
            colour={saved?.colour}
            command="deck.hotcue"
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
        const name = named(stored, "loop", index)?.name ?? "";
        const reason = feature ?? gridless ?? (!loop && !slot.transport.loop ? "Set a loop first, then press an empty pad to save it" : null);
        return (
          <Pad
            key={index}
            label={loop ? `Saved loop ${index}${name ? ` "${name}"` : ""}, ${beatsLabel(loop.beats)} beats, deck ${letter}: recall` : `Saved loop ${index}, deck ${letter}, empty: saves the current loop`}
            main={loop ? (name || `Loop ${index}`) : `${index}`}
            sub={loop ? `${beatsLabel(loop.beats)} beats` : "Save"}
            lit={Boolean(loop)}
            tone={index}
            colour={named(stored, "loop", index)?.colour}
            reason={reason}
            command={loop ? "deck.loop.recall" : "deck.loop.save"}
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
          main={`${beats < 0 ? "◀" : ""} ${Math.abs(beats)} ${beats > 0 ? "▶" : ""}`.trim()}
          sub={beats < 0 ? "Back" : "Forward"}
          lit={false}
          reason={gridless}
          command="deck.beat_jump"
          onClick={() => void run("deck.beat_jump", { deck, beats })}
        />
      ))}
    </>
  );
}

function RollPads({ deck, slot, gridless }: { deck: DeckId; slot: DeckSlot; gridless: string | null }) {
  const run = useDeckRun(deck);
  const rolling = useStudio((state) => Number(state.controls[`deck.${deck}.loop.roll`] ?? 0));
  const letter = DECK_LETTER[deck];
  const active = slot.transport.loop?.active ? slot.transport.loop.endBeat - slot.transport.loop.startBeat : null;
  return (
    <>
      {ROLL_SIZES.map((beats) => {
        const on = rolling === beats || (rolling > 0 && active !== null && Math.abs(active - beats) < 1e-6);
        return (
          <Pad
            key={beats}
            label={`Hold to roll ${beatsLabel(beats)} beat, deck ${letter}`}
            main={beatsLabel(beats)}
            sub={on ? "Rolling" : "Hold"}
            lit={on}
            reason={gridless}
            command="deck.loop.roll"
            hold={{
              press: () => void run("deck.loop.roll", { deck, beats, action: "press" }),
              release: () => void run("deck.loop.roll", { deck, beats, action: "release" }),
            }}
          />
        );
      })}
    </>
  );
}

function StemPads({ deck, slot }: { deck: DeckId; slot: DeckSlot }) {
  const run = useDeckRun(deck);
  const controls = useStudio((state) => state.controls);
  const letter = DECK_LETTER[deck];
  const reason = slot.transport.stems ? null : "This deck plays the mix only: split stems first";
  const pad = (stem: StemName, field: "kill" | "solo") => {
    const on = controls[`deck.${deck}.stem.${stem}.${field}`] === true;
    return (
      <Pad
        key={`${field}-${stem}`}
        label={`${field === "kill" ? "Kill" : "Solo"} ${STEM_LABEL[stem]}, deck ${letter}: ${on ? "on" : "off"}`}
        main={STEM_LABEL[stem]}
        sub={field === "kill" ? (on ? "Killed" : "Kill") : on ? "Solo on" : "Solo"}
        lit={on}
        colour={`var(--studio-stem-${stem})`}
        reason={reason}
        command={`deck.stem.${field}`}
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
            main={unit ? `${unit.name}` : `FX ${slot}`}
            sub="Echo out"
            lit={false}
            tone={slot + 4}
            reason={feature ?? (!unit ? "Choose an effect for this slot in the Effects panel" : releases ? null : `${unit.name} has no echo out`)}
            command="fx.deck.release"
            onClick={() => void run("fx.deck.release", { deck, slot })}
          />
        );
      })}
    </>
  );
}

/**
 * The mode switch beside the pads. Booth: a row of large radio buttons (arrow keys move along it). Studio, where room is short: a
 * select, plus the page switch for hot cues 9–16.
 */
function ModeSwitch({ deck, mode, setMode, studio, page, setPage }: {
  deck: DeckId; mode: PadMode; setMode: (mode: PadMode) => void; studio: boolean; page: 1 | 2; setPage: (page: 1 | 2) => void;
}) {
  const letter = DECK_LETTER[deck];
  if (studio) {
    return (
      <div className="deck-modes deck-modes-studio">
        <label className="deck-select" data-hint={`Pad mode, deck ${letter}`}>
          <span className="visually-hidden">Pad mode, deck {letter}</span>
          <select className="studio-input" value={mode} onChange={(event) => setMode(event.target.value as PadMode)}>
            {PAD_MODES.map((one) => <option key={one} value={one}>{PAD_MODE_LABEL[one]}</option>)}
          </select>
        </label>
        {mode === "hotcue" ? (
          <button
            type="button"
            className="studio-button deck-button deck-page"
            aria-label={`Hot cues ${page === 1 ? "9 to 16" : "1 to 8"}, deck ${letter}`}
            data-hint={`Show hot cues ${page === 1 ? "9 to 16" : "1 to 8"}`}
            onClick={() => setPage(page === 1 ? 2 : 1)}
          >
            {page === 1 ? "1–8" : "9–16"}
          </button>
        ) : null}
      </div>
    );
  }
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
    event.preventDefault();
    const at = PAD_MODES.indexOf(mode);
    const next = PAD_MODES[(at + (event.key === "ArrowRight" ? 1 : PAD_MODES.length - 1)) % PAD_MODES.length]!;
    setMode(next);
    event.currentTarget.querySelector<HTMLButtonElement>(`[data-mode="${next}"]`)?.focus();
  };
  return (
    <div className="deck-modes" role="radiogroup" aria-label={`Pad mode, deck ${letter}`} onKeyDown={onKeyDown}>
      {PAD_MODES.map((one) => (
        <button
          key={one}
          type="button"
          role="radio"
          className="deck-mode"
          data-mode={one}
          aria-checked={one === mode}
          tabIndex={one === mode ? 0 : -1}
          aria-label={PAD_MODE_LABEL[one]}
          data-hint={`${PAD_MODE_LABEL[one]} pads, deck ${letter}`}
          onClick={() => setMode(one)}
        >
          {PAD_MODE_SHORT[one]}
        </button>
      ))}
    </div>
  );
}

/** Eight performance pads per deck and the mode switch above them (DESIGN.md, Deck: Pad modes). */
export function DeckPads({ deck, slot, stored, workspace, gridless }: {
  deck: DeckId; slot: DeckSlot; stored: readonly StoredCue[]; workspace: Workspace; gridless: string | null;
}) {
  const [view, setView] = useDeckView(deck);
  const studio = workspace === "studio";
  const page = studio ? view.cuePage : 1;
  const letter = DECK_LETTER[deck];
  const pads = () => {
    switch (view.padMode) {
      case "hotcue": return <HotCuePads deck={deck} slot={slot} stored={stored} page={page} studio={studio} />;
      case "loop": return <SavedLoopPads deck={deck} slot={slot} stored={stored} gridless={gridless} />;
      case "jump": return <JumpPads deck={deck} gridless={gridless} />;
      case "roll": return <RollPads deck={deck} slot={slot} gridless={gridless} />;
      case "stems": return <StemPads deck={deck} slot={slot} />;
      case "fx": return <FxPads deck={deck} />;
    }
  };
  return (
    <div className="deck-padarea">
      <ModeSwitch deck={deck} mode={view.padMode} setMode={(padMode) => setView({ padMode })} studio={studio} page={page} setPage={(cuePage) => setView({ cuePage })} />
      <div className="deck-pads" role="group" aria-label={`${PAD_MODE_LABEL[view.padMode]} pads, deck ${letter}`} data-mode={view.padMode}>
        {pads()}
      </div>
    </div>
  );
}
