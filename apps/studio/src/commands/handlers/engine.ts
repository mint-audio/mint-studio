import type { CrossfaderCurve, DeckId, EngineCommand, LaunchMode, PadIndex, Position, Quantize, Ramp, StemName, SyncMode } from "../../bridge/engine";
import { PAD_INDICES } from "../../bridge/engine";
import { primaryLocation, type Uid } from "../../bridge/library";
import { newUid } from "../../bridge/uid";
import { DECK_LETTER } from "../../components/format";
import { padKey } from "../../state/pads";
import { CommandFailure, type CommandContext, type Handler } from "../types";

type Action = "press" | "release";
type Deck = { readonly deck: DeckId };
type Pad = { readonly row: PadIndex; readonly column: PadIndex };

const send = (context: CommandContext, command: EngineCommand) => context.studio.run(command);
const deckOf = (context: CommandContext, deck: DeckId) => context.studio.state.get().decks[deck];
const control = (context: CommandContext, path: string) => context.studio.state.get().controls[path];
const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

/** Registry params named as the engine command's own fields: the command is the params with its `cmd`. */
const direct = <P extends object>(cmd: EngineCommand["cmd"]): Handler => (params: P, context: CommandContext) =>
  send(context, { cmd, ...params } as EngineCommand);

async function loadLibraryTrack(context: CommandContext, deck: DeckId, uid: Uid, edit: Uid | null | undefined): Promise<unknown> {
  const { tracks } = await context.library.tracksGet([uid]);
  const track = tracks[0];
  if (!track) throw new CommandFailure("library", "not_found", `No track ${uid} in the library.`);
  const location = primaryLocation(track);
  await context.studio.loadTrack(deck, location.plugin_id, {
    id: location.track_id, title: track.meta.title, artist: track.meta.artist, ...(track.meta.album ? { album: track.meta.album } : {}),
    ...(track.meta.duration_ms ? { durationSec: track.meta.duration_ms / 1000 } : {}),
  });
  if (edit) await applyEdit(context, deck, edit);
  return { deck, track: uid };
}

/** Plays a stored edit list on a deck (or the original with null) and names it on the deck once the engine took it. */
async function applyEdit(context: CommandContext, deck: DeckId, edit: Uid | null): Promise<void> {
  if (edit === null) {
    await send(context, { cmd: "deck.edit.set", deck, regions: null });
    return;
  }
  const track = deckOf(context, deck).trackUid;
  if (!track) throw new CommandFailure("engine", "deck_empty", `Deck ${DECK_LETTER[deck]} has no library track loaded.`);
  const list = (await context.library.editsList(track)).edit_lists.find((one) => one.uid === edit);
  if (!list) throw new CommandFailure("library", "not_found", "That edit list is not one of this track's.");
  await send(context, { cmd: "deck.edit.set", deck, regions: list.regions });
  context.studio.nameEdit(deck, { uid: list.uid, name: list.name, regions: list.regions });
}

