import { EngineCommandError, STEM_NAMES, type BeatGrid, type ControlValue, type DeckId, type EngineBridge, type EngineCommand, type EngineErrorCode, type EngineEvent, type EngineMessage, type Peak, type Position, type StemCacheRef, type StemName } from "./engine";
import { mockStemLevels } from "./mockWaveform";

export interface MockEngineOptions {
  readonly sampleRate?: number;
  readonly deckCount?: 2 | 3 | 4;
  readonly connectMs?: number;
  readonly loadMs?: number;
  readonly primeMs?: number;
  readonly now?: () => number;
}

interface Loop {
  start: number;
  end: number;
  active: boolean;
}

interface MockDeck {
  loaded: boolean;
  ready: boolean;
  playing: boolean;
  /** Track frames at the engine rate. */
  position: number;
  stamp: number;
  epoch: number;
  durationFrames: number;
  baseBpm: number;
  beatsPerBar: number;
  firstBeat: number;
  cue: number;
  ratio: number;
  pitch: number;
  keylock: boolean;
  sync: "off" | "tempo" | "phase";
  loop: Loop | null;
  /** Where the deck would be without the loop roll, while one is held. */
  roll: number | null;
  /** The position to return to when a held cue or hot cue preview is released. */
  preview: number | null;
  hotcues: Map<number, number>;
}

interface Subscription {
  readonly id: string;
  readonly paths: readonly string[];
  readonly rateHz: number;
}

const OUTPUT = { device_id: "mock-out", name: "Mock output (no audio)", channel_pair: 0 } as const;
const STATE_HZ = 60;
const METER_EVERY = 2;
const PREVIEW_TOLERANCE = 64;

const matches = (pattern: string, path: string) => {
  const a = pattern.split(".");
  const b = path.split(".");
  return a.length === b.length && a.every((part, at) => part === "*" || part === b[at]);
};

const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

/**
 * An in-memory engine that speaks the same events and commands as docs/engine-protocol.md so the UI can be built and tested before
 * the Rust engine is wired. It plays no audio. Its events are checked against schemas/engine-event.schema.json in the tests.
 */
export class MockEngine implements EngineBridge {
  readonly label = "Mock engine (no audio)";
  private readonly listeners = new Set<(message: EngineMessage) => void>();
  private readonly timers = new Set<ReturnType<typeof setTimeout>>();
  private readonly subscriptions = new Map<string, Subscription>();
  private readonly decks = new Map<DeckId, MockDeck>();
  private readonly controls = new Map<string, ControlValue>();
  private ticker: ReturnType<typeof setInterval> | undefined;
  private ticks = 0;
  private seq = 0;
  private connected = false;
  private started = false;
  private deviceLost = false;
  private failNext = false;
  private recording: { path: string; since: number } | null = null;
  private recordings = 0;
  private readonly started0: number;
  private readonly sampleRate: number;
  private readonly deckCount: number;
  private readonly connectMs: number;
  private readonly loadMs: number;
  private readonly primeMs: number;
  private readonly now: () => number;

  constructor(options: MockEngineOptions = {}) {
    this.sampleRate = options.sampleRate ?? 48000;
    this.deckCount = options.deckCount ?? 2;
    this.connectMs = options.connectMs ?? 400;
    this.loadMs = options.loadMs ?? 500;
    this.primeMs = options.primeMs ?? 150;
    this.now = options.now ?? (() => Date.now());
    this.started0 = this.now();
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
    this.seq += 1;
    const deck = "deck" in command ? command.deck : undefined;
    if (deck !== undefined && deck > this.deckCount) return this.fail("no_such_deck", `This engine has ${this.deckCount} decks.`, deck);
    return this.apply(command);
  }

  /** Test and demo controls: what a real engine does on its own. */
  loseOutputDevice(): void {
    if (!this.connected || this.deviceLost) return;
    this.deviceLost = true;
    for (const deck of this.decks.values()) deck.playing = false;
    this.emit({ event: "device.lost", role: "master", device_id: OUTPUT.device_id, fallback_device_id: null });
  }

  restoreOutputDevice(): void {
    if (!this.connected || !this.deviceLost) return;
    this.deviceLost = false;
    this.emit({ event: "device.changed", role: "master", device_id: OUTPUT.device_id, reason: "restored" });
    this.emitOutputState();
  }

