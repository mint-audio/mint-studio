// The set planner's state: the lineup, automix options, the revisions of the arrangement, the saved sets, the set player and the transition
// preview. It lives apart from the panel (one per services) so it survives a workspace switch and feeds the Booth's set chip.
import { AutomixError, type AutomixArrangement, type AutomixDiagnostic, type AutomixStatus, type AutomixTrack } from "../../bridge/host";
import type { IsoDateTime, LibrarySet, LibraryTrack, Uid } from "../../bridge/library";
import type { ControlResponse } from "../../bridge/control";
import { newUid } from "../../bridge/uid";
import type { Services } from "../../services";
import { Store } from "../../state/store";
import { lineupSong, playsFullMix, trackFacts, unusableReason, type LineupSong } from "./facts";
import {
  changeProblem, deleteSong, moveSong, readArrangement, reshapeChange, withRefusal, setTransitionKind, toggleSongLock, togglePartMute, toggleTransitionLock, trimSong, type Arrangement, type SetOptions,
} from "./model";
import type { TransitionKind } from "../../bridge/suggest";

export interface Revision {
  readonly arrangement: Arrangement;
  /** What made it: "Planned", "Another take", "Moved Night Drive 4 bars later". */
  readonly label: string;
  readonly at: number;
}

export interface Failure {
  readonly title: string;
  readonly message: string;
  readonly code: string;
}

export type SavedSets =
  | { readonly state: "pending" }
  | { readonly state: "failed"; readonly message: string }
  | { readonly state: "ready"; readonly sets: readonly { readonly uid: Uid; readonly name: string; readonly updated_at: IsoDateTime }[] };

export interface Preview {
  readonly transition: string;
  readonly state: "pending" | "playing";
}

/** A stem split of lineup songs under way: one song at a time, `done` of `total` finished, `uid` and `title` the one splitting now. */
export interface Splitting {
  readonly done: number;
  readonly total: number;
  readonly failed: number;
  readonly uid: Uid;
  readonly title: string;
  /** Asked to stop: the song splitting now finishes, the rest are left. */
  readonly stopping: boolean;
}

export interface SetState {
  readonly lineup: readonly LineupSong[];
  /** Songs being looked up before they join the lineup. */
  readonly adding: number;
  readonly options: SetOptions;
  readonly seed: number;
  readonly name: string;
  /** The library set this is, once saved or opened. */
  readonly saved: { readonly uid: Uid; readonly created_at: IsoDateTime } | null;
  /** Revisions since the last save or open. */
  readonly dirty: boolean;
  readonly revisions: readonly Revision[];
  /** Index into `revisions` of the one shown; -1 before the first plan. */
  readonly current: number;
  /** The planning or saving under way, in words. */
  readonly busy: string | null;
  readonly splitting: Splitting | null;
  /** The last stem split's failures, shown beside the split action with a retry. */
  readonly splitFailure: Failure | null;
  readonly failure: Failure | null;
  readonly playing: AutomixStatus | null;
  readonly preview: Preview | null;
  /** The selected song, part or transition id. */
  readonly selected: string | null;
  readonly sets: SavedSets;
  /** Horizontal zoom, CSS px per mix beat. */
  readonly pxPerBeat: number;
}

export const DEFAULT_OPTIONS: SetOptions = { vibe: "build", bold: "club", stay: "medium", lead: true, max_decks: 2 };
/** Zoom steps, CSS px per mix beat (0.25 to 16). */
export const ZOOMS = [0.25, 0.35, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8, 12, 16] as const;
const POLL_MS = 1000;

const initial = (): SetState => ({
  lineup: [], adding: 0, options: DEFAULT_OPTIONS, seed: 1, name: "", saved: null, dirty: false, revisions: [], current: -1, busy: null, splitting: null, splitFailure: null, failure: null,
  playing: null, preview: null, selected: null, sets: { state: "pending" }, pxPerBeat: 2,
});

