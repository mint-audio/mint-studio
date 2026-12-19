import { commandSpec } from "../../commands/registry";
import type { ControlBridge, ControlRequest, ControlResponse, LocalRunner, RemoteClient, Workspace } from "../control";
import type { ChangedBeatGrid, DeckId } from "../engine";
import type { LibraryBridge } from "../library";

/** How long the mock's offline render takes, per minute of audio. */
const RENDER_MS_PER_MINUTE = 150;

/** What the mock executor reads of the engine to record a grid edit's inverse. */
export interface GridReader {
  deckGrid(deck: DeckId): { readonly trackHash: string | null; readonly grid: ChangedBeatGrid | null };
}

/** The engine grid edits the browser preview undoes, as the Rust executor inverts them (docs/control.md, Undo). */
const GRID_EDITS = new Set(["deck.beatgrid.shift", "deck.beatgrid.scale", "deck.beatgrid.set_bpm", "deck.beatgrid.set_downbeat"]);

interface GridStep {
  readonly deck: DeckId;
  readonly trackHash: string | null;
  readonly request: ControlRequest;
  readonly inverse: ControlRequest;
}

/** The opposite edit of a grid edit, given the deck's grid before it: `shift −ms`, `scale 1/factor`, the previous tempo or downbeat. */
function inverseOf(request: ControlRequest, deck: DeckId, before: ChangedBeatGrid | null): ControlRequest | null {
  const params = request.params ?? {};
  switch (request.command) {
    case "deck.beatgrid.shift": return { command: request.command, params: { deck, ms: -Number(params.ms) } };
    case "deck.beatgrid.scale": return { command: request.command, params: { deck, factor: params.factor === 2 ? 0.5 : 2 } };
    case "deck.beatgrid.set_bpm": return before ? { command: request.command, params: { deck, bpm: before.bpm } } : { command: "deck.beatgrid.reset", params: { deck } };
    case "deck.beatgrid.set_downbeat": {
      const seconds = before?.beats[before.downbeat_index];
      return seconds === undefined ? null : { command: request.command, params: { deck, position: { ms: seconds * 1000 } } };
    }
    default: return null;
  }
}

/** Runs a request on the UI's runner; what waits for the answer runs once the caller has it. */
async function answer(runner: LocalRunner, request: ControlRequest): Promise<ControlResponse> {
  const { response, answered } = await runner(request);
  if (answered) setTimeout(answered, 0);
  return response;
}

/**
 * The browser has no Rust executor: requests run on the UI's own runner and no remote client ever attaches. Undo covers the engine grid
 * edits, inverted as the executor inverts them; any other undoable command applies without a history entry and ends the grid history, so
 * `app.undo` never reaches past it (it answers `nothing_to_undo`, saying why). `export.track` runs as a mock render job that writes
 * nothing and answers the executor's report (`path`, `frames`, `sample_rate`, `bit_depth`, `seconds`) for the track or its edit list.
 */
export class MockControl implements ControlBridge {
  private runner: LocalRunner | null = null;
  private readonly undoSteps: GridStep[] = [];
  private readonly redoSteps: GridStep[] = [];
  workspace: Workspace = "studio";

  constructor(private readonly library: LibraryBridge | null = null, private readonly latencyMs = 40, private readonly grids: GridReader | null = null) {}

  async run(request: ControlRequest): Promise<ControlResponse> {
    if (request.command === "app.undo") return this.replay(request, this.undoSteps, this.redoSteps, "inverse");
    if (request.command === "app.redo") return this.replay(request, this.redoSteps, this.undoSteps, "request");
    if (request.command === "export.track" && this.library) return this.renderTrack(request, this.library);
    if (!this.runner) return { ok: false, command: request.command, error: { code: "no_app", message: "The command executor is not running yet." } };
    if (GRID_EDITS.has(request.command) && this.grids && !request.dry_run) return this.recordGridEdit(request, this.runner, this.grids);
    const response = await answer(this.runner, request);
    if (response.ok && commandSpec(request.command)?.undoable && !request.dry_run) {
      this.undoSteps.length = 0;
      this.redoSteps.length = 0;
    }
    return response;
  }

