import { ALL_DECKS, type ControlValue, type DeckId, type EngineCommand, type StemName } from "../bridge/engine";
import type { Track } from "../bridge/host";
import { FX_SLOTS, MASTER_FX_SLOTS, type FxState } from "../state/fx";
import { Store } from "../state/store";
import type { Studio, StudioState } from "../state/studio";

/** What a deck held when the engine went away: enough to load it again, paused where it was. */
export interface DeckSnapshot {
  readonly deck: DeckId;
  readonly pluginId: string;
  readonly track: Track;
  readonly positionFrame: number;
  readonly tempoRatio: number;
  readonly pitchSemitones: number;
  readonly keylock: boolean;
  readonly sync: "off" | "tempo" | "phase";
  /** The loop, with the length asked for (the `loop.beats` control), which the loop's own beats can fall short of when clamped. */
  readonly loop: { readonly active: boolean; readonly startBeat: number; readonly beats: number } | null;
}

/** How long a restore waits for one deck to finish loading before it reports the deck as not restored. */
export const RESTORE_WAIT_MS = 60_000;

const snapshotOf = (state: StudioState): readonly DeckSnapshot[] =>
  ALL_DECKS.flatMap((deck): DeckSnapshot[] => {
    const slot = state.decks[deck];
    if (slot.stage === "empty" || slot.stage === "failed" || !slot.track || !slot.pluginId) return [];
    const { transport } = slot;
    const asked = state.controls[`deck.${deck}.loop.beats`];
    const loop = transport.loop && {
      active: transport.loop.active, startBeat: transport.loop.startBeat,
      beats: typeof asked === "number" && asked > 0 ? asked : transport.loop.endBeat - transport.loop.startBeat,
    };
    return [{
      deck, pluginId: slot.pluginId, track: slot.track, positionFrame: transport.positionFrame, tempoRatio: transport.tempoRatio,
      pitchSemitones: transport.pitchSemitones, keylock: transport.keylock, sync: transport.sync, loop,
    }];
  });

/**
 * The mixer's settings a new engine process starts without: channel faders, EQ, filter, gain and trim, crossfader assign and cue, stem
 * gain, kill and solo, the crossfader and its curve, master and cue levels, pad row levels and the grid's quantize. Absolute values only
 * (DESIGN.md, Engine reconnect); transport, loops, tempo and sync come back with each deck, effects with `effectsOf`.
 */
const MIXER_CONTROL = /^(deck\.[1-4]\.(stem\.\w+\.(gain|kill|solo)|eq\.\w+(\.kill)?|filter|gain|fader|xfade|pfl|quantize|trim)|mixer\.(crossfader(\.curve)?|master\.gain|cue\.(gain|mix))|row\.[1-8]\.(gain|mute|filter|cue)|grid\.quantize)$/;

const mixerOf = (controls: StudioState["controls"]): readonly (readonly [string, ControlValue])[] =>
  Object.entries(controls).filter(([path]) => MIXER_CONTROL.test(path));

/** An effect slot's wet share and parameters; its on switch is left out, so a restored effect comes back dry. */
const FX_SETTING = /^(deck\.[1-4]\.fx\.[1-4]|fx\.master\.[12])\.(mix|param\.\d+)$/;

/**
 * The effect units in their slots, then their mix and parameters, each switched off: a new engine starts every slot empty, and an
 * effect that was on is not made audible by itself (DESIGN.md, Engine reconnect).
 */
function effectsOf(fx: FxState, controls: StudioState["controls"]): readonly EngineCommand[] {
  const units: EngineCommand[] = [
    ...ALL_DECKS.flatMap((deck) => FX_SLOTS.flatMap((slot): EngineCommand[] => {
      const held = fx.decks[deck][slot];
      return held.unit === null ? [] : [{ cmd: "deck.fx.unit", deck, slot, unit: held.unit, ...(held.stems ? { stems: held.stems as readonly StemName[] } : {}) }];
    })),
    ...MASTER_FX_SLOTS.flatMap((slot): EngineCommand[] => (fx.master[slot].unit === null ? [] : [{ cmd: "fx.master.unit", slot, unit: fx.master[slot].unit }])),
  ];
  if (units.length === 0) return [];
  const filled = (path: string) => units.some((unit) => path.startsWith(unit.cmd === "fx.master.unit" ? `fx.master.${unit.slot}.` : unit.cmd === "deck.fx.unit" ? `deck.${unit.deck}.fx.${unit.slot}.` : "-"));
  const settings = Object.entries(controls).filter(([path]) => FX_SETTING.test(path) && filled(path)).map(([path, value]): EngineCommand => ({ cmd: "control.set", path, value }));
  return [...units, ...settings];
}

/**
 * Keeps what the decks and the mixer held while the engine was connected. When a dropped connection comes back (a new engine process
 * starts empty), it puts them back by itself: each deck loaded again, paused where it was with its tempo, key, sync and loop, every
 * mixer setting sent again, and the effect units back in their slots, switched off (DESIGN.md, Engine reconnect). Playback never resumes by itself: the DJ starts the music. While the engine is
 * away the hint bar says what will come back, and the DJ can decline it.
 */
