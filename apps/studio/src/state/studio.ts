import type { AnalysisBridge, AnalysisEvent, AnalysisGrid, AnalysisResult, Loudness } from "../bridge/analysis";
import {
  ALL_DECKS, EngineCommandError, STEM_NAMES, UI_PROTOCOL, type BeatGrid, type ClipCapturedEvent, type ControlValue, type DeckId, type DeviceCaps, type EngineBridge,
  type EngineCommand, type EngineEvent, type EngineFeature, type EngineMessage, type LaunchMode, type OutputMode, type PadIndex, type Peak, type Quantize, type StemCacheRef,
  type StemName,
} from "../bridge/engine";
import { HostError, type HostBridge, type MixRef, type StemJobEvent, type Track } from "../bridge/host";
import { gridAsBeatGrid, LibraryError, type DeckCues, type LibraryBridge, type LibraryClip, type LibraryTrack, type Uid } from "../bridge/library";
import type { StemsWaveform } from "../bridge/waveformV2";
import { DECK_LETTER } from "../components/format";
import { clockBeatAt, clockFrom, type ClockInfo } from "./clock";
import { cuesFrom, emptySlot, IDLE_TRANSPORT, transportFrom, type DeckEdit, type DeckSlot, type DeckTransport, type Failure, type StemRun } from "./decks";
import { initialFx, type FxState } from "./fx";
import { advance, audible, type PlayInProgress } from "./history";
import { EMPTY_PAD, emptyPads, padFrom, padKey, type PadCell, type PadCells } from "./pads";
import { Store } from "./store";

export type { DeckCount, DeckEdit, DeckError, DeckSlot, DeckTransport, Failure, SavedLoop, SlotStage, StemRun } from "./decks";
export { deckOrder, laneOrder } from "./decks";

export type Connection = "connecting" | "connected" | "disconnected";

/** A loaded track's stems waveform (analysis waveform v2, `waveform-stems.<model>.v2.bin`), by track hash. */
export type WaveformEntry = { readonly state: "pending" } | { readonly state: "ready"; readonly data: StemsWaveform } | { readonly state: "failed"; readonly message: string };

export interface MeterFrame {
  readonly master: Peak;
  readonly cue: Peak;
  readonly decks: Readonly<Partial<Record<DeckId, { peak: Peak; stems: Record<StemName, Peak> }>>>;
  /** Pad grid rows (1.2), by row. */
  readonly rows: Readonly<Partial<Record<PadIndex, Peak>>>;
}

export interface OutputInfo {
  /** Null with no device (`mode: none`). */
  readonly host: string | null;
  readonly mode: OutputMode;
  readonly device: string | null;
  readonly sampleRate: number;
  readonly bufferFrames: number;
  readonly reportedLatencyMs: number;
  readonly measuredRoundTripMs: number | null;
  readonly fallback: string | null;
}

export interface Recording {
  readonly state: "recording" | "stopped" | "failed";
  readonly path: string;
  readonly frames: number;
  readonly bytes: number;
}

export interface QueuedTrack {
  readonly key: number;
  readonly pluginId: string;
  readonly track: Track;
}

export interface StudioState {
  readonly connection: Connection;
  readonly disconnectReason: string | null;
  /** The engine's `hello` arrived on this connection: until then `features` is not known yet (show pending, not "not supported"). */
  readonly helloReceived: boolean;
  /** What the engine said it supports in `hello` (empty for a 1.0/1.1 engine). */
  readonly features: readonly EngineFeature[];
  readonly outputAvailable: boolean;
  readonly output: OutputInfo | null;
  readonly xruns: number;
  /** What the engine reported it can open; `null` until it answers `capabilities.query`. */
  readonly devices: readonly DeviceCaps[] | null;
  readonly recording: Recording | null;
  readonly decks: Readonly<Record<DeckId, DeckSlot>>;
  readonly controls: Readonly<Record<string, ControlValue>>;
  /** The master clock; null until the first `clock.state` (or with no `clock` feature). */
  readonly clock: ClockInfo | null;
  readonly pads: PadCells;
  readonly fx: FxState;
  readonly queue: readonly QueuedTrack[];
  /** For the polite live region: load, split and failure events (DESIGN.md, Accessibility). */
  readonly announcement: string;
  readonly notice: Failure | null;
}

export const initialState = (): StudioState => ({
  connection: "connecting",
  disconnectReason: null,
  helloReceived: false,
  features: [],
  outputAvailable: false,
  output: null,
  xruns: 0,
  devices: null,
  recording: null,
  decks: { 1: emptySlot(), 2: emptySlot(), 3: emptySlot(), 4: emptySlot() },
  controls: {},
  clock: null,
  pads: emptyPads(),
  fx: initialFx(),
  queue: [],
  announcement: "",
  notice: null,
});

export const SUBSCRIPTION_PATHS = [
  "deck.*.gain", "deck.*.fader", "deck.*.filter", "deck.*.pfl", "deck.*.xfade", "deck.*.tempo", "deck.*.pitch", "deck.*.keylock", "deck.*.sync", "deck.*.stem.*.gain", "deck.*.stem.*.kill",
  "deck.*.stem.*.solo", "deck.*.eq.*", "deck.*.eq.*.kill", "deck.*.hotcue.*.active", "deck.*.loop.beats", "mixer.crossfader", "mixer.crossfader.curve",
  "mixer.master.gain", "mixer.cue.gain", "mixer.cue.mix", "record.active",
] as const;