const failureOf = (title: string, error: unknown): Failure => ({
  title, message: error instanceof Error ? error.message : String(error), code: error instanceof AutomixError ? error.code : (error as { code?: string }).code ?? "failed",
});

/** The result of a registry command, or its refusal thrown with the domain's code. */
function resultOf<T>(response: ControlResponse): T {
  if (response.ok) return response.result as T;
  throw Object.assign(new Error(response.error.message), { code: response.error.domain_code ?? response.error.code });
}

const pickSeed = () => 1 + Math.floor(Math.random() * 2 ** 31);

/** The document (`settings/set-draft.json`) the set being worked on is kept in, saved or not, so a relaunch picks it up again. */
export const DRAFT_NAME = "set-draft";

/** What the draft keeps: the lineup by uid, the options, the name and library set, and the arrangement shown (not its revision history). */
interface Draft {
  readonly v: 1;
  readonly lineup: readonly Uid[];
  readonly options: SetOptions;
  readonly seed: number;
  readonly name: string;
  readonly saved: SetState["saved"];
  readonly dirty: boolean;
  readonly arrangement: Arrangement | null;
}

const draftOf = (state: SetState): Draft => ({
  v: 1, lineup: state.lineup.map((song) => song.uid), options: state.options, seed: state.seed, name: state.name, saved: state.saved, dirty: state.dirty,
  arrangement: state.revisions[state.current]?.arrangement ?? null,
});

/** A stored draft, or null when there is none or it is not one this version wrote. */
function readDraft(text: string | null): Draft | null {
  if (text === null) return null;
  const raw = JSON.parse(text) as Partial<Draft> | null;
  if (raw?.v !== 1 || !Array.isArray(raw.lineup) || typeof raw.name !== "string" || typeof raw.seed !== "number") return null;
  return {
    v: 1, lineup: raw.lineup.filter((uid): uid is Uid => typeof uid === "string"), options: { ...DEFAULT_OPTIONS, ...raw.options }, seed: raw.seed, name: raw.name,
    saved: raw.saved ?? null, dirty: raw.dirty === true, arrangement: raw.arrangement ? readArrangement(raw.arrangement as unknown as AutomixArrangement) : null,
  };
}

export class SetController {
  readonly state = new Store<SetState>(initial());
  /** Planner facts by `track_id`, built once per lineup song. */
  private readonly facts = new Map<string, AutomixTrack | null>();
  private modelId: Promise<string> | null = null;
  private poll: ReturnType<typeof setInterval> | null = null;
  private readonly stops: (() => void)[] = [];
  private disposed = false;
  /** The draft as last read or written, so an unchanged one is not written again. */
  private draftText: string | null = null;
  private draftWriting: Promise<void> = Promise.resolve();

  constructor(private readonly services: Services) {
    this.stops.push(services.library.subscribe((event) => {
      if (event.type !== "library.changed") return;
      if (event.areas?.includes("sets")) void this.refreshSets();
      const updated = new Set(event.tracks?.updated ?? []);
      const touched = this.state.get().lineup.filter((song) => updated.has(song.uid)).map((song) => song.uid);
      if (touched.length > 0) void this.reloadSongs(touched);
    }));
    this.stops.push(services.studio.state.subscribe(() => void this.takeQueue()));
    void this.takeQueue();
    void this.restoreDraft().finally(() => {
      if (this.disposed) return;
      this.stops.push(this.state.subscribe(() => this.keepDraft()));
      this.keepDraft();
    });
  }

  // The draft: the set being worked on survives a relaunch

