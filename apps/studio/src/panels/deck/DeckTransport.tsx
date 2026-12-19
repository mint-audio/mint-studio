import { HoldButton } from "@mint-studio/ui";
import { useRef } from "react";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useServices, useStudio } from "../../services";
import { deckAudible } from "../../shell/audible";
import { useHint } from "../../shell/hints";
import type { DeckSlot } from "../../state/studio";
import { DeckButton } from "./DeckButton";
import { useDeckRun, usePress } from "./useDeckData";

/**
 * Cue (held previews), play/pause, sync to the master clock and the master pin, the same in both workspaces (Booth only makes them
 * bigger). `pending` says why the deck cannot play yet (the song is still on its way to the engine): the buttons stay in place, refuse,
 * and say why.
 */
export function DeckTransport({ deck, slot, gridless, pending = null }: { deck: DeckId; slot: DeckSlot; gridless: string | null; pending?: string | null }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const { transport } = slot;
  const letter = DECK_LETTER[deck];
  const cue = usePress(
    () => void run("deck.cue", { deck, action: "press" }),
    () => void run("deck.cue", { deck, action: "release" }),
    Boolean(pending),
  );
  const clockReason = pending ?? (studio.has("clock") ? gridless : "This engine has no master clock");
  const playLabel = transport.playing ? `Pause deck ${letter}` : `Play deck ${letter}`;
  const syncState = transport.sync === "off" ? "Off" : transport.sync === "phase" ? "Phase" : "Tempo";
  return (
    <div className="deck-transport" role="group" aria-label={`Transport, deck ${letter}`}>
      <button
        type="button"
        className="deck-round deck-cue"
        aria-label={`Cue, deck ${letter}: hold to preview`}
        aria-disabled={pending ? true : undefined}
        aria-description={pending ?? undefined}
        data-hint={`Cue, deck ${letter}: hold to preview`}
        data-hint-disabled={pending ?? undefined}
        data-command="deck.cue"
        data-command-params={JSON.stringify({ deck })}
        {...cue}
      >
        CUE
      </button>
      <button
        type="button"
        className="deck-round play-button"
        aria-pressed={transport.playing}
        aria-label={playLabel}
        aria-disabled={pending ? true : undefined}
        aria-description={pending ?? undefined}
        data-hint={playLabel}
        data-hint-disabled={pending ?? undefined}
        data-command="deck.play_pause"
        data-command-params={JSON.stringify({ deck })}
        onClick={() => { if (!pending) void run("deck.play_pause", { deck }); }}
      >
        <Icon name={transport.playing ? "pause" : "play"} size={20} />
        <span className="deck-round-text">{transport.playing ? "Pause" : "Play"}</span>
      </button>
      <DeckButton
        className="deck-toggle deck-sync"
        label={transport.sync === "off" ? `Sync deck ${letter} to the master clock. Shift+click syncs tempo only` : `${syncState} sync to the master clock, deck ${letter}${transport.syncLocked ? "" : ", not locked"}: press to turn off`}
        command="deck.sync.toggle"
        params={{ deck }}
        pressed={transport.sync !== "off"}
        reason={clockReason}
        onClick={(event) => {
          if (event.shiftKey && transport.sync === "off") void run("deck.sync", { deck, mode: "tempo", to: "master" });
          else void run("deck.sync.toggle", { deck });
        }}
      >
        <span className="deck-toggle-name">Sync</span>
        <span className="deck-pill">{syncState}</span>
      </DeckButton>
      <DeckButton
        className="deck-toggle deck-master"
        label={transport.master ? `Deck ${letter} leads the master clock` : `Make deck ${letter} the master`}
        command="clock.master"
        params={{ deck }}
        pressed={transport.master}
        reason={clockReason}
        onClick={() => void run("clock.master", { deck })}
      >
        <span className="deck-toggle-name">Master</span>
        <span className="deck-pill">{transport.master ? "Leads" : "Off"}</span>
      </DeckButton>
    </div>
  );
}

/** Quantize: jumps, cues and loops land on the beat. */
export function QuantizeButton({ deck, slot, gridless }: { deck: DeckId; slot: DeckSlot; gridless: string | null }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const on = slot.transport.quantize;
  return (
    <DeckButton
      className="deck-q"
      label={`Quantize, deck ${DECK_LETTER[deck]}: ${on ? "on" : "off"}`}
      command="deck.quantize"
      params={{ deck }}
      pressed={on}
      reason={studio.has("quantized_seek") ? gridless : "This engine does not quantize jumps"}
      onClick={() => void run("deck.quantize", { deck, on: !on })}
    >
      Q
    </DeckButton>
  );
}

/** Slip: the song runs on underneath loops, rolls, censor and scratches, and picks up where it would have been. */
export function SlipButton({ deck, slot }: { deck: DeckId; slot: DeckSlot }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const on = slot.transport.slip.on;
  return (
    <DeckButton
      className="deck-slip"
      label={`Slip, deck ${DECK_LETTER[deck]}: ${on ? "on" : "off"}`}
      command="deck.slip"
      params={{ deck }}
      pressed={on}
      reason={studio.has("slip") ? null : "This engine has no slip mode"}
      onClick={() => void run("deck.slip", { deck, on: !on })}
    >
      Slip
    </DeckButton>
  );
}

/**
 * Eject: immediate when the deck is silent, hold-to-confirm while it is heard (DESIGN.md, Booth rules: Hold to confirm). An empty deck
 * keeps the button in place, disabled, so nothing moves when a song loads.
 */
export function EjectButton({ deck, empty }: { deck: DeckId; empty: boolean }) {
  const run = useDeckRun(deck);
  const say = useHint();
  const audible = useStudio((state) => deckAudible(state, deck));
  const letter = DECK_LETTER[deck];
  const label = empty ? `Deck ${letter} is empty` : audible ? `Hold to eject deck ${letter}` : `Eject deck ${letter}`;
  const button = useRef<HTMLButtonElement>(null);
  return (
    <HoldButton
      ref={button}
      className="studio-button deck-button deck-eject"
      required={audible}
      disabled={empty}
      aria-label={label}
      data-hint={label}
      data-command="deck.eject"
      data-command-params={JSON.stringify({ deck })}
      onConfirm={() => {
        // The button turns disabled once the deck is empty: focus moves to the deck's panel first, so it never falls back to the page.
        if (button.current && document.activeElement === button.current) button.current.closest<HTMLElement>("[data-panel-body]")?.focus({ preventScroll: true });
        void run("deck.eject", { deck });
      }}
      onCancel={() => say(`Hold to eject deck ${letter}`)}
    >
      <Icon name="eject" size={16} />
    </HoldButton>
  );
}
