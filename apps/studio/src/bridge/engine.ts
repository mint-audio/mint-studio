// Typed mirror of docs/engine-protocol.md 1.2 (schemas/engine-event.schema.json, engine-command.schema.json, engine-clip-ref.schema.json).
// The contract test (contracts.test.ts) validates a sample of every command and event below against those schemas.
export type DeckId = 1 | 2 | 3 | 4;
export const ALL_DECKS: readonly DeckId[] = [1, 2, 3, 4];
export type StemName = "voice" | "drums" | "bass" | "rest";
export const STEM_NAMES: readonly StemName[] = ["voice", "drums", "bass", "rest"];
export type Band = "low" | "mid" | "high";
export type Peak = readonly [left: number, right: number];
export type AudioHost = "wasapi" | "asio" | "coreaudio" | "alsa" | "jack" | "pipewire" | "pulse";
/** `none` (1.2): no device; the null backend runs the clock and discards the audio. */
export type OutputMode = "exclusive" | "shared" | "asio" | "none";
export type DeviceMode = Exclude<OutputMode, "none">;
export type SampleFormat = "i16" | "i24" | "i32" | "f32";
export type ControlValue = number | boolean | string;
export type CrossfaderCurve = "smooth" | "sharp" | "constant_power" | "cut";
export type SyncMode = "off" | "tempo" | "phase";
export type Client = "ui" | "hardware" | "automix" | "plugin" | "test";
/** Pad grid rows and columns, 1–8. */
export type PadIndex = 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8;
export const PAD_INDICES: readonly PadIndex[] = [1, 2, 3, 4, 5, 6, 7, 8];
export type LaunchMode = "loop" | "retrigger" | "oneshot" | "gate";
export type Quantize = "off" | "beat" | "bar" | "2bars" | "4bars";
export const QUANTIZE_VALUES: readonly Quantize[] = ["off", "beat", "bar", "2bars", "4bars"];
export type ClipState = "empty" | "loaded" | "queued" | "playing" | "stopping";
export type FxSlot = 1 | 2 | 3 | 4;
export type MasterFxSlot = 1 | 2;
export type BeatgridReason = "shift" | "set_bpm" | "set_downbeat" | "tap" | "scale" | "reset";

/** What an engine implements (`hello.features`, 1.2); a command of a feature not listed answers `unsupported_command`. */
export type EngineFeature =
  | "clock" | "pad_grid" | "clip_capture" | "edit_list" | "quantized_seek" | "slip" | "reverse" | "saved_loops" | "beatgrid_edit"
  | "trim" | "jog_bend" | "fx_catalog" | "fx_master" | "fx_release" | "output_none" | "gridless" | "mix_load" | "calibrate";
export const ENGINE_FEATURES: readonly EngineFeature[] = [
  "clock", "pad_grid", "clip_capture", "edit_list", "quantized_seek", "slip", "reverse", "saved_loops", "beatgrid_edit",
  "trim", "jog_bend", "fx_catalog", "fx_master", "fx_release", "output_none", "gridless", "mix_load", "calibrate",
];

/** The protocol version this UI speaks. */
export const UI_PROTOCOL = { major: 1, minor: 2 } as const;

export interface ActiveRoute {
  readonly device_id: string;
  readonly name: string;
  readonly channel_pair: number;
}

export interface TrackRef {
  readonly plugin_id: string;
  readonly track_id: string;
}

/** `engine-cache-ref`: a stem cache entry. */
export interface StemCacheRef {
  readonly track_hash: string;
  readonly model_id: string;
}

/** `beatGrid` of `deck.load`: beat times in seconds from the start of the stems. */
export interface BeatGrid {
  readonly beats: readonly number[];
  readonly bpm: number;
  readonly downbeat_index: number;
  readonly beats_per_bar?: number;
}

/** The grid `deck.beatgrid.changed` carries: the `deck.load` shape with `beats_per_bar` always present. */
export interface ChangedBeatGrid extends BeatGrid {
  readonly beats_per_bar: number;
}

/** `engine-clip-ref`: the audio a pad plays. */
export interface ClipRef {
  readonly path: string;
  readonly bpm: number;
  readonly beats: number;
  readonly start_ms?: number;
  readonly gain_db?: number;
}

/** One region of an edit list: a downbeat of the grid and a whole number of bars, in beats. */
export interface EditRegion {
  readonly source_beat: number;
  readonly beats: number;
}