  /** Picks up the set a previous launch was working on, unless the DJ already started another. */
  private async restoreDraft(): Promise<void> {
    let draft: Draft | null;
    try {
      const text = await this.services.documents.read("settings", DRAFT_NAME);
      this.draftText = text;
      draft = readDraft(text);
    } catch (error) {
      this.update({ failure: failureOf("The set from last time did not come back", error) });
      return;
    }
    const now = this.state.get();
    if (this.disposed || !draft || now.lineup.length > 0 || now.adding > 0 || now.revisions.length > 0 || now.name !== "") return;
    const { arrangement } = draft;
    this.update({
      options: draft.options, seed: draft.seed, name: draft.name, saved: draft.saved, dirty: draft.dirty,
      revisions: arrangement ? [{ arrangement, label: draft.saved && !draft.dirty ? `Opened ${draft.name}` : "Kept from last time", at: Date.now() }] : [],
      current: arrangement ? 0 : -1,
    });
    await this.addTracks(draft.lineup);
  }

  /** Writes the draft when what it keeps changed; writes run one after another so the last one wins. */
  private keepDraft(): void {
    const text = JSON.stringify(draftOf(this.state.get()));
    if (text === this.draftText) return;
    this.draftText = text;
    this.draftWriting = this.draftWriting.then(() => this.services.documents.write("settings", DRAFT_NAME, text)).catch((error: unknown) => {
      this.update({ failure: failureOf("The set in progress was not kept for next time", error) });
    });
  }

  dispose(): void {
    this.disposed = true;
    for (const stop of this.stops.splice(0)) stop();
    if (this.poll) clearInterval(this.poll);
  }

  private update(change: Partial<SetState>): void {
    this.state.update((state) => ({ ...state, ...change }));
  }

  get arrangement(): Arrangement | null {
    const { revisions, current } = this.state.get();
    return revisions[current]?.arrangement ?? null;
  }

  // Lineup

  /** Songs the browser queued ("Add to set") join the lineup, looked up in the library by their source location. */
  private async takeQueue(): Promise<void> {
    const queue = this.services.studio.state.get().queue;
    if (queue.length === 0) return;
    for (const item of queue) this.services.studio.removeQueued(item.key);
    await this.addRefs(queue.map((item) => ({ plugin_id: item.pluginId, track_id: item.track.id })));
  }

  /** Adds songs by their source location (a drop from a source listing). */
  async addRefs(refs: readonly { readonly plugin_id: string; readonly track_id: string }[]): Promise<void> {
    this.update({ adding: this.state.get().adding + refs.length });
    const found: LibraryTrack[] = [];
    let failed: unknown = null;
    for (const ref of refs) {
      try { found.push(await this.services.library.tracksLookup(ref)); } catch (error) { failed = error; }
    }
    this.update({ adding: Math.max(0, this.state.get().adding - refs.length) });
    this.append(found);
    if (failed) this.update({ failure: failureOf("Could not add a song", failed) });
  }

  /** Adds library tracks by uid, in order, skipping ones already lined up. */
  async addTracks(uids: readonly Uid[]): Promise<void> {
    if (uids.length === 0) return;
    this.update({ adding: this.state.get().adding + uids.length, failure: null });
    try {
      const { tracks } = await this.services.library.tracksGet(uids);
      this.append(tracks);
    } catch (error) {
      this.update({ failure: failureOf("Could not add songs", error) });
    } finally {
      this.update({ adding: Math.max(0, this.state.get().adding - uids.length) });
    }
  }

  private append(tracks: readonly LibraryTrack[]): void {
    const lineup = this.state.get().lineup;
    const have = new Set(lineup.map((song) => song.uid));
    const fresh = tracks.filter((track) => !have.has(track.uid) && (have.add(track.uid), true)).map(lineupSong);
    if (fresh.length > 0) this.update({ lineup: [...lineup, ...fresh] });
  }

  private async reloadSongs(uids: readonly Uid[]): Promise<void> {
    const { tracks } = await this.services.library.tracksGet(uids);
    const byUid = new Map(tracks.map((track) => [track.uid, lineupSong(track)]));
    for (const song of byUid.values()) this.facts.delete(song.track_id);
    this.update({ lineup: this.state.get().lineup.map((song) => byUid.get(song.uid) ?? song) });
  }

