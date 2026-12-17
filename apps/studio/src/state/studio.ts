import { EngineCommandError, type BeatGrid, type DeviceCaps, type ControlValue, type DeckId, type EngineBridge, type EngineCommand, type EngineEvent, type EngineMessage, type Peak, type StemName, type StemCacheRef } from "../bridge/engine";
import { HostError, type HostBridge, type StemJobEvent, type Track } from "../bridge/host";
import type { WaveformData } from "../bridge/waveform";
import { Store } from "./store";

export type Connection = "connecting" | "connected" | "disconnected";
export type SlotStage = "empty" | "preparing" | "loading" | "ready" | "failed";
export const DECK_IDS: readonly DeckId[] = [1, 2];

export interface DeckTransport {
  readonly playing: boolean;
  readonly positionFrame: number;
  readonly durationFrames: number;
  readonly sampleRate: number;
  readonly bpm: number;
  readonly tempoRatio: number;
  readonly beat: number;
  readonly bar: number;
  readonly step: number;
  readonly beatsPerBar: number;
  readonly keylock: boolean;
  readonly loop: { readonly active: boolean; readonly startBeat: number; readonly endBeat: number } | null;
  readonly sync: "off" | "tempo" | "phase";
  readonly syncLocked: boolean;
  readonly epoch: number;
  readonly stems: StemCacheRef | null;
}

export interface StemRun {
  readonly provider: string;
  readonly device: string;
  readonly fallbackFrom?: string;
}

export interface Failure {
  /** The failing component by name (DESIGN.md, States). */
  readonly component: string;
  readonly message: string;
}

export interface DeckSlot {
  readonly stage: SlotStage;
  readonly track: Track | null;
  readonly pluginId: string | null;
  readonly jobId: string | null;
  readonly splitStage: "load" | "split" | "encode" | null;
  readonly splitFraction: number;
  readonly etaSeconds: number | null;
  readonly cached: boolean;
  readonly run: StemRun | null;
  readonly failure: Failure | null;
  readonly transport: DeckTransport;
  /** The beat grid the deck was loaded with (analysis output, in track seconds); drawn under the waveform. */
  readonly grid: BeatGrid | null;
  /** Seconds into the track of each hot cue this UI placed, by index. A pad lit by a controller has no marker until set here. */
  readonly cues: Readonly<Record<number, number>>;
}

export type WaveformEntry = { readonly state: "pending" } | { readonly state: "ready"; readonly data: WaveformData } | { readonly state: "failed"; readonly message: string };

export interface MeterFrame {
  readonly master: Peak;
  readonly cue: Peak;
  readonly decks: Readonly<Partial<Record<DeckId, { peak: Peak; stems: Record<StemName, Peak> }>>>;
}

export interface OutputInfo {
  readonly host: string;
  readonly mode: string;
  readonly device: string;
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
  readonly outputAvailable: boolean;
  readonly output: OutputInfo | null;
  readonly xruns: number;
  /** What the engine reported it can open; `null` until it answers `capabilities.query`. */
  readonly devices: readonly DeviceCaps[] | null;
  readonly recording: Recording | null;
  readonly decks: Readonly<Record<DeckId, DeckSlot>>;
  readonly controls: Readonly<Record<string, ControlValue>>;
  readonly queue: readonly QueuedTrack[];
  /** For the polite live region: load, split and failure events (DESIGN.md, Accessibility). */
  readonly announcement: string;
  readonly notice: Failure | null;
}

const IDLE_TRANSPORT: DeckTransport = {
  playing: false, positionFrame: 0, durationFrames: 0, sampleRate: 48000, bpm: 0, tempoRatio: 1, beat: 0, bar: 0, step: 0, beatsPerBar: 4,
  keylock: false, loop: null, sync: "off", syncLocked: false, epoch: 0, stems: null,
};