/** `sourceSpans`: what a capture copied; any grid beat, whole beats. */
export interface SourceSpan {
  readonly source_beat: number;
  readonly beats: number;
}

export type EngineErrorCode =
  | "bad_message" | "unsupported_command" | "version_mismatch" | "invalid_value" | "unknown_control" | "control_read_only" | "no_such_deck"
  | "deck_empty" | "deck_not_ready" | "unknown_subscription" | "too_many_subscriptions" | "stems_not_ready" | "stems_meta_invalid"
  | "device_not_found" | "device_busy" | "exclusive_unavailable" | "format_unsupported" | "buffer_unsupported" | "queue_full"
  | "scheduler_full" | "record_failed" | "export_failed" | "io_error" | "internal" | "pad_empty" | "pad_busy" | "pad_memory";

export type Position = { readonly frame: number } | { readonly beat: number } | { readonly ms: number };
export type Route = { readonly device_id: string; readonly channel_pair?: number };
export type Ramp = { readonly beats: number; readonly curve?: "linear" | "smooth" } | { readonly frames: number; readonly curve?: "linear" | "smooth" };

/** `at`: schedule a command on the one clock. */
export type At =
  | { readonly frame: number }
  | { readonly deck: DeckId; readonly beat: number }
  | { readonly deck: DeckId; readonly timeline_beat: number }
  | { readonly clock: { readonly beat: number } | { readonly bar: number } };

export interface DeviceCaps {
  readonly device_id: string;
  readonly name: string;
  readonly host: AudioHost;
  readonly modes: readonly DeviceMode[];
  readonly min_frames: number;
  readonly default_frames: number;
  readonly supported_rates: readonly number[];
  readonly exclusive_formats: readonly SampleFormat[];
  readonly channels: number;
  readonly is_default: boolean;
}

/** A source position as beats from the first grid beat (null on a gridless deck) and milliseconds. */
export interface Mark {
  readonly beat: number | null;
  readonly ms: number;
}

export interface FxParam {
  readonly index: number;
  readonly name: string;
  readonly unit: "" | "beats" | "ms" | "hz" | "db" | "bits" | "x";
  readonly min: number;
  readonly max: number;
  /** Wire value (0–1) a new instance starts with. */
  readonly default: number;
  readonly scale: "linear" | "log" | "steps";
  /** Only with `scale: steps`: the values the 0–1 wire value selects. */
  readonly steps?: readonly number[];
  readonly beat_synced: boolean;
}

export interface FxUnit {
  readonly id: string;
  readonly name: string;
  /** Supports `deck.fx.release` (echo-out). */
  readonly release: boolean;
  readonly params: readonly FxParam[];
}

export interface DeckLoop {
  readonly active: boolean;
  readonly start_beat: number;
  readonly end_beat: number;
}

interface EventBase<Name extends string> {
  readonly v: 1;
  readonly frame: number;
  readonly event: Name;
}

