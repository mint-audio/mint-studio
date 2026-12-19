import {
  cancelled, ENGINE_FEATURES, EngineCommandError, PAD_INDICES, STEM_NAMES, type At, type ChangedBeatGrid, type ControlValue, type DeckId, type EngineBridge, type EngineCommand,
  type EngineEvent, type EngineMessage, type FxSlot, type MasterFxSlot, type PadIndex, type Peak, type Position, type Quantize, type StemName,
} from "./engine";
import { MockClock, Refusal, Tapper, glideAt, type ClockLead, type EventBody, type Glide } from "./mockEngineClock";
import { MOCK_FX_CATALOG, emptySlot, fxLevel, fxUnit, releaseSeconds, slotDefaults, type MockFxSlot } from "./mockEngineFx";
import { MockGrid, MockTimeline, mod } from "./mockEngineGrid";
import { MockPads } from "./mockEnginePads";
import { mockStemLevels } from "./mockWaveform";

export interface MockEngineOptions {
  readonly sampleRate?: number;
  readonly connectMs?: number;
  readonly loadMs?: number;
  readonly primeMs?: number;
  /** Start on the null backend (`output.state.mode: "none"`), as an engine does when no output device opens. */
  readonly withoutDevice?: boolean;
  readonly now?: () => number;
  /** How long the track with this hash is, in seconds, when the mock knows its file; otherwise a load lasts to one beat past its grid. */
  readonly trackSeconds?: (trackHash: string) => number | null;
}

interface Loop {
  /** Source frames. */
  start: number;
  end: number;
  active: boolean;
}

/** A jump waiting for its beat: quantized seeks, hot cues and loop recalls on a playing deck (docs/engine-protocol.md, Quantize). */
interface PendingJump {
  readonly frame: number;
  readonly land: () => void;
}

interface MockDeck {
  readonly id: DeckId;
  loaded: boolean;
  ready: boolean;
  playing: boolean;
  /** Engine frame the deck last started playing, to pick the master deck. */
  playSince: number;
  /** Source frames at the engine rate. */
  position: number;
  epoch: number;
  duration: number;
  mix: boolean;
  grid: MockGrid | null;
  /** The grid `deck.load` gave, for `deck.beatgrid.reset`. */
  loadGrid: MockGrid | null;
  /** The track hash of the load in place. */
  trackHash: string | null;
  cue: number;
  ratio: number;
  glide: Glide | null;
  pitch: number;
  keylock: boolean;
  sync: "off" | "tempo" | "phase";
  syncTo: "master" | DeckId | null;
  loop: Loop | null;
  /** While a loop roll is held: the loop it replaced (restored inactive on release). */
  roll: { readonly before: Loop | null } | null;
  /** The position to return to when a held cue or hot cue preview of a paused deck is released. */
  preview: number | null;
  /** A hot cue held on a playing deck with slip on. */
  heldCue: boolean;
  hotcues: Map<number, number>;
  saved: Map<number, { readonly start: number; readonly beats: number }>;
  quantize: boolean;
  slip: boolean;
  reverse: boolean;
  censor: boolean;
  /** Where the track would be without whatever holds the playhead (slip). */
  shadow: number | null;
  trim: number;
  timeline: MockTimeline | null;
  region: number;
  /** Jog bend still to apply, in source frames. */
  jog: number;
  jump: PendingJump | null;
  /** Engine frame of a pending echo-out pause. */
  releaseAt: number | null;
  tail: { slot: number; level: number; perSecond: number } | null;
  readonly fx: MockFxSlot[];
  readonly fxStems: (readonly StemName[])[];
  readonly taps: Tapper;
  level: number;
}

interface Subscription {
  readonly id: string;
  readonly paths: readonly string[];
}

interface Scheduled {
  readonly seq: number;
  readonly tag: string | undefined;
  readonly due: { readonly frame: number } | { readonly beat: number };
  readonly command: EngineCommand;
  readonly resolve: (frame: number) => void;
  readonly reject: (error: EngineCommandError) => void;
}

/** What the mock serves: every 1.2 feature but `calibrate`, as the real engine. */
const MOCK_FEATURES = ENGINE_FEATURES.filter((feature) => feature !== "calibrate");
const OUTPUT = { device_id: "mock-out", name: "Mock output (no audio)", channel_pair: 0 } as const;
const STATE_HZ = 60;
const PREVIEW_TOLERANCE = 64;
const BLOCK = 64;
/** Render-ahead target plus the device buffer: a quantized jump lands on the first beat after this many frames. */
const HORIZON = 4096 + 256;
const DEFAULT_SECONDS = 210;
const SCHEDULE_LIMIT = 256;
const TAIL_FLOOR = 10 ** (-90 / 20);
const ALL_DECKS: readonly DeckId[] = [1, 2, 3, 4];

/** Commands that take `at` (docs/engine-protocol.md, Not supported in 1.2); any other answers `unsupported_command` with it. */
const SCHEDULABLE = new Set<string>([
  "deck.play", "deck.pause", "deck.tempo", "deck.keylock", "deck.pitch", "deck.loop.set", "deck.loop.active", "deck.loop.resize", "deck.loop.move",
  "deck.loop.roll", "deck.loop.clear", "deck.slip", "deck.reverse", "deck.censor", "deck.trim", "deck.stem.gain", "deck.stem.kill", "deck.stem.solo",
  "deck.fx.unit", "deck.fx.on", "deck.fx.mix", "deck.fx.param", "deck.fx.release", "fx.master.unit", "fx.master.on", "fx.master.mix", "fx.master.param",
  "deck.eq", "deck.eq.kill", "deck.filter", "mixer.crossfader", "mixer.crossfader.curve", "mixer.deck.gain", "mixer.deck.fader", "mixer.deck.xfade",
  "mixer.cue.route", "mixer.cue.mix", "mixer.cue.gain", "mixer.master.gain", "clock.set_tempo", "clip.launch", "clip.stop", "column.launch", "row.gain",
  "row.mute", "row.filter", "row.cue",
]);

const matches = (pattern: string, path: string) => {
  const a = pattern.split(".");
  const b = path.split(".");
  return a.length === b.length && a.every((part, at) => part === "*" || part === b[at]);
};

const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));
const within = (value: number, min: number, max: number, what: string, deck?: DeckId) => {
  if (!Number.isFinite(value) || value < min || value > max) throw new Refusal("invalid_value", `${what} must be ${min} to ${max}.`, deck === undefined ? {} : { deck });
};
const duplicated = (indices: readonly number[]) => new Set(indices).size !== indices.length;
/** Whole frames up to a computed frame count, forgiving float error so a beat lands on its own frame. */
const wholeFrames = (frames: number) => Math.ceil(frames - 1e-6);

/**
 * An in-memory engine that speaks protocol 1.2 (docs/engine-protocol.md) so the UI can be built and demoed before the Rust engine is
 * wired: one clock counted in frames, decks, the master clock, the pad grid, effects, edit lists and scheduling. It plays no audio. Time
 * advances in 64-frame blocks, cut short where a pad, scheduled command or quantized jump is due, so those land exactly on their frame.
 * Its events are checked against schemas/engine-event.schema.json in the tests.
 */
export class MockEngine implements EngineBridge {
  readonly label = "Mock engine (no audio)";
  private readonly listeners = new Set<(message: EngineMessage) => void>();
  private readonly timers = new Set<ReturnType<typeof setTimeout>>();
  private readonly subscriptions = new Map<string, Subscription>();
  private readonly decks = new Map<DeckId, MockDeck>();
  private readonly controls = new Map<string, ControlValue>();
  private readonly scheduled: Scheduled[] = [];
  private readonly masterFx: MockFxSlot[] = [emptySlot(), emptySlot()];
  private clock = new MockClock();
  private pads!: MockPads;
  private ticker: ReturnType<typeof setInterval> | undefined;
  private ticks = 0;
  private seq = 0;
  /** The engine frame the simulation has reached. */
  private sim = 0;
  private connected = false;
  private started = false;
  private device: boolean;
  private failNext = 0;
  private failNextClip = false;
  private recording: { path: string; since: number } | null = null;
  private recordings = 0;
  private origin: number;
  private readonly sampleRate: number;
  private readonly connectMs: number;
  private readonly loadMs: number;
  private readonly primeMs: number;
  private readonly now: () => number;
  private readonly trackSeconds: (trackHash: string) => number | null;

  constructor(options: MockEngineOptions = {}) {
    this.sampleRate = options.sampleRate ?? 48000;
    this.connectMs = options.connectMs ?? 400;
    this.loadMs = options.loadMs ?? 500;
    this.primeMs = options.primeMs ?? 150;
    this.device = !options.withoutDevice;
    this.now = options.now ?? (() => Date.now());
    this.trackSeconds = options.trackSeconds ?? (() => null);
    this.origin = this.now();
    this.resetState();
  }

  subscribe(listener: (message: EngineMessage) => void): () => void {
    this.listeners.add(listener);
    if (!this.started) {
      this.started = true;
      this.later(this.connectMs, () => this.connect());
    }
    return () => this.listeners.delete(listener);
  }

  async send(command: EngineCommand): Promise<number> {
    if (!this.connected) throw new EngineCommandError("disconnected", "The engine is not connected.");
    this.pump();
    this.seq += 1;
    const seq = this.seq;
    try {
      if (command.tag !== undefined && command.at === undefined) throw new Refusal("invalid_value", "A tag needs `at`.");
      if (command.at !== undefined) {
        if (!SCHEDULABLE.has(command.cmd)) throw new Refusal("unsupported_command", `${command.cmd} does not take \`at\`.`);
        const due = this.resolveAt(command.at);
        const now = "frame" in due ? due.frame <= this.sim : due.beat <= this.clock.beat;
        if (!now) {
          if (this.scheduled.length >= SCHEDULE_LIMIT) throw new Refusal("scheduler_full", `At most ${SCHEDULE_LIMIT} commands wait at once.`);
          return new Promise<number>((resolve, reject) => {
            this.scheduled.push({ seq, tag: command.tag, due, command, resolve, reject });
          });
        }
        return this.run(command, seq, true);
      }
    } catch (error) {
      throw this.refuse(error, seq);
    }
    return this.run(command, seq, false);
  }

  /** Test and demo controls: what a real engine does on its own. With no fallback the engine moves to the null backend and keeps time. */
  loseOutputDevice(): void {
    if (!this.connected || !this.device) return;
    this.device = false;
    this.emit({ event: "device.lost", role: "master", device_id: OUTPUT.device_id, fallback_device_id: null });
    this.emitOutputState();
  }

  restoreOutputDevice(): void {
    if (!this.connected || this.device) return;
    this.device = true;
    this.emit({ event: "device.changed", role: "master", device_id: OUTPUT.device_id, reason: "restored" });
    this.emitOutputState();
  }

  disconnect(reason = "The mock engine was disconnected."): void {
    if (!this.connected) return;
    this.connected = false;
    this.clearTimers();
    this.subscriptions.clear();
    this.stopTicker();
    for (const waiting of this.scheduled.splice(0)) waiting.reject(new EngineCommandError("disconnected", reason));
    this.broadcast({ kind: "connection", state: "disconnected", reason });
  }

  reconnect(): void {
    if (this.connected) return;
    this.resetState();
    this.later(this.connectMs, () => this.connect());
  }

  /** The next `loads` `deck.load`s fail with `io_error` (a load that plays the full mix first is two: the mix, then its stems). */
  failNextLoad(loads = 1): void {
    this.failNext = loads;
  }

  /** The next `clip.load` fails with `io_error` once the worker has tried to read the file. */
  /** Demo and test control, for the mock executor's undo: the track a deck holds (its hash) and its grid now. */
  deckGrid(id: DeckId): { readonly trackHash: string | null; readonly grid: ChangedBeatGrid | null } {
    const deck = this.decks.get(id);
    return { trackHash: deck?.trackHash ?? null, grid: deck?.grid?.wire() ?? null };
  }

  failNextClipLoad(): void {
    this.failNextClip = true;
  }

  dispose(): void {
    this.clearTimers();
    this.stopTicker();
    this.listeners.clear();
  }

  // ── Time ────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────