/** The 1.2 controls, in a second subscription so a 1.1 engine (which refuses unknown paths) still serves the first. */
export const SUBSCRIPTION_PATHS_12 = [
  "deck.*.quantize", "deck.*.slip", "deck.*.reverse", "deck.*.trim", "deck.*.master", "deck.*.loop.saved.*.present", "deck.*.fx.*.on", "deck.*.fx.*.mix",
  "deck.*.fx.*.param.*", "fx.master.*.on", "fx.master.*.mix", "fx.master.*.param.*", "clock.bpm", "clock.source", "clip.*.*.state", "row.*.gain", "row.*.mute",
  "row.*.filter", "row.*.cue", "grid.quantize",
] as const;

const HOTCUE_ACTIVE = /^deck\.(\d)\.hotcue\.(\d+)\.active$/;
const CLIP_STATE = /^clip\.([1-8])\.([1-8])\.state$/;

const withSlot = (state: StudioState, deck: DeckId, change: Partial<DeckSlot>): StudioState => ({
  ...state,
  decks: { ...state.decks, [deck]: { ...state.decks[deck], ...change } },
});

const quote = (track: Track | null) => (track ? `"${track.title}"` : "the song");
/** Decks are A–D wherever the DJ reads them (DESIGN.md, Decks); the protocol numbers them 1–4. */
const letter = (deck: DeckId) => DECK_LETTER[deck]!;
const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** Pure: how one engine event changes what the UI shows. Anything not shown is ignored. */
export function applyEngineEvent(state: StudioState, event: EngineEvent): StudioState {
  switch (event.event) {
    case "hello":
      return { ...state, helloReceived: true, features: event.features ?? [] };
    case "output.state":
      return {
        ...state,
        outputAvailable: event.mode !== "none",
        output: {
          host: event.host, mode: event.mode, device: event.master?.name ?? null, sampleRate: event.sample_rate, bufferFrames: event.granted_frames,
          reportedLatencyMs: event.reported_latency_ms, measuredRoundTripMs: event.measured_round_trip_ms, fallback: event.fallback_from?.reason ?? null,
        },
      };
    case "device.lost":
      return event.role === "master" && event.fallback_device_id === null
        ? { ...state, outputAvailable: false, announcement: "The output device was lost. Audio is silent." }
        : state;
    case "device.changed":
      return event.role === "master" ? { ...state, outputAvailable: true } : state;
    case "capabilities":
      return { ...state, devices: event.devices };
    case "record.progress":
      return { ...state, recording: { state: event.state, path: event.path, frames: event.frames, bytes: event.bytes } };
    case "xrun":
      return { ...state, xruns: event.count };
    case "control.changed": {
      const controls = { ...state.controls };
      let next = state;
      for (const { path, value } of event.changes) {
        controls[path] = value;
        const cleared = value === false ? HOTCUE_ACTIVE.exec(path) : null;
        if (cleared) {
          const deck = Number(cleared[1]) as DeckId;
          const { [Number(cleared[2])]: _gone, ...cues } = next.decks[deck]?.cues ?? {};
          if (next.decks[deck]) next = withSlot(next, deck, { cues });
        }
        const clip = CLIP_STATE.exec(path);
        if (clip && value === "empty") {
          next = { ...next, pads: { ...next.pads, [padKey(Number(clip[1]) as PadIndex, Number(clip[2]) as PadIndex)]: EMPTY_PAD } };
        }
      }
      return { ...next, controls };
    }
    case "clock.state":
      return { ...state, clock: clockFrom(event) };
    case "clip.state": {
      const key = padKey(event.row, event.column);
      return { ...state, pads: { ...state.pads, [key]: padFrom(event, state.pads[key]) } };
    }
    case "fx.catalog":
      return { ...state, fx: { ...state.fx, catalog: event.units } };
    case "deck.cues.changed":
      return withSlot(state, event.deck, cuesFrom(event));
    case "deck.beatgrid.changed":
      return withSlot(state, event.deck, { grid: event.beat_grid });
    case "deck.loaded": {
      const slot = state.decks[event.deck];
      // A ready deck that played its full mix and now has its stems is the switch to stems (`Studio.swapToStems`), attached in place: it
      // stays ready, playing or not, at its position, so its controls neither vanish nor move. A new load clears the last refusal.
      const swap = slot.stage === "ready" && slot.transport.stems === null && event.model_id !== null;
      return withSlot(state, event.deck, {
        stage: slot.stage === "failed" ? slot.stage : swap ? "ready" : "loading",
        error: null,
        stemsReady: event.model_id === null ? slot.stemsReady : null,
        transport: {
          ...slot.transport, durationFrames: event.duration_frames, sampleRate: event.sample_rate, bpm: event.bpm, beatsPerBar: event.beats_per_bar ?? 4,
          epoch: event.epoch, positionFrame: swap ? slot.transport.positionFrame : 0, playing: swap && slot.transport.playing, trimDb: event.gain_db ?? slot.transport.trimDb, trackHash: event.track_hash,
          stems: event.model_id === null ? null : { track_hash: event.track_hash, model_id: event.model_id },
        },
      });
    }
    case "deck.ready": {
      const slot = state.decks[event.deck];
      if (event.epoch < slot.transport.epoch) return state;
      return {
        // A load that names `start` (a switch to stems) is primed there; the next deck.state confirms it.
        ...withSlot(state, event.deck, { stage: "ready", transport: { ...slot.transport, positionFrame: event.start_frame } }),
        announcement: `Deck ${letter(event.deck)} loaded ${quote(slot.track)}${slot.transport.stems ? "" : ", playing its full mix while the stems split"}.`,
      };
    }
    case "deck.state": {
      const slot = state.decks[event.deck];
      if (event.epoch < slot.transport.epoch) return state;
      if (!event.loaded) return slot.stage === "empty" ? state : withSlot(state, event.deck, { stage: "empty", track: null, transport: IDLE_TRANSPORT });
      return withSlot(state, event.deck, { transport: transportFrom(slot.transport, event) });
    }
    default:
      return state;
  }
}