/** Deck, mixer, clock, pad grid and effects commands: each one engine command, some with the UI's state filled in. */
export const ENGINE_HANDLERS: Readonly<Record<string, Handler>> = {
  "deck.load": (p: Deck & { readonly track: Uid; readonly edit?: Uid | null }, c: CommandContext) => loadLibraryTrack(c, p.deck, p.track, p.edit),
  "deck.load_selected": async (p: Partial<Deck>, c: CommandContext) => {
    const { selection, focusDeck } = c.view.get();
    const state = c.studio.state.get();
    const deck = p.deck ?? focusDeck ?? ([1, 2, 3, 4] as const).find((one) => !state.decks[one].transport.playing) ?? null;
    if (deck === null) throw new CommandFailure("app", "no_free_deck", "Every deck is playing: choose the deck to load.");
    const first = selection.tracks[0];
    if (first) return loadLibraryTrack(c, deck, first, undefined);
    if (selection.source) {
      await c.studio.loadTrack(deck, selection.source.pluginId, selection.source.track);
      return { deck };
    }
    throw new CommandFailure("app", "no_selection", "Select a track first.");
  },
  "deck.eject": (p: Deck, c: CommandContext) => c.studio.eject(p.deck),
  "deck.play": direct("deck.play"),
  "deck.pause": direct("deck.pause"),
  "deck.play_pause": (p: Deck, c: CommandContext) => send(c, { cmd: deckOf(c, p.deck).transport.playing ? "deck.pause" : "deck.play", deck: p.deck }),
  "deck.cue": direct("deck.cue"),
  "deck.cue.set": (p: Deck & { readonly position?: Position }, c: CommandContext) =>
    send(c, p.position ? { cmd: "deck.cue.set", deck: p.deck, position: p.position } : { cmd: "deck.cue", deck: p.deck, action: "set" }),
  "deck.seek": direct("deck.seek"),
  "deck.beat_jump": (p: Deck & { readonly beats: number }, c: CommandContext) =>
    send(c, { cmd: "deck.seek", deck: p.deck, to: { beat: p.beats }, relative: true, ...(deckOf(c, p.deck).transport.quantize ? { quantize: true } : {}) }),
  "deck.tempo": (p: Deck & { readonly bpm?: number; readonly ratio?: number; readonly ramp?: Ramp }, c: CommandContext) => {
    const ramp = p.ramp ? { ramp: p.ramp } : {};
    if (p.bpm !== undefined) return send(c, { cmd: "deck.tempo", deck: p.deck, bpm: p.bpm, ...ramp });
    return send(c, { cmd: "deck.tempo", deck: p.deck, ratio: p.ratio ?? 1, ...ramp });
  },
  "deck.tempo.reset": (p: Deck, c: CommandContext) => send(c, { cmd: "deck.tempo", deck: p.deck, ratio: 1 }),
  "deck.pitch": direct("deck.pitch"),
  "deck.keylock": direct("deck.keylock"),
  "deck.sync": direct("deck.sync"),
  "deck.sync.toggle": (p: Deck, c: CommandContext) => {
    const mode: SyncMode = deckOf(c, p.deck).transport.sync === "off" ? "phase" : "off";
    return send(c, { cmd: "deck.sync", deck: p.deck, mode, ...(mode === "off" || !c.studio.has("clock") ? {} : { to: "master" as const }) });
  },
  "deck.quantize": direct("deck.quantize"),
  "deck.slip": direct("deck.slip"),
  "deck.reverse": direct("deck.reverse"),
  "deck.censor": direct("deck.censor"),
  "deck.trim": direct("deck.trim"),
  "deck.trim.auto": (p: Deck, c: CommandContext) => {
    const gain = deckOf(c, p.deck).analysis?.loudness.gain_db;
    if (gain === undefined || gain === null) throw new CommandFailure("analysis", "not_analyzed", `The track on deck ${DECK_LETTER[p.deck]} has no loudness measured.`);
    return send(c, { cmd: "deck.trim", deck: p.deck, gain_db: clamp(gain, -24, 24) });
  },
  "deck.bend": (p: Deck & { readonly delta: number }, c: CommandContext) => send(c, { cmd: "deck.jog", deck: p.deck, delta: p.delta, mode: "bend" }),
  "deck.loop.set": (p: Deck & { readonly beats: number; readonly start?: Position }, c: CommandContext) =>
    send(c, { cmd: "deck.loop.set", deck: p.deck, beats: p.beats, enable: true, ...(p.start ? { start: p.start } : {}) }),
  "deck.loop.toggle": (p: Deck & { readonly beats?: number }, c: CommandContext) =>
    send(c, deckOf(c, p.deck).transport.loop?.active ? { cmd: "deck.loop.clear", deck: p.deck } : { cmd: "deck.loop.set", deck: p.deck, beats: p.beats ?? 4, enable: true }),
  "deck.loop.halve": (p: Deck, c: CommandContext) => send(c, { cmd: "deck.loop.resize", deck: p.deck, factor: 0.5 }),
  "deck.loop.double": (p: Deck, c: CommandContext) => send(c, { cmd: "deck.loop.resize", deck: p.deck, factor: 2 }),
  "deck.loop.move": direct("deck.loop.move"),
  "deck.loop.roll": (p: Deck & { readonly beats: number; readonly action: Action }, c: CommandContext) =>
    send(c, { cmd: "deck.loop.roll", deck: p.deck, beats: p.beats, on: p.action === "press" }),
  "deck.loop.clear": direct("deck.loop.clear"),
  "deck.loop.save": (p: Deck & { readonly index: number }, c: CommandContext) => {
    const loop = deckOf(c, p.deck).transport.loop;
    if (!loop) throw new CommandFailure("engine", "invalid_value", `Deck ${DECK_LETTER[p.deck]} has no loop to save.`);
    return send(c, { cmd: "deck.loop.saved.set", deck: p.deck, index: p.index, loop: { start: { beat: loop.startBeat }, beats: loop.endBeat - loop.startBeat } });
  },
  "deck.loop.recall": direct("deck.loop.recall"),
  "deck.hotcue": (p: Deck & { readonly index: number; readonly action: Action }, c: CommandContext) => {
    const lit = control(c, `deck.${p.deck}.hotcue.${p.index}.active`) === true || deckOf(c, p.deck).cues[p.index] !== undefined;
    if (lit) return send(c, { cmd: "deck.hotcue.trigger", deck: p.deck, index: p.index, action: p.action });
    return p.action === "press" ? c.studio.setHotcue(p.deck, p.index) : undefined;
  },
  "deck.hotcue.set": (p: Deck & { readonly index: number; readonly position?: Position }, c: CommandContext) =>
    p.position ? send(c, { cmd: "deck.hotcue.set", deck: p.deck, index: p.index, position: p.position }) : c.studio.setHotcue(p.deck, p.index),
  "deck.hotcue.clear": direct("deck.hotcue.clear"),
  "deck.stem.gain": direct("deck.stem.gain"),
  "deck.stem.kill": direct("deck.stem.kill"),
  "deck.stem.solo": direct("deck.stem.solo"),
  "deck.eq": direct("deck.eq"),
  "deck.eq.kill": direct("deck.eq.kill"),
  "deck.filter": direct("deck.filter"),
  "deck.beatgrid.shift": direct("deck.beatgrid.shift"),
  "deck.beatgrid.set_bpm": direct("deck.beatgrid.set_bpm"),
  "deck.beatgrid.set_downbeat": direct("deck.beatgrid.set_downbeat"),
  "deck.beatgrid.tap": direct("deck.beatgrid.tap"),
  "deck.beatgrid.scale": direct("deck.beatgrid.scale"),
  "deck.beatgrid.reset": direct("deck.beatgrid.reset"),
  "deck.beatgrid.save": (p: Deck, c: CommandContext) => {
    const { trackUid, grid } = deckOf(c, p.deck);
    if (!trackUid || !grid) throw new CommandFailure("engine", "deck_empty", `Deck ${DECK_LETTER[p.deck]} has no library track with a grid.`);
    return c.library.gridSaveDeck({ track: trackUid, beat_grid: { ...grid, beats_per_bar: grid.beats_per_bar ?? 4 } });
  },
  "deck.edit.apply": (p: Deck & { readonly edit: Uid | null }, c: CommandContext) => applyEdit(c, p.deck, p.edit),

  "mixer.crossfader": direct("mixer.crossfader"),
  "mixer.crossfader.nudge": (p: { readonly by: number }, c: CommandContext) =>
    send(c, { cmd: "mixer.crossfader", value: clamp(Math.round((Number(control(c, "mixer.crossfader") ?? 0) + p.by) * 100) / 100, -1, 1) }),
  "mixer.crossfader.center": (_p: object, c: CommandContext) => send(c, { cmd: "mixer.crossfader", value: 0 }),
  "mixer.crossfader.curve": (p: { readonly curve: CrossfaderCurve }, c: CommandContext) => send(c, { cmd: "mixer.crossfader.curve", curve: p.curve }),
  "mixer.deck.gain": direct("mixer.deck.gain"),
  "mixer.deck.fader": direct("mixer.deck.fader"),
  "mixer.deck.xfade": direct("mixer.deck.xfade"),
  "mixer.deck.cue": direct("mixer.cue.route"),
  "mixer.cue.mix": direct("mixer.cue.mix"),
  "mixer.cue.gain": direct("mixer.cue.gain"),
  "mixer.master.gain": direct("mixer.master.gain"),

  "clock.tempo": direct("clock.set_tempo"),
  "clock.tap": direct("clock.tap"),
  "clock.nudge": direct("clock.nudge"),
  "clock.source": direct("clock.source"),
  "clock.master": (p: Deck, c: CommandContext) => send(c, { cmd: "clock.source", source: "deck", deck: p.deck }),

  "grid.quantize": direct("grid.quantize"),
  "grid.stop_all": (p: { readonly quantize?: Quantize }, c: CommandContext) => send(c, { cmd: "clip.stop", all: true, ...(p.quantize ? { quantize: p.quantize } : {}) }),
  "grid.column.launch": direct("column.launch"),
  "grid.row.stop": direct("clip.stop"),
  "grid.row.gain": direct("row.gain"),
  "grid.row.mute": direct("row.mute"),
  "grid.row.filter": direct("row.filter"),
  "grid.row.cue": direct("row.cue"),
  "grid.preset.load": async (p: { readonly preset: Uid }, c: CommandContext) => {
    const [{ presets }, { clips }] = await Promise.all([c.library.padsList(), c.library.clipsList()]);
    const preset = presets.find((one) => one.uid === p.preset);
    if (!preset) throw new CommandFailure("library", "not_found", "No such pad preset.");
    await send(c, { cmd: "grid.quantize", value: preset.quantize });
    const missing: string[] = [];
    for (const pad of preset.pads) {
      const clip = clips.find((one) => one.uid === pad.clip);
      if (!clip) missing.push(`${pad.row}.${pad.column}`);
      else await c.studio.loadClip(pad.row as PadIndex, pad.column as PadIndex, clip, { mode: pad.launch_mode });
    }
    return { loaded: preset.pads.length - missing.length, missing };
  },
  "grid.preset.save": async (p: { readonly name: string; readonly preset?: Uid }, c: CommandContext) => {
    const { pads } = c.studio.state.get();
    const now = new Date().toISOString();
    const existing = p.preset ? (await c.library.padsList()).presets.find((one) => one.uid === p.preset) : undefined;
    const assignments = PAD_INDICES.flatMap((row) => PAD_INDICES.flatMap((column) => {
      const cell = pads[padKey(row, column)];
      return cell.clip && cell.mode ? [{ row, column, clip: cell.clip, launch_mode: cell.mode }] : [];
    }));
    const quantize = c.studio.state.get().controls["grid.quantize"];
    return c.library.padsPut({
      uid: existing?.uid ?? p.preset ?? newUid(), name: p.name, quantize: (typeof quantize === "string" ? quantize : "bar") as Quantize, pads: assignments,
      created_at: existing?.created_at ?? now, updated_at: now,
    });
  },
  "grid.clear": async (_p: object, c: CommandContext) => {
    const { pads } = c.studio.state.get();
    for (const row of PAD_INDICES) for (const column of PAD_INDICES) {
      if (pads[padKey(row, column)].state !== "empty") await c.studio.padCommand({ cmd: "clip.unload", row, column });
    }
  },
  "clip.load": async (p: Pad & { readonly clip: Uid; readonly mode?: LaunchMode }, c: CommandContext) => {
    const clip = (await c.library.clipsList()).clips.find((one) => one.uid === p.clip);
    if (!clip) throw new CommandFailure("library", "not_found", "No such clip.");
    await c.studio.loadClip(p.row, p.column, clip, p.mode ? { mode: p.mode } : {});
  },
  "clip.unload": (p: Pad, c: CommandContext) => c.studio.padCommand({ cmd: "clip.unload", row: p.row, column: p.column }),
  "clip.launch": direct("clip.launch"),
  "clip.mode": async (p: Pad & { readonly mode: LaunchMode }, c: CommandContext) => {
    const cell = c.studio.state.get().pads[padKey(p.row, p.column)];
    if (!cell.clip) throw new CommandFailure("engine", "pad_empty", "That pad holds no library clip.");
    const clip = (await c.library.clipsList()).clips.find((one) => one.uid === cell.clip);
    if (!clip) throw new CommandFailure("library", "not_found", "The pad's clip is no longer in the library.");
    await c.studio.loadClip(p.row, p.column, clip, { mode: p.mode });
  },
  "clip.capture": async (p: Deck & Pad & { readonly bars: 1 | 2 | 4 | 8 | 16; readonly stems?: readonly StemName[]; readonly launch?: boolean; readonly name?: string }, c: CommandContext) => {
    const track = deckOf(c, p.deck).trackUid;
    if (!track) throw new CommandFailure("engine", "deck_empty", `Deck ${DECK_LETTER[p.deck]} has no library track loaded.`);
    const path = await c.library.clipsIncomingPath();
    const captured = await c.studio.captureClip({
      cmd: "clip.capture", deck: p.deck, bars: p.bars, row: p.row, column: p.column, path, ...(p.stems ? { stems: p.stems } : {}), ...(p.launch ? { launch: true } : {}),
    });
    return c.library.clipsAddCaptured({ clip_captured: captured, track, ...(p.name ? { name: p.name } : {}) });
  },

  "fx.catalog": async (_p: object, c: CommandContext) => {
    await send(c, { cmd: "fx.catalog.query" });
    return { units: c.studio.state.get().fx.catalog ?? [] };
  },
  "fx.deck.unit": direct("deck.fx.unit"),
  "fx.deck.on": direct("deck.fx.on"),
  "fx.deck.mix": direct("deck.fx.mix"),
  "fx.deck.param": direct("deck.fx.param"),
  "fx.deck.release": direct("deck.fx.release"),
  "fx.master.unit": direct("fx.master.unit"),
  "fx.master.on": direct("fx.master.on"),
  "fx.master.mix": direct("fx.master.mix"),
  "fx.master.param": direct("fx.master.param"),

  "set.preview": (p: Parameters<CommandContext["suggest"]["preview"]>[0], c: CommandContext) => c.suggest.preview(p),
  "export.record": (p: { readonly on: boolean; readonly path?: string }, c: CommandContext) =>
    send(c, p.on ? { cmd: "record.start", ...(p.path ? { path: p.path } : {}) } : { cmd: "record.stop" }),
  "export.record.toggle": (_p: object, c: CommandContext) => c.studio.toggleRecord(),
  "app.output.devices": async (_p: object, c: CommandContext) => {
    await send(c, { cmd: "capabilities.query" });
    return { devices: c.studio.state.get().devices ?? [] };
  },
  "app.output.configure": (p: object, c: CommandContext) => send(c, { cmd: "output.configure", ...p } as EngineCommand),
  "app.output.calibrate": (_p: object, c: CommandContext) => send(c, { cmd: "output.calibrate", action: "start" }),
};
