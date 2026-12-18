import type { CSSProperties } from "react";
import type { DeckId } from "../../bridge/engine";
import type { StoredCue } from "../../bridge/library";
import { DECK_LETTER, formatTime } from "../../components/format";
import { Overview } from "../../components/Overview";
import type { DeckSlot } from "../../state/studio";
import { END_WARN_SECONDS, SECTION_LABEL, sectionSpans } from "./deckModel";
import type { DeckAnalysis } from "./useDeckData";

/** A cue's name and where it sits, as a fraction of the track. */
interface Mark {
  readonly key: string;
  readonly at: number;
  readonly text: string;
  readonly kind: "hot" | "memory";
  readonly colour: string | null;
  readonly index: number | null;
}

function marksOf(slot: DeckSlot, stored: readonly StoredCue[], duration: number): readonly Mark[] {
  if (duration <= 0) return [];
  const hot = Object.entries(slot.cues).map(([index, seconds]) => {
    const saved = stored.find((cue) => cue.kind === "hot" && cue.index === Number(index));
    return { key: `hot-${index}`, at: seconds / duration, text: saved?.name ? `${index} ${saved.name}` : index, kind: "hot" as const, colour: saved?.colour ?? null, index: Number(index) };
  });
  const memory = stored
    .filter((cue) => cue.kind === "memory")
    .map((cue) => ({ key: cue.uid, at: cue.position_ms / 1000 / duration, text: cue.name || "Memory", kind: "memory" as const, colour: cue.colour, index: null }));
  return [...hot, ...memory].filter((mark) => mark.at >= 0 && mark.at <= 1).sort((a, b) => a.at - b.at);
}

/**
 * The whole track: sections above (kind in words, energy as height), the shared overview (played part, cues, loop, playhead; click or
 * arrows to seek), and the cue names below. The last 30 s are hatched while the end warning shows.
 */
export function DeckOverview({ deck, slot, analysis, stored }: { deck: DeckId; slot: DeckSlot; analysis: DeckAnalysis; stored: readonly StoredCue[] }) {
  const duration = slot.transport.durationFrames / slot.transport.sampleRate;
  const result = analysis.state === "ready" ? analysis.result : null;
  const spans = sectionSpans(result, duration);
  const marks = marksOf(slot, stored, duration);
  const tail = duration > 0 ? Math.min(100, ((END_WARN_SECONDS * Math.abs(slot.transport.tempoRatio)) / duration) * 100) : 0;
  const letter = DECK_LETTER[deck];

  return (
    <div className="deck-overview" style={{ "--deck-tail": `${tail}%` } as CSSProperties}>
      <ol className="deck-sections" aria-label={`Sections, deck ${letter}`} data-state={analysis.state}>
        {spans.length > 0
          ? spans.map((span, at) => (
              <li
                key={at}
                className="deck-section"
                data-kind={span.kind}
                style={{ left: `${span.from * 100}%`, width: `${Math.max(0, span.to - span.from) * 100}%`, "--energy": span.energy } as CSSProperties}
                title={`${SECTION_LABEL[span.kind]} at ${formatTime(span.from * duration)}${span.voice ? ", vocals" : ""}`}
              >
                <span className="deck-section-name">{SECTION_LABEL[span.kind]}</span>
              </li>
            ))
          : <li className="deck-sections-note">{analysis.state === "pending" ? "Finding sections…" : analysis.state === "failed" ? "No sections: analysis failed" : "No sections"}</li>}
      </ol>
      <div className="deck-overview-wave">
        <Overview deck={deck} />
        <span className="deck-tail" aria-hidden="true" />
        <ol className="deck-marks" aria-label={`Cue names, deck ${letter}`}>
          {marks.map((mark, at) => {
            const next = marks[at + 1]?.at ?? 1;
            return (
              <li
                key={mark.key}
                className="deck-mark"
                data-kind={mark.kind}
                data-cue={mark.index === null ? undefined : ((mark.index - 1) % 8) + 1}
                style={{ left: `${mark.at * 100}%`, maxWidth: `${Math.max(1.5, (next - mark.at) * 100)}%`, ...(mark.colour ? { "--mark": mark.colour } : {}) } as CSSProperties}
                title={`${mark.kind === "hot" ? "Hot cue" : "Memory cue"} ${mark.text} at ${formatTime(mark.at * duration)}`}
              >
                {mark.text}
              </li>
            );
          })}
        </ol>
      </div>
    </div>
  );
}