export type EngineEvent =
  | (EventBase<"hello"> & {
      readonly engine_version: string; readonly protocol: { readonly major: number; readonly minor: number }; readonly sample_rate: number;
      readonly features?: readonly EngineFeature[]; readonly decks?: 4; readonly grid?: { readonly rows: 8; readonly columns: 8 };
    })
  | (EventBase<"ack"> & { readonly seq: number; readonly client: Client; readonly applied_frame: number; readonly late?: boolean })
  | (EventBase<"error"> & {
      readonly seq: number | null; readonly client: Client | null; readonly code: EngineErrorCode; readonly message: string; readonly deck?: DeckId;
      readonly export_id?: string; readonly row?: PadIndex; readonly column?: PadIndex;
    })
  | (EventBase<"capabilities"> & { readonly devices: readonly DeviceCaps[] })
  | (EventBase<"output.state"> & (
      | { readonly host: AudioHost; readonly mode: DeviceMode; readonly master: ActiveRoute; readonly cue: ActiveRoute | null }
      | { readonly host: null; readonly mode: "none"; readonly master: null; readonly cue: null }
    ) & {
      readonly sample_rate: number; readonly requested_frames: number; readonly granted_frames: number; readonly reported_latency_ms: number;
      readonly measured_round_trip_ms: number | null; readonly render_ahead_frames: number; readonly load_lead_ms: number | null;
      readonly fallback_from?: { readonly mode: DeviceMode; readonly reason: string };
    })
  | (EventBase<"xrun"> & { readonly count: number; readonly late_count: number; readonly starved_count: number; readonly worst_wake_ms: number })
  | (EventBase<"device.lost"> & { readonly role: "master" | "cue"; readonly device_id: string; readonly fallback_device_id: string | null })
  | (EventBase<"device.changed"> & { readonly role: "master" | "cue"; readonly device_id: string; readonly reason: "user" | "hotplug" | "default_changed" | "restored" })
  | (EventBase<"deck.loaded"> & {
      readonly seq: number; readonly deck: DeckId; readonly track_hash: string; readonly model_id: string | null; readonly duration_frames: number;
      readonly sample_rate: number; readonly bpm: number | null; readonly beats_per_bar: number | null; readonly epoch: number; readonly load_ms: number;
      readonly gain_db?: number;
    })
  | (EventBase<"deck.ready"> & {
      readonly seq: number; readonly deck: DeckId; readonly epoch: number; readonly start_frame: number; readonly ahead_frames: number; readonly prime_ms: number;
    })
  | (EventBase<"deck.state"> & {
      readonly deck: DeckId; readonly epoch: number; readonly loaded: boolean; readonly playing: boolean; readonly position_frame: number;
      readonly beat: number | null; readonly bar: number | null; readonly step: number | null; readonly bpm: number | null; readonly tempo_ratio: number;
      readonly pitch_semitones: number; readonly keylock: boolean; readonly sync: SyncMode; readonly sync_locked: boolean; readonly loop: DeckLoop | null;
      readonly master?: boolean; readonly quantize?: boolean; readonly reverse?: boolean; readonly trim_db?: number;
      readonly slip?: { readonly on: boolean; readonly shadow_beat: number | null };
      readonly edit?: { readonly region: number; readonly timeline_beat: number; readonly timeline_beats: number } | null;
    })
  | (EventBase<"meter"> & {
      readonly master: Peak; readonly cue: Peak; readonly decks: readonly { readonly deck: DeckId; readonly peak: Peak; readonly stems: Readonly<Record<StemName, Peak>> }[];
      readonly rows?: readonly { readonly row: PadIndex; readonly peak: Peak }[];
    })
  | (EventBase<"control.changed"> & {
      readonly subscription: string; readonly snapshot: boolean; readonly changes: readonly { readonly path: string; readonly value: ControlValue }[];
    })
  | (EventBase<"render.ahead"> & { readonly deck: DeckId; readonly ahead_frames: number; readonly target_frames: number; readonly state: "ok" | "low" | "starved" })
  | (EventBase<"record.progress"> & { readonly state: "recording" | "stopped" | "failed"; readonly path: string; readonly frames: number; readonly bytes: number })
  | (EventBase<"export.progress"> & { readonly export_id: string; readonly fraction: number })
  | (EventBase<"export.done"> & { readonly export_id: string; readonly path: string; readonly frames: number })
  | (EventBase<"schedule.cancelled"> & { readonly seq: number; readonly client: Client; readonly tag?: string })
  | (EventBase<"clock.state"> & {
      readonly bpm: number; readonly beat: number; readonly bar: number; readonly bar_beat: number; readonly beats_per_bar: number;
      readonly source: "deck" | "internal"; readonly master_deck: DeckId | null; readonly pinned: boolean; readonly epoch: number;
    })
  | (EventBase<"clip.state"> & (
      | { readonly state: "empty"; readonly mode: null; readonly beats: null; readonly follow_tempo: null }
      | { readonly state: Exclude<ClipState, "empty">; readonly mode: LaunchMode; readonly beats: number; readonly follow_tempo: boolean }
    ) & {
      readonly row: PadIndex; readonly column: PadIndex; readonly at_beat: number | null; readonly position_beats: number | null; readonly seq?: number;
    })
  | (EventBase<"clip.captured"> & {
      readonly seq: number; readonly client: Client; readonly deck: DeckId; readonly row: PadIndex; readonly column: PadIndex;
      readonly stems: readonly StemName[]; readonly clip: ClipRef; readonly source_regions: readonly SourceSpan[]; readonly frames: number;
    })
  | (EventBase<"deck.beatgrid.changed"> & { readonly deck: DeckId; readonly reason: BeatgridReason; readonly renumbered?: boolean; readonly beat_grid: ChangedBeatGrid | null })
  | (EventBase<"deck.cues.changed"> & {
      readonly deck: DeckId; readonly cue_point: Mark;
      readonly hot_cues: readonly { readonly index: number; readonly beat: number | null; readonly ms: number }[];
      readonly saved_loops: readonly { readonly index: number; readonly start_beat: number; readonly start_ms: number; readonly beats: number }[];
    })
  | (EventBase<"fx.catalog"> & { readonly units: readonly FxUnit[] })
  | (EventBase<"calibration.result"> & { readonly round_trip_ms: number; readonly round_trip_frames: number });

