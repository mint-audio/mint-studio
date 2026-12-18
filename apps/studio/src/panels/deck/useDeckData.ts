import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import type { ControlResponse } from "../../bridge/control";
import type { AnalysisResult } from "../../bridge/analysis";
import type { DeckId } from "../../bridge/engine";
import type { LibraryGrid, LibraryTrack, StoredCue, Uid } from "../../bridge/library";
import { newUid } from "../../bridge/uid";
import { DECK_LETTER } from "../../components/format";
import { useServices, useStudio } from "../../services";

/**
 * Runs a registry command for a deck panel (one path for keys, controllers, scripts and buttons). An engine refusal is already on the
 * deck's reserved line and in the notice; any other refusal (workspace, library, missing selection) goes to the notice here.
 */
export function useDeckRun(deck: DeckId): (command: string, params?: Readonly<Record<string, unknown>>) => Promise<ControlResponse> {
  const { commands, studio } = useServices();
  return useCallback(
    (command, params = {}) =>
      commands.run(command, params).then((response) => {
        if (!response.ok && !(response.error.code === "failed" && response.error.domain === "engine")) {
          studio.fail(`Deck ${DECK_LETTER[deck]}`, response.error.message);
        }
        return response;
      }),
    [commands, studio, deck],
  );
}

const PRESS_KEYS = new Set(["Enter", " "]);

/**
 * Momentary controls (cue, hot cue, roll, censor, pad FX): pointer or Enter/Space down presses, up (or leaving, cancelling, blurring)
 * releases, so gate-style actions work from the keyboard too.
 */
export function usePress(onPress: (event: { readonly shiftKey: boolean }) => void, onRelease: () => void, disabled = false) {
  const held = useRef(false);
  const release = () => {
    if (!held.current) return;
    held.current = false;
    onRelease();
  };
  const press = (event: { readonly shiftKey: boolean }) => {
    if (disabled || held.current) return;
    held.current = true;
    onPress(event);
  };
  return {
    onPointerDown: (event: PointerEvent<HTMLElement>) => {
      if (event.button !== 0) return;
      // Capture keeps the release on this control when the finger slides off; a synthetic pointer has nothing to capture.
      try {
        event.currentTarget.setPointerCapture(event.pointerId);
      } catch {
        event.currentTarget.addEventListener("pointerleave", release, { once: true });
      }
      press(event);
    },
    onPointerUp: release,
    onPointerCancel: release,
    onLostPointerCapture: release,
    onBlur: release,
    onKeyDown: (event: KeyboardEvent<HTMLElement>) => {
      if (!PRESS_KEYS.has(event.key)) return;
      event.preventDefault();
      if (!event.repeat) press(event);
    },
    onKeyUp: (event: KeyboardEvent<HTMLElement>) => {
      if (!PRESS_KEYS.has(event.key)) return;
      event.preventDefault();
      release();
    },
  };
}

export type Loadable<T> =
  | { readonly state: "idle" }
  | { readonly state: "pending" }
  | { readonly state: "ready"; readonly value: T }
  | { readonly state: "failed"; readonly message: string };

export interface StoredTrack {
  readonly track: LibraryTrack | null;
  readonly cues: readonly StoredCue[];
  readonly grid: LibraryGrid | null;
}

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/**
 * The library's view of a deck's track: its entry (artwork, grid lock), its saved cues (names, colours, memory cues) and its grid
 * override. Re-read whenever the library says the track, its cues or its grid changed.
 */
export function useStoredTrack(uid: Uid | null): Loadable<StoredTrack> {
  const { library } = useServices();
  const [entry, setEntry] = useState<{ readonly uid: Uid; readonly value: Loadable<StoredTrack> } | null>(null);
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    if (!uid) return undefined;
    return library.subscribe((event) => {
      if (event.type !== "library.changed") return;
      const touched = event.tracks && [...event.tracks.updated, ...event.tracks.removed].includes(uid);
      if (touched || event.areas?.some((area) => area === "cues" || area === "grids")) setRevision((value) => value + 1);
    });
  }, [library, uid]);

  useEffect(() => {
    if (!uid) return undefined;
    let live = true;
    setEntry((previous) => (previous?.uid === uid ? previous : { uid, value: { state: "pending" } }));
    Promise.all([library.tracksGet([uid]), library.cuesGet(uid), library.gridGet(uid)]).then(
      ([{ tracks }, { cues }, grid]) => { if (live) setEntry({ uid, value: { state: "ready", value: { track: tracks[0] ?? null, cues, grid } } }); },
      (error: unknown) => { if (live) setEntry({ uid, value: { state: "failed", message: messageOf(error) } }); },
    );
    return () => { live = false; };
  }, [library, uid, revision]);

  if (!uid) return { state: "idle" };
  return entry?.uid === uid ? entry.value : { state: "pending" };
}

export type DeckAnalysis =
  | { readonly state: "idle" }
  | { readonly state: "pending"; readonly fraction: number | null }
  | { readonly state: "ready"; readonly result: AnalysisResult }
  | { readonly state: "failed"; readonly message: string };

/**
 * The analysis of the deck's track: the result the deck loaded with, else a deck-priority job this panel queues and follows (key,
 * sections and auto-gain need it), with its progress.
 */
export function useDeckAnalysis(deck: DeckId): DeckAnalysis {
  const { analysis } = useServices();
  const loaded = useStudio((state) => state.decks[deck].analysis);
  const ready = useStudio((state) => state.decks[deck].stage === "ready");
  const uid = useStudio((state) => state.decks[deck].trackUid);
  const hash = useStudio((state) => state.decks[deck].transport.stems?.track_hash ?? null);
  const [own, setOwn] = useState<{ readonly key: string; readonly value: DeckAnalysis } | null>(null);
  const key = `${uid ?? ""}:${hash ?? ""}`;
  const needed = ready && !loaded && uid !== null && hash !== null;

  useEffect(() => {
    if (!needed || !uid || !hash) return undefined;
    const jobId = `deck-${deck}-${newUid()}`;
    let live = true;
    const put = (value: DeckAnalysis) => { if (live) setOwn({ key, value }); };
    put({ state: "pending", fraction: null });
    const stop = analysis.subscribe((event) => {
      if (!("job_id" in event) || event.job_id !== jobId) return;
      if (event.type === "analysis.progress") put({ state: "pending", fraction: event.fraction });
      else if (event.type === "analysis.failed") put({ state: "failed", message: event.message });
      else if (event.type === "analysis.done") {
        analysis.result(hash).then(
          (result) => put(result ? { state: "ready", result } : { state: "failed", message: "Analysis finished without a result." }),
          (error: unknown) => put({ state: "failed", message: messageOf(error) }),
        );
      }
    });
    analysis.submit({ job_id: jobId, track: uid, priority: "deck" }).catch((error: unknown) => put({ state: "failed", message: messageOf(error) }));
    return () => {
      live = false;
      stop();
    };
  }, [analysis, deck, hash, key, needed, uid]);

  if (loaded) return { state: "ready", result: loaded };
  if (!needed) return { state: "idle" };
  return own?.key === key ? own.value : { state: "pending", fraction: null };
}