  removeSong(uid: Uid): void {
    this.update({ lineup: this.state.get().lineup.filter((song) => song.uid !== uid) });
  }

  moveInLineup(uid: Uid, offset: -1 | 1): void {
    const lineup = [...this.state.get().lineup];
    const at = lineup.findIndex((song) => song.uid === uid);
    const to = at + offset;
    if (at < 0 || to < 0 || to >= lineup.length) return;
    [lineup[at], lineup[to]] = [lineup[to]!, lineup[at]!];
    this.update({ lineup });
  }

  clearLineup(): void {
    this.update({ lineup: [] });
  }

  /** Queues analysis for lineup songs that have none (the registry's `analysis.run`). */
  async analyse(): Promise<void> {
    const uids = this.state.get().lineup.filter((song) => !song.analysed && !song.missing).map((song) => song.uid);
    if (uids.length === 0) return;
    try {
      resultOf(await this.services.commands.run("analysis.run", { tracks: uids }));
      this.services.studio.announce(`Analysing ${uids.length} ${uids.length === 1 ? "song" : "songs"} for the set.`);
    } catch (error) {
      this.update({ failure: failureOf("Analysis did not start", error) });
    }
  }

  /**
   * Splits the stems of the lineup songs that play their full mix (the registry's `stems.split`, one song at a time so the panel can
   * count), then, when a set is planned, replans around it so the newly split songs mix by stems. A song whose split fails is counted and
   * keeps playing its full mix.
   */
  async splitStems(): Promise<void> {
    if (this.state.get().splitting) return;
    const songs = this.state.get().lineup.filter(playsFullMix);
    if (songs.length === 0) return;
    this.update({ splitting: { done: 0, total: songs.length, failed: 0, uid: songs[0]!.uid, title: songs[0]!.title, stopping: false }, splitFailure: null });
    let failed = 0;
    let lastFailure = "";
    const split: Uid[] = [];
    for (const [at, song] of songs.entries()) {
      const now = this.state.get().splitting;
      if (!now || now.stopping) break;
      this.update({ splitting: { ...now, done: at, uid: song.uid, title: song.title } });
      try {
        resultOf(await this.services.commands.run("stems.split", { tracks: [song.uid] }));
        split.push(song.uid);
      } catch (error) {
        failed += 1;
        lastFailure = `${song.title}: ${error instanceof Error ? error.message : String(error)}`;
        this.update({ splitting: { ...this.state.get().splitting!, failed } });
      }
    }
    this.update({ splitting: null });
    const words = (count: number) => `${count} ${count === 1 ? "song" : "songs"}`;
    if (split.length > 0) {
      try {
        await this.reloadSongs(split);
      } catch (error) {
        this.update({ splitFailure: failureOf("The lineup did not refresh after the split", error) });
        return;
      }
      this.services.studio.announce(`Split the stems of ${words(split.length)} for the set.`);
      if (this.arrangement) await this.plan("replan");
    }
    if (failed > 0) this.update({ splitFailure: { title: `${words(failed)} could not be split`, message: lastFailure, code: "split_failed" } });
  }

  /** Stops a stem split after the song splitting now. */
  stopSplitting(): void {
    const splitting = this.state.get().splitting;
    if (splitting) this.update({ splitting: { ...splitting, stopping: true } });
  }

  setOptions(change: Partial<SetOptions>): void {
    this.update({ options: { ...this.state.get().options, ...change } });
  }

  setName(name: string): void {
    this.update({ name, dirty: true });
  }

  // Planning

  private stemModel(): Promise<string> {
    this.modelId ??= this.services.setup.plan({ analysis: false }).then((plan) => plan.model_id).catch((error: unknown) => {
      this.modelId = null;
      throw error;
    });
    return this.modelId;
  }

