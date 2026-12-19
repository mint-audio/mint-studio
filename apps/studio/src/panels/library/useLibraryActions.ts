import { useMemo } from "react";
import type { ControlResponse } from "../../bridge/control";
import type { DeckId } from "../../bridge/engine";
import type { PluginInfo } from "../../bridge/host";
import { primaryLocation, type LibraryTrack, type Uid } from "../../bridge/library";
import { newUid } from "../../bridge/uid";
import { DECK_LETTER } from "../../components/format";
import { useServices } from "../../services";
import { deckAudible } from "../../shell/audible";
import { useHint } from "../../shell/hints";
import type { StudioState } from "../../state/studio";
import { useVisibleDecks } from "../../workspace/useProfile";
import { jobTracker } from "./jobs";

/** Why a track cannot be loaded, or null when it can; it names the track, so it reads on its own in the hint bar. */
export function loadBlocker(plugins: readonly PluginInfo[] | null, track: LibraryTrack): string | null {
  const title = `“${track.meta.title}”`;
  if (fileMissing(track)) return `${title} is missing: relocate its file first (Relocate… at the end of its row, in Studio).`;
  const plugin = plugins?.find((one) => one.id === primaryLocation(track).plugin_id);
  if (!plugin) return `${title} cannot load: its source plugin is not installed.`;
  if (plugin.lifecycle !== "ready" && plugin.lifecycle !== "degraded") return `${title} cannot load: ${plugin.name} is ${plugin.lifecycle}, turn it on in Plugins.`;
  if (!plugin.capabilities?.includes("resolve")) return `${plugin.name} is browse-only here: ${title} cannot be loaded on a deck.`;
  return null;
}

export const fileMissing = (track: LibraryTrack): boolean => track.flags.missing || primaryLocation(track).status === "missing";

/** The source can list the track but not hand it to a deck (plugin-api: no `resolve`), so the row is browse-only. */
export function browseOnly(plugins: readonly PluginInfo[] | null, track: LibraryTrack): PluginInfo | null {
  const plugin = plugins?.find((one) => one.id === primaryLocation(track).plugin_id);
  return plugin && !plugin.capabilities?.includes("resolve") ? plugin : null;
}

/** Enter's deck: the first shown deck that is empty, else the first that is not playing; null when all play. */
export function freeDeck(state: StudioState, visible: readonly DeckId[]): DeckId | null {
  const byLetter = [...visible].sort((a, b) => a - b);
  return byLetter.find((deck) => state.decks[deck].stage === "empty") ?? byLetter.find((deck) => !state.decks[deck].transport.playing) ?? null;
}

/** The first shown deck with nothing loaded, or null: a suggestion loads here before it would replace a loaded track. */
export function emptyDeck(state: StudioState, visible: readonly DeckId[]): DeckId | null {
  return [...visible].sort((a, b) => a - b).find((deck) => state.decks[deck].stage === "empty") ?? null;
}

/** `Shift+←/→`: the left and right deck of the shown pair (C and D when the focus is on one of them). */
export function deckPair(visible: readonly DeckId[], focus: DeckId | null): readonly [DeckId, DeckId] {
  return visible.length === 4 && (focus === 3 || focus === 4) ? [3, 4] : [1, 2];
}

export const describeFailure = (response: ControlResponse): string =>
  response.ok ? "" : `${response.error.domain_code ?? response.error.code}: ${response.error.message}`;

/** What the library does, each through the registry, with failures shown. */
export function useLibraryActions() {
  const services = useServices();
  const { commands, studio, host, analysis, system, view } = services;
  const say = useHint();
  const visible = useVisibleDecks();
  const tracker = jobTracker(analysis, host);

  return useMemo(() => {
    const run = async (label: string, command: string, params: Readonly<Record<string, unknown>>): Promise<ControlResponse> => {
      const response = await commands.run(command, params);
      if (!response.ok) studio.fail(label, describeFailure(response));
      return response;
    };

    // Said as the load starts: `deck.load` answers only once the deck is prepared, after Studio has already said it loaded.
    const load = async (deck: DeckId, track: LibraryTrack): Promise<void> => {
      studio.announce(`Loading ${track.meta.title} on deck ${DECK_LETTER[deck]}.`);
      await run(`Deck ${DECK_LETTER[deck]}`, "deck.load", { deck, track: track.uid });
    };

    return {
      run,
      load,
      audible: (deck: DeckId) => deckAudible(studio.state.get(), deck),
      freeDeck: () => freeDeck(studio.state.get(), visible),
      emptyDeck: () => emptyDeck(studio.state.get(), visible),
      pair: () => deckPair(visible, view.get().focusDeck),
      /** Says which deck a held key is loading onto (null when the hold ends), for the deck's own hold ring. */
      holdOnto: (deck: DeckId | null) => view.update((state) => (state.loadHold === deck ? state : { ...state, loadHold: deck })),
      say,
      addToCrate: async (crate: Uid, name: string, tracks: readonly Uid[]) => {
        const response = await run("Library", "crate.add", { crate, tracks });
        if (response.ok) {
          const { added, already_present } = response.result as { added: number; already_present: number };
          say(`Added ${added} to ${name}${already_present > 0 ? ` (${already_present} already there)` : ""}`);
        }
      },
      analyse: async (tracks: readonly Uid[], force = false) => {
        const response = await run("Analysis", "analysis.run", { tracks, ...(force ? { force: true } : {}) });
        if (response.ok) {
          const { jobs } = response.result as { jobs: readonly { job_id: string; track: Uid }[] };
          tracker.analysing(jobs);
          say(`Analysing ${jobs.length} ${jobs.length === 1 ? "track" : "tracks"}`);
        }
      },
      /** Splits stems one track after another (`stems.split`, one job per track so each row ends on its own); a cache hit answers at once. */
      splitStems: async (tracks: readonly LibraryTrack[]) => {
        say(`Splitting stems for ${tracks.length} ${tracks.length === 1 ? "track" : "tracks"}`);
        const rows = tracks.map((track) => ({ track, row: `library-split-${newUid()}` }));
        for (const { track, row } of rows) tracker.splitting(row, track.uid);
        for (const { track, row } of rows) {
          const response = await commands.run("stems.split", { tracks: [track.uid] });
          if (response.ok && (response.result as { readonly failed: number }).failed === 0) tracker.splitDone(row, track.uid);
          else {
            const failure = response.ok ? { code: "split_failed", message: "The split failed." } : { code: response.error.domain_code ?? response.error.code, message: response.error.message };
            tracker.splitFailed(row, track.uid, failure.code, failure.message);
            studio.fail("Stems", `${track.meta.title}: ${failure.message}`);
          }
        }
      },
      relocate: async (track: LibraryTrack) => {
        const path = await system.pickFile({ title: `Find “${track.meta.title}”`, filters: [{ name: "Audio", extensions: ["wav", "flac", "mp3", "aiff", "m4a", "ogg"] }] });
        if (!path) return;
        const response = await run("Library", "track.relocate", { uid: track.uid, path });
        if (response.ok) say(`Relocated ${track.meta.title}`);
      },
    };
  }, [analysis, commands, say, studio, system, tracker, view, visible]);
}

export type LibraryActions = ReturnType<typeof useLibraryActions>;
