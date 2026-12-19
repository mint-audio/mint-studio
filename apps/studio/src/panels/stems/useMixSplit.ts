import { useCallback, useEffect, useRef, useState } from "react";
import type { DeckId, StemCacheRef } from "../../bridge/engine";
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
  /** Attaches the split stems to the deck in place, playing or paused (`Studio.swapToStems`). */
  switchToStems(): void;
}

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

export function useMixSplit(deck: DeckId): MixSplit {
  const { host, studio } = useServices();
  const track = useStudio((state) => state.decks[deck].track);
  const pluginId = useStudio((state) => state.decks[deck].pluginId);
  const epoch = useStudio((state) => state.decks[deck].transport.epoch);
  // The deck's own load job splits too: its finished stems and its failure count as this rack's.
  const stemsReady = useStudio((state) => state.decks[deck].stemsReady);
  const splitFailure = useStudio((state) => state.decks[deck].splitFailure);
  const [progress, setProgress] = useState<SplitProgress | null>(null);
  const [split, setSplit] = useState<StemCacheRef | null>(null);
  const [error, setError] = useState<string | null>(null);
  const job = useRef<string | null>(null);

  // A new load on the deck forgets the previous song's split.
  useEffect(() => {
    job.current = null;
    setProgress(null);
    setSplit(null);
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
        setSplit({ track_hash: event.track_hash, model_id: event.model_id });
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
    setSplit(null);
    setProgress({ stage: stageLabel(null), fraction: 0, etaSeconds: null, run: null });
    host.prepareTrack(pluginId, track, id).then(
      (prepared) => {
        if (job.current !== id) return;
        setProgress(null);
        setSplit(prepared.stems);
        void studio.swapToStems(deck, prepared.stems);
      },
      (cause: unknown) => {
        if (job.current !== id) return;
        job.current = null;
        setProgress(null);
        setError(`Stem splitter: ${messageOf(cause)}`);
      },
    );
  }, [host, studio, track, pluginId, deck]);

  const ready = split ?? stemsReady;
  const switchToStems = useCallback(() => {
    if (ready) void studio.swapToStems(deck, ready);
  }, [studio, deck, ready]);

  const failed = error ?? (splitFailure && !split && !progress ? `${splitFailure.component}: ${splitFailure.message}` : null);
  return { progress, done: ready !== null, error: failed, start, switchToStems };
}
