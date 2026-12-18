import type { ControlResponse } from "../../bridge/control";
import type { DeckId, LaunchMode, PadIndex, Quantize, StemName } from "../../bridge/engine";
import { STEM_NAMES } from "../../bridge/engine";
import type { LibraryClip, PadPreset, TrackColour, Uid } from "../../bridge/library";
import { DECK_LETTER } from "../../components/format";
import type { Services } from "../../services";
import type { DeckSlot } from "../../state/decks";
import { padKey } from "../../state/pads";
import { masterDeck, type Studio } from "../../state/studio";
import { barsPlayed, captureName, fitBars, isBusy, type PadAt } from "./padModel";
import { libraryLists, markCapture, padView, type CaptureChoice, type CaptureWait } from "./padView";

/** Where the pad grid's refusals go: the hint bar's spoken line (gestures) and the notice line (failures, via `studio.fail`). */
export type Say = (text: string) => void;

const where = ({ row, column }: PadAt) => `row ${row}, column ${column}`;

/** Bars a deck has played before its playhead for a capture, or null when its span is not bars (a loop pass, a gridless deck). */
export function playedFor(slot: DeckSlot): number | null {
  const { transport, grid } = slot;
  if (!grid) return null;
  const { loop, beat } = transport;
  if (loop?.active && beat !== null && beat >= loop.startBeat && beat < loop.endBeat) return null;
  return barsPlayed({ beat, timelineBeat: transport.edit?.timelineBeat ?? null, downbeat: grid.downbeat_index, beatsPerBar: transport.beatsPerBar });
}

/** The one follower per `Studio` that fires a waiting capture (see `CaptureWait`), whichever grid action started it. */
const waiters = new WeakMap<Studio, () => void>();

/**
 * Every pad grid action, each one a registry command (docs/control.md) so keys, controllers, scripts and these buttons share one path.
 * Engine refusals already show on the pad and in the hint bar (`Studio.run`); other refusals name their component in the notice line.
 */
export class PadActions {
  constructor(private readonly services: Services, private readonly say: Say) {}

  private get view() {
    return padView(this.services.studio);
  }

  private report(label: string, response: ControlResponse): boolean {
    if (!response.ok && response.error.domain !== "engine") this.services.studio.fail(label, response.error.message);
    return response.ok;
  }

  private async run(label: string, command: string, params: Readonly<Record<string, unknown>>): Promise<ControlResponse> {
    const response = await this.services.commands.run(command, params);
    this.report(label, response);
    return response;
  }

  private cell(pad: PadAt) {
    return this.services.studio.state.get().pads[padKey(pad.row, pad.column)];
  }

  launch(pad: PadAt, action: "press" | "release"): void {
    void this.run("Pad grid", "clip.launch", { row: pad.row, column: pad.column, action });
  }

  stopRow(row: PadIndex): void {
    void this.run("Pad grid", "grid.row.stop", { row });
  }

  stopAll(): void {
    void this.run("Pad grid", "grid.stop_all", {});
  }

  launchColumn(column: PadIndex): void {
    void this.run("Pad grid", "grid.column.launch", { column });
  }

  quantize(value: Quantize): void {
    void this.run("Pad grid", "grid.quantize", { value });
  }

  rowMute(row: PadIndex, on: boolean): void {
    void this.run("Pad grid", "grid.row.mute", { row, on });
  }

  rowCue(row: PadIndex, on: boolean): void {
    void this.run("Pad grid", "grid.row.cue", { row, on });
  }

  rowGain(row: PadIndex, gain: number): void {
    void this.run("Pad grid", "grid.row.gain", { row, gain });
  }

  /**
   * Drops a library clip on a pad. An empty pad loads at once; a loaded one waits for a hold (it is replaced); a busy one is refused, as the
   * engine would (`pad_busy`).
   */
  dropClip(pad: PadAt, clip: Uid): void {
    const cell = this.cell(pad);
    if (isBusy(cell)) {
      this.say(`Stop the pad first: ${where(pad)} is ${cell.state}`);
      return;
    }
    if (cell.state === "loaded") {
      this.view.update((state) => ({ ...state, staged: { ...pad, kind: "load", clip } }));
      this.say(`Hold ${where(pad)} to replace its clip · Esc cancels`);
      return;
    }
    void this.loadClip(pad, clip);
  }

