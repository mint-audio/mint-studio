// Typed subset of docs/engine-protocol.md (schemas/engine-event.schema.json, engine-command.schema.json) that the UI speaks.
export type DeckId = 1 | 2 | 3 | 4;
export type StemName = "voice" | "drums" | "bass" | "rest";
export const STEM_NAMES: readonly StemName[] = ["voice", "drums", "bass", "rest"];
export type Peak = readonly [left: number, right: number];
export type AudioHost = "wasapi" | "asio" | "coreaudio" | "alsa" | "jack" | "pipewire" | "pulse";
export type OutputMode = "exclusive" | "shared" | "asio";
export type ControlValue = number | boolean | string;
export type CrossfaderCurve = "smooth" | "sharp" | "constant_power" | "cut";

export interface ActiveRoute {
  readonly device_id: string;
  readonly name: string;
  readonly channel_pair: number;
}

export interface TrackRef {
  readonly plugin_id: string;
  readonly track_id: string;
}

export interface StemCacheRef {
  readonly track_hash: string;
  readonly model_id: string;
}

export interface BeatGrid {
  readonly beats: readonly number[];
  readonly bpm: number;
  readonly downbeat_index: number;
  readonly beats_per_bar?: number;
}

export type EngineErrorCode =
  | "bad_message" | "unsupported_command" | "version_mismatch" | "invalid_value" | "unknown_control" | "control_read_only" | "no_such_deck"
  | "deck_empty" | "deck_not_ready" | "unknown_subscription" | "too_many_subscriptions" | "stems_not_ready" | "stems_meta_invalid"
  | "device_not_found" | "device_busy" | "exclusive_unavailable" | "format_unsupported" | "buffer_unsupported" | "queue_full"
  | "scheduler_full" | "record_failed" | "export_failed" | "io_error" | "internal";

interface EventBase<Name extends string> {
  readonly v: 1;
  readonly frame: number;
  readonly event: Name;
}

export type Position = { readonly frame: number } | { readonly beat: number } | { readonly ms: number };
export interface Route {
  readonly device_id: string;
  readonly channel_pair?: number;
}

export interface DeviceCaps {
  readonly device_id: string;
  readonly name: string;
  readonly host: AudioHost;
  readonly modes: readonly OutputMode[];
  readonly min_frames: number;
  readonly default_frames: number;
  readonly supported_rates: readonly number[];
  readonly exclusive_formats: readonly string[];
  readonly channels: number;
  readonly is_default: boolean;
}

export type EngineEvent =
  | (EventBase<"hello"> & { engine_version: string; protocol: { major: number; minor: number }; sample_rate: number })
  | (EventBase<"ack"> & { seq: number; client: string; applied_frame: number; late?: boolean })
  | (EventBase<"error"> & { seq: number | null; client: string | null; code: EngineErrorCode; message: string; deck?: DeckId })
  | (EventBase<"output.state"> & {
      host: AudioHost; mode: OutputMode; master: ActiveRoute; cue: ActiveRoute | null; sample_rate: number;
      requested_frames: number; granted_frames: number; reported_latency_ms: number; measured_round_trip_ms: number | null;
      render_ahead_frames: number; load_lead_ms: number | null; fallback_from?: { mode: OutputMode; reason: string };
    })
  | (EventBase<"xrun"> & { count: number; late_count: number; starved_count: number; worst_wake_ms: number })
  | (EventBase<"device.lost"> & { role: "master" | "cue"; device_id: string; fallback_device_id: string | null })
  | (EventBase<"device.changed"> & { role: "master" | "cue"; device_id: string; reason: "user" | "hotplug" | "default_changed" | "restored" })
  | (EventBase<"capabilities"> & { devices: readonly DeviceCaps[] })
  | (EventBase<"record.progress"> & { state: "recording" | "stopped" | "failed"; path: string; frames: number; bytes: number })
  | (EventBase<"export.progress"> & { export_id: string; fraction: number })
  | (EventBase<"export.done"> & { export_id: string; path: string; frames: number })
  | (EventBase<"deck.loaded"> & {
      seq: number; deck: DeckId; track_hash: string; model_id: string; duration_frames: number; sample_rate: number;
      bpm: number; beats_per_bar: number; epoch: number; load_ms: number;
    })
  | (EventBase<"deck.ready"> & { seq: number; deck: DeckId; epoch: number; start_frame: number; ahead_frames: number; prime_ms: number })
  | (EventBase<"deck.state"> & {
      deck: DeckId; epoch: number; loaded: boolean; playing: boolean; position_frame: number; beat: number; bar: number; step: number;
      bpm: number; tempo_ratio: number; pitch_semitones: number; keylock: boolean; sync: "off" | "tempo" | "phase"; sync_locked: boolean;
      loop: { active: boolean; start_beat: number; end_beat: number } | null;
    })
  | (EventBase<"meter"> & { master: Peak; cue: Peak; decks: readonly { deck: DeckId; peak: Peak; stems: Record<StemName, Peak> }[] })
  | (EventBase<"control.changed"> & {
      subscription: string; snapshot?: boolean; changes: readonly { path: string; value: ControlValue }[];
    });

