import { useCallback, useEffect, useMemo, useState } from "react";
import { AnalysisError, type AnalysisGrid, type AnalysisResult, type Section } from "../../bridge/analysis";
import type { BeatGrid, DeckId } from "../../bridge/engine";
import { gridAsBeatGrid, type EditList, type Uid } from "../../bridge/library";
import type { WaveformData } from "../../bridge/waveform";
import type { MixWaveform } from "../../bridge/waveformV2";
import { DECK_LETTER } from "../../components/format";
import { useServices, useStore, useStudio } from "../../services";
import { barsOf, type Bars } from "./model";
import type { Target } from "./session";

/** The track the editor works on, once everything it needs is known. */
export interface EditorTrack {
  readonly track: Uid;
  readonly title: string;
  readonly artist: string;
  readonly grid: BeatGrid;
  readonly bars: Bars;
  readonly sections: readonly Section[];
  /** Content hash for waveforms; null when the library has none yet. */
  readonly hash: string | null;
  readonly duration: number;
  /** The deck it is loaded on (the audition deck), or null for a library track on no deck. */
  readonly deck: DeckId | null;
}

export type SourceState =
  | { readonly state: "empty" }
  | { readonly state: "pending"; readonly title: string; readonly detail: string; readonly progress?: number }
  | { readonly state: "unavailable"; readonly title: string; readonly detail: string }
  | { readonly state: "failed"; readonly title: string; readonly detail: string; readonly retry: () => void }
  | { readonly state: "ready"; readonly track: EditorTrack };

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

const NO_GRID = { state: "unavailable", title: "Set a grid first", detail: "This track has no beat grid, and edits are cut in whole bars. Set the grid on a deck (Studio's grid strip) or analyse the track." } as const;

/** An analysis grid in the engine's `deck.load` shape: its tempo from the span of its beats. */
export function analysisBeatGrid(grid: AnalysisGrid): BeatGrid | null {
  const { beats } = grid;
  if (beats.length < 2) return null;
  const bpm = (60 * (beats.length - 1)) / (beats[beats.length - 1]! - beats[0]!);
  return { beats, bpm, downbeat_index: grid.downbeat_index, beats_per_bar: grid.beats_per_bar };
}

/** The deck's track, from the studio state: pending while it loads, unavailable without a library entry or a grid. */
function useDeckSource(deck: DeckId | null): SourceState {
  const { studio } = useServices();
  const slot = useStudio((state) => (deck === null ? null : state.decks[deck]));
  const connection = useStudio((state) => state.connection);
  const features = useStudio((state) => state.features);
  const grid = slot?.grid ?? null;
  const uid = slot?.trackUid ?? null;
  const song = slot?.track ?? null;
  const hash = slot?.transport.stems?.track_hash ?? slot?.analysis?.track_hash ?? null;
  const result = useAnalysisResult(hash, slot?.analysis ?? null);
  const duration = slot ? slot.transport.durationFrames / slot.transport.sampleRate : 0;
  // One object per track and grid, so the editor's work keyed on it does not restart on every deck.state.
  const ready = useMemo<EditorTrack | null>(() => {
    const bars = grid ? barsOf(grid) : null;
    if (deck === null || !uid || !grid || !bars) return null;
    return {
      track: uid, title: song?.title ?? "Untitled", artist: song?.artist ?? "", grid, bars, sections: result?.sections ?? [], hash, duration, deck,
    };
  }, [deck, uid, grid, song, result, hash, duration]);
  if (deck === null || !slot) return { state: "empty" };
  const letter = DECK_LETTER[deck]!;
  if (connection === "connecting") return { state: "pending", title: "Connecting to the engine", detail: "The editor opens the deck's track when the engine answers." };
  if (connection === "disconnected") return { state: "unavailable", title: "Audio engine is off", detail: "The track editor works on a deck's track. The reason and Retry are at the top right." };
  if (!features.includes("edit_list")) return { state: "unavailable", title: "This engine does not support edit lists", detail: "Edits need an engine that lists the edit_list feature (protocol 1.2)." };
  switch (slot.stage) {
    case "empty":
      return { state: "empty" };
    case "preparing":
      return { state: "pending", title: `Preparing ${slot.track?.title ?? "the song"} on deck ${letter}`, detail: "Splitting stems and reading its grid.", progress: slot.jobId ? slot.splitFraction * 100 : 0 };
    case "loading":
      return { state: "pending", title: `Loading deck ${letter}`, detail: `${slot.track?.title ?? "The song"} opens here when the deck is ready.` };
    case "failed":
      return { state: "failed", title: `Deck ${letter} could not load the song`, detail: `${slot.failure?.component ?? "Engine"}: ${slot.failure?.message ?? "unknown cause"}`, retry: () => void studio.retryLoad(deck) };
    case "ready":
      break;
  }
  if (!uid) return { state: "unavailable", title: "Not in the library", detail: `Deck ${letter}'s song was not added to the library, so its edits cannot be kept. Reload it from the browser.` };
  return ready ? { state: "ready", track: ready } : NO_GRID;
}