export type EngineEventName = EngineEvent["event"];
export type EngineEventOf<Name extends EngineEventName> = Extract<EngineEvent, { event: Name }>;
export type CuesChangedEvent = EngineEventOf<"deck.cues.changed">;
export type ClipCapturedEvent = EngineEventOf<"clip.captured">;

/** A hot cue or saved loop as `deck.load` takes it. */
export interface SavedCue {
  readonly index: number;
  readonly position: Position;
}
export interface SavedLoopSlot {
  readonly index: number;
  readonly start: Position;
  readonly beats: number;
}

/** Command bodies the UI sends; the bridge adds `v`, `seq` and `client: "ui"`. `at` and `tag` schedule a command on the one clock. */
export type EngineCommandBody =
  | { cmd: "hello"; protocol: { major: number; minor: number } }
  | { cmd: "capabilities.query" }
  | { cmd: "output.configure"; host?: AudioHost; mode?: DeviceMode; buffer_frames?: number; sample_rate?: 44100 | 48000 | 88200 | 96000; sample_format?: SampleFormat; allow_fallback?: boolean; master?: Route; cue?: Route | null }
  | { cmd: "output.configure"; mode: "none" }
  | { cmd: "output.calibrate"; action: "start" | "cancel" }
  | {
      cmd: "deck.load"; deck: DeckId; track: TrackRef; stems?: StemCacheRef; mix?: { path: string; track_hash: string }; beat_grid?: BeatGrid; start?: Position;
      prepare?: boolean; gain_db?: number; cue_point?: Position; hot_cues?: readonly SavedCue[]; saved_loops?: readonly SavedLoopSlot[]; edit?: readonly EditRegion[];
    }
  | { cmd: "deck.eject"; deck: DeckId }
  | { cmd: "deck.play"; deck: DeckId }
  | { cmd: "deck.pause"; deck: DeckId }
  | { cmd: "deck.cue"; deck: DeckId; action: "press" | "release" | "set" }
  | { cmd: "deck.cue.set"; deck: DeckId; position: Position }
  | { cmd: "deck.seek"; deck: DeckId; to: Position; relative?: boolean; quantize?: boolean; timeline?: boolean }
  | { cmd: "deck.jog"; deck: DeckId; delta: number; mode?: "auto" | "bend" | "scratch" | "search" }
  | { cmd: "deck.scratch"; deck: DeckId; on: boolean }
  | { cmd: "deck.tempo"; deck: DeckId; ratio: number; ramp?: Ramp }
  | { cmd: "deck.tempo"; deck: DeckId; bpm: number; ramp?: Ramp }
  | { cmd: "deck.keylock"; deck: DeckId; on: boolean }
  | { cmd: "deck.pitch"; deck: DeckId; semitones: number }
  | { cmd: "deck.sync"; deck: DeckId; mode: SyncMode; to?: "master" | DeckId }
  | { cmd: "deck.beatgrid.shift"; deck: DeckId; ms: number }
  | { cmd: "deck.beatgrid.set_bpm"; deck: DeckId; bpm: number }
  | { cmd: "deck.beatgrid.set_downbeat"; deck: DeckId; position?: Position }
  | { cmd: "deck.beatgrid.tap"; deck: DeckId }
  | { cmd: "deck.beatgrid.scale"; deck: DeckId; factor: 0.5 | 2 }
  | { cmd: "deck.beatgrid.reset"; deck: DeckId }
  | { cmd: "deck.loop.set"; deck: DeckId; beats: number; start?: Position; enable?: boolean }
  | { cmd: "deck.loop.active"; deck: DeckId; on: boolean }
  | { cmd: "deck.loop.resize"; deck: DeckId; factor: 0.5 | 2 }
  | { cmd: "deck.loop.move"; deck: DeckId; beats: number }
  | { cmd: "deck.loop.roll"; deck: DeckId; beats: number; on: boolean }
  | { cmd: "deck.loop.clear"; deck: DeckId }
  | { cmd: "deck.loop.saved.set"; deck: DeckId; index: number; loop: { start: Position; beats: number } | null }
  | { cmd: "deck.loop.recall"; deck: DeckId; index: number }
  | { cmd: "deck.hotcue.set"; deck: DeckId; index: number; position?: Position }
  | { cmd: "deck.hotcue.trigger"; deck: DeckId; index: number; action: "press" | "release" }
  | { cmd: "deck.hotcue.clear"; deck: DeckId; index: number }
  | { cmd: "deck.stem.gain"; deck: DeckId; stem: StemName; gain: number }
  | { cmd: "deck.stem.kill"; deck: DeckId; stem: StemName; on: boolean }
  | { cmd: "deck.stem.solo"; deck: DeckId; stem: StemName; on: boolean }
  | { cmd: "deck.fx.unit"; deck: DeckId; slot: FxSlot; unit: string | null; stems?: readonly StemName[] }
  | { cmd: "deck.fx.on"; deck: DeckId; slot: FxSlot; on: boolean }
  | { cmd: "deck.fx.mix"; deck: DeckId; slot: FxSlot; mix: number }
  | { cmd: "deck.fx.param"; deck: DeckId; slot: FxSlot; param: number; value: number }
  | { cmd: "deck.fx.release"; deck: DeckId; slot: FxSlot }
  | { cmd: "deck.quantize"; deck: DeckId; on: boolean }
  | { cmd: "deck.slip"; deck: DeckId; on: boolean }
  | { cmd: "deck.reverse"; deck: DeckId; on: boolean }
  | { cmd: "deck.censor"; deck: DeckId; on: boolean }
  | { cmd: "deck.trim"; deck: DeckId; gain_db: number }
  | { cmd: "deck.edit.set"; deck: DeckId; regions: readonly EditRegion[] | null }
  | { cmd: "deck.eq"; deck: DeckId; band: Band; gain: number }
  | { cmd: "deck.eq.kill"; deck: DeckId; band: Band; on: boolean }
  | { cmd: "deck.filter"; deck: DeckId; value: number }
  | { cmd: "fx.catalog.query" }
  | { cmd: "fx.master.unit"; slot: MasterFxSlot; unit: string | null }
  | { cmd: "fx.master.on"; slot: MasterFxSlot; on: boolean }
  | { cmd: "fx.master.mix"; slot: MasterFxSlot; mix: number }
  | { cmd: "fx.master.param"; slot: MasterFxSlot; param: number; value: number }
  | { cmd: "clock.set_tempo"; bpm?: number; beats_per_bar?: number; ramp?: Ramp }
  | { cmd: "clock.tap" }
  | { cmd: "clock.nudge"; beats: number }
  | { cmd: "clock.source"; source: "internal" }
  | { cmd: "clock.source"; source: "deck"; deck?: DeckId }
  | { cmd: "clip.load"; row: PadIndex; column: PadIndex; clip: ClipRef; mode?: LaunchMode; follow_tempo?: boolean }
  | { cmd: "clip.unload"; row: PadIndex; column: PadIndex }
  | { cmd: "clip.launch"; row: PadIndex; column: PadIndex; quantize?: Quantize; action?: "press" | "release" }
  | { cmd: "clip.stop"; row: PadIndex; quantize?: Quantize }
  | { cmd: "clip.stop"; all: true; quantize?: Quantize }
  | { cmd: "column.launch"; column: PadIndex; quantize?: Quantize }
  | { cmd: "grid.quantize"; value: Quantize }
  | { cmd: "row.gain"; row: PadIndex; gain: number }
  | { cmd: "row.mute"; row: PadIndex; on: boolean }
  | { cmd: "row.filter"; row: PadIndex; value: number }
  | { cmd: "row.cue"; row: PadIndex; on: boolean }
  | { cmd: "clip.capture"; deck: DeckId; stems?: readonly StemName[]; bars: 1 | 2 | 4 | 8 | 16; row: PadIndex; column: PadIndex; path: string; mode?: LaunchMode; launch?: boolean }
  | { cmd: "mixer.crossfader"; value: number }
  | { cmd: "mixer.crossfader.curve"; curve: CrossfaderCurve }
  | { cmd: "mixer.deck.gain"; deck: DeckId; gain: number }
  | { cmd: "mixer.deck.fader"; deck: DeckId; value: number }
  | { cmd: "mixer.deck.xfade"; deck: DeckId; side: "left" | "center" | "right" }
  | { cmd: "mixer.cue.route"; deck: DeckId; on: boolean }
  | { cmd: "mixer.cue.mix"; value: number }
  | { cmd: "mixer.cue.gain"; gain: number }
  | { cmd: "mixer.master.gain"; gain: number }
  | { cmd: "record.configure"; directory?: string; format?: "wav" | "flac"; bit_depth?: 16 | 24 | 32 }
  | { cmd: "record.start"; path?: string }
  | { cmd: "record.stop" }
  | {
      cmd: "export.start"; export_id: string; path: string; format: "wav" | "flac"; sample_rate: 44100 | 48000 | 96000; bit_depth: 16 | 24 | 32;
      duration_frames: number; script: readonly ScriptedCommand[];
    }
  | { cmd: "export.cancel"; export_id: string }
  | { cmd: "schedule.cancel"; match: { client?: Client; tag?: string } }
  | { cmd: "control.set"; path: string; value: ControlValue }
  | { cmd: "state.subscribe"; id: string; paths: readonly string[]; rate_hz: number }
  | { cmd: "state.unsubscribe"; id: string };