export interface StudioOptions {
  readonly engine: EngineBridge;
  readonly host: HostBridge;
  readonly library: LibraryBridge;
  readonly analysis: AnalysisBridge;
  /** Milliseconds, for extrapolating playheads; `performance.now` by default. */
  readonly clock?: () => number;
  /** The wall clock for history times; `Date.now` by default. */
  readonly now?: () => number;
  /**
   * The trim (`deck.load gain_db`) a track of this loudness loads with, or null to load it untrimmed: the auto-gain preference. The
   * analysis' own `gain_db` by default.
   */
  readonly autoGain?: (loudness: Loudness) => number | null;
  /**
   * The quantize preference: whether a deck starts with quantize on (sent as each new track's load is ready, on a deck with a grid) and
   * the pad grid's launch quantize (sent once the engine is connected); answered once the preference is read. Without it the engine's
   * own defaults stay.
   */
  readonly quantize?: () => Promise<{ readonly deck: boolean; readonly launch: Quantize }>;
}

/** A load waiting for its prep job: what the job's `prep.analysed` needs to load the full mix first (feature `mix_load`). */
interface PendingLoad {
  readonly deck: DeckId;
  readonly pluginId: string;
  readonly track: Track;
  readonly current: () => boolean;
  /** The library's track, once `tracks_ensure` answered (null when it failed). */
  readonly ensured: Promise<LibraryTrack | null>;
  /** Settles true once the deck took the mix load; null until `prep.analysed` started one. */
  mix: Promise<boolean> | null;
  /**
   * Loads the full mix after all, when `prep.analysed` skipped it because the library has the stems split: a split on record may still
   * not load (cache cleared, model removed), and the deck then plays the mix. Null when no mix load was skipped.
   */
  fallback: (() => Promise<boolean>) | null;
}

/** A deck's saved cues as `deck.load` takes them, when the engine keeps cues (protocol 1.2). */
type StoredCues = Pick<Extract<EngineCommand, { cmd: "deck.load" }>, "cue_point" | "hot_cues" | "saved_loops">;

/** Whether a deck's grid is the analysis grid: the same downbeat, bar and beats to a tenth of a millisecond. */
export function sameGrid(grid: BeatGrid | null, analysed: AnalysisGrid): boolean {
  return grid !== null && grid.downbeat_index === analysed.downbeat_index && (grid.beats_per_bar ?? analysed.beats_per_bar) === analysed.beats_per_bar
    && grid.beats.length === analysed.beats.length && grid.beats.every((beat, at) => Math.abs(beat - analysed.beats[at]!) < 1e-4);
}

export class Studio {
  readonly state = new Store<StudioState>(initialState());
  /** Meters update at the engine's rate and live apart from `state`, so only meters re-render. */
  readonly meter = new Store<MeterFrame | null>(null);
  /** Waveforms by track hash, apart from `state` so a long track's arrays never ride along on every update. */
  readonly waveforms = new Store<Readonly<Record<string, WaveformEntry>>>({});
  /** When (`clock()`) each deck's latest `deck.state` arrived, so drawing can extrapolate between events. */
  private readonly stamps = new Map<DeckId, number>();
  private clockStamp = 0;
  private readonly clock: () => number;
  private readonly now: () => number;
  private readonly engine: EngineBridge;
  private readonly host: HostBridge;
  private readonly library: LibraryBridge;
  private readonly analysis: AnalysisBridge;
  private readonly autoGain: (loudness: Loudness) => number | null;
  private readonly quantize: StudioOptions["quantize"];
  private readonly loads = new Map<DeckId, number>();
  /** Loads by prep job id, until the job ends. */
  private readonly pending = new Map<string, PendingLoad>();
  private readonly plays = new Map<DeckId, PlayInProgress>();
  /** Captures waiting for their `clip.captured`; each answers whether the event was its own. */
  private readonly captures = new Set<(event: ClipCapturedEvent) => boolean>();
  private queueKey = 0;
  private stops: (() => void)[] = [];

  constructor({ engine, host, library, analysis, clock, now, autoGain, quantize }: StudioOptions) {
    this.engine = engine;
    this.host = host;
    this.library = library;
    this.analysis = analysis;
    this.autoGain = autoGain ?? ((loudness) => loudness.gain_db);
    this.quantize = quantize;
    this.clock = clock ?? (() => performance.now());
    this.now = now ?? (() => Date.now());
  }

  has(feature: EngineFeature): boolean {
    return this.state.get().features.includes(feature);
  }

  /**
   * Where deck `deck` is now, in track seconds: the latest `deck.state` advanced by the time since it arrived at its tempo, wrapped
   * inside an active loop (docs/engine-protocol.md, The one clock: the UI renders the latest state and extrapolates between events).
   */
  livePosition(deck: DeckId): number {
    const { transport, grid } = this.state.get().decks[deck];
    const at = transport.positionFrame / transport.sampleRate;
    if (!transport.playing) return at;
    const stamp = this.stamps.get(deck);
    const elapsed = stamp === undefined ? 0 : Math.min(0.25, (this.clock() - stamp) / 1000);
    let now = at + elapsed * transport.tempoRatio * (transport.reverse ? -1 : 1);
    if (transport.loop?.active && grid && grid.bpm > 0) {
      const first = grid.beats[0] ?? 0;
      const start = first + (transport.loop.startBeat * 60) / grid.bpm;
      const end = first + (transport.loop.endBeat * 60) / grid.bpm;
      if (end > start && now >= end && at < end) now = start + ((now - start) % (end - start));
    }
    return Math.max(0, Math.min(now, transport.durationFrames / transport.sampleRate));
  }