  disconnect(reason = "The mock engine was disconnected."): void {
    if (!this.connected) return;
    this.connected = false;
    this.clearTimers();
    this.subscriptions.clear();
    this.stopTicker();
    this.broadcast({ kind: "connection", state: "disconnected", reason });
  }

  reconnect(): void {
    if (this.connected) return;
    this.resetState();
    this.later(this.connectMs, () => this.connect());
  }

  failNextLoad(): void {
    this.failNext = true;
  }

  dispose(): void {
    this.clearTimers();
    this.stopTicker();
    this.listeners.clear();
  }

  private resetState(): void {
    this.decks.clear();
    this.controls.clear();
    this.deviceLost = false;
    this.recording = null;
    for (let id = 1; id <= this.deckCount; id += 1) {
      this.decks.set(id as DeckId, {
        loaded: false, ready: false, playing: false, position: 0, stamp: this.now(), epoch: 0, durationFrames: 1, baseBpm: 120, beatsPerBar: 4, firstBeat: 0, cue: 0,
        ratio: 1, pitch: 0, keylock: true, sync: "off", loop: null, roll: null, preview: null, hotcues: new Map(),
      });
      const set = (path: string, value: ControlValue) => this.controls.set(`deck.${id}.${path}`, value);
      set("gain", 1);
      set("fader", 1);
      set("filter", 0);
      set("pfl", false);
      set("xfade", "center");
      set("tempo", 1);
      set("pitch", 0);
      set("keylock", true);
      set("sync", "off");
      set("loop.beats", 0);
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
    }
    this.controls.set("mixer.crossfader", 0);
    this.controls.set("mixer.crossfader.curve", "constant_power");
    this.controls.set("mixer.master.gain", 1);
    this.controls.set("mixer.cue.gain", 1);
    this.controls.set("mixer.cue.mix", 0.5);
    this.controls.set("record.active", false);
  }

  private connect(): void {
    this.connected = true;
    this.broadcast({ kind: "connection", state: "connected" });
    this.emit({ event: "hello", engine_version: "mock-0", protocol: { major: 1, minor: 1 }, sample_rate: this.sampleRate });
    this.emitOutputState();
  }

  private emitOutputState(): void {
    this.emit({
      event: "output.state", host: "wasapi", mode: "shared", master: OUTPUT, cue: null, sample_rate: this.sampleRate, requested_frames: 256,
      granted_frames: 256, reported_latency_ms: 10.7, measured_round_trip_ms: null, render_ahead_frames: 4096, load_lead_ms: null,
    });
  }

  private later(ms: number, run: () => void): void {
    const timer = setTimeout(() => { this.timers.delete(timer); run(); }, ms);
    this.timers.add(timer);
  }

  private clearTimers(): void {
    for (const timer of this.timers) clearTimeout(timer);
    this.timers.clear();
  }

  private frame(): number {
    return Math.floor(((this.now() - this.started0) * this.sampleRate) / 1000);
  }

  private broadcast(message: EngineMessage): void {
    for (const listener of [...this.listeners]) listener(message);
  }

  private emit(event: DistributiveOmit<EngineEvent, "v" | "frame">): void {
    this.broadcast({ kind: "event", event: { v: 1, frame: this.frame(), ...event } as EngineEvent });
  }

  private fail(code: EngineErrorCode, message: string, deck?: DeckId): never {
    this.emit({ event: "error", seq: this.seq, client: "ui", code, message, ...(deck === undefined ? {} : { deck }) });
    throw new EngineCommandError(code, message, deck);
  }

  private deck(id: DeckId): MockDeck {
    return this.decks.get(id)!;
  }

  private beatOf(deck: MockDeck, frame: number): number {
    return (frame / this.sampleRate - deck.firstBeat) * (deck.baseBpm / 60);
  }

  private frameOf(deck: MockDeck, beat: number): number {
    return (deck.firstBeat + (beat * 60) / deck.baseBpm) * this.sampleRate;
  }

  /** A position as track frames, or as a frame offset when `relative`. */
  private toFrame(deck: MockDeck, position: Position, relative = false): number {
    if ("frame" in position) return position.frame;
    if ("ms" in position) return (position.ms / 1000) * this.sampleRate;
    return this.frameOf(deck, position.beat) - (relative ? this.frameOf(deck, 0) : 0);
  }