  /** Planner facts for the lineup, in lineup order; songs without analysis are left out (the panel says why). */
  private async lineupFacts(): Promise<AutomixTrack[]> {
    const lineup = this.state.get().lineup.filter((song) => unusableReason(song) !== "File missing");
    const wanted = lineup.filter((song) => !this.facts.has(song.track_id));
    if (wanted.length > 0) {
      const [modelId, { tracks }] = await Promise.all([this.stemModel(), this.services.library.tracksGet(wanted.map((song) => song.uid))]);
      const facts = await Promise.all(tracks.map((track) => trackFacts(track, this.services.analysis, modelId)));
      tracks.forEach((track, at) => this.facts.set(lineupSong(track).track_id, facts[at] ?? null));
    }
    return lineup.flatMap((song) => {
      const facts = this.facts.get(song.track_id);
      return facts ? [facts] : [];
    });
  }

  private async run(label: string, title: string, work: () => Promise<void>): Promise<void> {
    if (this.state.get().busy) return;
    this.update({ busy: label, failure: null });
    try {
      await work();
    } catch (error) {
      this.update({ failure: failureOf(title, error) });
    } finally {
      this.update({ busy: null });
    }
  }

  private push(arrangement: Arrangement, label: string): void {
    const { revisions, current } = this.state.get();
    const kept = revisions.slice(0, current + 1);
    this.update({ revisions: [...kept, { arrangement, label, at: Date.now() }], current: kept.length, dirty: true });
  }

  /**
   * Plans the lineup. `fresh` starts over (no locks kept, history restarts); `take` re-plans with a new seed keeping locked items (Another
   * take); `replan` keeps the seed and locked items, so only what the edits made room for changes.
   */
  plan(mode: "fresh" | "take" | "replan"): Promise<void> {
    const base = mode === "fresh" ? null : this.arrangement;
    const label = mode === "fresh" ? "Planning the set" : mode === "take" ? "Planning another take" : "Replanning around your changes";
    return this.run(label, "Automix could not plan the set", async () => {
      const tracks = await this.lineupFacts();
      if (tracks.length === 0) throw new AutomixError("no_usable_track", "No song in the lineup has an analysis with a beat grid yet.", []);
      const seed = mode === "take" || !base ? pickSeed() : base.seed;
      const { options } = this.state.get();
      const planned = readArrangement(await this.services.host.automix.plan({ seed, options, tracks, ...(base ? { base } : {}) }));
      const arrangement = base ? { ...planned, revision: this.nextRevision(), parent_revision: base.revision } : planned;
      if (!base) this.update({ revisions: [], current: -1 });
      this.update({ seed, selected: null });
      this.push(arrangement, mode === "fresh" ? "Planned" : mode === "take" ? "Another take" : "Replanned");
    });
  }

  private nextRevision(): number {
    return this.state.get().revisions.reduce((most, one) => Math.max(most, one.arrangement.revision), 0) + 1;
  }

  /** Applies a hand edit as a new revision. */
  private edit(label: string, change: (arrangement: Arrangement, revision: number) => Arrangement): void {
    const arrangement = this.arrangement;
    if (!arrangement || arrangement.preview) return;
    const next = change(arrangement, this.nextRevision());
    if (next !== arrangement) this.push(next, label);
  }

  private titleOf(songId: string): string {
    const song = this.arrangement?.songs.find((one) => one.id === songId);
    if (!song) return songId;
    return this.state.get().lineup.find((one) => one.track_id === song.track.track_id)?.title ?? this.facts.get(song.track.track_id)?.title ?? song.track.track_id;
  }

  moveSong(id: string, beats: number): void {
    const bars = Math.round(beats / (this.arrangement?.beats_per_bar ?? 4));
    this.edit(`Moved ${this.titleOf(id)} ${Math.abs(bars)} ${Math.abs(bars) === 1 ? "bar" : "bars"} ${bars > 0 ? "later" : "earlier"}`, (a, r) => moveSong(a, id, beats, r));
  }