  /** The master clock's beat now, extrapolated from the latest `clock.state`; null before one arrived. */
  liveClockBeat(): number | null {
    const clock = this.state.get().clock;
    return clock ? clockBeatAt(clock, this.clock() - this.clockStamp) : null;
  }

  /** Sets hot cue `index` where the deck is now, with the position named so the marker drawn is where the engine keeps it. */
  async setHotcue(deck: DeckId, index: number): Promise<void> {
    const seconds = this.livePosition(deck);
    this.state.update((state) => withSlot(state, deck, { cues: { ...state.decks[deck].cues, [index]: seconds } }));
    await this.command({ cmd: "deck.hotcue.set", deck, index, position: { ms: Math.round(seconds * 1000) } });
  }

  async toggleRecord(): Promise<void> {
    await this.command(this.state.get().controls["record.active"] === true ? { cmd: "record.stop" } : { cmd: "record.start" });
  }

  /** Reads the stems waveform of stems a deck loaded (docs/analysis.md: built from the stems entry on first read). */
  private fetchWaveform(stems: StemCacheRef): void {
    const known = this.waveforms.get()[stems.track_hash];
    if (known && known.state !== "failed") return;
    const put = (entry: WaveformEntry) => this.waveforms.update((all) => ({ ...all, [stems.track_hash]: entry }));
    put({ state: "pending" });
    this.analysis.waveformStems(stems.track_hash, stems.model_id).then(
      (data) => put({ state: "ready", data }),
      (error: unknown) => put({ state: "failed", message: messageOf(error) }),
    );
  }

  start(): void {
    this.stops = [
      this.engine.subscribe((message) => this.onEngine(message)),
      this.host.onStemJob((event) => this.onStemJob(event)),
      this.analysis.subscribe((event) => this.onAnalysis(event)),
    ];
  }

  stop(): void {
    for (const stop of this.stops) stop();
    this.stops = [];
  }

  /**
   * Sends a command; a refusal becomes a visible notice naming the engine (and the deck's or pad's reserved line when it names one),
   * never a silent drop. Rejects with the `EngineCommandError` for callers that report it further (the command executor).
   */
  async run(command: EngineCommand): Promise<void> {
    try {
      await this.engine.send(command);
    } catch (error) {
      if (error instanceof EngineCommandError) this.refused(error);
      throw error;
    }
    this.acknowledged(command);
  }

  /** `run` for callers that only need to know whether the engine acknowledged it (the refusal is already on screen). */
  async command(command: EngineCommand): Promise<boolean> {
    try {
      await this.run(command);
      return true;
    } catch (error) {
      if (error instanceof EngineCommandError) return false;
      throw error;
    }
  }

  private refused(error: EngineCommandError): void {
    // A scheduled command `schedule.cancel` withdrew was asked for, not refused.
    const { code } = error;
    if (code === "cancelled") return;
    this.state.update((state) => {
      let next: StudioState = { ...state, notice: { component: "Engine", message: error.message } };
      if (error.deck !== undefined && code !== "disconnected") next = withSlot(next, error.deck, { error: { code, message: error.message } });
      if (error.pad) {
        const key = padKey(error.pad.row, error.pad.column);
        next = { ...next, pads: { ...next.pads, [key]: { ...next.pads[key], pending: false, failure: error.message } } };
      }
      return next;
    });
  }

  /** What an acknowledged command tells the UI that no event repeats: the effect unit in a slot (no control or event carries it). */
  private acknowledged(command: EngineCommand): void {
    if (command.cmd === "deck.fx.unit") {
      const unit = { unit: command.unit, ...(command.stems ? { stems: command.stems } : {}) };
      this.state.update((state) => ({
        ...state, fx: { ...state.fx, decks: { ...state.fx.decks, [command.deck]: { ...state.fx.decks[command.deck], [command.slot]: unit } } },
      }));
    } else if (command.cmd === "fx.master.unit") {
      this.state.update((state) => ({ ...state, fx: { ...state.fx, master: { ...state.fx.master, [command.slot]: { unit: command.unit } } } }));
    } else if (command.cmd === "deck.edit.set") {
      // The deck plays these regions now: a stored version keeps its name (`nameEdit`), anything else is unsaved.
      const known = this.state.get().decks[command.deck].edit;
      const edit = command.regions === null ? null : known && known.regions === command.regions ? known : { uid: null, name: "Unsaved", regions: command.regions };
      this.state.update((state) => withSlot(state, command.deck, { edit, error: null }));
    } else if (command.cmd.startsWith("deck.") && command.cmd !== "deck.load") {
      const deck = (command as { readonly deck: DeckId }).deck;
      if (this.state.get().decks[deck].error) this.state.update((state) => withSlot(state, deck, { error: null }));
    }
  }

  /** Sends a pad command whose answer is a `clip.state` (load, unload, capture): the pad shows pending until it arrives. */
  private async runPad(command: Extract<EngineCommand, { cmd: "clip.load" | "clip.unload" | "clip.capture" }>): Promise<void> {
    const key = padKey(command.row, command.column);
    const mark = (change: Partial<PadCell>) => this.state.update((state) => ({ ...state, pads: { ...state.pads, [key]: { ...state.pads[key], ...change } } }));
    mark({ pending: true, failure: null });
    try {
      await this.run(command);
    } catch (error) {
      mark({ pending: false, failure: messageOf(error) });
      throw error;
    }
  }