export type EngineEventName = EngineEvent["event"];

/** Command bodies the UI sends; the bridge adds `v`, `seq` and `client: "ui"`. */
export type EngineCommand =
  | { cmd: "hello"; protocol: { major: number; minor: number } }
  | { cmd: "state.subscribe"; id: string; paths: readonly string[]; rate_hz: number }
  | { cmd: "state.unsubscribe"; id: string }
  | { cmd: "deck.load"; deck: DeckId; track: TrackRef; stems: StemCacheRef; beat_grid: BeatGrid; prepare?: boolean }
  | { cmd: "deck.eject"; deck: DeckId }
  | { cmd: "deck.play"; deck: DeckId }
  | { cmd: "deck.pause"; deck: DeckId }
  | { cmd: "deck.cue"; deck: DeckId; action: "press" | "release" | "set" }
  | { cmd: "deck.seek"; deck: DeckId; to: Position; relative?: boolean }
  | { cmd: "deck.tempo"; deck: DeckId; ratio: number }
  | { cmd: "deck.keylock"; deck: DeckId; on: boolean }
  | { cmd: "deck.pitch"; deck: DeckId; semitones: number }
  | { cmd: "deck.filter"; deck: DeckId; value: number }
  | { cmd: "deck.eq.kill"; deck: DeckId; band: "low" | "mid" | "high"; on: boolean }
  | { cmd: "deck.loop.set"; deck: DeckId; beats: number; enable?: boolean }
  | { cmd: "deck.loop.active"; deck: DeckId; on: boolean }
  | { cmd: "deck.loop.resize"; deck: DeckId; factor: 0.5 | 2 }
  | { cmd: "deck.loop.move"; deck: DeckId; beats: number }
  | { cmd: "deck.loop.roll"; deck: DeckId; beats: number; on: boolean }
  | { cmd: "deck.loop.clear"; deck: DeckId }
  | { cmd: "deck.hotcue.set"; deck: DeckId; index: number; position?: Position }
  | { cmd: "deck.hotcue.trigger"; deck: DeckId; index: number; action: "press" | "release" }
  | { cmd: "deck.hotcue.clear"; deck: DeckId; index: number }
  | { cmd: "mixer.deck.fader"; deck: DeckId; value: number }
  | { cmd: "mixer.deck.xfade"; deck: DeckId; side: "left" | "center" | "right" }
  | { cmd: "mixer.cue.route"; deck: DeckId; on: boolean }
  | { cmd: "mixer.cue.mix"; value: number }
  | { cmd: "mixer.cue.gain"; gain: number }
  | { cmd: "capabilities.query" }
  | { cmd: "output.configure"; host?: AudioHost; mode?: OutputMode; buffer_frames?: number; sample_rate?: number; allow_fallback?: boolean; master?: Route; cue?: Route | null }
  | { cmd: "record.configure"; directory?: string; format?: "wav" | "flac"; bit_depth?: 16 | 24 | 32 }
  | { cmd: "record.start"; path?: string }
  | { cmd: "record.stop" }
  | { cmd: "export.cancel"; export_id: string }
  | { cmd: "deck.sync"; deck: DeckId; mode: "off" | "tempo" | "phase" }
  | { cmd: "deck.stem.gain"; deck: DeckId; stem: StemName; gain: number }
  | { cmd: "deck.stem.kill"; deck: DeckId; stem: StemName; on: boolean }
  | { cmd: "deck.stem.solo"; deck: DeckId; stem: StemName; on: boolean }
  | { cmd: "deck.eq"; deck: DeckId; band: "low" | "mid" | "high"; gain: number }
  | { cmd: "mixer.deck.gain"; deck: DeckId; gain: number }
  | { cmd: "mixer.crossfader"; value: number }
  | { cmd: "mixer.crossfader.curve"; curve: CrossfaderCurve }
  | { cmd: "mixer.master.gain"; gain: number };

export class EngineCommandError extends Error {
  constructor(readonly code: EngineErrorCode | "disconnected", message: string, readonly deck?: DeckId) {
    super(message);
    this.name = "EngineCommandError";
  }
}

export type EngineMessage =
  | { readonly kind: "event"; readonly event: EngineEvent }
  | { readonly kind: "connection"; readonly state: "connected" }
  | { readonly kind: "connection"; readonly state: "disconnected"; readonly reason: string };

/** What the UI knows about the engine: events in, commands out. The UI owns no time or audio state. */
export interface EngineBridge {
  readonly label: string;
  subscribe(listener: (message: EngineMessage) => void): () => void;
  /** Resolves with the `applied_frame` of the engine's `ack`; rejects with `EngineCommandError` for an `error` event or a lost engine. */
  send(command: EngineCommand): Promise<number>;
  /** Asks a disconnected bridge to connect again; `subscribe` listeners hear `connected` when it works. */
  reconnect(): void;
}