  private resetState(): void {
    this.decks.clear();
    this.controls.clear();
    this.scheduled.length = 0;
    this.recording = null;
    this.origin = this.now();
    this.sim = 0;
    this.clock = new MockClock();
    this.pads = new MockPads({
      rate: this.sampleRate, clock: this.clock, frame: () => this.sim, emit: (event) => this.emit(event), setControl: (path, value) => this.setControl(path, value),
    });
    this.masterFx.splice(0, 2, emptySlot(), emptySlot());
    for (const id of ALL_DECKS) {
      this.decks.set(id, {
        id, loaded: false, ready: false, playing: false, playSince: 0, position: 0, epoch: 0, duration: 1, mix: false, grid: null, loadGrid: null, trackHash: null, cue: 0,
        ratio: 1, glide: null, pitch: 0, keylock: true, sync: "off", syncTo: null, loop: null, roll: null, preview: null, heldCue: false, hotcues: new Map(),
        saved: new Map(), quantize: false, slip: false, reverse: false, censor: false, shadow: null, trim: 0, timeline: null, region: 0, jog: 0, jump: null,
        releaseAt: null, tail: null, fx: [emptySlot(), emptySlot(), emptySlot(), emptySlot()], fxStems: [STEM_NAMES, STEM_NAMES, STEM_NAMES, STEM_NAMES],
        taps: new Tapper(), level: 0,
      });
      const set = (path: string, value: ControlValue) => this.controls.set(`deck.${id}.${path}`, value);
      for (const [path, value] of [
        ["play", false], ["gain", 1], ["fader", 1], ["filter", 0], ["pfl", false], ["xfade", id % 2 === 1 ? "left" : "right"], ["tempo", 1], ["pitch", 0], ["keylock", true], ["sync", "off"],
        ["sync.locked", false], ["loop.beats", 0], ["loop.active", false], ["quantize", false], ["slip", false], ["reverse", false], ["trim", 0],
        ["master", false], ["loaded", false], ["ready", false],
      ] as const) set(path, value);
      for (const stem of STEM_NAMES) {
        set(`stem.${stem}.gain`, 1);
        set(`stem.${stem}.kill`, false);
        set(`stem.${stem}.solo`, false);
      }
      for (const band of ["low", "mid", "high"]) {
        set(`eq.${band}`, 1);
        set(`eq.${band}.kill`, false);
      }
      for (let index = 1; index <= 16; index += 1) set(`hotcue.${index}.active`, false);
      for (let index = 1; index <= 8; index += 1) set(`loop.saved.${index}.present`, false);
      for (let slot = 1; slot <= 4; slot += 1) this.fxControls(`deck.${id}.fx.${slot}`, emptySlot());
    }
    for (let slot = 1; slot <= 2; slot += 1) this.fxControls(`fx.master.${slot}`, emptySlot());
    for (const row of PAD_INDICES) {
      for (const column of PAD_INDICES) this.controls.set(`clip.${row}.${column}.state`, "empty");
      for (const [path, value] of [["gain", 1], ["mute", false], ["filter", 0], ["cue", false]] as const) this.controls.set(`row.${row}.${path}`, value);
    }
    for (const [path, value] of [
      ["mixer.crossfader", 0], ["mixer.crossfader.curve", "constant_power"], ["mixer.master.gain", 1], ["mixer.cue.gain", 1], ["mixer.cue.mix", 0.5],
      ["record.active", false], ["clock.bpm", 120], ["clock.source", "deck"], ["clock.master_deck", 0], ["grid.quantize", "bar"],
    ] as const) this.controls.set(path, value);
  }

  private fxControls(prefix: string, slot: MockFxSlot): void {
    this.controls.set(`${prefix}.on`, slot.on);
    this.controls.set(`${prefix}.mix`, slot.mix);
    slot.params.forEach((value, at) => this.controls.set(`${prefix}.param.${at + 1}`, value));
  }

  private connect(): void {
    this.connected = true;
    this.origin = this.now() - (this.sim * 1000) / this.sampleRate;
    this.broadcast({ kind: "connection", state: "connected" });
    this.emitHello();
    this.emitOutputState();
    this.emit(this.clock.wire());
    this.startTicker();
  }

  private emitHello(): void {
    this.emit({
      event: "hello", engine_version: "mock-1.2", protocol: { major: 1, minor: 2 }, sample_rate: this.sampleRate, features: MOCK_FEATURES, decks: 4,
      grid: { rows: 8, columns: 8 },
    });
  }

  private emitOutputState(): void {
    const common = { sample_rate: this.sampleRate, requested_frames: 256, granted_frames: 256, render_ahead_frames: 4096, measured_round_trip_ms: null, load_lead_ms: null };
    if (!this.device) {
      this.emit({ event: "output.state", host: null, mode: "none", master: null, cue: null, ...common, reported_latency_ms: 0 });
      return;
    }
    this.emit({ event: "output.state", host: "wasapi", mode: "shared", master: OUTPUT, cue: null, ...common, reported_latency_ms: 10.7 });
  }

  private later(ms: number, run: () => void): void {
    const timer = setTimeout(() => {
      this.timers.delete(timer);
      this.pump();
      run();
    }, ms);
    this.timers.add(timer);
  }

  private clearTimers(): void {
    for (const timer of this.timers) clearTimeout(timer);
    this.timers.clear();
  }

  /** The engine frame now, from the wall clock. */
  private frameNow(): number {
    return Math.max(this.sim, Math.floor(((this.now() - this.origin) * this.sampleRate) / 1000));
  }

  /** Runs the engine up to now, block by block, stopping where something is due so it lands on its exact frame. */
  private pump(): void {
    if (!this.connected) return;
    const target = this.frameNow();
    while (this.sim < target) {
      const blockEnd = Math.floor(this.sim / BLOCK) * BLOCK + BLOCK;
      const end = Math.max(this.sim + 1, Math.min(target, blockEnd, this.nextDue()));
      this.step(end - this.sim);
    }
  }

  /** The first engine frame after now at which a pad, scheduled command, quantized jump or echo-out is due. */
  private nextDue(): number {
    const perFrame = this.clock.beatsPerFrame(this.sampleRate);
    const atBeat = (beat: number) => (Number.isFinite(beat) ? this.sim + Math.max(1, Math.ceil((beat - this.clock.beat) / perFrame - 1e-6)) : Infinity);
    const pads = this.pads.nextChange();
    let due = Math.min(atBeat(pads.beat), pads.frame);
    for (const waiting of this.scheduled) due = Math.min(due, "frame" in waiting.due ? waiting.due.frame : atBeat(waiting.due.beat));
    for (const deck of this.decks.values()) {
      if (deck.jump) due = Math.min(due, deck.jump.frame);
      if (deck.releaseAt !== null) due = Math.min(due, deck.releaseAt);
    }
    return Math.max(this.sim + 1, Math.ceil(due));
  }

  private step(frames: number): void {
    const start = this.sim;
    const ended: DeckId[] = [];
    for (const deck of this.decks.values()) if (deck.loaded && deck.playing && this.advanceDeck(deck, frames)) ended.push(deck.id);
    this.sim = start + frames;
    const masterBefore = this.clock.master;
    this.pickMaster();
    const jumped = this.clock.advance(frames, start, this.sampleRate, this.lead());
    this.pads.fireDue();
    for (const deck of this.decks.values()) {
      if (deck.jump && this.sim >= deck.jump.frame) {
        const { land } = deck.jump;
        deck.jump = null;
        land();
        this.emitDeckState(deck.id);
      }
      if (deck.releaseAt !== null && this.sim >= deck.releaseAt) {
        deck.releaseAt = null;
        this.pause(deck);
        this.emitDeckState(deck.id);
      }
      if (deck.tail) {
        deck.tail.level *= deck.tail.perSecond ** (frames / this.sampleRate);
        if (deck.tail.level < TAIL_FLOOR) deck.tail = null;
      }
    }
    for (const id of ended) this.emitDeckState(id);
    if (jumped || masterBefore !== this.clock.master) this.emitClock();
    this.fireScheduled();
  }

  private fireScheduled(): void {
    for (const waiting of [...this.scheduled]) {
      const due = "frame" in waiting.due ? this.sim >= waiting.due.frame : this.clock.beat >= waiting.due.beat - 1e-7;
      if (!due) continue;
      this.scheduled.splice(this.scheduled.indexOf(waiting), 1);
      try {
        waiting.resolve(this.run(waiting.command, waiting.seq, false));
      } catch (error) {
        waiting.reject(error instanceof EngineCommandError ? error : new EngineCommandError("internal", String(error)));
      }
    }
  }

  /** Where `at` falls: an engine frame, or a clock beat for clock times (callback commands compare with the clock each block). */
  private resolveAt(at: At): { readonly frame: number } | { readonly beat: number } {
    if ("frame" in at) return { frame: at.frame };
    if ("clock" in at) return { beat: "beat" in at.clock ? at.clock.beat : this.clock.barBeat(at.clock.bar) };
    const deck = this.deck(at.deck);
    if (!deck.loaded) throw new Refusal("deck_empty", "No track is loaded on this deck.", { deck: at.deck });
    const grid = deck.grid;
    if (!grid || !deck.playing || deck.reverse || deck.censor) throw new Refusal("invalid_value", "That deck's beats never arrive: it is paused, gridless or playing backwards.", { deck: at.deck });
    const now = this.beatNow(deck)!;
    let ahead: number;
    if ("timeline_beat" in at) ahead = at.timeline_beat - (deck.timeline ? deck.timeline.toTimeline(deck.region, now) : now);
    else if (deck.timeline) {
      const here = deck.timeline.toTimeline(deck.region, now);
      const next = deck.timeline.regions.map((region, index) => (at.beat >= region.source_beat && at.beat < region.source_beat + region.beats ? deck.timeline!.toTimeline(index, at.beat) : -Infinity))
        .filter((beat) => beat > here).sort((a, b) => a - b)[0];
      if (next === undefined) throw new Refusal("invalid_value", "That beat does not come again on the deck's edit list.", { deck: at.deck });
      ahead = next - here;
    } else ahead = at.beat - now;
    return { frame: this.sim + wholeFrames(this.framesForBeats(deck, ahead)) };
  }

  // ── Decks ───────────────────────────────────────────────────────────────────────────────────────────────────────────────────────

  private deck(id: DeckId): MockDeck {
    const deck = this.decks.get(id);
    if (!deck) throw new Refusal("no_such_deck", `There is no deck ${String(id)}.`);
    return deck;
  }

  private beatOfFrame(deck: MockDeck, frame: number): number | null {
    return deck.grid ? deck.grid.beatAt(frame / this.sampleRate) : null;
  }

  private beatNow(deck: MockDeck): number | null {
    return this.beatOfFrame(deck, deck.position);
  }

  private frameOfBeat(deck: MockDeck, beat: number): number {
    return deck.grid!.timeOf(beat) * this.sampleRate;
  }

  /** Engine frames the deck takes to play `beats` at its tempo now. */
  private framesForBeats(deck: MockDeck, beats: number): number {
    return (beats * 60 * this.sampleRate) / ((deck.grid?.bpm ?? 120) * this.ratioOf(deck));
  }

  /** A position as source frames; positions in beats need a grid. */
  private toFrame(deck: MockDeck, position: Position): number {
    if ("frame" in position) return position.frame;
    if ("ms" in position) return (position.ms / 1000) * this.sampleRate;
    if (!deck.grid) throw new Refusal("invalid_value", "This deck has no beat grid; give positions in ms or frames.", { deck: deck.id });
    return this.frameOfBeat(deck, position.beat);
  }

  /** The tempo ratio the deck renders at engine frame `frame`: its own (gliding) ratio, or what sync gives it. */
  private ratioOf(deck: MockDeck, depth = 0): number {
    if (deck.glide) {
      const value = glideAt(deck.glide, this.sim);
      if (value === null) {
        deck.ratio = deck.glide.to;
        deck.glide = null;
      } else return value;
    }
    if (deck.sync === "off" || !deck.grid || depth > 3) return deck.ratio;
    if (deck.syncTo === "master") return this.clock.master === deck.id ? deck.ratio : clamp(this.clock.bpm / deck.grid.bpm, 0.5, 2);
    const leader = this.leaderOf(deck);
    return leader?.grid ? clamp((leader.grid.bpm * this.ratioOf(leader, depth + 1)) / deck.grid.bpm, 0.5, 2) : deck.ratio;
  }

  private syncLocked(deck: MockDeck): boolean {
    if (deck.sync === "off" || !deck.grid) return false;
    if (deck.syncTo === "master") {
      const wanted = this.clock.bpm / deck.grid.bpm;
      return this.clock.master === deck.id || (wanted >= 0.5 && wanted <= 2);
    }
    return this.leaderOf(deck) !== null;
  }