/** A command with its optional schedule. */
export type EngineCommand = EngineCommandBody & { at?: At; tag?: string };

/** One line of an `export.start` script: a whole command message. */
export type ScriptedCommand = EngineCommand & { v: 1; seq: number; client: Client };

/**
 * Why `EngineBridge.send` rejected: the engine's `error` code, `disconnected` for a lost engine, or `cancelled` for a scheduled command
 * that `schedule.cancel` withdrew before it fired (its `schedule.cancelled` arrives in place of the ack).
 */
export class EngineCommandError extends Error {
  constructor(
    readonly code: EngineErrorCode | "disconnected" | "cancelled",
    message: string,
    readonly deck?: DeckId,
    readonly pad?: { readonly row: PadIndex; readonly column: PadIndex },
  ) {
    super(message);
    this.name = "EngineCommandError";
  }
}

/** The rejection of a scheduled command `schedule.cancel` withdrew. */
export const cancelled = (tag: string | undefined): EngineCommandError =>
  new EngineCommandError("cancelled", `The scheduled command${tag === undefined ? "" : ` tagged "${tag}"`} was cancelled before it fired.`);

export type EngineMessage =
  | { readonly kind: "event"; readonly event: EngineEvent }
  | { readonly kind: "connection"; readonly state: "connected" }
  | { readonly kind: "connection"; readonly state: "disconnected"; readonly reason: string };

