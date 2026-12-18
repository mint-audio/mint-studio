import { useEffect, useRef, useState } from "react";
import { useFrame } from "../../components/useFrame";
import { useServices, useStore } from "../../services";
import { decksNow } from "./live";
import { KIND_LABEL, barsAway, nextTransition, playheadOf, upNext, type Arrangement } from "./model";
import { setControllerFor } from "./setStore";

const bars = (count: number) => `${count} ${count === 1 ? "bar" : "bars"}`;

/** "next change in 6 bars" for a set at mix beat `beat`; null when no change is left. */
export function countdownText(arrangement: Arrangement, beat: number | null): string {
  if (beat === null) return "waiting for the first song";
  const next = nextTransition(arrangement, beat);
  if (!next) return "last song";
  const away = barsAway(next.beats, arrangement.beats_per_bar);
  return away === 0 ? `${next.transition.kind} now` : `next change in ${bars(away)}`;
}

/**
 * The playing set at a glance, for the top bar (Booth hides the set timeline: DESIGN.md, What each shows): "Set: name · next change in
 * N bars", and on press the songs up next. It never edits the set. Renders nothing while no set plays.
 */
export function SetChip({ booth = false }: { booth?: boolean }) {
  const services = useServices();
  const controller = setControllerFor(services);
  const playing = useStore(controller.state, (state) => state.playing);
  const name = useStore(controller.state, (state) => state.name);
  const arrangement = useStore(controller.state, (state) => state.revisions[state.current]?.arrangement ?? null);
  const [open, setOpen] = useState(false);
  const [beat, setBeat] = useState<number | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const text = useRef<HTMLSpanElement>(null);

  useFrame(() => {
    if (!arrangement || !text.current) return;
    const now = playheadOf(arrangement, decksNow(services.studio));
    text.current.textContent = countdownText(arrangement, now);
    for (const when of root.current?.querySelectorAll<HTMLElement>("[data-at]") ?? []) {
      const away = now === null ? null : barsAway(Number(when.dataset.at) - now, arrangement.beats_per_bar);
      when.textContent = away === null ? "waiting" : away === 0 ? "now" : `in ${bars(away)}`;
    }
  }, root);

  useEffect(() => {
    if (!open) return;
    const onPointer = (event: PointerEvent) => { if (!root.current?.contains(event.target as Node)) setOpen(false); };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setOpen(false);
      root.current?.querySelector<HTMLButtonElement>(".set-chip-button")?.focus();
    };
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  if (!playing?.active || !arrangement) return null;
  const title = name.trim() || "Untitled set";
  const next = upNext(arrangement, beat ?? -1, 3);
  const songTitle = (trackId: string) => controller.state.get().lineup.find((song) => song.track_id === trackId)?.title ?? trackId;

  return (
    <div className="set-chip" ref={root} data-booth={booth || undefined}>
      <button type="button" className="set-chip-button" aria-expanded={open} aria-haspopup="true"
        onClick={() => {
          if (!open) setBeat(playheadOf(arrangement, decksNow(services.studio)));
          setOpen(!open);
        }}
        data-hint="The set playing: press for the songs up next">
        <span className="set-chip-dot" aria-hidden="true" />
        <span className="set-chip-name">Set: {title}</span>
        <span className="set-chip-sep" aria-hidden="true">·</span>
        <span className="set-chip-next" ref={text}>{countdownText(arrangement, null)}</span>
      </button>
      {open ? (
        <div className="set-chip-pop" role="region" aria-label="Up next">
          <p className="section-label">Up next</p>
          {next.length === 0 ? <p className="set-chip-empty">This is the last song of the set.</p> : (
            <ol className="set-chip-list">
              {next.map(({ song, transition, beats: away }) => (
                <li key={song.id}>
                  <span className="set-chip-when" data-at={(transition?.at_beat ?? song.at_beat)}>in {bars(barsAway(away, arrangement.beats_per_bar))}</span>
                  <span className="set-chip-song">{songTitle(song.track.track_id)}</span>
                  <span className="set-chip-kind">{transition ? KIND_LABEL[transition.kind] : "Starts"}</span>
                </li>
              ))}
            </ol>
          )}
        </div>
      ) : null}
    </div>
  );
}