  async loadClip(pad: PadAt, clip: Uid, mode?: LaunchMode): Promise<boolean> {
    const response = await this.run("Pad grid", "clip.load", { row: pad.row, column: pad.column, clip, ...(mode ? { mode } : {}) });
    return response.ok;
  }

  unload(pad: PadAt): void {
    const cell = this.cell(pad);
    if (isBusy(cell)) {
      this.say(`Stop the pad first: ${where(pad)} is ${cell.state}`);
      return;
    }
    if (cell.state === "empty") return;
    void this.run("Pad grid", "clip.unload", { row: pad.row, column: pad.column });
  }

  /** Confirms the staged replacement once its hold completes. */
  confirmStaged(): void {
    const staged = this.view.get().staged;
    if (!staged) return;
    this.view.update((state) => ({ ...state, staged: null }));
    if (staged.kind === "load") void this.loadClip(staged, staged.clip);
    else void this.capture(staged, staged.choice);
  }

  cancelStaged(): void {
    if (this.view.get().staged) this.view.update((state) => ({ ...state, staged: null }));
  }

  /** The deck a capture takes from: the strip's choice, else the master deck, else the first ready deck. */
  captureDeck(choice: CaptureChoice = this.view.get().choice): DeckId | null {
    const state = this.services.studio.state.get();
    return choice.deck ?? masterDeck(state);
  }

  armCapture(on: boolean): void {
    this.view.update((state) => ({ ...state, capturing: on, staged: on ? state.staged : null, issue: on ? state.issue : null }));
    if (on) {
      const deck = this.captureDeck();
      if (deck !== null && this.view.get().choice.deck === null) this.setChoice({ deck });
    }
  }

  /** A changed choice answers the last issue: the strip goes back to its prompt. */
  setChoice(change: Partial<CaptureChoice>): void {
    this.view.update((state) => ({ ...state, choice: { ...state.choice, ...change }, issue: null }));
  }

  /**
   * The target of an armed capture (or `Alt+C` on a pad): an empty pad captures at once, a loaded one waits for a hold, a busy one is
   * refused with "Stop the pad first". A deck that has not yet played the bars asked for keeps the strip armed and offers the bars it has
   * or the next ones (`takeShort`, `waitForBars`) instead of sending a capture the engine would refuse.
   */
  captureInto(pad: PadAt, choice: CaptureChoice = this.view.get().choice): void {
    const cell = this.cell(pad);
    if (isBusy(cell)) {
      this.say("Stop the pad first");
      return;
    }
    const deck = this.captureDeck(choice);
    const played = deck === null ? null : playedFor(this.services.studio.state.get().decks[deck]);
    if (deck !== null && played !== null && played < choice.bars) {
      this.view.update((state) => ({ ...state, capturing: true, staged: null, issue: { kind: "short", ...pad, deck, played, bars: choice.bars } }));
      this.say(`Deck ${DECK_LETTER[deck]} has played ${played} of ${choice.bars} bars: take ${played === 0 ? "the next bars" : "what there is or the next bars"}`);
      return;
    }
    if (cell.state === "loaded") {
      this.view.update((state) => ({ ...state, staged: { ...pad, kind: "capture", choice } }));
      this.say(`Hold ${where(pad)} to replace it with the capture · Esc cancels`);
      return;
    }
    void this.capture(pad, choice);
  }

  /** Answers a short capture with the bars the deck has played (the longest choice that fits). */
  takeShort(): void {
    const issue = this.view.get().issue;
    if (issue?.kind !== "short") return;
    const bars = fitBars(issue.played);
    if (bars === null) return;
    this.captureInto(issue, { ...this.view.get().choice, deck: issue.deck, bars });
  }

