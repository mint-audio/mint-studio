import { SegmentedControl } from "@mint-studio/ui";
import { useEffect, useRef } from "react";
import { STEM_NAMES, type StemName } from "../../bridge/engine";
import { DECK_LETTER, STEM_LABEL } from "../../components/format";
import { useServices, useStore, useStudio } from "../../services";
import type { DeckSlot } from "../../state/studio";
import { useVisibleDecks, useWorkspaceMode } from "../../workspace/useProfile";
import { useStemSetup } from "../set/stemSetup";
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

/**
 * Why a capture from a ready deck takes its full mix and not stems, or null when the deck plays stems: `short` for the strip's prompt
 * line, `long` for the hint and the stems group's name. The split under way, finished (the switch refused) or failed is said, never a
 * silently disabled stem choice; with no stem model installed (`modelMissing`) no split can run, so that is said instead of a failure.
 */
export function mixOnlyReason(slot: DeckSlot, modelMissing = false): { readonly short: string; readonly long: string } | null {
  if (slot.stage !== "ready" || slot.transport.stems !== null) return null;
  if (modelMissing && !slot.stemsReady) {
    return { short: "Mix only: no stem model installed", long: "No stem model is installed, so this deck has no stems: the capture takes the mix. Set up stems installs one." };
  }
  if (slot.splitFailure) return { short: "Mix only: the stem split failed", long: `The stem split failed (${slot.splitFailure.message}): the capture takes the mix` };
  if (slot.stemsReady) return { short: "Mix only: the switch to stems was refused", long: "Stems are split but the engine refused the switch to them: switch from the stems rack; until then the capture takes the mix" };
  if (slot.jobId !== null) {
    const percent = `${Math.round(slot.splitFraction * 100)}%`;
    return { short: `Mix only: stems splitting, ${percent}`, long: `Stems are splitting, ${percent}: until they are ready the capture takes the mix` };
  }
  return { short: "Mix only: this deck has no stems", long: "This deck has no stems: the capture takes the mix" };
}

/** The beats of the loop holding a deck's playhead: a capture then takes one pass of it and ignores the bars. */
export function loopPass(slot: DeckSlot): number | null {
  const { loop, beat } = slot.transport;
  if (!loop?.active || beat === null || beat < loop.startBeat || beat >= loop.endBeat) return null;
  return Math.round((loop.endBeat - loop.startBeat) * 100) / 100;
}

/**
 * Capture from a deck (DESIGN.md, Pad grid), inline and never a dialog: it takes the header's reserved space beside Stop all, which stays.
 * Deck, stems, bars (or the loop pass) and "Launch after"; then the next pad pressed is the target, `Esc` cancels. A capture the engine
 * refused keeps the strip armed with the same choices and says why on its second line.
 */
export function CaptureStrip() {
  const { studio } = useServices();
  const actions = usePadActions();
  const view = padView(studio);
  const choice = useStore(view, (state) => state.choice);
  const issue = useStore(view, (state) => state.issue);
  const decks = useVisibleDecks();
  const slots = useStudio((state) => state.decks);
  const deckChoice = useRef<HTMLDivElement>(null);
  const size = useWorkspaceMode() === "booth" ? "booth" : "compact";
  const deck = actions.captureDeck(choice);
  const slot = deck === null ? null : slots[deck];
  const pass = slot ? loopPass(slot) : null;
  const stemSetup = useStemSetup();
  const mixOnly = slot === null ? null : mixOnlyReason(slot, stemSetup.missing);
  useEffect(() => deckChoice.current?.querySelector<HTMLElement>("[tabindex=\"0\"]")?.focus(), []);

  const toggleStem = (stem: StemName) => {
    const on = choice.stems.includes(stem);
    if (on && choice.stems.length === 1) return;
    actions.setChoice({ stems: on ? choice.stems.filter((one) => one !== stem) : STEM_NAMES.filter((one) => one === stem || choice.stems.includes(one)) });
  };
  const refusal = slot ? captureRefusal(slot) : "is empty";
  const blocked = deck === null ? "Load a track on a deck first" : refusal ? `Deck ${DECK_LETTER[deck]} ${refusal}` : null;

  return (
    <div className="pad-capture" role="group" aria-label="Capture from a deck" onKeyDown={(event) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      actions.armCapture(false);
    }}>
      <div className="pad-capture-line">
        <span className="pad-capture-title"><PadIcon name="capture" size={16} /><span>Capture</span></span>
        <SegmentedControl
          ref={deckChoice}
          label="Deck"
          size={size}
          value={deck}
          onChange={(one) => actions.setChoice({ deck: one })}
          options={decks.map((one) => {
            const why = captureRefusal(slots[one]);
            return { value: one, label: DECK_LETTER[one], ariaLabel: `Deck ${DECK_LETTER[one]}${why ? `, ${why}` : ""}`, hint: why ? `Deck ${DECK_LETTER[one]} ${why}` : `Capture from deck ${DECK_LETTER[one]}` };
          })}
        />
        <div className="pad-seg pad-stems-choice" role="group" aria-label={mixOnly ? `Stems: ${mixOnly.long}` : "Stems"}>
          {STEM_NAMES.map((stem) => (
            <button
              key={stem}
              type="button"
              className="pad-seg-item pad-stem-choice"
              data-stem={stem}
              aria-pressed={!mixOnly && choice.stems.includes(stem)}
              disabled={mixOnly !== null}
              data-hint={mixOnly ? mixOnly.long : `${STEM_LABEL[stem]} in the capture (at least one)`}
              onClick={() => toggleStem(stem)}
            >
              <span className="pad-stem-dot" aria-hidden="true" />
              {STEM_LABEL[stem]}
            </button>
          ))}
        </div>
      </div>
      <div className="pad-capture-line">
        {pass !== null ? (
          <span className="pad-capture-pass" role="status">Loop pass ({pass} beats)</span>
        ) : (
          <SegmentedControl
            label="Bars"
            size={size}
            value={choice.bars}
            onChange={(bars) => actions.setChoice({ bars })}
            options={CAPTURE_BARS.map((bars) => ({ value: bars, label: String(bars), ariaLabel: `${bars} ${bars === 1 ? "bar" : "bars"}` }))}
          />
        )}
        {pass !== null ? null : <span className="pad-capture-unit" aria-hidden="true">bars</span>}
        <button type="button" className="pad-tool" aria-pressed={choice.launch} onClick={() => actions.setChoice({ launch: !choice.launch })} data-hint="Launch the pad as soon as the capture lands">
          Launch after
        </button>
        {issue ? (
          <span className="pad-capture-issue" role="status" title={issue.message} data-hint={`Capture failed: ${issue.message}`}>
            <span className="pad-capture-failed">Failed</span>
            <span className="pad-capture-why">{issue.message} Press a pad to try again.</span>
          </span>
        ) : (
          <span className="pad-capture-prompt" data-blocked={blocked !== null || undefined} data-hint={blocked ?? mixOnly?.long}>
            {blocked ?? (mixOnly ? `${mixOnly.short} · Press a pad` : "Press a pad · Esc cancels")}
          </span>
        )}
        {blocked === null && mixOnly && stemSetup.missing ? (
          <button type="button" className="pad-tool" onClick={stemSetup.open} data-hint="Open Setup on its Stems step to install a stem model">Set up stems</button>
        ) : null}
        <button type="button" className="pad-tool pad-capture-cancel" aria-label="Cancel capture" data-hint="Cancel capture · Esc" onClick={() => actions.armCapture(false)}>
          <PadIcon name="close" size={16} />
        </button>
      </div>
    </div>
  );
}