  private async recordGridEdit(request: ControlRequest, runner: LocalRunner, grids: GridReader): Promise<ControlResponse> {
    const deck = request.params?.deck as DeckId;
    const { trackHash, grid } = grids.deckGrid(deck);
    const inverse = inverseOf(request, deck, grid);
    const response = await answer(runner, request);
    if (!response.ok) return response;
    this.redoSteps.length = 0;
    if (inverse) this.undoSteps.push({ deck, trackHash, request: { command: request.command, params: { ...request.params } }, inverse });
    else this.undoSteps.length = 0;
    return response;
  }

  /** Runs the newest step's inverse (undo) or the step again (redo), if its deck still holds the same track, and moves the step across. */
  private async replay(request: ControlRequest, from: GridStep[], to: GridStep[], run: "inverse" | "request"): Promise<ControlResponse> {
    const command = request.command;
    const undo = command === "app.undo";
    const step = from[from.length - 1];
    if (!step) {
      const message = undo ? "Nothing to undo: the browser preview undoes beat grid edits only." : "Nothing to redo.";
      return { ok: false, command, error: { code: "nothing_to_undo", message } };
    }
    if (!this.runner || !this.grids) return { ok: false, command, error: { code: "no_app", message: "The command executor is not running yet." } };
    if (this.grids.deckGrid(step.deck).trackHash !== step.trackHash) {
      from.length = 0;
      return { ok: false, command, error: { code: "failed", domain: "engine", domain_code: "deck_empty", message: `The deck no longer holds the track whose grid changed, so there is nothing to ${undo ? "undo" : "redo"}.` } };
    }
    const response = await answer(this.runner, step[run]);
    if (!response.ok) return { ...response, command };
    from.pop();
    to.push(step);
    return { ok: true, command, result: { [undo ? "undone" : "redone"]: [step.request.command] } };
  }

  private async renderTrack(request: ControlRequest, library: LibraryBridge): Promise<ControlResponse> {
    const command = request.command;
    const params = request.params ?? {};
    const { track: uid, edit, path, bit_depth: bitDepth = 24, sample_rate: sampleRate = 48_000 } = params as {
      readonly track?: unknown; readonly edit?: unknown; readonly path?: unknown; readonly bit_depth?: unknown; readonly sample_rate?: unknown;
    };
    const invalid = (param: string, message: string): ControlResponse => ({ ok: false, command, error: { code: "invalid_params", param, message } });
    if (typeof uid !== "string") return invalid("track", "track is a library track uid.");
    if (typeof path !== "string" || !/\.wav$/i.test(path)) return invalid("path", "path is a .wav file.");
    if (bitDepth !== 16 && bitDepth !== 24 && bitDepth !== 32) return invalid("bit_depth", "bit_depth is 16, 24 or 32.");
    if (sampleRate !== 44_100 && sampleRate !== 48_000) return invalid("sample_rate", "sample_rate is 44100 or 48000.");
    const failed = (domainCode: string, message: string): ControlResponse => ({ ok: false, command, error: { code: "failed", domain: "library", domain_code: domainCode, message } });
    const track = (await library.tracksGet([uid])).tracks[0];
    if (!track) return failed("not_found", `No track ${uid} in the library.`);
    let seconds = (track.meta.duration_ms ?? 0) / 1000;
    if (edit !== undefined) {
      const list = (await library.editsList(uid)).edit_lists.find((one) => one.uid === edit);
      if (!list) return failed("not_found", `No edit list ${String(edit)} for "${track.meta.title}".`);
      if (track.meta.bpm === null) return failed("no_grid", `"${track.meta.title}" has no beat grid to render its edit list on.`);
      seconds = (list.regions.reduce((sum, region) => sum + region.beats, 0) * 60) / track.meta.bpm;
    }
    // Tests answer at once (latency 0); the demo takes a moment that grows with the audio.
    const renderMs = this.latencyMs === 0 ? 0 : this.latencyMs + (seconds / 60) * RENDER_MS_PER_MINUTE;
    await new Promise((done) => setTimeout(done, renderMs));
    const frames = Math.round(seconds * sampleRate);
    return { ok: true, command, job: `export-mock-${Date.now().toString(36)}`, ran: "attached", result: { path, frames, sample_rate: sampleRate, bit_depth: bitDepth, seconds: frames / sampleRate } };
  }

  serve(runner: LocalRunner): () => void {
    this.runner = runner;
    return () => {
      if (this.runner === runner) this.runner = null;
    };
  }

  async setWorkspace(workspace: Workspace): Promise<void> {
    this.workspace = workspace;
  }

  onClients(listener: (clients: readonly RemoteClient[]) => void): () => void {
    listener([]);
    return () => undefined;
  }
}