  /**
   * Answers a short capture by waiting for the deck to play the next bars: from the bar now playing, as many as were asked. The strip
   * closes; the pad counts the bars down and fires the capture when the deck's position reaches them.
   */
  waitForBars(): void {
    const { issue, choice } = this.view.get();
    if (issue?.kind !== "short") return;
    const { studio } = this.services;
    const slot = studio.state.get().decks[issue.deck];
    const played = playedFor(slot) ?? issue.played;
    const wait: CaptureWait = { row: issue.row, column: issue.column, deck: issue.deck, track: slot.trackUid, until: played + issue.bars, choice: { ...choice, deck: issue.deck } };
    this.view.update((state) => ({ ...state, capturing: false, issue: null, wait }));
    this.say(`Captures the next ${issue.bars} bars of deck ${DECK_LETTER[issue.deck]} into ${where(issue)}${slot.transport.playing ? "" : " once it plays"} · press the pad to cancel`);
    if (waiters.has(studio)) return;
    const stop = studio.state.subscribe(() => this.followWait());
    waiters.set(studio, stop);
  }

  cancelWait(): void {
    const wait = this.view.get().wait;
    if (!wait) return;
    this.endWait();
    this.say(`Capture into ${where(wait)} cancelled`);
  }

  private endWait(): void {
    this.view.update((state) => ({ ...state, wait: null }));
    const { studio } = this.services;
    waiters.get(studio)?.();
    waiters.delete(studio);
  }

  /** Fires the waiting capture once its deck has played the bars, or drops it when the deck no longer holds that track. */
  private followWait(): void {
    const wait = this.view.get().wait;
    if (!wait) return;
    const slot = this.services.studio.state.get().decks[wait.deck];
    if (slot.stage !== "ready" || slot.trackUid !== wait.track) {
      this.endWait();
      this.say(`Capture into ${where(wait)} cancelled: deck ${DECK_LETTER[wait.deck]} changed its track`);
      return;
    }
    const played = playedFor(slot);
    if (played !== null && played < wait.until) return;
    this.endWait();
    void this.capture(wait, wait.choice);
  }

  /**
   * Sends `clip.capture` (the shell keeps the file in the library), named for its stems and track; the pad is pending until its
   * `clip.state`. A refusal re-arms the strip with the same choices and says why on it.
   */
  async capture(pad: PadAt, choice: CaptureChoice = this.view.get().choice): Promise<LibraryClip | null> {
    const { studio } = this.services;
    const deck = this.captureDeck(choice);
    if (deck === null) {
      this.say("Load a track on a deck to capture from it");
      return null;
    }
    const slot = studio.state.get().decks[deck];
    const stems: readonly StemName[] = slot.transport.stems ? choice.stems : [];
    const name = captureName(stems.length === 0 ? "mix" : stems, slot.track?.title ?? `Deck ${DECK_LETTER[deck]}`);
    this.view.update((state) => ({ ...state, capturing: false, issue: null }));
    markCapture(this.view, pad.row, pad.column, true);
    const response = await this.services.commands.run("clip.capture", {
      deck, bars: choice.bars, row: pad.row, column: pad.column, launch: choice.launch, name,
      ...(stems.length > 0 && stems.length < STEM_NAMES.length ? { stems } : {}),
    });
    markCapture(this.view, pad.row, pad.column, false);
    if (!response.ok) {
      this.report("Capture", response);
      this.view.update((state) => ({ ...state, capturing: true, issue: { kind: "failed", ...pad, message: response.error.message } }));
      return null;
    }
    const clip = response.result as LibraryClip;
    this.remember(pad, clip.uid);
    void libraryLists(this.services.library).clips.reload();
    studio.announce(`Captured ${clip.name} from deck ${DECK_LETTER[deck]} into ${where(pad)}.`);
    return clip;
  }

  /** Records which library clip a pad holds after a capture, as `Studio.loadClip` does for loads (the engine knows only the file). */
  private remember(pad: PadAt, clip: Uid): void {
    const key = padKey(pad.row, pad.column);
    this.services.studio.state.update((state) => state.pads[key].state === "empty" ? state : { ...state, pads: { ...state.pads, [key]: { ...state.pads[key], clip } } });
  }

