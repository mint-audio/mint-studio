import { useEffect, useMemo, useState } from "react";
import { ALL_DECKS, type DeckId } from "../../bridge/engine";
import type { LibraryBridge, LibraryTrack, MusicalKey, Uid } from "../../bridge/library";
import { ratioSemitones } from "../../components/format";
import { useServices, useStudio } from "../../services";
import { masterDeck, type StudioState } from "../../state/studio";
import { shifted } from "./keys";
import { parseKey } from "./search";

/** What the library measures against on a loaded deck: the engine's transport and the deck's own analysis, as the deck shows them. */
export interface DeckFacts {
  readonly deck: DeckId;
  readonly uid: Uid | null;
  readonly title: string | null;
  readonly playing: boolean;
  /** Semitones the deck moves its key by now: its pitch shift, plus its tempo change when key lock is off. */
  readonly semitones: number;
  readonly bpm: number | null;
  readonly beatsPerBar: number;
  /** The key of the analysis the deck loaded with. */
  readonly analysisKey: MusicalKey | null;
  /** The source's key tag ("8A", "Am"), which the deck shows when it has no analysis. */
  readonly tagKey: string | null;
}

/** The deck the library measures against: the master deck, else (before any deck is ready) the one loading a track, so its rail waits. */
export function referenceDeck(state: StudioState): DeckId | null {
  return masterDeck(state) ?? ALL_DECKS.find((deck) => state.decks[deck].stage === "preparing" || state.decks[deck].stage === "loading") ?? null;
}

/** A deck's facts as one string, so a store selector keeps its identity while nothing the library uses changed. */
export function deckFactsText(state: StudioState, deck: DeckId | null): string {
  if (deck === null) return "";
  const slot = state.decks[deck];
  if (slot.stage === "empty" || (!slot.trackUid && !slot.track)) return "";
  const { transport } = slot;
  const semitones = transport.keylock ? transport.pitchSemitones : transport.pitchSemitones + ratioSemitones(transport.tempoRatio);
  const key = slot.analysis?.key;
  return JSON.stringify({
    deck, uid: slot.trackUid, title: slot.track?.title ?? null, playing: transport.playing, semitones: Math.round(semitones * 10) / 10, bpm: transport.bpm,
    beatsPerBar: transport.beatsPerBar, analysisKey: key ? { tonic: key.tonic, mode: key.mode } : null, tagKey: slot.track?.key ?? null,
  } satisfies DeckFacts);
}

/** The loaded track's facts on a deck, or null while the deck is empty. */
export function useDeckFacts(deck: DeckId | null): DeckFacts | null {
  const text = useStudio((state) => deckFactsText(state, deck));
  return useMemo(() => (text ? (JSON.parse(text) as DeckFacts) : null), [text]);
}

/** A library track by uid, kept current: every `library.changed` that names it reads it again (analysis landing, rating, tags). */
export function useLibraryTrack(uid: Uid | null): LibraryTrack | null {
  const { library } = useServices();
  const [held, setHeld] = useState<{ readonly uid: Uid; readonly track: LibraryTrack | null } | null>(null);
  useEffect(() => {
    if (!uid) return undefined;
    let live = true;
    const read = () => readTrack(library, uid).then((track) => { if (live) setHeld({ uid, track }); });
    void read();
    const stop = library.subscribe((event) => {
      if (event.type !== "library.changed") return;
      const named = event.tracks?.updated.includes(uid) || event.merged?.some((merge) => merge.into === uid) || event.external;
      if (named) void read();
    });
    return () => { live = false; stop(); };
  }, [library, uid]);
  return uid && held?.uid === uid ? held.track : null;
}

const readTrack = (library: LibraryBridge, uid: Uid): Promise<LibraryTrack | null> =>
  library.tracksGet([uid]).then(({ tracks }) => tracks[0] ?? null, () => null);

/** Where a reference key came from: an analysis (the deck's or the library's), or the file's tags. */
export type KeySource = "analysis" | "tags";

/**
 * The key heard on a deck, from the same facts the deck header uses: its analysis, else the library's stored key (an analysis that
 * finished after the load, or the user's), else the source's tag; then moved by the deck's pitch.
 */
export function heardKey(facts: DeckFacts, track: LibraryTrack | null): { readonly key: MusicalKey; readonly source: KeySource } | null {
  const analysed = facts.analysisKey ?? track?.meta.key ?? null;
  const tagged = analysed ? null : parseKey(facts.tagKey ?? "") ?? parseKey(track?.meta.key_hint ?? "");
  const key = analysed ?? tagged;
  return key ? { key: shifted(key, facts.semitones), source: analysed ? "analysis" : "tags" } : null;
}