  /** `runPad` for callers that only need to know whether the engine accepted it (the refusal shows on the pad). */
  async padCommand(command: Extract<EngineCommand, { cmd: "clip.load" | "clip.unload" | "clip.capture" }>): Promise<boolean> {
    try {
      await this.runPad(command);
      return true;
    } catch (error) {
      if (error instanceof EngineCommandError) return false;
      throw error;
    }
  }

  /** Loads a library clip into a pad and remembers which clip it is once the engine accepts it. */
  async loadClip(row: PadIndex, column: PadIndex, clip: LibraryClip, options: { readonly mode?: LaunchMode; readonly followTempo?: boolean } = {}): Promise<void> {
    const ref = await this.library.clipRef(clip);
    const loaded = await this.padCommand({
      cmd: "clip.load", row, column, clip: ref, ...(options.mode ? { mode: options.mode } : {}), ...(options.followTempo === undefined ? {} : { follow_tempo: options.followTempo }),
    });
    if (!loaded) return;
    const key = padKey(row, column);
    this.state.update((state) => ({ ...state, pads: { ...state.pads, [key]: { ...state.pads[key], clip: clip.uid } } }));
  }

  /**
   * Captures a clip into a pad and answers the engine's `clip.captured` (the file it wrote and the source regions), for the library to
   * keep. The pad shows pending until its `clip.state`.
   */
  captureClip(command: Extract<EngineCommand, { cmd: "clip.capture" }>): Promise<ClipCapturedEvent> {
    return new Promise((resolve, reject) => {
      const waiter = (event: ClipCapturedEvent) => {
        if (event.row !== command.row || event.column !== command.column || event.deck !== command.deck) return false;
        resolve(event);
        return true;
      };
      this.captures.add(waiter);
      this.runPad(command).catch((error: unknown) => {
        this.captures.delete(waiter);
        reject(error);
      });
    });
  }

  announce(announcement: string): void {
    this.state.update((state) => ({ ...state, announcement }));
  }

  /** Shows a failure in the notice line, naming the failing component. */
  fail(component: string, message: string): void {
    this.state.update((state) => ({ ...state, notice: { component, message } }));
  }

  dismissNotice(): void {
    this.state.update((state) => ({ ...state, notice: null }));
  }

  /**
   * Loads a source track: prepares it (decode, analysis, split) and, when the engine takes mix loads (`mix_load`), plays its full mix as
   * soon as `prep.analysed` names the file, then switches to the stems in place once they are split, playing or paused. Without
   * `mix_load` it loads the stems when the split is done.
   */
  async loadTrack(deck: DeckId, pluginId: string, track: Track): Promise<void> {
    const token = (this.loads.get(deck) ?? 0) + 1;
    this.loads.set(deck, token);
    const current = () => this.loads.get(deck) === token;
    this.recordPlay(deck, false);
    const jobId = `ui-${deck}-${token}-${Date.now().toString(36)}`;
    this.state.update((state) => withSlot(state, deck, { ...emptySlot(), stage: "preparing", track, pluginId, jobId }));
    const ensured = this.library.tracksEnsure({ plugin_id: pluginId, track }).then(
      (entry): LibraryTrack | null => entry,
      (error: unknown) => {
        this.fail("Library", `Deck ${letter(deck)}: ${quote(track)} was not added to the library, so its cues and history are not kept. ${messageOf(error)}`);
        return null;
      },
    );
    const load: PendingLoad = { deck, pluginId, track, current, ensured, mix: null, fallback: null };
    this.pending.set(jobId, load);
    let prepared;
    try {
      prepared = await this.host.prepareTrack(pluginId, track, jobId);
    } catch (error) {
      this.pending.delete(jobId);
      const mixed = (await (load.mix ?? Promise.resolve(false))) || (await this.loadFallback(load));
      if (!current()) return;
      const failure: Failure = error instanceof HostError ? { component: error.pluginName, message: error.message } : { component: "Stems", message: messageOf(error) };
      if (mixed) this.playMixInstead(deck, failure);
      else this.failLoad(deck, track, failure);
      return;
    }
    this.pending.delete(jobId);
    const mixed = await (load.mix ?? Promise.resolve(false));
    if (!current()) return;
    // A mix the engine has not made ready yet has no position or trim to keep: the stems load in its place.
    if (mixed && this.state.get().decks[deck].stage === "ready") {
      await this.swapToStems(deck, prepared.stems);
      return;
    }
    try {
      const trackUid = (await ensured)?.uid ?? null;
      const [stored, override, analysis] = await Promise.all([
        this.storedCues(trackUid), trackUid ? this.library.gridGet(trackUid).catch(() => null) : null, this.analysis.result(prepared.stems.track_hash, { effective: true }).catch(() => null),
      ]);
      if (!current()) return;
      const grid = (override && gridAsBeatGrid(override)) ?? prepared.beat_grid;
      this.state.update((state) => withSlot(state, deck, { stage: "loading", trackUid, grid, analysis }));
      await this.engine.send(this.loadCommand(deck, { stems: prepared.stems }, prepared.track, grid, analysis, stored));
    } catch (error) {
      if (!current()) return;
      const failure: Failure = error instanceof EngineCommandError ? { component: "Engine", message: error.message } : { component: "Stems", message: messageOf(error) };
      if (!mixed && (await this.loadFallback(load)) && current()) this.playMixInstead(deck, failure);
      else if (current()) this.failLoad(deck, track, failure);
    }
  }

  /** Runs a pending load's skipped mix load (`PendingLoad.fallback`), once; false when none was skipped or the deck did not take it. */
  private async loadFallback(load: PendingLoad): Promise<boolean> {
    const fallback = load.fallback;
    load.fallback = null;
    return fallback ? fallback() : false;
  }