  trimSong(id: string, edge: "start" | "end", beats: number): void {
    const song = this.arrangement?.songs.find((one) => one.id === id);
    const length = song ? this.facts.get(song.track.track_id)?.beats.length : undefined;
    this.edit(`Trimmed the ${edge} of ${this.titleOf(id)}`, (a, r) => trimSong(a, id, edge, beats, r, length));
  }

  deleteSong(id: string): void {
    const title = this.titleOf(id);
    this.edit(`Removed ${title}`, (a, r) => deleteSong(a, id, r));
    if (this.state.get().selected === id) this.update({ selected: null });
  }

  toggleSongLock(id: string): void {
    const locked = this.arrangement?.songs.find((one) => one.id === id)?.locked;
    this.edit(`${locked ? "Unlocked" : "Locked"} ${this.titleOf(id)}`, (a, r) => toggleSongLock(a, id, r));
  }

  toggleTransitionLock(id: string): void {
    const transition = this.arrangement?.transitions.find((one) => one.id === id);
    if (!transition) return;
    this.edit(`${transition.locked ? "Unlocked" : "Locked"} the ${transition.kind} into ${this.titleOf(transition.to_song)}`, (a, r) => toggleTransitionLock(a, id, r));
  }

  setTransitionKind(id: string, kind: TransitionKind): void {
    const transition = this.arrangement?.transitions.find((one) => one.id === id);
    if (!transition) return;
    this.edit(`Made the change into ${this.titleOf(transition.to_song)} a ${kind}`, (a, r) => setTransitionKind(a, id, kind, r));
  }

  /** The outgoing track's length in its own beats, when its facts are known. */
  private fromTrackBeats(transitionId: string): number | undefined {
    const transition = this.arrangement?.transitions.find((one) => one.id === transitionId);
    const from = transition && this.arrangement?.songs.find((one) => one.id === transition.from_song);
    return from ? this.facts.get(from.track.track_id)?.beats.length : undefined;
  }

  /** Why a change cannot span mix beats `[start, end]`, or null when it can. */
  changeProblem(id: string, start: number, end: number): string | null {
    const arrangement = this.arrangement;
    return arrangement ? changeProblem(arrangement, id, start, end, this.fromTrackBeats(id)) : "No set is planned";
  }

  /** Makes a change `bars` long from where it starts. */
  setChangeBars(id: string, bars: number): void {
    const transition = this.arrangement?.transitions.find((one) => one.id === id);
    if (!transition) return;
    const end = transition.at_beat + bars * (this.arrangement?.beats_per_bar ?? 4);
    this.edit(`Made the change into ${this.titleOf(transition.to_song)} ${bars} ${bars === 1 ? "bar" : "bars"} long`,
      (a, r) => reshapeChange(a, id, transition.at_beat, end, r, this.fromTrackBeats(id)));
  }

  /** Moves a change by whole bars; both songs' music stays where it is, only the handover moves. */
  nudgeChange(id: string, bars: number): void {
    const transition = this.arrangement?.transitions.find((one) => one.id === id);
    if (!transition || bars === 0) return;
    const beats = bars * (this.arrangement?.beats_per_bar ?? 4);
    this.edit(`Started the change into ${this.titleOf(transition.to_song)} ${Math.abs(bars)} ${Math.abs(bars) === 1 ? "bar" : "bars"} ${bars > 0 ? "later" : "earlier"}`,
      (a, r) => reshapeChange(a, id, transition.at_beat + beats, transition.at_beat + transition.beats + beats, r, this.fromTrackBeats(id)));
  }

  togglePartMute(id: string): void {
    const part = this.arrangement?.parts.find((one) => one.id === id);
    if (!part) return;
    this.edit(`${part.muted ? "Unmuted" : "Muted"} a part`, (a, r) => togglePartMute(a, id, r));
  }

  select(id: string | null): void {
    this.update({ selected: id });
  }