export class DeckRestore {
  /** Decks to put back once the engine is here; empty when there is nothing to restore. */
  readonly pending = new Store<readonly DeckSnapshot[]>([]);
  /** The decks being put back now. */
  readonly restoring = new Store<readonly DeckId[]>([]);
  private last: readonly DeckSnapshot[] = [];
  private lastMixer: readonly (readonly [string, ControlValue])[] = [];
  private mixer: readonly (readonly [string, ControlValue])[] = [];
  private lastEffects: readonly EngineCommand[] = [];
  private effects: readonly EngineCommand[] = [];
  /** The connection dropped with something to put back, and the DJ has not declined it. */
  private away = false;

  constructor(private readonly studio: Studio, private readonly onDone: (failed: readonly DeckId[], restored: readonly DeckId[]) => void = () => undefined) {}

  /** Follows the studio state; returns the cleanup. */
  watch(): () => void {
    let connection = this.studio.state.get().connection;
    const onChange = () => {
      const state = this.studio.state.get();
      if (state.connection === "connected") {
        if (this.away) {
          // The new engine said hello: its decks and controls are known, so what it lacks can be sent.
          if (state.helloReceived) {
            this.away = false;
            void this.restore().then(({ failed, restored }) => this.onDone(failed, restored));
          }
        } else if (this.restoring.get().length === 0) {
          this.last = snapshotOf(state);
          this.lastMixer = mixerOf(state.controls);
          this.lastEffects = effectsOf(state.fx, state.controls);
        }
      } else if (state.connection === "disconnected" && connection === "connected" && (this.last.length > 0 || this.lastMixer.length > 0 || this.lastEffects.length > 0)) {
        this.away = true;
        this.pending.set(this.last);
        this.mixer = this.lastMixer;
        this.effects = this.lastEffects;
      }
      connection = state.connection;
    };
    onChange();
    return this.studio.state.subscribe(onChange);
  }

  /** The DJ declines: nothing is put back when the engine returns. */
  dismiss(): void {
    this.away = false;
    this.pending.set([]);
    this.mixer = [];
    this.effects = [];
  }

  /** Sends the mixer settings and the effects (dry) again, then loads every pending deck and puts it back where it was, paused. */
  private async restore(): Promise<{ readonly failed: readonly DeckId[]; readonly restored: readonly DeckId[] }> {
    const decks = this.pending.get();
    const mixer = this.mixer;
    const effects = this.effects;
    this.pending.set([]);
    this.mixer = [];
    this.effects = [];
    this.restoring.set(decks.map((one) => one.deck));
    const failed: DeckId[] = [];
    try {
      await Promise.all(mixer.map(([path, value]) => this.studio.command({ cmd: "control.set", path, value })));
      // A unit goes into its slot before its parameters are set.
      for (const command of effects) await this.studio.command(command);
      await Promise.all(decks.map(async (one) => {
        if (!(await this.restoreDeck(one))) failed.push(one.deck);
      }));
    } finally {
      this.restoring.set([]);
    }
    return { failed: failed.sort((a, b) => a - b), restored: decks.map((one) => one.deck).filter((deck) => !failed.includes(deck)) };
  }

  private async restoreDeck(one: DeckSnapshot): Promise<boolean> {
    await this.studio.loadTrack(one.deck, one.pluginId, one.track);
    if (!(await this.ready(one.deck))) return false;
    const { deck } = one;
    const commands: EngineCommand[] = [
      { cmd: "deck.seek", deck, to: { frame: one.positionFrame } },
      ...(one.tempoRatio !== 1 ? [{ cmd: "deck.tempo", deck, ratio: one.tempoRatio } as const] : []),
      ...(one.keylock ? [{ cmd: "deck.keylock", deck, on: true } as const] : []),
      ...(one.pitchSemitones !== 0 ? [{ cmd: "deck.pitch", deck, semitones: one.pitchSemitones } as const] : []),
      ...(one.loop ? [{ cmd: "deck.loop.set", deck, beats: one.loop.beats, start: { beat: one.loop.startBeat }, enable: one.loop.active } as const] : []),
      ...(one.sync !== "off" ? [{ cmd: "deck.sync", deck, mode: one.sync } as const] : []),
    ];
    let ok = true;
    for (const command of commands) ok = (await this.studio.command(command)) && ok;
    return ok;
  }

  /** Resolves true once the deck is loaded, false when its load fails or takes too long. */
  private ready(deck: DeckId): Promise<boolean> {
    return new Promise((resolve) => {
      const check = () => {
        const stage = this.studio.state.get().decks[deck].stage;
        if (stage === "ready" || stage === "failed" || stage === "empty") finish(stage === "ready");
      };
      const timer = setTimeout(() => finish(false), RESTORE_WAIT_MS);
      const stop = this.studio.state.subscribe(check);
      function finish(ok: boolean) {
        clearTimeout(timer);
        stop();
        resolve(ok);
      }
      check();
    });
  }
}