  /** The stems of a deck that plays its full mix could not load: the deck keeps the mix and says why. */
  private playMixInstead(deck: DeckId, failure: Failure): void {
    // The job is over: its progress no longer stands for a split under way.
    this.state.update((state) => ({
      ...withSlot(state, deck, { splitFailure: failure, jobId: null }),
      announcement: `Deck ${letter(deck)} plays the full mix: ${failure.component}, ${failure.message}`,
    }));
  }

  private failLoad(deck: DeckId, track: Track, failure: Failure): void {
    this.state.update((state) => ({
      ...withSlot(state, deck, { stage: "failed", failure }),
      announcement: `Deck ${letter(deck)} could not load ${quote(track)}: ${failure.component}, ${failure.message}`,
    }));
  }

  /** The library's saved cues of a track in `deck.load` shape; none from a 1.0/1.1 engine, which does not keep them. */
  private async storedCues(trackUid: Uid | null): Promise<StoredCues> {
    if (!trackUid || this.state.get().features.length === 0) return {};
    const stored: DeckCues | null = await this.library.cuesForDeck(trackUid).catch(() => null);
    if (!stored) return {};
    return { ...(stored.cue_point ? { cue_point: stored.cue_point } : {}), hot_cues: stored.hot_cues, ...(this.has("saved_loops") ? { saved_loops: stored.saved_loops } : {}) };
  }

  /** `deck.load` of stems or a mix, with the grid, the auto-gain trim (feature `trim`) and the saved cues. */
  private loadCommand(deck: DeckId, source: { readonly stems: StemCacheRef } | { readonly mix: MixRef }, track: Extract<EngineCommand, { cmd: "deck.load" }>["track"], grid: BeatGrid | null, analysis: AnalysisResult | null, cues: StoredCues): EngineCommand {
    const gain = this.has("trim") && analysis ? this.autoGain(analysis.loudness) : null;
    // Saved loops need a grid to be measured in (a gridless load refuses them).
    const { saved_loops: loops, ...rest } = cues;
    return {
      cmd: "deck.load", deck, track, ...source, ...(grid ? { beat_grid: grid } : {}), prepare: true,
      ...(gain !== null ? { gain_db: Math.max(-24, Math.min(24, gain)) } : {}), ...rest, ...(grid && loops ? { saved_loops: loops } : {}),
    };
  }

  /** `prep.analysed` of a pending load: loads the full mix while the split runs. Settles whether the deck took it. */
  private async loadMix(load: PendingLoad, event: Extract<StemJobEvent, { type: "prep.analysed" }>, mix: MixRef, skipSplit = true): Promise<boolean> {
    const { deck, current } = load;
    const entry = await load.ensured;
    if (!current()) return false;
    // The library knows the stems are split: they load at once, so the mix would only be decoded to be replaced. It stays the fallback.
    if (skipSplit && entry?.flags.has_stems) {
      load.fallback = () => this.loadMix(load, event, mix, false);
      return false;
    }
    const trackUid = entry?.uid ?? null;
    const [stored, override] = await Promise.all([this.storedCues(trackUid), trackUid ? this.library.gridGet(trackUid).catch(() => null) : null]);
    if (!current()) return false;
    const grid = (override && gridAsBeatGrid(override)) ?? event.beat_grid;
    this.state.update((state) => withSlot(state, deck, { stage: "loading", trackUid, grid, analysis: event.analysis }));
    try {
      await this.engine.send(this.loadCommand(deck, { mix }, { plugin_id: load.pluginId, track_id: load.track.id }, grid, event.analysis, stored));
      return true;
    } catch (error) {
      // The engine could not play the file itself (its format, a lost file): the deck waits for the stems instead.
      if (current()) this.state.update((state) => withSlot(state, deck, { stage: "preparing" }));
      if (!(error instanceof EngineCommandError)) throw error;
      return false;
    }
  }

  /**
   * Switches a deck that plays its full mix to its split stems (`stems`, or `stemsReady` from a switch the engine refused), playing or
   * paused: `deck.load` with the stems of the same track attaches them in place (docs/engine-protocol.md, Attaching the stems), so the
   * playhead, transport, epoch, grid, cues, loops, edit, tempo and sync stay and no `deck.ready` follows; `deck.loaded` names the model.
   * A refusal keeps the stems as `stemsReady` for another try. Answers whether the engine took the load.
   */
  async swapToStems(deck: DeckId, stems?: StemCacheRef): Promise<boolean> {
    const slot = this.state.get().decks[deck];
    const target = stems ?? slot.stemsReady;
    if (!target || !slot.track || !slot.pluginId) return false;
    this.state.update((state) => withSlot(state, deck, { stemsReady: null, splitFailure: null }));
    const loaded = await this.command({ cmd: "deck.load", deck, track: { plugin_id: slot.pluginId, track_id: slot.track.id }, stems: target });
    if (!loaded) {
      this.state.update((state) => withSlot(state, deck, { stemsReady: target }));
      return false;
    }
    this.announce(`Deck ${letter(deck)} switched to its stems.`);
    return true;
  }

  /** Names the edit list a deck plays (the stored version it came from), after its `deck.edit.set`. */
  nameEdit(deck: DeckId, edit: DeckEdit | null): void {
    this.state.update((state) => withSlot(state, deck, { edit }));
  }

  retryLoad(deck: DeckId): Promise<void> {
    const { track, pluginId } = this.state.get().decks[deck];
    return track && pluginId ? this.loadTrack(deck, pluginId, track) : Promise.resolve();
  }