  /** Shows an earlier or later revision; editing it starts a new branch from there. */
  showRevision(index: number): void {
    const { revisions } = this.state.get();
    if (index < 0 || index >= revisions.length) return;
    this.update({ current: index, selected: null, dirty: true });
  }

  undo(): void {
    this.showRevision(this.state.get().current - 1);
  }

  redo(): void {
    this.showRevision(this.state.get().current + 1);
  }

  setZoom(pxPerBeat: number): void {
    this.update({ pxPerBeat: Math.min(16, Math.max(0.25, pxPerBeat)) });
  }

  zoomStep(direction: 1 | -1): void {
    const { pxPerBeat } = this.state.get();
    const next = direction > 0 ? ZOOMS.find((one) => one > pxPerBeat + 1e-6) : [...ZOOMS].reverse().find((one) => one < pxPerBeat - 1e-6);
    if (next !== undefined) this.setZoom(next);
  }

  // Saved sets

  async refreshSets(): Promise<void> {
    if (this.state.get().sets.state !== "ready") this.update({ sets: { state: "pending" } });
    try {
      const { sets } = resultOf<{ sets: Extract<SavedSets, { state: "ready" }>["sets"] }>(await this.services.commands.run("set.list"));
      this.update({ sets: { state: "ready", sets } });
    } catch (error) {
      this.update({ sets: { state: "failed", message: error instanceof Error ? error.message : String(error) } });
    }
  }

  save(): Promise<void> {
    const arrangement = this.arrangement;
    const { name, saved } = this.state.get();
    if (!arrangement || arrangement.preview || !name.trim()) return Promise.resolve();
    return this.run(`Saving ${name.trim()}`, "The set was not saved", async () => {
      const now = new Date().toISOString();
      const set: LibrarySet = { uid: saved?.uid ?? newUid(), name: name.trim(), arrangement, created_at: saved?.created_at ?? now, updated_at: now };
      const stored = resultOf<LibrarySet>(await this.services.commands.run("set.put", { set }));
      this.update({ saved: { uid: stored.uid, created_at: stored.created_at }, name: stored.name, dirty: false });
      this.services.studio.announce(`Saved the set ${stored.name}.`);
    });
  }

  open(uid: Uid): Promise<void> {
    return this.run("Opening the set", "The set did not open", async () => {
      const set = resultOf<LibrarySet>(await this.services.commands.run("set.show", { uid }));
      const arrangement = readArrangement(set.arrangement);
      const looked = await Promise.allSettled(arrangement.songs.map((song) => this.services.library.tracksLookup(song.track)));
      const found = looked.flatMap((one) => (one.status === "fulfilled" ? [one.value] : []));
      const lost = looked.length - found.length;
      this.facts.clear();
      this.update({
        lineup: [], name: set.name, saved: { uid: set.uid, created_at: set.created_at }, revisions: [{ arrangement, label: `Opened ${set.name}`, at: Date.now() }],
        current: 0, dirty: false, selected: null, seed: arrangement.seed, options: { ...DEFAULT_OPTIONS, ...arrangement.options },
      });
      this.append(found);
      if (lost > 0) {
        this.update({ failure: { title: `${lost} ${lost === 1 ? "song" : "songs"} of ${set.name} missing`, message: "The library no longer has them: the set shows them but cannot play or preview them.", code: "not_found" } });
      }
    });
  }

  async deleteSet(uid: Uid): Promise<void> {
    try {
      resultOf(await this.services.commands.run("set.delete", { uid }));
      if (this.state.get().saved?.uid === uid) this.update({ saved: null, dirty: true });
      await this.refreshSets();
    } catch (error) {
      this.update({ failure: failureOf("The set was not deleted", error) });
    }
  }

  /** A new, empty set: the lineup stays. */
  newSet(): void {
    this.update({ name: "", saved: null, revisions: [], current: -1, dirty: false, selected: null, failure: null });
  }