  /**
   * Moves a pad's clip onto another pad, or swaps the two (Studio): `clip.load` and `clip.unload` pairs, refused when either is busy or the
   * source has no library clip.
   */
  async move(from: PadAt, to: PadAt): Promise<void> {
    if (from.row === to.row && from.column === to.column) return;
    const source = this.cell(from);
    const target = this.cell(to);
    if (isBusy(source) || isBusy(target)) {
      this.say("Stop both pads first: a playing pad cannot move");
      return;
    }
    if (!source.clip || !source.mode) {
      this.say(source.state === "empty" ? "That pad is empty" : "That pad's clip is not in the library, so it cannot move");
      return;
    }
    const [sourceClip, sourceMode] = [source.clip, source.mode];
    if (target.state !== "empty" && target.clip && target.mode) {
      const [targetClip, targetMode] = [target.clip, target.mode];
      if (await this.loadClip(to, sourceClip, sourceMode)) await this.loadClip(from, targetClip, targetMode);
    } else if (await this.loadClip(to, sourceClip, sourceMode)) {
      await this.run("Pad grid", "clip.unload", { row: from.row, column: from.column });
    }
    this.view.update((state) => ({ ...state, focus: to }));
  }

  /** `clip.mode` loads the clip again with the default follow tempo, so a pad that does not follow keeps its setting through the load. */
  async setMode(pad: PadAt, mode: LaunchMode, clip: LibraryClip): Promise<void> {
    const cell = this.cell(pad);
    if (cell.followTempo === false) await this.services.studio.loadClip(pad.row, pad.column, clip, { mode, followTempo: false });
    else await this.run("Pad settings", "clip.mode", { row: pad.row, column: pad.column, mode });
  }

  /** Follow tempo has no registry command of its own: it is part of the pad's load, so the clip is loaded again with it. */
  async setFollowTempo(pad: PadAt, clip: LibraryClip, followTempo: boolean): Promise<void> {
    const cell = this.cell(pad);
    await this.services.studio.loadClip(pad.row, pad.column, clip, { ...(cell.mode ? { mode: cell.mode } : {}), followTempo });
  }

  async updateClip(clip: Uid, change: { readonly name?: string; readonly colour?: TrackColour | null; readonly gain_db?: number }): Promise<LibraryClip | null> {
    const response = await this.run("Clips", "clip.update", { uid: clip, ...change });
    if (!response.ok) return null;
    void libraryLists(this.services.library).clips.reload();
    return response.result as LibraryClip;
  }

  /** A clip's gain is part of its reference: the library keeps it, then the pad is loaded again so the engine plays it. */
  async setGain(pad: PadAt, clip: Uid, gainDb: number): Promise<void> {
    const updated = await this.updateClip(clip, { gain_db: gainDb });
    const cell = this.cell(pad);
    if (updated && cell.clip === clip && !isBusy(cell)) await this.loadClip(pad, clip, cell.mode ?? undefined);
  }

  async loadPreset(preset: PadPreset): Promise<void> {
    const response = await this.run("Pad presets", "grid.preset.load", { preset: preset.uid });
    if (!response.ok) return;
    this.view.update((state) => ({ ...state, preset: preset.uid }));
    const result = response.result as { readonly loaded: number; readonly missing: readonly string[] };
    this.services.studio.announce(`Loaded preset ${preset.name}: ${result.loaded} pads${result.missing.length > 0 ? `, ${result.missing.length} clips missing` : ""}.`);
  }

  async savePreset(name: string, preset?: Uid): Promise<PadPreset | null> {
    const response = await this.run("Pad presets", "grid.preset.save", { name, ...(preset ? { preset } : {}) });
    if (!response.ok) return null;
    const saved = response.result as PadPreset;
    this.view.update((state) => ({ ...state, preset: saved.uid }));
    void libraryLists(this.services.library).presets.reload();
    this.services.studio.announce(`Saved preset ${saved.name}.`);
    return saved;
  }

  /** Renames and deletes have no registry command: they are the library's `pads_put` and `pads_delete` (DESIGN.md, Pad grid: presets). */
  async renamePreset(preset: PadPreset, name: string): Promise<void> {
    try {
      await this.services.library.padsPut({ ...preset, name, updated_at: new Date().toISOString() });
      void libraryLists(this.services.library).presets.reload();
    } catch (error) {
      this.services.studio.fail("Pad presets", error instanceof Error ? error.message : String(error));
    }
  }

  async deletePreset(preset: PadPreset): Promise<void> {
    try {
      await this.services.library.padsDelete(preset.uid);
      if (this.view.get().preset === preset.uid) this.view.update((state) => ({ ...state, preset: null }));
      void libraryLists(this.services.library).presets.reload();
    } catch (error) {
      this.services.studio.fail("Pad presets", error instanceof Error ? error.message : String(error));
    }
  }
}