  async eject(deck: DeckId): Promise<void> {
    this.loads.set(deck, (this.loads.get(deck) ?? 0) + 1);
    this.recordPlay(deck, false);
    this.state.update((state) => withSlot(state, deck, emptySlot()));
    if (this.state.get().connection === "connected") await this.command({ cmd: "deck.eject", deck });
  }

  enqueue(pluginId: string, track: Track): void {
    this.state.update((state) => ({ ...state, queue: [...state.queue, { key: (this.queueKey += 1), pluginId, track }] }));
  }

  moveQueued(key: number, offset: -1 | 1): void {
    this.state.update((state) => {
      const at = state.queue.findIndex((item) => item.key === key);
      const to = at + offset;
      if (at < 0 || to < 0 || to >= state.queue.length) return state;
      const queue = [...state.queue];
      [queue[at], queue[to]] = [queue[to]!, queue[at]!];
      return { ...state, queue };
    });
  }

  removeQueued(key: number): void {
    this.state.update((state) => ({ ...state, queue: state.queue.filter((item) => item.key !== key) }));
  }

  /** Writes the deck's play to the history (docs/library.md, History: the library decides whether it counts) and forgets it. */
  private recordPlay(deck: DeckId, ended: boolean): void {
    const play = this.plays.get(deck);
    if (!play) return;
    this.plays.delete(deck);
    this.library
      .historyRecordPlay({
        track: play.track, deck, started_at: play.startedAt, played_ms: Math.round(play.playedMs), ended,
        ...(play.editList ? { edit_list: play.editList } : {}),
      })
      .catch((error: unknown) => this.fail("Library", `The play on deck ${letter(deck)} was not added to the history. ${messageOf(error)}`));
  }

  /** Follows a deck's audible time between `deck.state` events, starts a play on its first play, and records it at the end. */
  private trackPlay(deck: DeckId, before: DeckTransport, elapsedMs: number): void {
    const { decks, controls } = this.state.get();
    const slot = decks[deck];
    if (!slot.trackUid || slot.stage !== "ready") return;
    const playing = slot.transport.playing;
    let play = this.plays.get(deck);
    if (!play && playing) {
      play = { track: slot.trackUid, editList: slot.edit?.uid ?? null, startedAt: new Date(this.now()).toISOString(), playedMs: 0 };
    }
    if (!play) return;
    this.plays.set(deck, before.playing ? advance(play, elapsedMs, audible(controls, deck)) : play);
    const end = slot.transport.durationFrames;
    if (before.playing && !playing && end > 0 && slot.transport.positionFrame >= end - slot.transport.sampleRate * 0.05) this.recordPlay(deck, true);
  }

  private uidOf(deck: DeckId): Uid | null {
    return this.state.get().decks[deck].trackUid;
  }

  private persist(event: EngineEvent): void {
    if (event.event === "deck.cues.changed") {
      const track = this.uidOf(event.deck);
      if (!track) return;
      const grid = this.state.get().decks[event.deck].grid;
      this.library
        .cuesSaveDeck({ track, cues_changed: event, ...(grid ? { beat_grid: grid } : {}) })
        .catch((error: unknown) => this.fail("Library", `Cues on deck ${letter(event.deck)} were not saved. ${messageOf(error)}`));
    } else if (event.event === "deck.beatgrid.changed") {
      // A reset returns the deck to the grid it loaded with: the stored override goes, and the library falls back to the analysis grid. So
      // does a change that lands back on the analysis grid (undoing the only edit): keeping an override equal to it would still read "edited".
      const track = this.uidOf(event.deck);
      if (!track) return;
      const hash = this.state.get().decks[event.deck].transport.trackHash;
      const analysed: Promise<AnalysisResult | null> = event.reason === "reset" || !hash ? Promise.resolve(null) : this.analysis.result(hash, { effective: false }).catch(() => null);
      const saved = analysed.then<unknown>((result) => event.reason === "reset" || (result?.grid && sameGrid(event.beat_grid, result.grid))
        ? this.library.gridClear(track)
        : this.library.gridSaveDeck({ track, beat_grid: event.beat_grid }));
      saved.catch((error: unknown) =>
        this.fail("Library", error instanceof LibraryError && error.code === "grid_locked"
          ? `Grid is locked: the change on deck ${letter(event.deck)} plays but is not saved. Unlock the grid to keep it.`
          : `The grid on deck ${letter(event.deck)} was not saved. ${messageOf(error)}`),
      );
    }
  }

  /** Turns a newly loaded deck's quantize to the preference, when the deck has a grid to quantize to and differs from it. */
  private async startQuantize(deck: DeckId, epoch: number): Promise<void> {
    if (!this.quantize || !this.has("quantized_seek")) return;
    const { deck: on } = await this.quantize();
    const slot = this.state.get().decks[deck];
    if (slot.stage === "ready" && slot.grid && slot.transport.epoch === epoch && slot.transport.quantize !== on) await this.command({ cmd: "deck.quantize", deck, on });
  }

  private async handshake(): Promise<void> {
    if (!(await this.command({ cmd: "hello", protocol: { ...UI_PROTOCOL } }))) return;
    await this.command({ cmd: "state.subscribe", id: "ui", paths: SUBSCRIPTION_PATHS, rate_hz: 30 });
    if (this.state.get().features.length > 0) await this.command({ cmd: "state.subscribe", id: "ui-12", paths: SUBSCRIPTION_PATHS_12, rate_hz: 30 });
    if (this.has("fx_catalog")) await this.command({ cmd: "fx.catalog.query" });
    if (this.quantize && this.has("pad_grid")) await this.command({ cmd: "grid.quantize", value: (await this.quantize()).launch });
    await this.command({ cmd: "capabilities.query" });
  }