/** What the UI knows about the engine: events in, commands out. The UI owns no time or audio state. */
export interface EngineBridge {
  readonly label: string;
  subscribe(listener: (message: EngineMessage) => void): () => void;
  /**
   * Resolves with the `applied_frame` of the engine's `ack`; rejects with `EngineCommandError` for an `error` event, a lost engine
   * (`disconnected`), or a scheduled command `schedule.cancel` withdrew before it fired (`cancelled`, on its `schedule.cancelled`).
   */
  send(command: EngineCommand): Promise<number>;
  /** Asks a disconnected bridge to connect again; `subscribe` listeners hear `connected` when it works. */
  reconnect(): void;
}

/** The value a 0–1 wire value means for a catalog parameter (docs/engine-protocol.md, Effects). */
export function fxParamValue(param: FxParam, wire: number): number {
  const v = Math.min(1, Math.max(0, wire));
  if (param.scale === "steps") {
    const steps = param.steps ?? [];
    return steps[Math.min(steps.length - 1, Math.floor(v * steps.length))] ?? param.min;
  }
  if (param.scale === "log" && param.min > 0 && param.max > 0) return param.min * (param.max / param.min) ** v;
  return param.min + v * (param.max - param.min);
}

/**
 * The track time (seconds) of a source beat on a grid, beats counted from its first beat: linear between beats, the first and last
 * interval extended past the ends (docs/library.md, Saved cues).
 */
export function beatTime(grid: BeatGrid, beat: number): number {
  const beats = grid.beats;
  if (beats.length < 2) return (beats[0] ?? 0) + (beat * 60) / grid.bpm;
  const at = Math.min(beats.length - 2, Math.max(0, Math.floor(beat)));
  return beats[at]! + (beat - at) * (beats[at + 1]! - beats[at]!);
}