const emptySlot = (): DeckSlot => ({
  stage: "empty", track: null, pluginId: null, jobId: null, splitStage: null, splitFraction: 0, etaSeconds: null, cached: false, run: null, failure: null, transport: IDLE_TRANSPORT,
  grid: null, cues: {},
});

export const initialState = (): StudioState => ({
  connection: "connecting",
  disconnectReason: null,
  outputAvailable: false,
  output: null,
  xruns: 0,
  devices: null,
  recording: null,
  decks: { 1: emptySlot(), 2: emptySlot(), 3: emptySlot(), 4: emptySlot() },
  controls: {},
  queue: [],
  announcement: "",
  notice: null,
});

export const SUBSCRIPTION_PATHS = [
  "deck.*.gain", "deck.*.fader", "deck.*.filter", "deck.*.pfl", "deck.*.xfade", "deck.*.tempo", "deck.*.pitch", "deck.*.keylock", "deck.*.sync", "deck.*.stem.*.gain", "deck.*.stem.*.kill",
  "deck.*.stem.*.solo", "deck.*.eq.*", "deck.*.eq.*.kill", "deck.*.hotcue.*.active", "deck.*.loop.beats", "mixer.crossfader", "mixer.crossfader.curve",
  "mixer.master.gain", "mixer.cue.gain", "mixer.cue.mix", "record.active",
] as const;

const HOTCUE_ACTIVE = /^deck\.(\d)\.hotcue\.(\d+)\.active$/;

const withSlot = (state: StudioState, deck: DeckId, change: Partial<DeckSlot>): StudioState => ({
  ...state,
  decks: { ...state.decks, [deck]: { ...state.decks[deck], ...change } },
});

const withTransport = (state: StudioState, deck: DeckId, change: Partial<DeckTransport>): StudioState =>
  withSlot(state, deck, { transport: { ...state.decks[deck].transport, ...change } });

const quote = (track: Track | null) => (track ? `"${track.title}"` : "the song");

/** Pure: how one engine event changes what the UI shows. Anything not shown is ignored. */
export function applyEngineEvent(state: StudioState, event: EngineEvent): StudioState {
  switch (event.event) {
    case "output.state":
      return {
        ...state,
        outputAvailable: true,
        output: {
          host: event.host, mode: event.mode, device: event.master.name, sampleRate: event.sample_rate, bufferFrames: event.granted_frames,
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
      }
      return { ...next, controls };
    }
    case "deck.loaded": {
      const slot = state.decks[event.deck];
      return withSlot(state, event.deck, {
        stage: slot.stage === "failed" ? slot.stage : "loading",
        transport: {
          ...slot.transport, durationFrames: event.duration_frames, sampleRate: event.sample_rate, bpm: event.bpm, beatsPerBar: event.beats_per_bar,
          epoch: event.epoch, positionFrame: 0, playing: false, stems: { track_hash: event.track_hash, model_id: event.model_id },
        },
      });
    }
    case "deck.ready": {
      const slot = state.decks[event.deck];
      if (event.epoch < slot.transport.epoch) return state;
      return {
        ...withSlot(state, event.deck, { stage: "ready" }),
        announcement: `Deck ${event.deck} loaded ${quote(slot.track)}.`,
      };
    }
    case "deck.state": {
      const slot = state.decks[event.deck];
      if (event.epoch < slot.transport.epoch) return state;
      if (!event.loaded) return slot.stage === "empty" ? state : withSlot(state, event.deck, { stage: "empty", track: null, transport: IDLE_TRANSPORT });
      return withTransport(state, event.deck, {
        playing: event.playing, positionFrame: event.position_frame, bpm: event.bpm, tempoRatio: event.tempo_ratio, beat: event.beat, bar: event.bar,
        step: event.step, keylock: event.keylock, loop: event.loop ? { active: event.loop.active, startBeat: event.loop.start_beat, endBeat: event.loop.end_beat } : null, sync: event.sync, syncLocked: event.sync_locked, epoch: event.epoch,
      });
    }
    default:
      return state;
  }
}