  /** The deck a deck syncs to: `to`, else the lowest-numbered other deck playing, else the lowest other loaded one (with a grid). */
  private leaderOf(deck: MockDeck): MockDeck | null {
    if (typeof deck.syncTo === "number") {
      const named = this.deck(deck.syncTo);
      return named.loaded && named.grid ? named : null;
    }
    const others = [...this.decks.values()].filter((other) => other.id !== deck.id && other.loaded && other.grid);
    return others.find((other) => other.playing) ?? others[0] ?? null;
  }

  /** A gentle tempo bend (at most ±10 %) that pulls a phase-synced deck's beat fraction onto its leader's or the clock's. */
  private phaseBend(deck: MockDeck): number {
    if (deck.sync !== "phase" || !deck.grid) return 1;
    let target: number;
    if (deck.syncTo === "master") {
      if (this.clock.master === deck.id) return 1;
      target = this.clock.beat;
    } else {
      const leader = this.leaderOf(deck);
      if (!leader) return 1;
      target = this.beatNow(leader)!;
    }
    const error = mod(this.beatNow(deck)! - target + 0.5, 1) - 0.5;
    return 1 + clamp(-error * 0.25, -0.1, 0.1);
  }

  /** Plays a deck on for `frames` frames; answers whether it stopped at an end of its timeline. */
  private advanceDeck(deck: MockDeck, frames: number): boolean {
    const speed = this.ratioOf(deck) * this.phaseBend(deck);
    let delta = frames * speed;
    if (deck.jog !== 0) {
      const bend = Math.sign(deck.jog) * Math.min(Math.abs(deck.jog), 0.1 * delta);
      deck.jog -= bend;
      delta += bend;
    }
    if (deck.shadow !== null) deck.shadow = this.moveForward(deck, deck.shadow, frames * speed).position;
    const backwards = deck.reverse || deck.censor;
    const before = deck.position;
    let stopped = false;
    if (backwards) {
      let next = before - delta;
      const loop = deck.loop;
      if (loop?.active && before >= loop.start && before < loop.end && next < loop.start && loop.end > loop.start) {
        next = loop.end - mod(loop.start - next, loop.end - loop.start);
        deck.epoch += 1;
      } else if (deck.timeline) {
        const region = deck.timeline.region(deck.region);
        const from = this.frameOfBeat(deck, region.source_beat);
        if (next < from) {
          if (deck.region > 0) {
            deck.region -= 1;
            const previous = deck.timeline.region(deck.region);
            next = this.frameOfBeat(deck, previous.source_beat + previous.beats) - (from - next);
          } else {
            next = from;
            stopped = true;
          }
        }
      } else if (next <= 0) {
        next = 0;
        stopped = true;
      }
      deck.position = next;
    } else {
      let next = before + delta;
      const loop = deck.loop;
      if (loop?.active && before < loop.end && next >= loop.end && loop.end > loop.start) {
        next = loop.start + mod(next - loop.end, loop.end - loop.start);
        deck.epoch += 1;
        deck.position = next;
      } else {
        const moved = this.moveForward(deck, before, delta);
        deck.position = moved.position;
        deck.region = moved.region;
        stopped = moved.ended;
      }
      if (!loop?.active) deck.position = Math.max(0, deck.position);
    }
    if (stopped) this.pause(deck);
    return stopped;
  }

  /** A forward move along the deck's timeline (its edit list, else the track), without loops; `ended` at the timeline's end. */
  private moveForward(deck: MockDeck, from: number, delta: number): { position: number; region: number; ended: boolean } {
    let next = from + delta;
    if (!deck.timeline) return next >= deck.duration ? { position: deck.duration, region: 0, ended: true } : { position: next, region: 0, ended: false };
    let region = deck.timeline.regionOf(this.beatOfFrame(deck, from)!, deck.region) ?? deck.region;
    for (;;) {
      const current = deck.timeline.region(region);
      const end = this.frameOfBeat(deck, current.source_beat + current.beats);
      if (next < end) return { position: next, region, ended: false };
      if (region + 1 >= deck.timeline.regions.length) return { position: end, region, ended: true };
      region += 1;
      next = this.frameOfBeat(deck, deck.timeline.region(region).source_beat) + (next - end);
    }
  }

  private pause(deck: MockDeck): void {
    deck.playing = false;
    deck.jump = null;
    this.setControl(`deck.${deck.id}.play`, false);
  }

  /** Moves the playhead (epoch bumps); on an edit list it lands on the first occurrence of the source position, else refuses. */
  private jumpTo(deck: MockDeck, frame: number): void {
    const position = clamp(frame, 0, deck.duration);
    if (deck.timeline) {
      const region = deck.timeline.regionOf(this.beatOfFrame(deck, position)!);
      if (region === null) throw new Refusal("invalid_value", "That position is in no region of the deck's edit list.", { deck: deck.id });
      deck.region = region;
    }
    deck.position = position;
    deck.epoch += 1;
  }

  /** Moves the playhead by `beats` along the timeline (edit list or track). */
  private jumpBeats(deck: MockDeck, beats: number): void {
    const beat = this.beatNow(deck)!;
    if (deck.timeline) {
      const target = deck.timeline.fromTimeline(deck.timeline.toTimeline(deck.region, beat) + beats);
      deck.region = target.region;
      deck.position = this.frameOfBeat(deck, target.sourceBeat);
    } else deck.position = clamp(this.frameOfBeat(deck, Math.max(0, beat + beats)), 0, deck.duration);
    deck.epoch += 1;
  }

  /** The engine frame of the deck's first beat at or after the render-ahead horizon (now if it is paused). */
  private quantizedFrame(deck: MockDeck): number {
    if (!deck.playing) return this.sim;
    const beat = this.beatNow(deck)!;
    const horizon = (HORIZON * this.ratioOf(deck) * deck.grid!.bpm) / (60 * this.sampleRate);
    return this.sim + wholeFrames(this.framesForBeats(deck, Math.ceil(beat + horizon) - beat));
  }

  /**
   * Runs `land` now on a paused deck, else on the deck's first beat past the horizon; with slip the shadow moves the same way. A
   * `relative` jump sent while another still waits adds to it (two beat jumps pressed within one beat move twice as far); any other
   * replaces it.
   */
  private quantized(deck: MockDeck, land: () => void, relative = false): void {
    const waiting = deck.jump;
    if (relative && waiting) {
      deck.jump = { frame: waiting.frame, land: () => { waiting.land(); land(); } };
      return;
    }
    const frame = this.quantizedFrame(deck);
    if (frame <= this.sim) land();
    else deck.jump = { frame, land };
  }

  /** Slip (docs/engine-protocol.md, Slip, reverse, censor): a shadow playhead runs while something holds the playhead. */
  private updateSlip(deck: MockDeck): void {
    const holding = deck.roll !== null || deck.censor || (deck.slip && ((deck.loop?.active ?? false) || deck.reverse || deck.heldCue));
    if (holding && deck.shadow === null) deck.shadow = deck.position;
    else if (!holding && deck.shadow !== null) {
      const shadow = deck.shadow;
      deck.shadow = null;
      deck.position = shadow;
      if (deck.timeline) deck.region = deck.timeline.regionOf(this.beatOfFrame(deck, shadow)!, deck.region) ?? deck.region;
      deck.epoch += 1;
    }
  }

  private requireLoaded(id: DeckId): MockDeck {
    const deck = this.deck(id);
    if (!deck.loaded) throw new Refusal("deck_empty", "No track is loaded on this deck.", { deck: id });
    return deck;
  }

  private requireReady(id: DeckId): MockDeck {
    const deck = this.requireLoaded(id);
    if (!deck.ready) throw new Refusal("deck_not_ready", "The deck is still loading.", { deck: id });
    return deck;
  }

  private requireGrid(id: DeckId, what: string): MockDeck & { grid: MockGrid } {
    const deck = this.requireReady(id);
    if (!deck.grid) throw new Refusal("invalid_value", `${what} needs a beat grid; this deck has none.`, { deck: id });
    return deck as MockDeck & { grid: MockGrid };
  }

  private setLoop(deck: MockDeck, loop: Loop | null): void {
    deck.loop = loop;
    const beats = loop && deck.grid ? this.beatOfFrame(deck, loop.end)! - this.beatOfFrame(deck, loop.start)! : 0;
    this.setControl(`deck.${deck.id}.loop.beats`, Math.max(0, beats));
    this.setControl(`deck.${deck.id}.loop.active`, loop?.active ?? false);
    this.updateSlip(deck);
  }

  /** A loop of `beats` from source frame `start`; on an edit list it must lie inside the region the playhead is in. */
  private makeLoop(deck: MockDeck, start: number, beats: number, active: boolean): Loop {
    const end = this.frameOfBeat(deck, this.beatOfFrame(deck, start)! + beats);
    if (deck.timeline) {
      const region = deck.timeline.region(deck.region);
      const from = this.frameOfBeat(deck, region.source_beat);
      const to = this.frameOfBeat(deck, region.source_beat + region.beats);
      if (start < from - 1 || end > to + 1) throw new Refusal("invalid_value", "A loop must lie inside the edit-list region the playhead is in.", { deck: deck.id });
    }
    return { start, end, active };
  }

  /** The master deck (docs/engine-protocol.md, Master clock): pinned, or the one playing longest; never a gridless deck. */
  private pickMaster(): void {
    const clock = this.clock;
    const before = clock.master;
    if (clock.source === "internal") clock.master = null;
    else if (clock.pinned) {
      const pinned = clock.master === null ? null : this.deck(clock.master);
      if (!pinned?.loaded || !pinned.grid) {
        clock.pinned = false;
        clock.master = null;
      }
    }
    if (clock.source === "deck" && !clock.pinned) {
      const current = clock.master === null ? null : this.deck(clock.master);
      if (!(current?.loaded && current.playing && current.grid)) {
        const playing = [...this.decks.values()].filter((deck) => deck.loaded && deck.playing && deck.grid).sort((a, b) => a.playSince - b.playSince || a.id - b.id);
        clock.master = playing[0]?.id ?? null;
      }
    }
    if (before !== clock.master) {
      this.setControl("clock.master_deck", clock.master ?? 0);
      for (const deck of this.decks.values()) this.setControl(`deck.${deck.id}.master`, clock.master === deck.id);
      for (const id of [before, clock.master]) if (id !== null && this.deck(id).loaded) this.emitDeckState(id);
    }
  }

  private lead(): ClockLead | null {
    if (this.clock.source !== "deck" || this.clock.master === null) return null;
    const deck = this.deck(this.clock.master);
    if (!deck.loaded || !deck.playing || !deck.grid || deck.reverse || deck.censor) return null;
    return { bpm: deck.grid.bpm * this.ratioOf(deck), beatsPerBar: deck.grid.beatsPerBar, barBeat: deck.grid.barBeat(this.beatNow(deck)!) };
  }

  // ── Commands ────────────────────────────────────────────────────────────────────────────────────────────────────────────────────

  private refuse(error: unknown, seq: number): EngineCommandError {
    if (!(error instanceof Refusal)) throw error;
    const { deck, row, column } = error.where;
    this.emit({
      event: "error", seq, client: "ui", code: error.code, message: error.message, ...(deck === undefined ? {} : { deck }),
      ...(row === undefined ? {} : { row: row as PadIndex }), ...(column === undefined ? {} : { column: column as PadIndex }),
    });
    return new EngineCommandError(error.code, error.message, deck, row !== undefined && column !== undefined ? { row: row as PadIndex, column: column as PadIndex } : undefined);
  }

  private run(command: EngineCommand, seq: number, late: boolean): number {
    try {
      this.apply(command, seq);
    } catch (error) {
      throw this.refuse(error, seq);
    }
    this.emit({ event: "ack", seq, client: "ui", applied_frame: this.sim, ...(late ? { late: true } : {}) });
    return this.sim;
  }