/**
 * The analysis result (sections) of a deck's track: the one it loaded with, else read from analysis, again whenever a job for the track
 * finishes (the deck queues one when it loaded an unanalysed track).
 */
function useAnalysisResult(hash: string | null, loaded: AnalysisResult | null): AnalysisResult | null {
  const { analysis } = useServices();
  const [read, setRead] = useState<{ readonly hash: string; readonly result: AnalysisResult | null } | null>(null);
  const [done, setDone] = useState(0);
  useEffect(() => analysis.subscribe((event) => {
    if (event.type === "analysis.done" && event.track_hash === hash) setDone((at) => at + 1);
  }), [analysis, hash]);
  useEffect(() => {
    if (loaded || !hash) return;
    let live = true;
    analysis.result(hash).then((result) => live && setRead({ hash, result }), () => live && setRead({ hash, result: null }));
    return () => { live = false; };
  }, [analysis, hash, loaded, done]);
  return loaded ?? (read && read.hash === hash ? read.result : null);
}

/** A library track on no deck: its stored grid (or the analysis grid), sections and title. */
function useLibrarySource(track: Uid | null): SourceState {
  const { library, analysis } = useServices();
  const [state, setState] = useState<SourceState>({ state: "empty" });
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (track === null) {
      setState({ state: "empty" });
      return;
    }
    let live = true;
    setState({ state: "pending", title: "Opening the track", detail: "Reading its grid and sections from the library." });
    (async () => {
      const record = (await library.tracksGet([track])).tracks[0];
      if (!record) throw new Error(`The library has no track ${track}.`);
      const [override, result] = await Promise.all([
        library.gridGet(track),
        record.content_hash ? analysis.result(record.content_hash) : Promise.resolve(null),
      ]);
      const grid = (override && gridAsBeatGrid(override)) ?? (result?.grid ? analysisBeatGrid(result.grid) : null);
      const bars = grid ? barsOf(grid) : null;
      if (!live) return;
      if (!grid || !bars) {
        setState(NO_GRID);
        return;
      }
      const duration = record.meta.duration_ms ? record.meta.duration_ms / 1000 : result?.duration_seconds ?? grid.beats[grid.beats.length - 1]!;
      setState({
        state: "ready",
        track: {
          track, title: record.meta.title, artist: record.meta.artist, grid, bars, sections: result?.sections ?? [], hash: record.content_hash,
          duration, deck: null,
        },
      });
    })().catch((error: unknown) => {
      if (live) setState({ state: "failed", title: "Library could not open the track", detail: messageOf(error), retry: () => setAttempt((at) => at + 1) });
    });
    return () => { live = false; };
  }, [library, analysis, track, attempt]);
  return state;
}

