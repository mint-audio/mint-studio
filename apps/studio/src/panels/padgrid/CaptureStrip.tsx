import { useEffect, useRef } from "react";
import { STEM_NAMES, type DeckId, type StemName } from "../../bridge/engine";
import { DECK_LETTER, STEM_LABEL } from "../../components/format";
import { useServices, useStore, useStudio } from "../../services";
import type { DeckSlot } from "../../state/studio";
import { useVisibleDecks } from "../../workspace/useProfile";
import { usePadActions } from "./clipDrag";
import { PadIcon } from "./PadIcon";
import { CAPTURE_BARS } from "./padModel";
import { padView } from "./padView";

/** Why a deck cannot be captured from, or null when it can (docs/engine-protocol.md, Clip capture). */
export function captureRefusal(slot: DeckSlot): string | null {
  if (slot.stage === "empty") return "is empty";
  if (slot.stage !== "ready") return "is still loading";
  if (!slot.grid) return "has no beat grid";
  return null;
}

/** The beats of the loop holding a deck's playhead: a capture then takes one pass of it and ignores the bars. */
export function loopPass(slot: DeckSlot): number | null {
  const { loop, beat } = slot.transport;
  if (!loop?.active || beat === null || beat < loop.startBeat || beat >= loop.endBeat) return null;
  return Math.round((loop.endBeat - loop.startBeat) * 100) / 100;
}

/**
 * Capture from a deck (DESIGN.md, Pad grid), inline and never a dialog: it takes the header's reserved space. Deck, stems, bars (or the
 * loop pass) and "Launch after"; then the next pad pressed is the target, `Esc` cancels.
 */
export function CaptureStrip() {
  const { studio } = useServices();
  const actions = usePadActions();
  const view = padView(studio);
  const choice = useStore(view, (state) => state.choice);
  const decks = useVisibleDecks();
  const slots = useStudio((state) => state.decks);
  const first = useRef<HTMLButtonElement>(null);
  const deck = actions.captureDeck(choice);
  const slot = deck === null ? null : slots[deck];
  const pass = slot ? loopPass(slot) : null;
  const mixOnly = slot !== null && slot.transport.stems === null;
  useEffect(() => first.current?.focus(), []);

  const toggleStem = (stem: StemName) => {
    const on = choice.stems.includes(stem);
    if (on && choice.stems.length === 1) return;
    actions.setChoice({ stems: on ? choice.stems.filter((one) => one !== stem) : STEM_NAMES.filter((one) => one === stem || choice.stems.includes(one)) });
  };
  const refusal = slot ? captureRefusal(slot) : "is empty";
  const prompt = deck === null ? "Load a track on a deck to capture from it" : refusal ? `Deck ${DECK_LETTER[deck]} ${refusal}` : "Press a pad to capture into it · Esc cancels";

  return (
    <div className="pad-capture" role="group" aria-label="Capture from a deck" onKeyDown={(event) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      actions.armCapture(false);
    }}>
      <div className="pad-capture-line">
        <span className="pad-capture-title"><PadIcon name="capture" size={16} />Capture</span>
        <div className="pad-seg" role="radiogroup" aria-label="Deck">
          {decks.map((one, at) => {
            const why = captureRefusal(slots[one]);
            return (
              <button
                key={one}
                ref={at === 0 ? first : undefined}
                type="button"
                role="radio"
                className="pad-seg-item pad-deck-choice"
                data-deck={one}
                aria-checked={deck === one}
                aria-label={`Deck ${DECK_LETTER[one]}${why ? `, ${why}` : ""}`}
                data-hint={why ? `Deck ${DECK_LETTER[one]} ${why}` : `Capture from deck ${DECK_LETTER[one]}`}
                onClick={() => actions.setChoice({ deck: one as DeckId })}
              >
                {DECK_LETTER[one]}
              </button>
            );
          })}
        </div>
        <div className="pad-seg" role="group" aria-label={mixOnly ? "Stems: this deck has the mix only" : "Stems"}>
          {STEM_NAMES.map((stem) => (
            <button
              key={stem}
              type="button"
              className="pad-seg-item pad-stem-choice"
              data-stem={stem}
              aria-pressed={!mixOnly && choice.stems.includes(stem)}
              disabled={mixOnly}
              data-hint={mixOnly ? "This deck has no stems: the capture takes the mix" : `${STEM_LABEL[stem]} in the capture (at least one)`}
              onClick={() => toggleStem(stem)}
            >
              <span className="pad-stem-dot" aria-hidden="true" />
              {STEM_LABEL[stem]}
            </button>
          ))}
        </div>
        <button type="button" className="pad-tool pad-capture-cancel" aria-label="Cancel capture" data-hint="Cancel capture · Esc" onClick={() => actions.armCapture(false)}>
          <PadIcon name="close" size={16} />
        </button>
      </div>
      <div className="pad-capture-line">
        {pass !== null ? (
          <span className="pad-capture-pass" role="status">Loop pass ({pass} beats)</span>
        ) : (
          <div className="pad-seg" role="radiogroup" aria-label="Bars">
            {CAPTURE_BARS.map((bars) => (
              <button
                key={bars}
                type="button"
                role="radio"
                className="pad-seg-item"
                aria-checked={choice.bars === bars}
                aria-label={`${bars} ${bars === 1 ? "bar" : "bars"}`}
                onClick={() => actions.setChoice({ bars })}
              >
                {bars}
              </button>
            ))}
          </div>
        )}
        <span className="pad-capture-unit" aria-hidden="true">{pass !== null ? "" : "bars"}</span>
        <button type="button" className="pad-tool" aria-pressed={choice.launch} onClick={() => actions.setChoice({ launch: !choice.launch })} data-hint="Launch the pad as soon as the capture lands">
          Launch after
        </button>
        <span className="pad-capture-prompt" data-blocked={refusal !== null || undefined}>{prompt}</span>
      </div>
    </div>
  );
}