  /** The deck this one follows when synced: the lowest-numbered other deck that is playing, else the lowest other loaded one. */
  private leader(id: DeckId): MockDeck | null {
    const others = [...this.decks].filter(([other, deck]) => other !== id && deck.loaded);
    return (others.find(([, deck]) => deck.playing) ?? others[0])?.[1] ?? null;
  }

  private effectiveRatio(id: DeckId): number {
    const deck = this.deck(id);
    if (deck.sync === "off") return deck.ratio;
    const leader = this.leader(id);
    return leader && leader.sync === "off" ? clamp((leader.baseBpm * leader.ratio) / deck.baseBpm, 0.5, 2) : deck.ratio;
  }

  private advance(id: DeckId): MockDeck {
    const deck = this.deck(id);
    const at = this.now();
    if (deck.playing) {
      const moved = ((at - deck.stamp) * this.sampleRate * this.effectiveRatio(id)) / 1000;
      deck.position += moved;
      if (deck.roll !== null) deck.roll += moved;
      if (deck.loop?.active) {
        const start = this.frameOf(deck, deck.loop.start);
        const end = this.frameOf(deck, deck.loop.end);
        if (deck.position >= end && end > start) deck.position = start + ((deck.position - start) % (end - start));
      }
      if (deck.position >= deck.durationFrames) {
        deck.position = deck.durationFrames;
        deck.playing = false;
      }
    }
    deck.stamp = at;
    return deck;
  }

  private setControl(path: string, value: ControlValue): void {
    if (this.controls.get(path) === value) return;
    this.controls.set(path, value);
    for (const sub of this.subscriptions.values()) {
      if (sub.paths.some((pattern) => matches(pattern, path))) this.emit({ event: "control.changed", subscription: sub.id, snapshot: false, changes: [{ path, value }] });
    }
  }

  private requireReady(id: DeckId): MockDeck {
    const deck = this.deck(id);
    if (!deck.loaded) return this.fail("deck_empty", "No track is loaded on this deck.", id);
    if (!deck.ready) return this.fail("deck_not_ready", "The deck is still loading.", id);
    return this.advance(id);
  }

  private jump(deck: MockDeck, frame: number): void {
    deck.position = clamp(frame, 0, deck.durationFrames);
    deck.epoch += 1;
  }

  private setLoop(id: DeckId, loop: Loop | null): void {
    const deck = this.deck(id);
    deck.loop = loop;
    this.setControl(`deck.${id}.loop.beats`, loop ? loop.end - loop.start : 0);
  }