/** The deck that follows focus: the focused deck when it has a song, else the first deck with one. */
export function useFollowedDeck(): DeckId | null {
  const { view } = useServices();
  const focus = useStore(view, (state) => state.focusDeck);
  const loaded = useStudio((state) => ([1, 2, 3, 4] as const).filter((deck) => state.decks[deck].stage !== "empty").join(","));
  const decks = loaded ? loaded.split(",").map((one) => Number(one) as DeckId) : [];
  if (focus !== null && decks.includes(focus)) return focus;
  return decks[0] ?? null;
}

export function useEditorSource(target: Target | null): SourceState {
  const followed = useFollowedDeck();
  const deck = target === null ? followed : target.kind === "deck" ? target.deck : null;
  const fromDeck = useDeckSource(deck);
  const fromLibrary = useLibrarySource(target?.kind === "track" ? target.track : null);
  return target?.kind === "track" ? fromLibrary : fromDeck;
}

export type Versions =
  | { readonly state: "pending" }
  | { readonly state: "ready"; readonly list: readonly EditList[] }
  | { readonly state: "failed"; readonly message: string };

/** The track's saved versions (`edits_list`), refreshed when the library's edits change. */
export function useVersions(track: Uid | null): { readonly versions: Versions; readonly reload: () => void } {
  const { library } = useServices();
  const [versions, setVersions] = useState<Versions>({ state: "pending" });
  const [revision, setRevision] = useState(0);
  const reload = useCallback(() => setRevision((at) => at + 1), []);
  useEffect(() => library.subscribe((event) => {
    if (event.type === "library.changed" && (event.external || event.areas?.includes("edits"))) reload();
  }), [library, reload]);
  useEffect(() => {
    if (track === null) return;
    let live = true;
    library.editsList(track).then(
      ({ edit_lists }) => live && setVersions({ state: "ready", list: edit_lists }),
      (error: unknown) => live && setVersions({ state: "failed", message: messageOf(error) }),
    );
    return () => { live = false; };
  }, [library, track, revision]);
  useEffect(() => setVersions({ state: "pending" }), [track]);
  return { versions, reload };
}

export type Wave =
  | { readonly state: "pending" }
  | { readonly state: "mix"; readonly data: MixWaveform }
  | { readonly state: "stems"; readonly data: WaveformData }
  | { readonly state: "failed"; readonly message: string };

/**
 * The source waveform: the three-band mix waveform from analysis, else the stem levels the deck loaded. Pending until
 * `analysis.waveform` names the track when neither exists yet.
 */
export function useWaveform(hash: string | null): Wave {
  const { analysis, studio } = useServices();
  const stems = useStore(studio.waveforms, (all) => (hash ? all[hash] : undefined));
  const [mix, setMix] = useState<{ readonly hash: string; readonly wave: Wave } | null>(null);
  const [arrived, setArrived] = useState(0);
  useEffect(() => analysis.subscribe((event) => {
    if ((event.type === "analysis.waveform" || event.type === "analysis.done") && event.track_hash === hash) setArrived((at) => at + 1);
  }), [analysis, hash]);
  useEffect(() => {
    if (!hash) return;
    let live = true;
    analysis.waveformMix(hash).then(
      (data) => live && setMix({ hash, wave: { state: "mix", data } }),
      (error: unknown) => {
        if (!live) return;
        const notYet = error instanceof AnalysisError && error.code === "invalid_input";
        setMix({ hash, wave: notYet ? { state: "pending" } : { state: "failed", message: messageOf(error) } });
      },
    );
    return () => { live = false; };
  }, [analysis, hash, arrived]);
  const fromMix = mix && mix.hash === hash ? mix.wave : null;
  if (fromMix?.state === "mix") return fromMix;
  if (stems?.state === "ready") return { state: "stems", data: stems.data };
  if (fromMix?.state === "failed" && stems?.state !== "pending") return fromMix;
  if (stems?.state === "failed" && fromMix) return { state: "failed", message: stems.message };
  return { state: "pending" };
}