  // Playing

  play(): Promise<void> {
    const arrangement = this.arrangement;
    if (!arrangement) return Promise.resolve();
    return this.run("Starting the set", "The set did not start", async () => {
      const tracks = await this.lineupFacts();
      const sent = await this.services.host.automix.apply(arrangement, tracks).catch((error: unknown) => {
        if (error instanceof AutomixError) this.markRefused(arrangement, error.diagnostics);
        throw error;
      });
      this.services.studio.announce(`The set started: ${sent.commands} commands planned.`);
      await this.refreshStatus();
      this.watch();
    });
  }

  /** Puts compile's refusal on the revision it refused, in place (it is the same revision, now checked), so Play says why it cannot. */
  private markRefused(arrangement: Arrangement, diagnostics: readonly AutomixDiagnostic[]): void {
    const checked = withRefusal(arrangement, diagnostics);
    if (checked === arrangement) return;
    this.update({ revisions: this.state.get().revisions.map((one) => (one.arrangement === arrangement ? { ...one, arrangement: checked } : one)) });
  }

  async stop(): Promise<void> {
    try {
      await this.services.host.automix.stop();
      this.services.studio.announce("The set stopped; what plays keeps playing.");
    } catch (error) {
      this.update({ failure: failureOf("The set did not stop", error) });
    }
    await this.refreshStatus();
  }

  private async refreshStatus(): Promise<void> {
    try {
      const status = await this.services.host.automix.status();
      this.update({ playing: status.active ? status : null });
      if (!status.active && this.poll) {
        clearInterval(this.poll);
        this.poll = null;
      }
    } catch (error) {
      this.update({ playing: null, failure: failureOf("Lost track of the set", error) });
    }
  }

  private watch(): void {
    if (this.poll) return;
    this.poll = setInterval(() => void this.refreshStatus(), POLL_MS);
  }

  // Transition preview

  /** Pre-listens a transition on the cue output (the registry's `set.preview`), never disturbing master. */
  async preview(transitionId: string): Promise<void> {
    const arrangement = this.arrangement;
    const transition = arrangement?.transitions.find((one) => one.id === transitionId);
    if (!arrangement || !transition) return;
    const uidOf = (songId: string) => {
      const song = arrangement.songs.find((one) => one.id === songId);
      return song && this.state.get().lineup.find((one) => one.track_id === song.track.track_id && one.plugin_id === song.track.plugin_id)?.uid;
    };
    const from = uidOf(transition.from_song);
    const to = uidOf(transition.to_song);
    if (!from || !to) {
      this.update({ failure: { title: "No preview", message: "Both songs of this change must be in the library to preview it.", code: "not_found" } });
      return;
    }
    if (this.state.get().preview) await this.stopPreview();
    this.update({ preview: { transition: transitionId, state: "pending" }, failure: null });
    try {
      resultOf(await this.services.commands.run("set.preview", { from, to, kind: transition.kind }));
      this.update({ preview: { transition: transitionId, state: "playing" } });
      this.services.studio.announce(`Previewing the ${transition.kind} into ${this.titleOf(transition.to_song)} on the cue output.`);
    } catch (error) {
      this.update({ preview: null, failure: failureOf("The preview did not start", error) });
    }
  }

  async stopPreview(): Promise<void> {
    this.update({ preview: null });
    try {
      await this.services.suggest.stopPreview();
    } catch (error) {
      this.update({ failure: failureOf("The preview did not stop", error) });
    }
  }

  dismissFailure(): void {
    this.update({ failure: null });
  }

  dismissSplitFailure(): void {
    this.update({ splitFailure: null });
  }
}

const controllers = new WeakMap<Services, SetController>();

/** The set controller of these services, made on first use. */
export function setControllerFor(services: Services): SetController {
  let controller = controllers.get(services);
  if (!controller) {
    controller = new SetController(services);
    controllers.set(services, controller);
  }
  return controller;
}