  private apply(command: EngineCommand): number {
    switch (command.cmd) {
      case "hello":
        break;
      case "state.subscribe": {
        this.subscriptions.set(command.id, { id: command.id, paths: command.paths, rateHz: command.rate_hz });
        const changes = [...this.controls].filter(([path]) => command.paths.some((pattern) => matches(pattern, path))).map(([path, value]) => ({ path, value }));
        if (changes.length > 0) this.emit({ event: "control.changed", subscription: command.id, snapshot: true, changes });
        this.restartTicker();
        break;
      }
      case "state.unsubscribe":
        if (!this.subscriptions.delete(command.id)) return this.fail("unknown_subscription", `No subscription "${command.id}".`);
        this.restartTicker();
        break;
      case "deck.load":
        this.load(command.deck, command.stems, command.beat_grid);
        break;
      case "deck.eject": {
        const deck = this.deck(command.deck);
        Object.assign(deck, { loaded: false, ready: false, playing: false, position: 0, epoch: deck.epoch + 1, roll: null, preview: null });
        this.clearHotcues(command.deck);
        this.setLoop(command.deck, null);
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.play": {
        const deck = this.requireReady(command.deck);
        if (this.deviceLost) return this.fail("device_not_found", "There is no output device.", command.deck);
        deck.preview = null;
        deck.playing = deck.position < deck.durationFrames;
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.pause": {
        const deck = this.requireReady(command.deck);
        deck.playing = false;
        deck.preview = null;
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.cue": {
        const deck = this.requireReady(command.deck);
        if (command.action === "set") deck.cue = deck.position;
        else if (command.action === "press") {
          if (deck.playing) {
            deck.playing = false;
            this.jump(deck, deck.cue);
          } else if (Math.abs(deck.position - deck.cue) <= PREVIEW_TOLERANCE) {
            deck.preview = deck.cue;
            deck.playing = true;
          } else {
            deck.cue = Math.round(deck.position);
          }
        } else if (deck.preview !== null) {
          deck.playing = false;
          this.jump(deck, deck.preview);
          deck.preview = null;
        }
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.seek": {
        const deck = this.requireReady(command.deck);
        const to = this.toFrame(deck, command.to, command.relative === true);
        this.jump(deck, command.relative ? deck.position + to : to);
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.tempo": {
        const deck = this.requireReady(command.deck);
        deck.ratio = command.ratio;
        deck.sync = "off";
        this.setControl(`deck.${command.deck}.tempo`, command.ratio);
        this.setControl(`deck.${command.deck}.sync`, "off");
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.sync": {
        const deck = this.requireReady(command.deck);
        if (command.mode !== "off") {
          const leader = this.leader(command.deck);
          if (!leader) return this.fail("invalid_value", "There is no other loaded deck to follow.", command.deck);
          deck.ratio = this.effectiveRatio(command.deck);
          if (command.mode === "phase") {
            const lead = this.beatOf(leader, leader.position);
            const own = this.beatOf(deck, deck.position);
            const shift = (lead - Math.floor(lead)) - (own - Math.floor(own));
            this.jump(deck, this.frameOf(deck, own + shift));
          }
        }
        deck.sync = command.mode;
        this.setControl(`deck.${command.deck}.sync`, command.mode);
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.keylock":
        this.requireReady(command.deck).keylock = command.on;
        this.setControl(`deck.${command.deck}.keylock`, command.on);
        this.emitDeckState(command.deck);
        break;
      case "deck.pitch":
        this.requireReady(command.deck).pitch = command.semitones;
        this.setControl(`deck.${command.deck}.pitch`, command.semitones);
        this.emitDeckState(command.deck);
        break;
      case "deck.loop.set": {
        const deck = this.requireReady(command.deck);
        const start = Math.floor(this.beatOf(deck, deck.position));
        this.setLoop(command.deck, { start, end: start + command.beats, active: command.enable ?? true });
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.loop.active": {
        const deck = this.requireReady(command.deck);
        if (!deck.loop) return this.fail("invalid_value", "There is no loop to turn on.", command.deck);
        deck.loop.active = command.on;
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.loop.resize": {
        const deck = this.requireReady(command.deck);
        if (!deck.loop) return this.fail("invalid_value", "There is no loop to resize.", command.deck);
        const beats = clamp((deck.loop.end - deck.loop.start) * command.factor, 0.0625, 64);
        this.setLoop(command.deck, { ...deck.loop, end: deck.loop.start + beats });
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.loop.move": {
        const deck = this.requireReady(command.deck);
        if (!deck.loop) return this.fail("invalid_value", "There is no loop to move.", command.deck);
        this.setLoop(command.deck, { ...deck.loop, start: deck.loop.start + command.beats, end: deck.loop.end + command.beats });
        if (deck.loop?.active) this.jump(deck, deck.position + this.frameOf(deck, command.beats) - this.frameOf(deck, 0));
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.loop.roll": {
        const deck = this.requireReady(command.deck);
        if (command.on) {
          const start = Math.floor(this.beatOf(deck, deck.position) / command.beats) * command.beats;
          deck.roll = deck.position;
          this.setLoop(command.deck, { start, end: start + command.beats, active: true });
        } else if (deck.roll !== null) {
          this.setLoop(command.deck, null);
          this.jump(deck, deck.roll);
          deck.roll = null;
        }
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.loop.clear":
        this.requireReady(command.deck);
        this.setLoop(command.deck, null);
        this.emitDeckState(command.deck);
        break;
      case "deck.hotcue.set": {
        const deck = this.requireReady(command.deck);
        deck.hotcues.set(command.index, command.position ? this.toFrame(deck, command.position) : deck.position);
        this.setControl(`deck.${command.deck}.hotcue.${command.index}.active`, true);
        break;
      }
      case "deck.hotcue.trigger": {
        const deck = this.requireReady(command.deck);
        const at = deck.hotcues.get(command.index);
        if (command.action === "press") {
          if (at === undefined) {
            deck.hotcues.set(command.index, deck.position);
            this.setControl(`deck.${command.deck}.hotcue.${command.index}.active`, true);
          } else {
            if (!deck.playing) {
              deck.preview = at;
              deck.playing = true;
            }
            this.jump(deck, at);
          }
        } else if (deck.preview !== null) {
          deck.playing = false;
          this.jump(deck, deck.preview);
          deck.preview = null;
        }
        this.emitDeckState(command.deck);
        break;
      }
      case "deck.hotcue.clear":
        this.requireReady(command.deck).hotcues.delete(command.index);
        this.setControl(`deck.${command.deck}.hotcue.${command.index}.active`, false);
        break;
      case "deck.stem.gain":
        this.setControl(`deck.${command.deck}.stem.${command.stem}.gain`, command.gain);
        break;
      case "deck.stem.kill":
        this.setControl(`deck.${command.deck}.stem.${command.stem}.kill`, command.on);
        break;
      case "deck.stem.solo":
        this.setControl(`deck.${command.deck}.stem.${command.stem}.solo`, command.on);
        break;
      case "deck.eq":
        this.setControl(`deck.${command.deck}.eq.${command.band}`, command.gain);
        break;
      case "deck.eq.kill":
        this.setControl(`deck.${command.deck}.eq.${command.band}.kill`, command.on);
        break;
      case "deck.filter":
        this.setControl(`deck.${command.deck}.filter`, command.value);
        break;
      case "mixer.deck.gain":
        this.setControl(`deck.${command.deck}.gain`, command.gain);
        break;
      case "mixer.deck.fader":
        this.setControl(`deck.${command.deck}.fader`, command.value);
        break;
      case "mixer.deck.xfade":
        this.setControl(`deck.${command.deck}.xfade`, command.side);
        break;
      case "mixer.cue.route":
        this.setControl(`deck.${command.deck}.pfl`, command.on);
        break;
      case "mixer.cue.mix":
        this.setControl("mixer.cue.mix", command.value);
        break;
      case "mixer.cue.gain":
        this.setControl("mixer.cue.gain", command.gain);
        break;
      case "mixer.crossfader":
        this.setControl("mixer.crossfader", command.value);
        break;
      case "mixer.crossfader.curve":
        this.setControl("mixer.crossfader.curve", command.curve);
        break;
      case "mixer.master.gain":
        this.setControl("mixer.master.gain", command.gain);
        break;
      case "record.configure":
        break;
      case "record.start": {
        if (this.recording) return this.fail("record_failed", "A recording is already running.");
        this.recordings += 1;
        this.recording = { path: command.path ?? `mint-studio-mock-${this.recordings}.wav`, since: this.now() };
        this.setControl("record.active", true);
        this.emitRecord("recording");
        break;
      }
      case "record.stop": {
        if (!this.recording) break;
        this.emitRecord("stopped");
        this.recording = null;
        this.setControl("record.active", false);
        break;
      }
      case "capabilities.query":
        this.emit({
          event: "capabilities",
          devices: [{ device_id: OUTPUT.device_id, name: OUTPUT.name, host: "wasapi", modes: ["shared"], min_frames: 128, default_frames: 256, supported_rates: [this.sampleRate], exclusive_formats: [], channels: 2, is_default: true }],
        });
        break;
      default:
        return this.fail("unsupported_command", `The mock engine does not implement ${command.cmd}.`);
    }
    const applied = this.frame();
    this.emit({ event: "ack", seq: this.seq, client: "ui", applied_frame: applied });
    return applied;
  }

  private clearHotcues(id: DeckId): void {
    this.deck(id).hotcues.clear();
    for (let index = 1; index <= 16; index += 1) this.setControl(`deck.${id}.hotcue.${index}.active`, false);
  }

  private load(id: DeckId, stems: StemCacheRef, grid: BeatGrid): void {
    if (this.failNext) {
      this.failNext = false;
      this.fail("io_error", "The file could not be decoded.", id);
    }
    const deck = this.deck(id);
    Object.assign(deck, { loaded: false, ready: false, playing: false, position: 0, cue: 0, ratio: 1, sync: "off", roll: null, preview: null });
    this.clearHotcues(id);
    this.setLoop(id, null);
    this.setControl(`deck.${id}.tempo`, 1);
    this.setControl(`deck.${id}.sync`, "off");
    const epoch = deck.epoch + 1;
    deck.epoch = epoch;
    const seq = this.seq;
    this.later(this.loadMs, () => {
      Object.assign(deck, {
        loaded: true,
        durationFrames: Math.ceil(((grid.beats.at(-1) ?? 0) + 60 / grid.bpm) * this.sampleRate),
        baseBpm: grid.bpm,
        beatsPerBar: grid.beats_per_bar ?? 4,
        firstBeat: grid.beats[0] ?? 0,
      });
      this.emit({
        event: "deck.loaded", seq, deck: id, track_hash: stems.track_hash, model_id: stems.model_id, duration_frames: deck.durationFrames,
        sample_rate: this.sampleRate, bpm: grid.bpm, beats_per_bar: deck.beatsPerBar, epoch, load_ms: this.loadMs,
      });
      this.later(this.primeMs, () => {
        deck.ready = true;
        deck.stamp = this.now();
        this.emit({ event: "deck.ready", seq, deck: id, epoch, start_frame: 0, ahead_frames: 4096, prime_ms: this.primeMs });
        this.emitDeckState(id);
      });
    });
  }

  private emitDeckState(id: DeckId): void {
    const deck = this.advance(id);
    const beat = Math.max(0, this.beatOf(deck, deck.position));
    const bar = Math.floor(beat / deck.beatsPerBar);
    const ratio = this.effectiveRatio(id);
    this.emit({
      event: "deck.state", deck: id, epoch: deck.epoch, loaded: deck.loaded, playing: deck.playing, position_frame: Math.floor(deck.position),
      beat, bar, step: Math.floor(4 * (beat - bar * deck.beatsPerBar)), bpm: deck.baseBpm * ratio, tempo_ratio: ratio,
      pitch_semitones: deck.pitch, keylock: deck.keylock, sync: deck.sync, sync_locked: deck.sync !== "off" && this.leader(id) !== null,
      loop: deck.loop ? { active: deck.loop.active, start_beat: deck.loop.start, end_beat: deck.loop.end } : null,
    });
  }

  private emitRecord(state: "recording" | "stopped"): void {
    if (!this.recording) return;
    const frames = Math.floor(((this.now() - this.recording.since) * this.sampleRate) / 1000);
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

  private peaks(id: DeckId, deck: MockDeck): Record<StemName, Peak> {
    const beat = this.beatOf(deck, deck.position);
    const levels = mockStemLevels(Math.max(0, beat));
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
    const decks = [...this.decks].filter(([, deck]) => deck.loaded && deck.playing).map(([id, deck]) => {
      const stems = this.peaks(id, deck);
      const level = Math.min(1.2, STEM_NAMES.reduce((sum, stem) => sum + stems[stem][0], 0) * 0.55 * this.number(`deck.${id}.gain`));
      const side = this.controls.get(`deck.${id}.xfade`);
      const fade = side === "left" ? this.crossfade("left") : side === "right" ? this.crossfade("right") : 1;
      master += level * this.number(`deck.${id}.fader`) * fade;
      if (this.controls.get(`deck.${id}.pfl`) === true) cue += level;
      return { deck: id, peak: [level, level * 0.97] as Peak, stems };
    });
    master *= this.number("mixer.master.gain") * 0.8;
    cue = cue * this.number("mixer.cue.gain") * (1 - this.number("mixer.cue.mix")) + master * this.number("mixer.cue.mix");
    this.emit({ event: "meter", master: [master, master * 0.97], cue: [cue, cue], decks });
  }

  private restartTicker(): void {
    this.stopTicker();
    if (this.subscriptions.size === 0) return;
    this.ticker = setInterval(() => {
      this.ticks += 1;
      for (const [id, deck] of this.decks) if (deck.loaded && deck.ready && (deck.playing || this.ticks % 6 === 0)) this.emitDeckState(id);
      if (this.ticks % METER_EVERY === 0) this.emitMeter();
      if (this.recording && this.ticks % STATE_HZ === 0) this.emitRecord("recording");
    }, 1000 / STATE_HZ);
  }

  private stopTicker(): void {
    if (this.ticker !== undefined) clearInterval(this.ticker);
    this.ticker = undefined;
  }
}

type DistributiveOmit<T, K extends PropertyKey> = T extends unknown ? Omit<T, K> : never;