export interface StudioOptions {
  readonly engine: EngineBridge;
  readonly host: HostBridge;
  /** Milliseconds, for extrapolating playheads; `performance.now` by default. */
  readonly clock?: () => number;
}

export class Studio {
  readonly state = new Store<StudioState>(initialState());
  /** Meters update at the engine's rate and live apart from `state`, so only meters re-render. */
  readonly meter = new Store<MeterFrame | null>(null);
  /** Waveforms by track hash, apart from `state` so a long track's arrays never ride along on every update. */
  readonly waveforms = new Store<Readonly<Record<string, WaveformEntry>>>({});
  /** When (`performance.now()`) each deck's latest `deck.state` arrived, so drawing can extrapolate between events. */
  private readonly stamps = new Map<DeckId, number>();
  private readonly clock: () => number;
  private readonly engine: EngineBridge;
  private readonly host: HostBridge;
  private readonly loads = new Map<DeckId, number>();
  private queueKey = 0;
  private stops: (() => void)[] = [];

  constructor({ engine, host, clock }: StudioOptions) {
    this.engine = engine;
    this.host = host;
    this.clock = clock ?? (() => performance.now());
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
    let now = at + elapsed * transport.tempoRatio;
    if (transport.loop?.active && grid && grid.bpm > 0) {
      const first = grid.beats[0] ?? 0;
      const start = first + (transport.loop.startBeat * 60) / grid.bpm;
      const end = first + (transport.loop.endBeat * 60) / grid.bpm;
      if (end > start && now >= end && at < end) now = start + ((now - start) % (end - start));
    }
    return Math.min(now, transport.durationFrames / transport.sampleRate);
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

  private fetchWaveform(stems: StemCacheRef): void {
    const known = this.waveforms.get()[stems.track_hash];
    if (known && known.state !== "failed") return;
    const put = (entry: WaveformEntry) => this.waveforms.update((all) => ({ ...all, [stems.track_hash]: entry }));
    put({ state: "pending" });
    this.host.waveform(stems).then(
      (data) => put({ state: "ready", data }),
      (error: unknown) => put({ state: "failed", message: error instanceof Error ? error.message : String(error) }),
    );
  }

  start(): void {
    this.stops = [
      this.engine.subscribe((message) => this.onEngine(message)),
      this.host.onStemJob((event) => this.onStemJob(event)),
    ];
  }

  stop(): void {
    for (const stop of this.stops) stop();
    this.stops = [];
  }

  /** Sends a command; a refusal becomes a visible notice naming the engine, never a silent drop. */
  async command(command: EngineCommand): Promise<void> {
    try {
      await this.engine.send(command);
    } catch (error) {
      if (error instanceof EngineCommandError) this.state.update((state) => ({ ...state, notice: { component: "Engine", message: error.message } }));
      else throw error;
    }
  }

  announce(announcement: string): void {
    this.state.update((state) => ({ ...state, announcement }));
  }

  dismissNotice(): void {
    this.state.update((state) => ({ ...state, notice: null }));
  }

  async loadTrack(deck: DeckId, pluginId: string, track: Track): Promise<void> {
    const token = (this.loads.get(deck) ?? 0) + 1;
    this.loads.set(deck, token);
    const current = () => this.loads.get(deck) === token;
    const jobId = `ui-${deck}-${token}-${Date.now().toString(36)}`;
    this.state.update((state) => withSlot(state, deck, { ...emptySlot(), stage: "preparing", track, pluginId, jobId, transport: IDLE_TRANSPORT }));
    try {
      const prepared = await this.host.prepareTrack(pluginId, track, jobId);
      if (!current()) return;
      this.state.update((state) => withSlot(state, deck, { stage: "loading", grid: prepared.beat_grid }));
      this.fetchWaveform(prepared.stems);
      await this.engine.send({ cmd: "deck.load", deck, track: prepared.track, stems: prepared.stems, beat_grid: prepared.beat_grid, prepare: true });
    } catch (error) {
      if (!current()) return;
      const failure: Failure =
        error instanceof HostError ? { component: error.pluginName, message: error.message }
        : error instanceof EngineCommandError ? { component: "Engine", message: error.message }
        : { component: "Stems", message: error instanceof Error ? error.message : String(error) };
      this.state.update((state) => ({
        ...withSlot(state, deck, { stage: "failed", failure }),
        announcement: `Deck ${deck} could not load ${quote(track)}: ${failure.component}, ${failure.message}`,
      }));
    }
  }

  retryLoad(deck: DeckId): Promise<void> {
    const { track, pluginId } = this.state.get().decks[deck];
    return track && pluginId ? this.loadTrack(deck, pluginId, track) : Promise.resolve();
  }

  async eject(deck: DeckId): Promise<void> {
    this.loads.set(deck, (this.loads.get(deck) ?? 0) + 1);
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

  private onEngine(message: EngineMessage): void {
    if (message.kind === "connection") {
      if (message.state === "connected") {
        this.state.update((state) => ({ ...state, connection: "connected", disconnectReason: null }));
        void this.command({ cmd: "hello", protocol: { major: 1, minor: 0 } }).then(() =>
          this.command({ cmd: "state.subscribe", id: "ui", paths: SUBSCRIPTION_PATHS, rate_hz: 30 }),
        ).then(() => this.command({ cmd: "capabilities.query" }));
      } else {
        this.meter.set(null);
        this.state.update((state) => ({ ...initialState(), connection: "disconnected", disconnectReason: message.reason, queue: state.queue }));
      }
      return;
    }
    const { event } = message;
    if (event.event === "deck.state") this.stamps.set(event.deck, this.clock());
    if (event.event === "meter") {
      this.meter.set({ master: event.master, cue: event.cue, decks: Object.fromEntries(event.decks.map(({ deck, peak, stems }) => [deck, { peak, stems }])) });
      return;
    }
    this.state.update((state) => applyEngineEvent(state, event));
  }

  private onStemJob(event: StemJobEvent): void {
    this.state.update((state) => {
      const deck = DECK_IDS.find((id) => state.decks[id].jobId === event.job_id);
      if (deck === undefined) return state;
      switch (event.type) {
        case "stems.started":
          return withSlot(state, deck, { run: { provider: event.provider, device: event.device, ...(event.fallback_from ? { fallbackFrom: event.fallback_from.reason } : {}) } satisfies StemRun });
        case "stems.progress":
          return withSlot(state, deck, { splitStage: event.stage, splitFraction: event.fraction, etaSeconds: event.eta_seconds ?? null });
        case "stems.done":
          return {
            ...withSlot(state, deck, { splitFraction: 1, cached: event.cached }),
            announcement: `Deck ${deck} stems ${event.cached ? "were cached" : "are split"}.`,
          };
        case "stems.failed":
          return { ...state, announcement: `Splitting stems for deck ${deck} failed: ${event.message}` };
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
  const stems = ["voice", "drums", "bass", "rest"] as const;
  const soloed = stems.some((stem) => path(stem, "solo") === true);
  return Object.fromEntries(stems.map((stem) => {
    const out = path(stem, "kill") === true || (soloed && path(stem, "solo") !== true);
    return [stem, out ? 0 : Number(path(stem, "gain") ?? 1)];
  })) as Record<StemName, number>;
}

/** The deck the others are measured against: the playing deck with the fader up, else the first loaded one. */
export function masterDeck(state: StudioState): DeckId | null {
  const loaded = DECK_IDS.filter((deck) => state.decks[deck].stage === "ready");
  const audible = loaded.filter((deck) => state.decks[deck].transport.playing && Number(state.controls[`deck.${deck}.fader`] ?? 1) > 0.05);
  return audible[0] ?? loaded[0] ?? null;
}