  private apply(command: EngineCommand, seq: number): void {
    switch (command.cmd) {
      case "hello":
        if (command.protocol.major !== 1) throw new Refusal("version_mismatch", `This engine speaks protocol 1, not ${command.protocol.major}.`);
        this.emitHello();
        return;
      case "capabilities.query":
        this.emit({
          event: "capabilities",
          devices: [{ device_id: OUTPUT.device_id, name: OUTPUT.name, host: "wasapi", modes: ["shared"], min_frames: 128, default_frames: 256, supported_rates: [this.sampleRate], exclusive_formats: [], channels: 2, is_default: true }],
        });
        return;
      case "output.configure":
        this.device = command.mode !== "none";
        this.emitOutputState();
        return;
      case "state.subscribe": {
        if (!this.subscriptions.has(command.id) && this.subscriptions.size >= 16) throw new Refusal("too_many_subscriptions", "At most 16 subscriptions per client.");
        this.subscriptions.set(command.id, { id: command.id, paths: command.paths });
        const changes = [...this.controls].filter(([path]) => command.paths.some((pattern) => matches(pattern, path))).map(([path, value]) => ({ path, value }));
        if (changes.length > 0) this.emit({ event: "control.changed", subscription: command.id, snapshot: true, changes });
        return;
      }
      case "state.unsubscribe":
        if (!this.subscriptions.delete(command.id)) throw new Refusal("unknown_subscription", `No subscription "${command.id}".`);
        return;
      case "control.set":
        this.apply(this.controlCommand(command.path, command.value), seq);
        return;
      case "schedule.cancel":
        for (const waiting of [...this.scheduled]) {
          if (command.match.tag !== undefined && waiting.tag !== command.match.tag) continue;
          if (command.match.client !== undefined && command.match.client !== "ui") continue;
          this.scheduled.splice(this.scheduled.indexOf(waiting), 1);
          this.emit({ event: "schedule.cancelled", seq: waiting.seq, client: "ui", ...(waiting.tag === undefined ? {} : { tag: waiting.tag }) });
          waiting.reject(cancelled(waiting.tag));
        }
        return;
      case "deck.load":
        this.load(command, seq);
        return;
      case "deck.eject": {
        const deck = this.deck(command.deck);
        Object.assign(deck, {
          loaded: false, ready: false, playing: false, position: 0, epoch: deck.epoch + 1, grid: null, loadGrid: null, trackHash: null, roll: null, preview: null, heldCue: false,
          shadow: null, timeline: null, jump: null, releaseAt: null, tail: null, censor: false, reverse: false, glide: null,
        });
        this.clearMarks(deck);
        this.setLoop(deck, null);
        this.setControl(`deck.${deck.id}.loaded`, false);
        this.setControl(`deck.${deck.id}.ready`, false);
        this.pickMaster();
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.play": {
        const deck = this.requireReady(command.deck);
        deck.preview = null;
        deck.tail = null;
        if (!deck.playing) deck.playSince = this.sim;
        deck.playing = deck.reverse ? deck.position > 0 : deck.position < deck.duration;
        this.setControl(`deck.${deck.id}.play`, deck.playing);
        this.pickMaster();
        this.emitDeckState(deck.id);
        this.emitClock();
        return;
      }
      case "deck.pause": {
        const deck = this.requireReady(command.deck);
        this.pause(deck);
        deck.preview = null;
        this.pickMaster();
        this.emitDeckState(deck.id);
        this.emitClock();
        return;
      }
      case "deck.cue":
        this.cue(this.requireReady(command.deck), command.action);
        return;
      case "deck.cue.set": {
        const deck = this.requireReady(command.deck);
        deck.cue = this.toFrame(deck, command.position);
        this.emitCues(deck);
        return;
      }
      case "deck.seek":
        this.seek(command);
        return;
      case "deck.jog": {
        if (command.mode === "scratch") throw new Refusal("unsupported_command", "Vinyl scratching is not supported.", { deck: command.deck });
        const deck = this.requireReady(command.deck);
        const mode = command.mode ?? "auto";
        if (mode === "bend" || (mode === "auto" && deck.playing)) deck.jog += (command.delta * this.sampleRate) / 1000;
        else this.jumpTo(deck, deck.position + (command.delta * this.sampleRate) / 100);
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.tempo":
        this.tempo(command);
        return;
      case "deck.sync":
        this.sync(command.deck, command.mode, command.to);
        return;
      case "deck.keylock":
        this.requireReady(command.deck).keylock = command.on;
        this.setControl(`deck.${command.deck}.keylock`, command.on);
        this.emitDeckState(command.deck);
        return;
      case "deck.pitch":
        within(command.semitones, -12, 12, "Pitch", command.deck);
        this.requireReady(command.deck).pitch = command.semitones;
        this.setControl(`deck.${command.deck}.pitch`, command.semitones);
        this.emitDeckState(command.deck);
        return;
      case "deck.beatgrid.shift":
      case "deck.beatgrid.set_bpm":
      case "deck.beatgrid.set_downbeat":
      case "deck.beatgrid.tap":
      case "deck.beatgrid.scale":
      case "deck.beatgrid.reset":
        this.beatgrid(command);
        return;
      case "deck.quantize": {
        const deck = this.requireReady(command.deck);
        if (command.on && !deck.grid) throw new Refusal("invalid_value", "Quantize needs a beat grid; this deck has none.", { deck: deck.id });
        deck.quantize = command.on;
        this.setControl(`deck.${deck.id}.quantize`, command.on);
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.slip": {
        const deck = this.requireReady(command.deck);
        deck.slip = command.on;
        if (!command.on && deck.roll === null && !deck.censor) deck.shadow = null;
        this.updateSlip(deck);
        this.setControl(`deck.${deck.id}.slip`, command.on);
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.reverse": {
        const deck = this.requireReady(command.deck);
        deck.reverse = command.on;
        deck.epoch += 1;
        this.updateSlip(deck);
        this.setControl(`deck.${deck.id}.reverse`, command.on);
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.censor": {
        const deck = this.requireReady(command.deck);
        deck.censor = command.on;
        deck.epoch += 1;
        this.updateSlip(deck);
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.trim": {
        within(command.gain_db, -24, 24, "Trim", command.deck);
        const deck = this.requireLoaded(command.deck);
        deck.trim = command.gain_db;
        this.setControl(`deck.${deck.id}.trim`, command.gain_db);
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.edit.set":
        this.editList(command.deck, command.regions);
        return;
      case "deck.loop.set": {
        within(command.beats, 0.0625, 64, "Loop length", command.deck);
        const deck = this.requireGrid(command.deck, "A loop");
        // Without a start the loop starts at the playhead (its nearest beat with quantize), never before beat 0.
        const now = this.beatNow(deck)!;
        const start = command.start ? this.toFrame(deck, command.start)
          : deck.quantize ? this.frameOfBeat(deck, Math.max(0, Math.round(now)))
          : now < 0 ? this.frameOfBeat(deck, 0) : deck.position;
        this.setLoop(deck, this.makeLoop(deck, start, command.beats, command.enable ?? true));
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.loop.active": {
        const deck = this.requireGrid(command.deck, "A loop");
        if (!deck.loop) throw new Refusal("invalid_value", "There is no loop to turn on.", { deck: deck.id });
        this.setLoop(deck, { ...deck.loop, active: command.on });
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.loop.resize": {
        const deck = this.requireGrid(command.deck, "A loop");
        if (!deck.loop) throw new Refusal("invalid_value", "There is no loop to resize.", { deck: deck.id });
        const beats = clamp((this.beatOfFrame(deck, deck.loop.end)! - this.beatOfFrame(deck, deck.loop.start)!) * command.factor, 0.0625, 64);
        this.setLoop(deck, this.makeLoop(deck, deck.loop.start, beats, deck.loop.active));
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.loop.move": {
        const deck = this.requireGrid(command.deck, "A loop");
        const loop = deck.loop;
        if (!loop) throw new Refusal("invalid_value", "There is no loop to move.", { deck: deck.id });
        const startBeat = this.beatOfFrame(deck, loop.start)! + command.beats;
        if (startBeat < 0) throw new Refusal("invalid_value", "A loop cannot start before the first beat.", { deck: deck.id });
        const beats = this.beatOfFrame(deck, loop.end)! - this.beatOfFrame(deck, loop.start)!;
        const inside = deck.position >= loop.start && deck.position < loop.end;
        this.setLoop(deck, this.makeLoop(deck, this.frameOfBeat(deck, startBeat), beats, loop.active));
        if (loop.active && inside) this.jumpTo(deck, this.frameOfBeat(deck, this.beatNow(deck)! + command.beats));
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.loop.roll":
        this.roll(command.deck, command.beats, command.on);
        return;
      case "deck.loop.clear": {
        const deck = this.requireReady(command.deck);
        this.setLoop(deck, null);
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.loop.saved.set": {
        const deck = this.requireReady(command.deck);
        within(command.index, 1, 8, "A saved loop index", deck.id);
        if (command.loop === null) deck.saved.delete(command.index);
        else {
          if (!deck.grid) throw new Refusal("invalid_value", "Saved loops need a beat grid; this deck has none.", { deck: deck.id });
          within(command.loop.beats, 0.0625, 64, "Loop length", deck.id);
          deck.saved.set(command.index, { start: this.toFrame(deck, command.loop.start), beats: command.loop.beats });
        }
        this.setControl(`deck.${deck.id}.loop.saved.${command.index}.present`, command.loop !== null);
        this.emitCues(deck);
        return;
      }
      case "deck.loop.recall": {
        const deck = this.requireGrid(command.deck, "A saved loop");
        const saved = deck.saved.get(command.index);
        if (!saved) throw new Refusal("invalid_value", `Saved loop ${command.index} is empty.`, { deck: deck.id });
        this.quantized(deck, () => {
          this.jumpTo(deck, saved.start);
          this.setLoop(deck, this.makeLoop(deck, saved.start, saved.beats, true));
        });
        this.emitDeckState(deck.id);
        return;
      }
      case "deck.hotcue.set": {
        const deck = this.requireReady(command.deck);
        within(command.index, 1, 16, "A hot cue index", deck.id);
        this.setHotcue(deck, command.index, command.position ? this.toFrame(deck, command.position) : deck.position);
        return;
      }
      case "deck.hotcue.trigger":
        this.hotcue(this.requireReady(command.deck), command.index, command.action);
        return;
      case "deck.hotcue.clear": {
        const deck = this.requireReady(command.deck);
        deck.hotcues.delete(command.index);
        this.setControl(`deck.${deck.id}.hotcue.${command.index}.active`, false);
        this.emitCues(deck);
        return;
      }
      case "deck.stem.gain":
      case "deck.stem.kill":
      case "deck.stem.solo": {
        const deck = this.deck(command.deck);
        if (deck.loaded && deck.mix) throw new Refusal("stems_not_ready", "This deck plays the mix; its stems are not split yet.", { deck: deck.id });
        if (command.cmd === "deck.stem.gain") {
          within(command.gain, 0, 1.5, "Stem gain", deck.id);
          this.setControl(`deck.${deck.id}.stem.${command.stem}.gain`, command.gain);
        } else this.setControl(`deck.${deck.id}.stem.${command.stem}.${command.cmd === "deck.stem.kill" ? "kill" : "solo"}`, command.on);
        return;
      }
      case "deck.fx.unit": {
        const deck = this.deck(command.deck);
        const stems = command.stems ?? STEM_NAMES;
        if (deck.loaded && deck.mix && stems.length !== 4) throw new Refusal("stems_not_ready", "This deck plays the mix; effects take all of it.", { deck: deck.id });
        this.fxUnit(deck.fx[command.slot - 1]!, `deck.${deck.id}.fx.${command.slot}`, command.unit, deck.id);
        deck.fxStems[command.slot - 1] = stems;
        if (deck.tail?.slot === command.slot) deck.tail = null;
        return;
      }
      case "deck.fx.on":
      case "deck.fx.mix":
      case "deck.fx.param": {
        const deck = this.deck(command.deck);
        this.fxSet(deck.fx[command.slot - 1]!, `deck.${deck.id}.fx.${command.slot}`, command, deck.id);
        if (command.cmd === "deck.fx.on" && !command.on && deck.tail?.slot === command.slot) deck.tail = null;
        return;
      }
      case "deck.fx.release":
        this.release(command.deck, command.slot);
        return;
      case "fx.catalog.query":
        this.emit({ event: "fx.catalog", units: MOCK_FX_CATALOG });
        return;
      case "fx.master.unit":
        this.fxUnit(this.masterSlot(command.slot), `fx.master.${command.slot}`, command.unit);
        return;
      case "fx.master.on":
      case "fx.master.mix":
      case "fx.master.param":
        this.fxSet(this.masterSlot(command.slot), `fx.master.${command.slot}`, command);
        return;
      case "deck.eq":
        within(command.gain, 0, 1.5, "EQ gain", command.deck);
        this.setControl(`deck.${command.deck}.eq.${command.band}`, command.gain);
        return;
      case "deck.eq.kill":
        this.setControl(`deck.${command.deck}.eq.${command.band}.kill`, command.on);
        return;
      case "deck.filter":
        within(command.value, -1, 1, "Filter", command.deck);
        this.setControl(`deck.${command.deck}.filter`, command.value);
        return;
      case "mixer.deck.gain":
        within(command.gain, 0, 1.5, "Gain", command.deck);
        this.setControl(`deck.${command.deck}.gain`, command.gain);
        return;
      case "mixer.deck.fader":
        within(command.value, 0, 1, "Fader", command.deck);
        this.setControl(`deck.${command.deck}.fader`, command.value);
        return;
      case "mixer.deck.xfade":
        this.setControl(`deck.${command.deck}.xfade`, command.side);
        return;
      case "mixer.cue.route":
        this.setControl(`deck.${command.deck}.pfl`, command.on);
        return;
      case "mixer.cue.mix":
        within(command.value, 0, 1, "Cue mix");
        this.setControl("mixer.cue.mix", command.value);
        return;
      case "mixer.cue.gain":
        within(command.gain, 0, 1.5, "Cue gain");
        this.setControl("mixer.cue.gain", command.gain);
        return;
      case "mixer.crossfader":
        within(command.value, -1, 1, "Crossfader");
        this.setControl("mixer.crossfader", command.value);
        return;
      case "mixer.crossfader.curve":
        this.setControl("mixer.crossfader.curve", command.curve);
        return;
      case "mixer.master.gain":
        within(command.gain, 0, 1.5, "Master gain");
        this.setControl("mixer.master.gain", command.gain);
        return;
      case "clock.set_tempo":
        this.clockTempo(command.bpm, command.beats_per_bar, command.ramp);
        return;
      case "clock.tap": {
        if (this.clock.source !== "internal") throw new Refusal("invalid_value", "Tap tempo works on the internal clock; switch the clock source first.");
        const bpm = this.clock.tapper.tap(this.sim, this.sampleRate);
        if (bpm !== null) {
          this.clock.bpm = bpm;
          this.clock.glide = null;
          this.clock.phaseToBeat();
          this.setControl("clock.bpm", bpm);
        }
        this.emitClock();
        return;
      }
      case "clock.nudge":
        if (this.clock.source !== "internal") throw new Refusal("invalid_value", "Nudge works on the internal clock; bend the master deck instead.");
        if (command.beats === 0) throw new Refusal("invalid_value", "A nudge needs a non-zero amount.");
        within(command.beats, -1, 1, "Nudge");
        this.clock.nudge(command.beats);
        return;
      case "clock.source":
        this.clockSource(command);
        return;
      case "grid.quantize":
        this.pads.quantize = command.value;
        this.setControl("grid.quantize", command.value);
        return;
      case "clip.load": {
        this.pads.requireIdle(command.row, command.column);
        this.pads.checkClip(command.row, command.column, command.clip);
        const { row, column, clip } = command;
        const fail = this.failNextClip;
        this.failNextClip = false;
        this.later(this.loadMs, () => {
          if (fail) {
            this.emit({ event: "error", seq, client: "ui", code: "io_error", message: `${clip.path} could not be read.`, row, column });
            return;
          }
          this.pads.place(row, column, clip, command.mode ?? "loop", command.follow_tempo ?? true, seq);
        });
        return;
      }
      case "clip.unload":
        this.pads.unload(command.row, command.column);
        return;
      case "clip.launch":
        this.pads.launch(command.row, command.column, command.action ?? "press", command.quantize);
        return;
      case "clip.stop":
        this.pads.stop("all" in command ? PAD_INDICES : [command.row], command.quantize);
        return;
      case "column.launch":
        this.pads.launchColumn(command.column, command.quantize);
        return;
      case "row.gain":
      case "row.mute":
      case "row.filter":
      case "row.cue": {
        const mixer = this.pads.rows[command.row - 1]!;
        if (command.cmd === "row.gain") {
          within(command.gain, 0, 1.5, "Row gain");
          mixer.gain = command.gain;
          this.setControl(`row.${command.row}.gain`, command.gain);
        } else if (command.cmd === "row.filter") {
          within(command.value, -1, 1, "Row filter");
          mixer.filter = command.value;
          this.setControl(`row.${command.row}.filter`, command.value);
        } else {
          mixer[command.cmd === "row.mute" ? "mute" : "cue"] = command.on;
          this.setControl(`row.${command.row}.${command.cmd === "row.mute" ? "mute" : "cue"}`, command.on);
        }
        return;
      }
      case "clip.capture":
        this.capture(command, seq);
        return;
      case "record.configure":
        return;
      case "record.start":
        if (this.recording) throw new Refusal("record_failed", "A recording is already running.");
        this.recordings += 1;
        this.recording = { path: command.path ?? `mint-studio-mock-${this.recordings}.wav`, since: this.sim };
        this.setControl("record.active", true);
        this.emitRecord("recording");
        return;
      case "record.stop":
        if (!this.recording) return;
        this.emitRecord("stopped");
        this.recording = null;
        this.setControl("record.active", false);
        return;
      default:
        throw new Refusal("unsupported_command", `The mock engine does not implement ${command.cmd}.`);
    }
  }

  private load(command: Extract<EngineCommand, { cmd: "deck.load" }>, seq: number): void {
    const id = command.deck;
    if (this.failNext > 0) {
      this.failNext -= 1;
      throw new Refusal("io_error", "The file could not be decoded.", { deck: id });
    }
    if (Boolean(command.stems) === Boolean(command.mix)) throw new Refusal("invalid_value", "A load names exactly one of stems or mix.", { deck: id });
    const current = this.deck(id);
    if (command.stems && current.loaded && current.mix && current.trackHash === command.stems.track_hash) return this.attachStems(current, command.stems.model_id, seq);
    const hotcues = command.hot_cues ?? [];
    const savedLoops = command.saved_loops ?? [];
    if (duplicated(hotcues.map((cue) => cue.index)) || duplicated(savedLoops.map((loop) => loop.index))) throw new Refusal("invalid_value", "Hot cue and saved loop indices must be unique.", { deck: id });
    if (command.gain_db !== undefined) within(command.gain_db, -24, 24, "Trim", id);
    const grid = command.beat_grid ? MockGrid.from(command.beat_grid) : null;
    if (!grid && (savedLoops.length > 0 || command.edit)) throw new Refusal("invalid_value", "Saved loops and edit lists need a beat grid.", { deck: id });
    const timeline = grid && command.edit ? new MockTimeline(command.edit) : null;
    if (grid && timeline && !MockTimeline.valid(timeline.regions, grid)) throw new Refusal("invalid_value", "Every region must start on a downbeat and be whole bars inside the grid.", { deck: id });
    const deck = this.deck(id);
    // Sync belongs to the deck: it keeps its mode and what it follows, takes the leader's tempo for the new track, and turns off when the
    // track has no grid or would need a ratio outside 0.5–2.
    const follows = { sync: deck.sync, syncTo: deck.syncTo };
    Object.assign(deck, {
      loaded: false, ready: false, playing: false, position: 0, cue: 0, ratio: 1, glide: null, sync: "off", syncTo: null, roll: null, preview: null, heldCue: false,
      shadow: null, reverse: false, censor: false, jump: null, releaseAt: null, tail: null, jog: 0, grid, loadGrid: grid, timeline, region: 0, mix: Boolean(command.mix),
      trim: command.gain_db ?? 0,
      duration: Math.ceil((this.trackSeconds(command.stems?.track_hash ?? command.mix!.track_hash) ?? (grid ? grid.timeOf(grid.lastBeat) + 60 / grid.bpm : DEFAULT_SECONDS)) * this.sampleRate),
    });
    // Positions resolve against the new grid now, so a bad one is refused before the load is accepted.
    const at = (position: Position) => this.toFrame(deck, position);
    const cue = command.cue_point ? at(command.cue_point) : 0;
    const cues = hotcues.map((one) => [one.index, at(one.position)] as const);
    const loops = savedLoops.map((one) => [one.index, { start: at(one.start), beats: one.beats }] as const);
    const start = command.start ? at(command.start) : timeline ? this.frameOfBeat(deck, timeline.region(0).source_beat) : 0;
    this.clearMarks(deck);
    this.setLoop(deck, null);
    if (follows.sync !== "off" && grid) {
      deck.sync = follows.sync;
      deck.syncTo = follows.syncTo;
      const ratio = this.ratioWanted(deck);
      if (ratio === null || ratio < 0.5 || ratio > 2) {
        deck.sync = "off";
        deck.syncTo = null;
      } else deck.ratio = ratio;
    }
    for (const [path, value] of [["tempo", deck.ratio], ["sync", deck.sync], ["reverse", false], ["trim", deck.trim], ["loaded", false], ["ready", false]] as const) this.setControl(`deck.${id}.${path}`, value);
    deck.epoch += 1;
    const epoch = deck.epoch;
    this.pickMaster();
    this.later(this.loadMs, () => {
      if (deck.epoch !== epoch) return;
      deck.loaded = true;
      deck.trackHash = command.stems?.track_hash ?? command.mix!.track_hash;
      deck.cue = cue;
      for (const [index, frame] of cues) deck.hotcues.set(index, frame);
      for (const [index, loop] of loops) deck.saved.set(index, loop);
      deck.position = clamp(start, 0, deck.duration);
      if (timeline) deck.region = timeline.regionOf(this.beatNow(deck)!) ?? 0;
      for (const [index] of cues) this.setControl(`deck.${id}.hotcue.${index}.active`, true);
      for (const [index] of loops) this.setControl(`deck.${id}.loop.saved.${index}.present`, true);
      this.setControl(`deck.${id}.loaded`, true);
      this.emit({
        event: "deck.loaded", seq, deck: id, track_hash: command.stems?.track_hash ?? command.mix!.track_hash, model_id: command.stems?.model_id ?? null,
        duration_frames: deck.duration, sample_rate: this.sampleRate, bpm: grid?.bpm ?? null, beats_per_bar: grid?.beatsPerBar ?? null, epoch, load_ms: this.loadMs,
        gain_db: deck.trim,
      });
      this.emitCues(deck);
      this.later(this.primeMs, () => {
        if (deck.epoch !== epoch) return;
        deck.ready = true;
        this.setControl(`deck.${id}.ready`, true);
        this.emit({ event: "deck.ready", seq, deck: id, epoch, start_frame: Math.floor(deck.position), ahead_frames: 4096, prime_ms: this.primeMs });
        this.emitDeckState(id);
      });
    });
  }

  /** The unclamped ratio a synced deck needs to match its leader or the clock; null with nothing to follow. */
  private ratioWanted(deck: MockDeck): number | null {
    if (!deck.grid) return null;
    if (deck.syncTo === "master") return this.clock.bpm / deck.grid.bpm;
    const leader = this.leaderOf(deck);
    return leader?.grid ? (leader.grid.bpm * this.ratioOf(leader)) / deck.grid.bpm : null;
  }

  /**
   * Stems for the track a mix-only deck plays (docs/engine-protocol.md, Attaching the stems): the material swaps in place after the load
   * time; playhead, transport, epoch, grid, cues, loops, tempo and sync stay, `deck.loaded` comes with the same epoch and the model, and
   * no `deck.ready` follows.
   */
  private attachStems(deck: MockDeck, modelId: string, seq: number): void {
    const hash = deck.trackHash;
    this.later(this.loadMs, () => {
      // Another load in the meantime replaced the track: these stems are for nothing on the deck.
      if (!deck.loaded || !deck.mix || deck.trackHash !== hash) return;
      deck.mix = false;
      this.emit({
        event: "deck.loaded", seq, deck: deck.id, track_hash: deck.trackHash!, model_id: modelId, duration_frames: deck.duration, sample_rate: this.sampleRate,
        bpm: deck.grid?.bpm ?? null, beats_per_bar: deck.grid?.beatsPerBar ?? null, epoch: deck.epoch, load_ms: this.loadMs, gain_db: deck.trim,
      });
      this.emitDeckState(deck.id);
    });
  }

  private clearMarks(deck: MockDeck): void {
    deck.hotcues.clear();
    deck.saved.clear();
    for (let index = 1; index <= 16; index += 1) this.setControl(`deck.${deck.id}.hotcue.${index}.active`, false);
    for (let index = 1; index <= 8; index += 1) this.setControl(`deck.${deck.id}.loop.saved.${index}.present`, false);
  }

  private cue(deck: MockDeck, action: "press" | "release" | "set"): void {
    if (action === "set") {
      deck.cue = deck.position;
      this.emitCues(deck);
    } else if (action === "press") {
      if (deck.playing) {
        this.pause(deck);
        this.jumpTo(deck, deck.cue);
      } else if (Math.abs(deck.position - deck.cue) <= PREVIEW_TOLERANCE) {
        deck.preview = deck.cue;
        deck.playing = true;
        deck.playSince = this.sim;
      } else {
        deck.cue = Math.round(deck.position);
        this.emitCues(deck);
      }
    } else if (deck.preview !== null) {
      const back = deck.preview;
      deck.preview = null;
      this.pause(deck);
      this.jumpTo(deck, back);
    }
    this.pickMaster();
    this.emitDeckState(deck.id);
  }

  private seek(command: Extract<EngineCommand, { cmd: "deck.seek" }>): void {
    const deck = this.requireReady(command.deck);
    const quantize = command.quantize ?? deck.quantize;
    if (command.quantize && !deck.grid) throw new Refusal("invalid_value", "A quantized seek needs a beat grid.", { deck: deck.id });
    const snap = quantize && deck.grid !== null;
    const shadowBefore = deck.shadow;
    const before = deck.position;
    if (command.relative) {
      let beats: number;
      if ("beat" in command.to) {
        if (!deck.grid) throw new Refusal("invalid_value", "This deck has no beat grid; seek by ms or frames.", { deck: deck.id });
        beats = command.to.beat;
      } else {
        const frames = "frame" in command.to ? command.to.frame : (command.to.ms / 1000) * this.sampleRate;
        if (!deck.grid) {
          this.jumpTo(deck, deck.position + frames);
          this.moveShadow(deck, shadowBefore, deck.position - before);
          this.emitDeckState(deck.id);
          return;
        }
        beats = (frames / this.sampleRate) * (deck.grid.bpm / 60);
      }
      const offset = snap ? Math.round(beats) : beats;
      const land = () => {
        const from = deck.position;
        this.jumpBeats(deck, offset);
        this.moveShadow(deck, deck.shadow, deck.position - from);
      };
      if (snap) this.quantized(deck, land, true);
      else land();
    } else if (command.timeline) {
      if (!deck.timeline || !("beat" in command.to)) throw new Refusal("invalid_value", "A timeline seek needs an edit list and a beat.", { deck: deck.id });
      const target = deck.timeline.fromTimeline(snap ? Math.round(command.to.beat) : command.to.beat);
      const land = () => {
        deck.region = target.region;
        deck.position = this.frameOfBeat(deck, target.sourceBeat);
        deck.epoch += 1;
      };
      if (snap) this.quantized(deck, land);
      else land();
    } else {
      const frame = this.toFrame(deck, command.to);
      const target = snap ? this.frameOfBeat(deck, deck.grid!.nearest(frame / this.sampleRate)) : frame;
      const land = () => {
        const from = deck.position;
        this.jumpTo(deck, target);
        this.moveShadow(deck, deck.shadow, deck.position - from);
      };
      if (snap) this.quantized(deck, land);
      else land();
    }
    this.emitDeckState(deck.id);
  }

  /** A seek or beat jump moves the slip shadow by the same amount. */
  private moveShadow(deck: MockDeck, shadow: number | null, by: number): void {
    if (shadow !== null) deck.shadow = clamp(shadow + by, 0, deck.duration);
  }

  private tempo(command: Extract<EngineCommand, { cmd: "deck.tempo" }>): void {
    const deck = this.requireReady(command.deck);
    let ratio: number;
    if ("bpm" in command) {
      within(command.bpm, 20, 400, "Tempo", deck.id);
      if (!deck.grid) throw new Refusal("invalid_value", "This deck has no beat grid; set its tempo as a ratio.", { deck: deck.id });
      ratio = command.bpm / deck.grid.bpm;
    } else ratio = command.ratio;
    within(ratio, 0.5, 2, "The tempo ratio", deck.id);
    const from = this.ratioOf(deck);
    deck.sync = "off";
    deck.syncTo = null;
    if (command.ramp) {
      if ("beats" in command.ramp && !deck.grid) throw new Refusal("invalid_value", "A ramp in beats needs a beat grid.", { deck: deck.id });
      const length = "frames" in command.ramp ? command.ramp.frames : Math.max(1, Math.round((command.ramp.beats * 60 * this.sampleRate) / (deck.grid!.bpm * ratio)));
      deck.glide = { from, to: ratio, start: this.sim, length, curve: command.ramp.curve ?? "linear" };
    } else deck.glide = null;
    deck.ratio = ratio;
    this.setControl(`deck.${deck.id}.tempo`, ratio);
    this.setControl(`deck.${deck.id}.sync`, "off");
    this.setControl(`deck.${deck.id}.sync.locked`, false);
    this.emitDeckState(deck.id);
  }

  private sync(id: DeckId, mode: "off" | "tempo" | "phase", to: "master" | DeckId | undefined): void {
    const deck = this.requireReady(id);
    if (mode !== "off") {
      if (!deck.grid) throw new Refusal("invalid_value", "Sync needs a beat grid; this deck has none.", { deck: id });
      let target: number;
      let phase: number | null = null;
      if (to === "master") {
        target = this.clock.bpm;
        if (mode === "phase") phase = this.clock.beat;
      } else {
        const leader = typeof to === "number" ? this.deck(to) : this.leaderOf({ ...deck, syncTo: null });
        if (!leader || leader.id === id || !leader.loaded) throw new Refusal("invalid_value", "There is no other loaded deck to follow.", { deck: id });
        if (!leader.grid) throw new Refusal("invalid_value", "A gridless deck cannot lead sync.", { deck: id });
        if (leader.sync !== "off" && (leader.syncTo === id || (leader.syncTo === null && this.leaderOf(leader)?.id === id))) throw new Refusal("invalid_value", "Two decks cannot follow each other.", { deck: id });
        target = leader.grid.bpm * this.ratioOf(leader);
        if (mode === "phase") phase = this.beatNow(leader);
      }
      const ratio = target / deck.grid.bpm;
      if (ratio < 0.5 || ratio > 2) throw new Refusal("invalid_value", "Sync would need a tempo outside 50–200 %.", { deck: id });
      deck.ratio = ratio;
      deck.glide = null;
      deck.syncTo = to ?? null;
      if (phase !== null) {
        const own = this.beatNow(deck)!;
        const shift = mod(phase - own + 0.5, 1) - 0.5;
        this.jumpTo(deck, this.frameOfBeat(deck, Math.max(0, own + shift)));
      }
    } else deck.syncTo = null;
    deck.sync = mode;
    this.setControl(`deck.${id}.tempo`, deck.ratio);
    this.setControl(`deck.${id}.sync`, mode);
    this.setControl(`deck.${id}.sync.locked`, this.syncLocked(deck));
    this.emitDeckState(id);
  }

  private beatgrid(command: Extract<EngineCommand, { cmd: `deck.beatgrid.${string}` }>): void {
    const deck = this.requireReady(command.deck);
    const where = { deck: deck.id };
    if (deck.timeline && command.cmd !== "deck.beatgrid.shift") throw new Refusal("invalid_value", "Only a shift edits the grid while an edit list is set.", where);
    const seconds = deck.duration / this.sampleRate;
    const here = deck.position / this.sampleRate;
    const uniform = (bpm: number, anchor: number): { grid: MockGrid; renumbered: boolean } => {
      if (!deck.grid) return { grid: MockGrid.uniform(bpm, anchor, 0, 4, seconds).grid, renumbered: true };
      const index = deck.grid.nearest(anchor);
      const made = MockGrid.uniform(bpm, deck.grid.timeOf(index), deck.grid.barBeat(index), deck.grid.beatsPerBar, seconds);
      return { grid: made.grid, renumbered: made.anchorIndex !== index || Math.abs(made.grid.beats[0]! - deck.grid.beats[0]!) > 1e-6 };
    };
    let next: { grid: MockGrid | null; renumbered: boolean } | null = null;
    switch (command.cmd) {
      case "deck.beatgrid.shift": {
        if (!deck.grid) throw new Refusal("invalid_value", "This deck has no beat grid to shift.", where);
        within(command.ms, -1000, 1000, "A shift", deck.id);
        const shifted = deck.grid.shift(command.ms);
        if (!shifted) throw new Refusal("invalid_value", "That shift would move the first beat before the start of the track.", where);
        next = { grid: shifted, renumbered: false };
        break;
      }
      case "deck.beatgrid.set_bpm":
        within(command.bpm, 20, 400, "Grid tempo", deck.id);
        next = uniform(command.bpm, here);
        break;
      case "deck.beatgrid.tap": {
        const bpm = deck.taps.tap(this.sim, this.sampleRate);
        if (bpm !== null) next = uniform(bpm, here);
        break;
      }
      case "deck.beatgrid.set_downbeat": {
        if (!deck.grid) throw new Refusal("invalid_value", "This deck has no beat grid.", where);
        const at = command.position ? this.toFrame(deck, command.position) : deck.position;
        next = { grid: deck.grid.withDownbeat(deck.grid.nearest(at / this.sampleRate)), renumbered: false };
        break;
      }
      case "deck.beatgrid.scale":
        if (!deck.grid) throw new Refusal("invalid_value", "This deck has no beat grid.", where);
        next = { grid: deck.grid.scale(command.factor), renumbered: true };
        break;
      case "deck.beatgrid.reset":
        if (!deck.grid && !deck.loadGrid) throw new Refusal("invalid_value", "This deck has no beat grid to reset.", where);
        next = { grid: deck.loadGrid, renumbered: deck.grid !== deck.loadGrid };
        break;
    }
    if (!next) return;
    deck.grid = next.grid;
    if (!deck.grid) {
      Object.assign(deck, { sync: "off", syncTo: null, quantize: false, loop: null, roll: null });
      deck.saved.clear();
    }
    const reason = command.cmd.slice("deck.beatgrid.".length) as "shift" | "set_bpm" | "set_downbeat" | "tap" | "scale" | "reset";
    this.emit({ event: "deck.beatgrid.changed", deck: deck.id, reason, ...(next.renumbered ? { renumbered: true } : {}), beat_grid: deck.grid?.wire() ?? null });
    this.pickMaster();
    this.emitCues(deck);
    this.emitDeckState(deck.id);
  }

  private editList(id: DeckId, regions: Extract<EngineCommand, { cmd: "deck.edit.set" }>["regions"]): void {
    const deck = this.requireGrid(id, "An edit list");
    if (regions === null) deck.timeline = null;
    else {
      if (!MockTimeline.valid(regions, deck.grid)) throw new Refusal("invalid_value", "Every region must start on a downbeat and be whole bars inside the grid.", { deck: id });
      const timeline = new MockTimeline(regions);
      const region = timeline.regionOf(this.beatNow(deck)!);
      deck.timeline = timeline;
      if (region === null) {
        deck.region = 0;
        deck.position = this.frameOfBeat(deck, timeline.region(0).source_beat);
      } else deck.region = region;
      if (deck.loop) this.setLoop(deck, null);
    }
    deck.jump = null;
    deck.epoch += 1;
    this.emitDeckState(id);
  }

  private roll(id: DeckId, beats: number, on: boolean): void {
    const deck = this.requireGrid(id, "A loop roll");
    if (on) {
      within(beats, 0.0625, 8, "A roll", id);
      const start = Math.max(0, Math.floor(this.beatNow(deck)! / beats + 1e-9) * beats);
      if (deck.roll === null) deck.roll = { before: deck.loop };
      deck.loop = this.makeLoop(deck, this.frameOfBeat(deck, start), beats, true);
      this.setLoop(deck, deck.loop);
    } else if (deck.roll !== null) {
      const { before } = deck.roll;
      deck.roll = null;
      this.setLoop(deck, before ? { ...before, active: false } : null);
    }
    this.emitDeckState(id);
  }

  private setHotcue(deck: MockDeck, index: number, frame: number): void {
    deck.hotcues.set(index, frame);
    this.setControl(`deck.${deck.id}.hotcue.${index}.active`, true);
    this.emitCues(deck);
  }

  private hotcue(deck: MockDeck, index: number, action: "press" | "release"): void {
    const at = deck.hotcues.get(index);
    if (action === "press") {
      if (at === undefined) this.setHotcue(deck, index, deck.position);
      else if (deck.playing) {
        if (deck.slip) {
          deck.heldCue = true;
          this.updateSlip(deck);
        }
        if (deck.quantize && deck.grid) this.quantized(deck, () => this.jumpTo(deck, at));
        else this.jumpTo(deck, at);
      } else {
        deck.preview = at;
        deck.playing = true;
        deck.playSince = this.sim;
        this.jumpTo(deck, at);
      }
    } else if (deck.preview !== null) {
      const back = deck.preview;
      deck.preview = null;
      this.pause(deck);
      this.jumpTo(deck, back);
    } else if (deck.heldCue) {
      deck.heldCue = false;
      this.updateSlip(deck);
    }
    this.pickMaster();
    this.emitDeckState(deck.id);
  }

  private masterSlot(slot: MasterFxSlot): MockFxSlot {
    return this.masterFx[slot - 1]!;
  }

  private fxUnit(slot: MockFxSlot, prefix: string, unit: string | null, deck?: DeckId): void {
    const found = fxUnit(unit);
    if (unit !== null && !found) throw new Refusal("invalid_value", `There is no effect "${unit}".`, deck === undefined ? {} : { deck });
    slot.unit = unit;
    slot.params = slotDefaults(found);
    slot.params.forEach((value, at) => this.setControl(`${prefix}.param.${at + 1}`, value));
  }

  private fxSet(slot: MockFxSlot, prefix: string, command: { cmd: string; on?: boolean; mix?: number; param?: number; value?: number }, deck?: DeckId): void {
    if (command.on !== undefined) {
      slot.on = command.on;
      this.setControl(`${prefix}.on`, command.on);
    } else if (command.mix !== undefined) {
      within(command.mix, 0, 1, "Effect mix", deck);
      slot.mix = command.mix;
      this.setControl(`${prefix}.mix`, command.mix);
    } else if (command.param !== undefined && command.value !== undefined) {
      within(command.param, 1, 8, "Parameter", deck);
      within(command.value, 0, 1, "A parameter value", deck);
      slot.params[command.param - 1] = command.value;
      this.setControl(`${prefix}.param.${command.param}`, command.value);
    }
  }

  /** Echo-out: at the deck's next beat it pauses and the slot's tail rings on through the channel until it fades below −90 dBFS. */
  private release(id: DeckId, slot: FxSlot): void {
    const deck = this.requireReady(id);
    const fx = deck.fx[slot - 1]!;
    if (!fx.on || !fxUnit(fx.unit)?.release) throw new Refusal("invalid_value", "Echo-out needs a slot that is on with an echo, delay or reverb.", { deck: id });
    deck.tail = { slot, level: Math.max(deck.level, 0.3), perSecond: 10 ** (-3 / releaseSeconds(fx)) };
    if (!deck.playing) return;
    const beat = this.beatNow(deck);
    deck.releaseAt = beat === null ? this.sim + 1 : this.sim + Math.max(1, wholeFrames(this.framesForBeats(deck, Math.ceil(beat + 1e-9) - beat)));
  }

  private clockTempo(bpm: number | undefined, beatsPerBar: number | undefined, ramp: Extract<EngineCommand, { cmd: "clock.set_tempo" }>["ramp"]): void {
    if (this.clock.source === "deck") throw new Refusal("invalid_value", "The clock follows the master deck; set that deck's tempo or switch the clock to internal.");
    if (bpm === undefined && beatsPerBar === undefined) throw new Refusal("invalid_value", "Give a tempo or beats per bar.");
    if (beatsPerBar !== undefined) {
      within(beatsPerBar, 1, 12, "Beats per bar");
      this.clock.pendingBeatsPerBar = beatsPerBar === this.clock.beatsPerBar ? null : beatsPerBar;
    }
    if (bpm !== undefined) {
      within(bpm, 20, 400, "Clock tempo");
      if (ramp) {
        const length = "frames" in ramp ? ramp.frames : Math.max(1, Math.round((ramp.beats * 60 * this.sampleRate) / bpm));
        this.clock.glide = { from: this.clock.bpm, to: bpm, start: this.sim, length, curve: ramp.curve ?? "linear" };
      } else {
        this.clock.bpm = bpm;
        this.clock.glide = null;
      }
      this.setControl("clock.bpm", bpm);
    }
    this.emitClock();
  }

  private clockSource(command: Extract<EngineCommand, { cmd: "clock.source" }>): void {
    if (command.source === "deck" && command.deck !== undefined) {
      const deck = this.requireLoaded(command.deck);
      if (!deck.grid) throw new Refusal("invalid_value", "A gridless deck cannot be the master deck.", { deck: deck.id });
      this.clock.master = deck.id;
      this.clock.pinned = true;
    } else this.clock.pinned = false;
    this.clock.source = command.source;
    this.setControl("clock.source", command.source);
    const before = this.clock.master;
    this.pickMaster();
    if (before === this.clock.master && this.clock.master !== null) this.emitDeckState(this.clock.master);
    this.setControl("clock.master_deck", this.clock.master ?? 0);
    for (const deck of this.decks.values()) this.setControl(`deck.${deck.id}.master`, this.clock.master === deck.id);
    this.emitClock();
  }

  /** Copies the deck's last bars (or one loop pass) into a pad (docs/engine-protocol.md, Clip capture). */
  private capture(command: Extract<EngineCommand, { cmd: "clip.capture" }>, seq: number): void {
    const deck = this.requireLoaded(command.deck);
    const where = { deck: deck.id, row: command.row, column: command.column };
    if (!deck.grid) throw new Refusal("invalid_value", "Capture needs a beat grid; this deck has none.", where);
    this.pads.requireIdle(command.row, command.column);
    if (deck.mix && command.stems) throw new Refusal("stems_not_ready", "This deck plays the mix; capture all of it.", where);
    const grid = deck.grid;
    const beat = this.beatNow(deck)!;
    let spans: { source_beat: number; beats: number }[];
    const loop = deck.loop;
    if (loop?.active && deck.position >= loop.start && deck.position < loop.end) {
      const start = this.beatOfFrame(deck, loop.start)!;
      const length = this.beatOfFrame(deck, loop.end)! - start;
      if (Math.abs(start - Math.round(start)) > 1e-3 || Math.abs(length - Math.round(length)) > 1e-3) throw new Refusal("invalid_value", "Capture takes loops of whole beats that start on a beat.", where);
      spans = [{ source_beat: Math.round(start), beats: Math.round(length) }];
    } else {
      const bar = grid.beatsPerBar;
      const beats = command.bars * bar;
      if (deck.timeline) {
        const end = Math.floor(deck.timeline.toTimeline(deck.region, beat) / bar + 1e-9) * bar;
        if (end - beats < 0) throw new Refusal("invalid_value", `There are fewer than ${command.bars} bars before the playhead.`, where);
        spans = deck.timeline.spans(end - beats, beats);
      } else {
        const end = Math.floor((beat - grid.downbeat) / bar + 1e-9) * bar + grid.downbeat;
        if (end - beats < 0) throw new Refusal("invalid_value", `There are fewer than ${command.bars} bars before the playhead.`, where);
        spans = [{ source_beat: end - beats, beats }];
      }
    }
    const beats = spans.reduce((sum, span) => sum + span.beats, 0);
    const seconds = spans.reduce((sum, span) => sum + grid.timeOf(span.source_beat + span.beats) - grid.timeOf(span.source_beat), 0);
    const clip = { path: command.path, bpm: clamp((beats * 60) / seconds, 20, 400), beats };
    this.pads.checkClip(command.row, command.column, clip);
    const stems = deck.mix ? [] : [...(command.stems ?? STEM_NAMES)];
    this.later(this.loadMs, () => {
      this.emit({
        event: "clip.captured", seq, client: "ui", deck: deck.id, row: command.row, column: command.column, stems, clip, source_regions: spans,
        frames: Math.max(1, Math.round(seconds * this.sampleRate)),
      });
      this.pads.place(command.row, command.column, clip, command.mode ?? "loop", true);
      if (command.launch) this.pads.launch(command.row, command.column, "press");
    });
  }

  /** The typed command a control write stands for (docs/engine-protocol.md, Addressable controls). */
  private controlCommand(path: string, value: ControlValue): EngineCommand {
    const number = Number(value);
    const on = value === true;
    const deckPath = /^deck\.([1-4])\.(.+)$/.exec(path);
    if (deckPath) {
      const deck = Number(deckPath[1]) as DeckId;
      const rest = deckPath[2]!;
      const parts = rest.split(".");
      const simple: Record<string, () => EngineCommand> = {
        play: () => ({ cmd: on ? "deck.play" : "deck.pause", deck }),
        cue: () => ({ cmd: "deck.cue", deck, action: on ? "press" : "release" }),
        "cue.set": () => ({ cmd: "deck.cue", deck, action: "set" }),
        "seek.beats": () => ({ cmd: "deck.seek", deck, to: { beat: number }, relative: true }),
        jog: () => ({ cmd: "deck.jog", deck, delta: number }),
        "jog.search": () => ({ cmd: "deck.jog", deck, delta: number, mode: "search" }),
        "jog.touch": () => ({ cmd: "deck.scratch", deck, on }),
        tempo: () => ({ cmd: "deck.tempo", deck, ratio: number }),
        keylock: () => ({ cmd: "deck.keylock", deck, on }),
        pitch: () => ({ cmd: "deck.pitch", deck, semitones: number }),
        sync: () => ({ cmd: "deck.sync", deck, mode: value as "off" | "tempo" | "phase" }),
        "beatgrid.shift": () => ({ cmd: "deck.beatgrid.shift", deck, ms: number }),
        "beatgrid.tap": () => ({ cmd: "deck.beatgrid.tap", deck }),
        "beatgrid.set_downbeat": () => ({ cmd: "deck.beatgrid.set_downbeat", deck }),
        "loop.active": () => ({ cmd: "deck.loop.active", deck, on }),
        "loop.beats": () => (number === 0 ? { cmd: "deck.loop.clear", deck } : { cmd: "deck.loop.set", deck, beats: number }),
        "loop.halve": () => ({ cmd: "deck.loop.resize", deck, factor: 0.5 }),
        "loop.double": () => ({ cmd: "deck.loop.resize", deck, factor: 2 }),
        "loop.move": () => ({ cmd: "deck.loop.move", deck, beats: number }),
        "loop.roll": () => ({ cmd: "deck.loop.roll", deck, beats: number === 0 ? 0.0625 : number, on: number !== 0 }),
        filter: () => ({ cmd: "deck.filter", deck, value: number }),
        gain: () => ({ cmd: "mixer.deck.gain", deck, gain: number }),
        fader: () => ({ cmd: "mixer.deck.fader", deck, value: number }),
        xfade: () => ({ cmd: "mixer.deck.xfade", deck, side: value as "left" | "center" | "right" }),
        pfl: () => ({ cmd: "mixer.cue.route", deck, on }),
        beatjump: () => ({ cmd: "deck.seek", deck, to: { beat: number }, relative: true, quantize: true }),
        quantize: () => ({ cmd: "deck.quantize", deck, on }),
        slip: () => ({ cmd: "deck.slip", deck, on }),
        reverse: () => ({ cmd: "deck.reverse", deck, on }),
        censor: () => ({ cmd: "deck.censor", deck, on }),
        trim: () => ({ cmd: "deck.trim", deck, gain_db: number }),
      };
      const make = simple[rest];
      if (make) return make();
      const [head, a, b, c] = parts;
      const index = Number(a);
      if (head === "hotcue" && index >= 1 && index <= 16) {
        if (b === "trigger") return { cmd: "deck.hotcue.trigger", deck, index, action: on ? "press" : "release" };
        if (b === "set") return { cmd: "deck.hotcue.set", deck, index };
        if (b === "clear") return { cmd: "deck.hotcue.clear", deck, index };
      }
      if (head === "stem" && STEM_NAMES.includes(a as StemName)) {
        const stem = a as StemName;
        if (b === "gain") return { cmd: "deck.stem.gain", deck, stem, gain: number };
        if (b === "kill") return { cmd: "deck.stem.kill", deck, stem, on };
        if (b === "solo") return { cmd: "deck.stem.solo", deck, stem, on };
      }
      if (head === "fx" && index >= 1 && index <= 4) {
        const slot = index as FxSlot;
        if (b === "on") return { cmd: "deck.fx.on", deck, slot, on };
        if (b === "mix") return { cmd: "deck.fx.mix", deck, slot, mix: number };
        if (b === "release") return { cmd: "deck.fx.release", deck, slot };
        if (b === "param" && c !== undefined) return { cmd: "deck.fx.param", deck, slot, param: Number(c), value: number };
      }
      if (head === "eq" && (a === "low" || a === "mid" || a === "high")) return b === "kill" ? { cmd: "deck.eq.kill", deck, band: a, on } : { cmd: "deck.eq", deck, band: a, gain: number };
      if (head === "loop" && a === "saved" && c === "recall") return { cmd: "deck.loop.recall", deck, index: Number(b) };
    }
    const pad = /^(clip|row|column)\.([1-8])(?:\.([1-8]))?\.(\w+)$/.exec(path);
    if (pad) {
      const [, kind, first, second, what] = pad;
      const one = Number(first) as PadIndex;
      if (kind === "clip" && second && what === "launch") return { cmd: "clip.launch", row: one, column: Number(second) as PadIndex, action: on ? "press" : "release" };
      if (kind === "column" && what === "launch") return { cmd: "column.launch", column: one };
      if (kind === "row" && what === "stop") return { cmd: "clip.stop", row: one };
      if (kind === "row" && what === "gain") return { cmd: "row.gain", row: one, gain: number };
      if (kind === "row" && what === "filter") return { cmd: "row.filter", row: one, value: number };
      if (kind === "row" && (what === "mute" || what === "cue")) return { cmd: what === "mute" ? "row.mute" : "row.cue", row: one, on };
    }
    const master = /^fx\.master\.([12])\.(on|mix|param)(?:\.([1-8]))?$/.exec(path);
    if (master) {
      const slot = Number(master[1]) as MasterFxSlot;
      if (master[2] === "on") return { cmd: "fx.master.on", slot, on };
      if (master[2] === "mix") return { cmd: "fx.master.mix", slot, mix: number };
      if (master[3]) return { cmd: "fx.master.param", slot, param: Number(master[3]), value: number };
    }
    const global: Record<string, () => EngineCommand> = {
      "mixer.crossfader": () => ({ cmd: "mixer.crossfader", value: number }),
      "mixer.crossfader.curve": () => ({ cmd: "mixer.crossfader.curve", curve: value as "smooth" | "sharp" | "constant_power" | "cut" }),
      "mixer.master.gain": () => ({ cmd: "mixer.master.gain", gain: number }),
      "mixer.cue.gain": () => ({ cmd: "mixer.cue.gain", gain: number }),
      "mixer.cue.mix": () => ({ cmd: "mixer.cue.mix", value: number }),
      "clock.bpm": () => ({ cmd: "clock.set_tempo", bpm: number }),
      "clock.tap": () => ({ cmd: "clock.tap" }),
      "clock.nudge": () => ({ cmd: "clock.nudge", beats: number }),
      "clock.source": () => (value === "internal" ? { cmd: "clock.source", source: "internal" } : { cmd: "clock.source", source: "deck" }),
      "grid.quantize": () => ({ cmd: "grid.quantize", value: value as Quantize }),
      "grid.stop": () => ({ cmd: "clip.stop", all: true }),
      "record.active": () => (on ? { cmd: "record.start" } : { cmd: "record.stop" }),
    };
    const make = global[path];
    if (make) return make();
    if (this.controls.has(path) || /^(deck\.[1-4]\.(bpm|position|beat\.phase|level|stem\.\w+\.level)|mixer\.(master|cue)\.level|clock\.(beat|bar)\.phase|row\.[1-8]\.level)$/.test(path)) {
      throw new Refusal("control_read_only", `${path} is read-only.`);
    }
    throw new Refusal("unknown_control", `There is no control ${path}.`);
  }

  // ── Events ──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────

  private broadcast(message: EngineMessage): void {
    for (const listener of [...this.listeners]) listener(message);
  }

  private emit(event: EventBody): void {
    this.broadcast({ kind: "event", event: { v: 1, frame: this.sim, ...event } as EngineEvent });
  }

  private setControl(path: string, value: ControlValue): void {
    if (this.controls.get(path) === value) return;
    this.controls.set(path, value);
    for (const sub of this.subscriptions.values()) {
      if (sub.paths.some((pattern) => matches(pattern, path))) this.emit({ event: "control.changed", subscription: sub.id, snapshot: false, changes: [{ path, value }] });
    }
  }

  private emitClock(): void {
    this.setControl("clock.bpm", Math.round(this.clock.bpm * 100) / 100);
    this.emit(this.clock.wire());
  }

  private emitCues(deck: MockDeck): void {
    const mark = (frame: number) => ({ beat: deck.grid ? Math.max(0, this.beatOfFrame(deck, frame)!) : null, ms: Math.max(0, (frame / this.sampleRate) * 1000) });
    this.emit({
      event: "deck.cues.changed", deck: deck.id, cue_point: mark(deck.cue),
      hot_cues: [...deck.hotcues].sort(([a], [b]) => a - b).map(([index, frame]) => ({ index, ...mark(frame) })),
      saved_loops: deck.grid ? [...deck.saved].sort(([a], [b]) => a - b).map(([index, loop]) => {
        const start = mark(loop.start);
        return { index, start_beat: start.beat ?? 0, start_ms: start.ms, beats: loop.beats };
      }) : [],
    });
  }

  private emitDeckState(id: DeckId): void {
    const deck = this.deck(id);
    const grid = deck.grid;
    const raw = this.beatNow(deck);
    const beat = raw === null ? null : Math.max(0, raw);
    const bar = beat === null || !grid ? null : Math.max(0, Math.floor((beat - grid.downbeat) / grid.beatsPerBar));
    const ratio = this.ratioOf(deck);
    const loop = deck.loop && grid ? {
      active: deck.loop.active, start_beat: Math.max(0, this.beatOfFrame(deck, deck.loop.start)!), end_beat: Math.max(0, this.beatOfFrame(deck, deck.loop.end)!),
    } : null;
    this.setControl(`deck.${id}.sync.locked`, this.syncLocked(deck));
    this.emit({
      event: "deck.state", deck: id, epoch: deck.epoch, loaded: deck.loaded, playing: deck.playing, position_frame: Math.max(0, Math.floor(deck.position)),
      beat, bar, step: beat === null || !grid ? null : clamp(Math.floor(4 * grid.barBeat(beat)), 0, 47), bpm: grid ? clamp(grid.bpm * ratio, 20, 400) : null,
      tempo_ratio: clamp(ratio, 0.5, 2), pitch_semitones: deck.pitch, keylock: deck.keylock, sync: deck.sync, sync_locked: this.syncLocked(deck), loop,
      master: this.clock.master === id, quantize: deck.quantize, reverse: deck.reverse, trim_db: deck.trim,
      slip: { on: deck.slip, shadow_beat: deck.shadow === null || !grid ? null : Math.max(0, this.beatOfFrame(deck, deck.shadow)!) },
      edit: deck.timeline && beat !== null ? { region: deck.region, timeline_beat: Math.max(0, deck.timeline.toTimeline(deck.region, beat)), timeline_beats: deck.timeline.beats } : null,
    });
  }

  private emitRecord(state: "recording" | "stopped"): void {
    if (!this.recording) return;
    const frames = this.sim - this.recording.since;
    this.emit({ event: "record.progress", state, path: this.recording.path, frames, bytes: frames * 6 });
  }

  private number(path: string): number {
    return Number(this.controls.get(path));
  }

  /** Crossfader gain of a side, from the curve. */
  private crossfade(side: "left" | "right"): number {
    const x = this.number("mixer.crossfader");
    const away = side === "left" ? (x + 1) / 2 : (1 - x) / 2;
    switch (this.controls.get("mixer.crossfader.curve")) {
      case "cut": return away < 0.98 ? 1 : 0;
      case "sharp": return clamp((1 - away) * 4, 0, 1);
      case "smooth": return 1 - away;
      default: return Math.cos((away * Math.PI) / 2);
    }
  }

  /** The beat that drives a deck's fictional song: its grid beat, or two per second on a gridless deck. */
  private songBeat(deck: MockDeck): number {
    return Math.max(0, this.beatNow(deck) ?? (deck.position / this.sampleRate) * 2);
  }

  private peaks(deck: MockDeck): Record<StemName, Peak> {
    const id = deck.id;
    const beat = this.songBeat(deck);
    const levels = mockStemLevels(beat);
    if (deck.mix) {
      const sum = (levels.voice + levels.drums + levels.bass + levels.rest) * 0.6;
      levels.voice = 0;
      levels.drums = 0;
      levels.bass = 0;
      levels.rest = sum;
    }
    const solo = STEM_NAMES.some((stem) => this.controls.get(`deck.${id}.stem.${stem}.solo`) === true);
    const band = (name: string) => (this.controls.get(`deck.${id}.eq.${name}.kill`) === true ? 0 : this.number(`deck.${id}.eq.${name}`));
    const eq: Record<StemName, number> = { voice: band("mid"), drums: (band("low") + band("high")) / 2, bass: band("low"), rest: (band("mid") + band("high")) / 2 };
    const filter = 1 - Math.abs(this.number(`deck.${id}.filter`)) * 0.7;
    const out = {} as Record<StemName, Peak>;
    for (const stem of STEM_NAMES) {
      const killed = this.controls.get(`deck.${id}.stem.${stem}.kill`) === true || (solo && this.controls.get(`deck.${id}.stem.${stem}.solo`) !== true);
      const level = killed ? 0 : levels[stem] * this.number(`deck.${id}.stem.${stem}.gain`) * eq[stem] * filter;
      out[stem] = [level, level * 0.96];
    }
    return out;
  }

  private emitMeter(): void {
    let master = 0;
    let cue = 0;
    const seconds = this.sim / this.sampleRate;
    const silent: Peak = [0, 0];
    const decks = [...this.decks.values()].filter((deck) => deck.loaded && (deck.playing || deck.tail)).map((deck) => {
      const id = deck.id;
      let stems: Record<StemName, Peak>;
      let level: number;
      if (deck.playing) {
        stems = this.peaks(deck);
        const beat = this.songBeat(deck);
        const fx = deck.fx.reduce((gain, slot) => gain * fxLevel(slot, beat, seconds), 1);
        level = STEM_NAMES.reduce((sum, stem) => sum + stems[stem][0], 0) * 0.55 * this.number(`deck.${id}.gain`) * 10 ** (deck.trim / 20) * fx;
      } else {
        stems = { voice: silent, drums: silent, bass: silent, rest: silent };
        level = deck.tail!.level * this.number(`deck.${id}.gain`) * 10 ** (deck.trim / 20);
      }
      level = Math.min(1.4, level);
      deck.level = level;
      const side = this.controls.get(`deck.${id}.xfade`);
      const fade = side === "left" ? this.crossfade("left") : side === "right" ? this.crossfade("right") : 1;
      master += level * this.number(`deck.${id}.fader`) * fade;
      if (this.controls.get(`deck.${id}.pfl`) === true) cue += level;
      return { deck: id, peak: [level, level * 0.97] as Peak, stems };
    });
    const rows = this.pads.rowPeaks();
    for (const { row, peak } of rows) {
      master += peak[0];
      if (this.pads.rows[row - 1]!.cue) cue += peak[0];
    }
    master *= this.masterFx.reduce((gain, slot) => gain * fxLevel(slot, this.clock.beat, seconds), 1) * this.number("mixer.master.gain") * 0.8;
    master = Math.min(1.4, master);
    cue = cue * this.number("mixer.cue.gain") * (1 - this.number("mixer.cue.mix")) + master * this.number("mixer.cue.mix");
    this.emit({ event: "meter", master: [master, master * 0.97], cue: [cue, cue], decks, rows });
  }

  private startTicker(): void {
    this.stopTicker();
    this.ticker = setInterval(() => {
      this.pump();
      this.ticks += 1;
      for (const deck of this.decks.values()) if (deck.loaded && deck.ready && (deck.playing || this.ticks % 6 === 0)) this.emitDeckState(deck.id);
      if (this.ticks % 2 === 0) {
        this.emitClock();
        this.emitMeter();
      }
      if (this.recording && this.ticks % STATE_HZ === 0) this.emitRecord("recording");
    }, 1000 / STATE_HZ);
  }

  private stopTicker(): void {
    if (this.ticker !== undefined) clearInterval(this.ticker);
    this.ticker = undefined;
  }
}
