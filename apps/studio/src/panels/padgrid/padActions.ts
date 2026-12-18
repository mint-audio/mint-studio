import type { ControlResponse } from "../../bridge/control";
import type { DeckId, LaunchMode, PadIndex, Quantize, StemName } from "../../bridge/engine";
import { STEM_NAMES } from "../../bridge/engine";
import type { LibraryClip, PadPreset, TrackColour, Uid } from "../../bridge/library";
import { DECK_LETTER } from "../../components/format";
import type { Services } from "../../services";
import { padKey } from "../../state/pads";
import { masterDeck } from "../../state/studio";
import { isBusy, type PadAt } from "./padModel";
import { libraryLists, markCapture, padView, type CaptureChoice } from "./padView";

/** Where the pad grid's refusals go: the hint bar's spoken line (gestures) and the notice line (failures, via `studio.fail`). */
export type Say = (text: string) => void;

const where = ({ row, column }: PadAt) => `row ${row}, column ${column}`;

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
    else void this.capture(staged);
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
    this.view.update((state) => ({ ...state, capturing: on, staged: on ? state.staged : null }));
    if (on) {
      const deck = this.captureDeck();
      if (deck !== null && this.view.get().choice.deck === null) this.setChoice({ deck });
    }
  }

  setChoice(change: Partial<CaptureChoice>): void {
    this.view.update((state) => ({ ...state, choice: { ...state.choice, ...change } }));
  }

  /**
   * The target of an armed capture (or `Alt+C` on a pad): an empty pad captures at once, a loaded one waits for a hold, a busy one is
   * refused with "Stop the pad first".
   */
  captureInto(pad: PadAt): void {
    const cell = this.cell(pad);
    if (isBusy(cell)) {
      this.say("Stop the pad first");
      return;
    }
    if (cell.state === "loaded") {
      this.view.update((state) => ({ ...state, staged: { ...pad, kind: "capture" } }));
      this.say(`Hold ${where(pad)} to replace it with the capture · Esc cancels`);
      return;
    }
    void this.capture(pad);
  }

  /** Sends `clip.capture` (the shell keeps the file in the library); the pad is pending until its `clip.state`. */
  async capture(pad: PadAt): Promise<LibraryClip | null> {
    const { studio } = this.services;
    const choice = this.view.get().choice;
    const deck = this.captureDeck(choice);
    if (deck === null) {
      this.say("Load a track on a deck to capture from it");
      return null;
    }
    const slot = studio.state.get().decks[deck];
    const stems: readonly StemName[] = slot.transport.stems ? choice.stems : [];
    this.view.update((state) => ({ ...state, capturing: false }));
    markCapture(this.view, pad.row, pad.column, true);
    const response = await this.services.commands.run("clip.capture", {
      deck, bars: choice.bars, row: pad.row, column: pad.column, launch: choice.launch,
      ...(stems.length > 0 && stems.length < STEM_NAMES.length ? { stems } : {}),
    });
    markCapture(this.view, pad.row, pad.column, false);
    if (!response.ok) {
      this.report("Capture", response);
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
