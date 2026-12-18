import { HoldButton } from "@mint-studio/ui";
import { useState } from "react";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useServices, useStudio } from "../../services";
import { deckAudible } from "../../shell/audible";
import { useHint } from "../../shell/hints";
import type { DeckSlot } from "../../state/studio";
import { DeckButton } from "./DeckButton";
import { useDeckRun, usePress } from "./useDeckData";

/** Cue (held previews), play/pause, sync to the master clock and the master pin. */
export function DeckTransport({ deck, slot, gridless }: { deck: DeckId; slot: DeckSlot; gridless: string | null }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const { transport } = slot;
  const letter = DECK_LETTER[deck];
  const cue = usePress(
    () => void run("deck.cue", { deck, action: "press" }),
    () => void run("deck.cue", { deck, action: "release" }),
  );
  const clockReason = studio.has("clock") ? gridless : "This engine has no master clock";
  const syncTarget = transport.sync === "off" ? null : "Master";
  return (
    <div className="deck-transport" role="group" aria-label={`Transport, deck ${letter}`}>
      <button type="button" className="deck-round deck-cue" aria-label={`Cue, deck ${letter}: hold to preview`} data-hint={`Cue, deck ${letter}: hold to preview`} data-command="deck.cue" {...cue}>
        CUE
      </button>
      <button
        type="button"
        className="deck-round play-button"
        aria-pressed={transport.playing}
        aria-label={transport.playing ? `Pause deck ${letter}` : `Play deck ${letter}`}
        data-hint={transport.playing ? `Pause deck ${letter}` : `Play deck ${letter}`}
        data-command="deck.play_pause"
        onClick={() => void run("deck.play_pause", { deck })}
      >
        <Icon name={transport.playing ? "pause" : "play"} size={26} />
        <span className="deck-round-text">{transport.playing ? "Pause" : "Play"}</span>
      </button>
      <DeckButton
        className="deck-sync"
        label={transport.sync === "off" ? `Sync deck ${letter} to the master clock. Shift+click syncs tempo only` : `Sync off, deck ${letter}`}
        command="deck.sync.toggle"
        pressed={transport.sync !== "off"}
        reason={clockReason}
        onClick={(event) => {
          if (event.shiftKey && transport.sync === "off") void run("deck.sync", { deck, mode: "tempo", to: "master" });
          else void run("deck.sync.toggle", { deck });
        }}
      >
        <span className="deck-two-line">
          <span>Sync</span>
          <span className="deck-button-sub">{syncTarget ? `${transport.sync === "phase" ? "Phase" : "Tempo"} · ${syncTarget}` : "Off"}</span>
        </span>
      </DeckButton>
      <DeckButton
        className="deck-master"
        label={transport.master ? `Deck ${letter} leads the master clock` : `Make deck ${letter} the master`}
        command="clock.master"
        pressed={transport.master}
        reason={clockReason}
        onClick={() => void run("clock.master", { deck })}
      >
        <span className="deck-two-line">
          <span>Master</span>
          <span className="deck-button-sub">{transport.master ? "Leads" : "Pin"}</span>
        </span>
      </DeckButton>
    </div>
  );
}

/** Quantize, slip, reverse (latched) and censor (held). */
export function DeckToggles({ deck, slot, gridless }: { deck: DeckId; slot: DeckSlot; gridless: string | null }) {
  const run = useDeckRun(deck);
  const { studio } = useServices();
  const { transport } = slot;
  const letter = DECK_LETTER[deck];
  // `deck.{deck}.censor` is write-only: the held state is the button's own while it is held.
  const [censorOn, setCensorOn] = useState(false);
  const reverseReason = studio.has("reverse") ? null : "This engine does not play backwards";
  const censor = usePress(
    () => { setCensorOn(true); void run("deck.censor", { deck, on: true }); },
    () => { setCensorOn(false); void run("deck.censor", { deck, on: false }); },
    Boolean(reverseReason),
  );
  return (
    <div className="deck-toggles" role="group" aria-label={`Play modes, deck ${letter}`}>
      <DeckButton
        label={`Quantize, deck ${letter}: ${transport.quantize ? "on" : "off"}`}
        command="deck.quantize"
        pressed={transport.quantize}
        reason={studio.has("quantized_seek") ? gridless : "This engine does not quantize jumps"}
        onClick={() => void run("deck.quantize", { deck, on: !transport.quantize })}
      >
        Q
      </DeckButton>
      <DeckButton
        label={`Slip, deck ${letter}: ${transport.slip.on ? "on" : "off"}`}
        command="deck.slip"
        pressed={transport.slip.on}
        reason={studio.has("slip") ? null : "This engine has no slip mode"}
        onClick={() => void run("deck.slip", { deck, on: !transport.slip.on })}
      >
        Slip
      </DeckButton>
      <DeckButton
        label={`Reverse, deck ${letter}: ${transport.reverse ? "on" : "off"}`}
        command="deck.reverse"
        pressed={transport.reverse}
        reason={reverseReason}
        onClick={() => void run("deck.reverse", { deck, on: !transport.reverse })}
      >
        Rev
      </DeckButton>
      <DeckButton label={`Censor, deck ${letter}: hold to play backwards`} command="deck.censor" pressed={censorOn} reason={reverseReason} {...censor}>
        Censor
      </DeckButton>
    </div>
  );
}

/** Eject: immediate when the deck is silent, hold-to-confirm while it is heard (DESIGN.md, Booth rules: Hold to confirm). */
export function EjectButton({ deck }: { deck: DeckId }) {
  const run = useDeckRun(deck);
  const say = useHint();
  const audible = useStudio((state) => deckAudible(state, deck));
  const letter = DECK_LETTER[deck];
  const label = audible ? `Hold to eject deck ${letter}` : `Eject deck ${letter}`;
  return (
    <HoldButton
      className="studio-button deck-button deck-eject"
      required={audible}
      aria-label={label}
      data-hint={label}
      data-command="deck.eject"
      onConfirm={() => void run("deck.eject", { deck })}
      onCancel={() => say(`Hold to eject deck ${letter}`)}
    >
      <Icon name="eject" size={16} />
    </HoldButton>
  );
}
