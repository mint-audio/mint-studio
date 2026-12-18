import { useCallback, useEffect, useRef, useState } from "react";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER } from "../../components/format";
import { useServices, useStudio } from "../../services";
import { stageLabel, type SplitProgress } from "./rackModel";

/** A split this rack started for a deck that plays its full mix, and the switch to its stems once they are in the cache. */
export interface MixSplit {
  /** Progress while the split runs; null before and after. */
  readonly progress: SplitProgress | null;
  /** The stems are in the cache: the deck can switch to them. */
  readonly done: boolean;
  /** Why the split failed, naming the component; null otherwise. */
  readonly error: string | null;
  start(): void;
  /** Loads the deck again from the cached stems. The engine never swaps material under a playing deck, so this is for a paused deck. */
  switchToStems(): void;
}

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

export function useMixSplit(deck: DeckId): MixSplit {
  const { host, studio } = useServices();
  const track = useStudio((state) => state.decks[deck].track);
  const pluginId = useStudio((state) => state.decks[deck].pluginId);
  const epoch = useStudio((state) => state.decks[deck].transport.epoch);
  const [progress, setProgress] = useState<SplitProgress | null>(null);
  const [done, setDone] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const job = useRef<string | null>(null);

  // A new load on the deck forgets the previous song's split.
  useEffect(() => {
    job.current = null;
    setProgress(null);
    setDone(false);
    setError(null);
  }, [epoch, track]);

  useEffect(() => host.onStemJob((event) => {
    if (event.job_id !== job.current) return;
    switch (event.type) {
      case "stems.started":
        setProgress((now) => ({
          stage: now?.stage ?? stageLabel(null), fraction: now?.fraction ?? 0, etaSeconds: now?.etaSeconds ?? null,
          run: { provider: event.provider, device: event.device, ...(event.fallback_from ? { fallbackFrom: event.fallback_from.reason } : {}) },
        }));
        return;
      case "stems.progress":
        setProgress((now) => ({ stage: stageLabel(event.stage), fraction: event.fraction, etaSeconds: event.eta_seconds ?? null, run: now?.run ?? null }));
        return;
      case "stems.done":
        setProgress(null);
        setDone(true);
        studio.announce(`Deck ${DECK_LETTER[deck]}: stems are ready.`);
        return;
      case "stems.failed":
        setProgress(null);
        setError(`Stem splitter: ${event.message}`);
        return;
      case "stems.cancelled":
        setProgress(null);
        setError("Stem splitter: the split was cancelled.");
        return;
      default:
    }
  }), [host, studio, deck]);

  const start = useCallback(() => {
    if (!track || !pluginId || job.current) return;
    const id = `rack-${deck}-${Date.now().toString(36)}`;
    job.current = id;
    setError(null);
    setDone(false);
    setProgress({ stage: stageLabel(null), fraction: 0, etaSeconds: null, run: null });
    host.prepareTrack(pluginId, track, id).then(
      () => {
        if (job.current !== id) return;
        setProgress(null);
        setDone(true);
      },
      (cause: unknown) => {
        if (job.current !== id) return;
        job.current = null;
        setProgress(null);
        setError(`Stem splitter: ${messageOf(cause)}`);
      },
    );
  }, [host, track, pluginId, deck]);

  const switchToStems = useCallback(() => {
    if (track && pluginId) void studio.loadTrack(deck, pluginId, track);
  }, [studio, deck, track, pluginId]);

  return { progress, done, error, start, switchToStems };
}