  private onEngine(message: EngineMessage): void {
    if (message.kind === "connection") {
      if (message.state === "connected") {
        this.state.update((state) => ({ ...state, connection: "connected", disconnectReason: null }));
        void this.handshake();
      } else {
        for (const deck of ALL_DECKS) this.recordPlay(deck, false);
        this.meter.set(null);
        this.state.update((state) => ({ ...initialState(), connection: "disconnected", disconnectReason: message.reason, queue: state.queue }));
      }
      return;
    }
    const { event } = message;
    if (event.event === "meter") {
      this.meter.set({
        master: event.master, cue: event.cue, decks: Object.fromEntries(event.decks.map(({ deck, peak, stems }) => [deck, { peak, stems }])),
        rows: Object.fromEntries((event.rows ?? []).map(({ row, peak }) => [row, peak])),
      });
      return;
    }
    if (event.event === "clock.state") this.clockStamp = this.clock();
    if (event.event === "deck.state") {
      const now = this.clock();
      const before = this.state.get().decks[event.deck].transport;
      const elapsed = now - (this.stamps.get(event.deck) ?? now);
      this.stamps.set(event.deck, now);
      this.state.update((state) => applyEngineEvent(state, event));
      this.trackPlay(event.deck, before, elapsed);
      return;
    }
    if (event.event === "clip.captured") {
      for (const waiter of [...this.captures]) if (waiter(event)) this.captures.delete(waiter);
    }
    this.state.update((state) => applyEngineEvent(state, event));
    // A switch to stems has no deck.ready: the deck keeps the quantize the DJ left it with.
    if (event.event === "deck.ready") void this.startQuantize(event.deck, event.epoch);
    if (event.event === "deck.loaded" && event.model_id !== null) this.fetchWaveform({ track_hash: event.track_hash, model_id: event.model_id });
    this.persist(event);
  }

  /** A deck-priority analysis a deck asked for (its track had none): the deck shows the result once it is done. */
  private onAnalysis(event: AnalysisEvent): void {
    if (event.type !== "analysis.done") return;
    const waiting = ALL_DECKS.filter((deck) => {
      const slot = this.state.get().decks[deck];
      return slot.analysis === null && slot.transport.trackHash === event.track_hash;
    });
    if (waiting.length === 0) return;
    this.analysis.result(event.track_hash, { effective: true }).then(
      (analysis) => {
        if (!analysis) return;
        this.state.update((state) => waiting.reduce((next, deck) => (next.decks[deck].transport.trackHash === event.track_hash ? withSlot(next, deck, { analysis }) : next), state));
      },
      (error: unknown) => this.fail("Analysis", `The analysis of the track on deck ${waiting.map(letter).join(" and ")} could not be read. ${messageOf(error)}`),
    );
  }

  private onStemJob(event: StemJobEvent): void {
    if (event.type === "prep.analysed") {
      const load = this.pending.get(event.job_id);
      if (load && load.current() && event.mix && this.has("mix_load")) load.mix = this.loadMix(load, event, event.mix);
      return;
    }
    this.state.update((state) => {
      const deck = ALL_DECKS.find((id) => state.decks[id].jobId === event.job_id);
      if (deck === undefined) return state;
      switch (event.type) {
        case "stems.started":
          return withSlot(state, deck, { run: { provider: event.provider, device: event.device, ...(event.fallback_from ? { fallbackFrom: event.fallback_from.reason } : {}) } satisfies StemRun });
        case "stems.progress":
          return withSlot(state, deck, { splitStage: event.stage, splitFraction: event.fraction, etaSeconds: event.eta_seconds ?? null });
        case "stems.done":
          return {
            ...withSlot(state, deck, { splitFraction: 1, cached: event.cached }),
            announcement: `Deck ${letter(deck)} stems ${event.cached ? "were cached" : "are split"}.`,
          };
        case "stems.failed":
          return { ...state, announcement: `Splitting stems for deck ${letter(deck)} failed: ${event.message}` };
        default:
          return state;
      }
    });
  }
}

export const stemControl = (state: StudioState, deck: DeckId, stem: StemName, field: "gain" | "kill" | "solo"): ControlValue | undefined =>
  state.controls[`deck.${deck}.stem.${stem}.${field}`];

/** What each stem of a deck is heard at, for drawing: its gain, 0 when killed or soloed out by another stem. */
export function audibleGains(controls: Readonly<Record<string, ControlValue>>, deck: DeckId): Record<StemName, number> {
  const path = (stem: StemName, field: string) => controls[`deck.${deck}.stem.${stem}.${field}`];
  const soloed = STEM_NAMES.some((stem) => path(stem, "solo") === true);
  return Object.fromEntries(STEM_NAMES.map((stem) => {
    const out = path(stem, "kill") === true || (soloed && path(stem, "solo") !== true);
    return [stem, out ? 0 : Number(path(stem, "gain") ?? 1)];
  })) as Record<StemName, number>;
}

/**
 * The deck the others are measured against: the engine's master deck when it names one (1.2 clock), else the playing deck with the
 * fader up, else the first loaded one.
 */
export function masterDeck(state: StudioState): DeckId | null {
  const engine = state.clock?.masterDeck ?? ALL_DECKS.find((deck) => state.decks[deck].transport.master);
  if (engine) return engine;
  const loaded = ALL_DECKS.filter((deck) => state.decks[deck].stage === "ready");
  const heard = loaded.filter((deck) => state.decks[deck].transport.playing && Number(state.controls[`deck.${deck}.fader`] ?? 1) > 0.05);
  return heard[0] ?? loaded[0] ?? null;
}
