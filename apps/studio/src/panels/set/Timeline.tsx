import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent, type WheelEvent } from "react";
import { STEM_NAMES, type StemName } from "../../bridge/engine";
import { Icon } from "../../components/Icon";
import { STEM_LABEL, formatTime } from "../../components/format";
import { useFrame } from "../../components/useFrame";
import { useServices } from "../../services";
import { decksNow } from "./live";
import {
  KIND_LABEL, barSpan, barsText, diagnosticsByItem, envelope, laneOf, packRows, partsOf, playheadOf, secondsAt, snapToBars, tempoAt, type Arrangement, type Diagnostic,
  type Part, type Song,
} from "./model";
import type { SetController, SetState } from "./setStore";

/** Width of the sticky label column, CSS px. */
export const GUTTER = 152;
const STEM_HEIGHT = 14;
const TEMPO_HEIGHT = 28;

export interface SongNames {
  readonly title: string;
  readonly artist: string;
}

type Drag = { readonly song: string; readonly mode: "move" | "start" | "end"; readonly x: number; readonly delta: number };

const x = (beat: number, px: number) => beat * px;

/** ", 2 automix notes: first message" for an item's accessible name; empty without notes. */
const notesText = (notes: readonly Diagnostic[] | undefined): string =>
  notes && notes.length > 0 ? `, ${notes.length} automix ${notes.length === 1 ? "note" : "notes"}: ${notes[0]!.message}` : "";

/** The worst note of an item, marked on its block (an icon and its severity word for screen readers, so colour is not the only sign). */
function NoteFlag({ notes }: { notes: readonly Diagnostic[] | undefined }) {
  const worst = notes?.[0];
  if (!worst) return null;
  return (
    <span className="tl-flag" data-severity={worst.severity} title={notes.map((one) => one.message).join("\n")}>
      <Icon name={worst.severity === "info" ? "help" : "warning"} size={12} />
    </span>
  );
}

/** Bars between ruler labels so they sit at least 56 px apart. */
function labelEvery(barPx: number): number {
  return [1, 2, 4, 8, 16, 32, 64].find((bars) => bars * barPx >= 56) ?? 128;
}

function Ruler({ arrangement, px }: { arrangement: Arrangement; px: number }) {
  const bpb = arrangement.beats_per_bar;
  const bars = Math.ceil(arrangement.total_beats / bpb);
  const barPx = bpb * px;
  const every = labelEvery(barPx);
  const tickEvery = barPx >= 6 ? 1 : 4;
  let ticks = "";
  for (let bar = 0; bar <= bars; bar += tickEvery) {
    const at = x(bar * bpb, px);
    ticks += `M${at} ${bar % every === 0 ? 0 : 12}V20`;
  }
  const labels = [];
  for (let bar = 0; bar <= bars; bar += every) {
    labels.push(
      <text key={bar} x={x(bar * bpb, px) + 4} y={11}>{bar + 1}</text>,
    );
  }
  return (
    <svg className="tl-ruler-svg" width={x(arrangement.total_beats, px)} height={20} aria-hidden="true">
      <path d={ticks} />
      {labels}
    </svg>
  );
}

function TempoLine({ arrangement, px }: { arrangement: Arrangement; px: number }) {
  const { tempo, total_beats: total } = arrangement;
  const corners = new Set<number>([0, total]);
  for (const point of tempo) {
    corners.add(point.beat);
    if (point.ramp_beats) corners.add(point.beat + point.ramp_beats);
  }
  const beats = [...corners].filter((beat) => beat <= total).sort((a, b) => a - b);
  const values = beats.map((beat) => tempoAt(tempo, beat));
  const low = Math.min(...values) - 1;
  const high = Math.max(...values) + 1;
  const y = (bpm: number) => 6 + (TEMPO_HEIGHT - 12) * (1 - (bpm - low) / (high - low));
  const points: string[] = [];
  beats.forEach((beat, at) => {
    const bpm = values[at]!;
    const stepped = tempo.find((point) => point.beat === beat && !point.ramp_beats);
    if (stepped && at > 0) points.push(`${x(beat, px)},${y(tempoAt(tempo, beat - 0.001))}`);
    points.push(`${x(beat, px)},${y(bpm)}`);
  });
  return (
    <svg className="tl-tempo-svg" width={x(total, px)} height={TEMPO_HEIGHT} aria-hidden="true">
      <polyline points={points.join(" ")} />
      {tempo.map((point) => (
        <text key={point.beat} x={x(point.beat + (point.ramp_beats ?? 0), px) + 4} y={Math.min(TEMPO_HEIGHT - 4, y(point.bpm) + (y(point.bpm) < 18 ? 12 : -4))}>
          {point.bpm.toFixed(1)}
        </text>
      ))}
    </svg>
  );
}

/** One stem's lane across a row: each part's gain shape, in the stem's colour, muted parts as a dashed outline. */
function StemLane({ arrangement, songs, stem, px, selected, onSelect }: {
  arrangement: Arrangement; songs: readonly Song[]; stem: StemName; px: number; selected: string | null; onSelect: (part: Part) => void;
}) {
  const parts = songs.flatMap((song) => {
    const lane = laneOf(arrangement, song.id, stem);
    return lane ? partsOf(arrangement, lane.id) : [];
  });
  const h = STEM_HEIGHT;
  const y = (gain: number) => h - 1 - (h - 3) * Math.min(1, gain / 1.25);
  return (
    <div className="tl-stem-track" data-stem={stem}>
      <svg width={x(arrangement.total_beats, px)} height={h} aria-hidden="true">
        {parts.map((part) => (
          <polygon key={part.id} className={part.muted ? "is-muted" : undefined} points={envelope(part).map(([beat, gain]) => `${x(beat, px)},${y(gain)}`).join(" ")} />
        ))}
      </svg>
      {parts.map((part) => (
        <button
          key={part.id} type="button" tabIndex={-1} className="tl-part-hit" data-item={part.id} aria-pressed={selected === part.id}
          aria-label={`${STEM_LABEL[stem]} part, ${barSpan(part.at_beat, part.beats, arrangement.beats_per_bar)}${part.muted ? ", muted" : ""}`}
          style={{ left: x(part.at_beat, px), width: Math.max(4, x(part.beats, px)) }} onClick={() => onSelect(part)}
        />
      ))}
    </div>
  );
}

export function Timeline({ controller, arrangement, state, names, onDropTracks, fitKey }: {
  controller: SetController;
  arrangement: Arrangement;
  state: Pick<SetState, "pxPerBeat" | "selected" | "preview">;
  names: (song: Song) => SongNames;
  onDropTracks: (data: DataTransfer) => boolean;
  /** Changes when a new plan or an opened set replaces the history: the view then fits the whole set. */
  fitKey: number;
}) {
  const { studio } = useServices();
  const px = state.pxPerBeat;
  const bpb = arrangement.beats_per_bar;
  const rows = useMemo(() => packRows(arrangement), [arrangement]);
  const order = useMemo(() => new Map(rows.flat().sort((a, b) => a.at_beat - b.at_beat).map((song, at) => [song.id, at + 1])), [rows]);
  const scroller = useRef<HTMLDivElement>(null);
  const playhead = useRef<HTMLDivElement>(null);
  const readout = useRef<HTMLSpanElement>(null);
  const anchor = useRef<{ beat: number; offset: number } | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [dropping, setDropping] = useState(false);
  const [follow, setFollow] = useState(true);
  const notes = useMemo(() => diagnosticsByItem(arrangement), [arrangement]);
  const width = x(arrangement.total_beats, px);
  const totalSeconds = useMemo(() => secondsAt(arrangement.tempo, arrangement.total_beats), [arrangement]);

  useFrame(() => {
    const line = playhead.current;
    if (!line) return;
    const beat = playheadOf(arrangement, decksNow(studio));
    line.hidden = beat === null;
    if (beat !== null) line.style.transform = `translateX(${GUTTER + x(beat, px)}px)`;
    const box = scroller.current;
    if (follow && beat !== null && box && drag === null) {
      // Page, never glide: when the playhead leaves the view it comes back a quarter of the way in, so the lanes stay still to read.
      const view = box.clientWidth - GUTTER;
      const at = x(beat, px);
      if (at < box.scrollLeft || at > box.scrollLeft + view - 16) box.scrollLeft = Math.max(0, at - view / 4);
    }
    if (readout.current) {
      readout.current.textContent = beat === null ? "Not playing" : `Bar ${Math.floor(beat / bpb) + 1}.${Math.floor(beat % bpb) + 1} · ${formatTime(secondsAt(arrangement.tempo, beat))}`;
    }
  }, scroller);

  useLayoutEffect(() => {
    const at = anchor.current;
    const box = scroller.current;
    if (!at || !box) return;
    box.scrollLeft = Math.max(0, x(at.beat, px) - at.offset);
    anchor.current = null;
  }, [px]);

  useEffect(() => {
    if (!state.selected) return;
    scroller.current?.querySelector(`[data-item="${CSS.escape(state.selected)}"]`)?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [state.selected]);

  const zoomAround = (direction: 1 | -1, offset: number) => {
    const box = scroller.current;
    if (box) anchor.current = { beat: (box.scrollLeft + offset) / px, offset };
    controller.zoomStep(direction);
  };

  const onWheel = (event: WheelEvent<HTMLDivElement>) => {
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    const box = scroller.current!.getBoundingClientRect();
    zoomAround(event.deltaY < 0 ? 1 : -1, Math.max(0, event.clientX - box.left - GUTTER));
  };

  const fit = () => {
    const box = scroller.current;
    if (box && box.clientWidth > GUTTER) controller.setZoom((box.clientWidth - GUTTER - 24) / arrangement.total_beats);
  };
  const fitted = useRef<number | null>(null);
  useLayoutEffect(() => {
    if (fitted.current === fitKey) return;
    fitted.current = fitKey;
    fit();
  });

  const startDrag = (event: PointerEvent<HTMLElement>, song: Song, mode: Drag["mode"]) => {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    controller.select(song.id);
    setDrag({ song: song.id, mode, x: event.clientX, delta: 0 });
  };
  const moveDrag = (event: PointerEvent<HTMLElement>) => {
    if (!drag) return;
    setDrag({ ...drag, delta: snapToBars((event.clientX - drag.x) / px, bpb) });
  };
  const endDrag = () => {
    if (!drag) return;
    setDrag(null);
    if (drag.delta === 0) return;
    if (drag.mode === "move") controller.moveSong(drag.song, drag.delta);
    else controller.trimSong(drag.song, drag.mode, drag.delta);
  };

  /** Keys on a focused song block; handled keys stop here so deck keys bound to the same letters do not fire. */
  const songKeys = (event: KeyboardEvent<HTMLButtonElement>, song: Song) => {
    const step = event.shiftKey ? 4 * bpb : bpb;
    if (event.key === "Escape" && drag) setDrag(null);
    else if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      const sign = event.key === "ArrowRight" ? 1 : -1;
      if (event.altKey) controller.trimSong(song.id, event.ctrlKey ? "start" : "end", sign * bpb);
      else controller.moveSong(song.id, sign * step);
    } else if (event.key === "Delete" || event.key === "Backspace") controller.deleteSong(song.id);
    else if (event.key.toLowerCase() === "l" && !event.ctrlKey && !event.metaKey) controller.toggleSongLock(song.id);
    else return;
    event.preventDefault();
    event.stopPropagation();
  };

  const shown = (song: Song) => {
    if (!drag || drag.song !== song.id) return { at: song.at_beat, beats: song.beats };
    if (drag.mode === "move") return { at: Math.max(0, song.at_beat + drag.delta), beats: song.beats };
    if (drag.mode === "end") return { at: song.at_beat, beats: Math.max(bpb, song.beats + drag.delta) };
    const delta = Math.min(drag.delta, song.beats - bpb);
    return { at: song.at_beat + delta, beats: song.beats - delta };
  };

  const tempoRange = (() => {
    const values = arrangement.tempo.map((point) => point.bpm);
    const [low, high] = [Math.min(...values), Math.max(...values)];
    return Math.abs(high - low) < 0.05 ? low.toFixed(1) : `${Math.floor(low)}–${Math.ceil(high)}`;
  })();

  return (
    <div className="tl" data-dropping={dropping || undefined}>
      <div className="tl-toolbar">
        <span className="tl-length">{barsText(arrangement.total_beats, bpb)} · {formatTime(totalSeconds)} · rev {arrangement.revision}</span>
        <span className="tl-readout" ref={readout} aria-live="off">Not playing</span>
        <span className="tl-toolbar-spacer" />
        <button type="button" className="studio-button studio-button-ghost tl-follow" aria-pressed={follow} onClick={() => setFollow(!follow)}
          data-hint={follow ? "Following the playhead: the view pages along while the set plays" : "Follow the playhead while the set plays"}>
          <Icon name="play" size={12} /> Follow
        </button>
        <span className="tl-zoom" role="group" aria-label="Set zoom">
          <button type="button" className="studio-button studio-button-ghost icon-button" aria-label="Zoom the set out" data-hint="Zoom out (Ctrl+wheel or −)" onClick={() => zoomAround(-1, (scroller.current?.clientWidth ?? 0) / 2)}><Icon name="zoomOut" size={16} /></button>
          <button type="button" className="studio-button studio-button-ghost icon-button" aria-label="Zoom the set in" data-hint="Zoom in (Ctrl+wheel or +)" onClick={() => zoomAround(1, (scroller.current?.clientWidth ?? 0) / 2)}><Icon name="zoomIn" size={16} /></button>
          <button type="button" className="studio-button studio-button-ghost" data-hint="Fit the whole set in view" onClick={fit}>Fit</button>
        </span>
      </div>
      <div
        className="tl-scroll" ref={scroller} role="group" aria-label={`Set timeline, ${order.size} songs`} onWheel={onWheel}
        onKeyDown={(event) => {
          if (event.target instanceof HTMLInputElement || event.ctrlKey || event.metaKey || event.altKey) return;
          if (event.key === "+" || event.key === "=") zoomAround(1, (scroller.current?.clientWidth ?? 0) / 2);
          else if (event.key === "-") zoomAround(-1, (scroller.current?.clientWidth ?? 0) / 2);
          else return;
          event.preventDefault();
          event.stopPropagation();
        }}
        onDragOver={(event) => { if (event.dataTransfer.types.length > 0) { event.preventDefault(); setDropping(true); } }}
        onDragLeave={() => setDropping(false)}
        onDrop={(event) => { setDropping(false); if (onDropTracks(event.dataTransfer)) event.preventDefault(); }}
      >
        <div className="tl-canvas" style={{ width: GUTTER + width }}>
          <div className="tl-row tl-ruler">
            <div className="tl-label">Bar</div>
            <div className="tl-track"><Ruler arrangement={arrangement} px={px} /></div>
          </div>
          <div className="tl-row tl-scenes">
            <div className="tl-label">Scenes</div>
            <div className="tl-track">
              {[...arrangement.scenes].sort((a, b) => a.at_beat - b.at_beat).map((scene, at, all) => {
                const next = all[at + 1];
                const owner = arrangement.songs.find((song) => song.id === scene.song);
                const title = owner ? names(owner).title : scene.title;
                return (
                  <span key={`${scene.song}-${scene.at_beat}`} className="tl-scene" title={scene.title}
                    style={{ left: x(scene.at_beat, px), maxWidth: Math.max(12, x((next?.at_beat ?? arrangement.total_beats) - scene.at_beat, px) - 4) }}>
                    {title}
                  </span>
                );
              })}
            </div>
          </div>
          <div className="tl-row tl-tempo">
            <div className="tl-label">Tempo<small>{tempoRange} BPM</small></div>
            <div className="tl-track"><TempoLine arrangement={arrangement} px={px} /></div>
          </div>
          <div className="tl-row tl-changes">
            <div className="tl-label">Changes</div>
            <div className="tl-track">
              {arrangement.transitions.map((transition) => {
                const into = arrangement.songs.find((song) => song.id === transition.to_song);
                const title = into ? names(into).title : transition.to_song;
                const left = x(transition.at_beat, px);
                const blockWidth = Math.max(notes.has(transition.id) ? 70 : 48, x(transition.beats, px));
                const previewing = state.preview?.transition === transition.id;
                return (
                  <div key={transition.id} className="tl-change" style={{ left, width: blockWidth + 34 }} data-kind={transition.kind}>
                    <button
                      type="button" className="tl-change-body" data-item={transition.id} aria-pressed={state.selected === transition.id} style={{ width: blockWidth }}
                      aria-label={`${KIND_LABEL[transition.kind]} into ${title}, ${barSpan(transition.at_beat, transition.beats, bpb)}, ${barsText(transition.beats, bpb)}${transition.locked ? ", locked" : ""}${previewing ? ", previewing" : ""}${notesText(notes.get(transition.id))}`}
                      title={`${KIND_LABEL[transition.kind]} into ${title} · ${barsText(transition.beats, bpb)}`}
                      onClick={() => controller.select(transition.id)}
                      onKeyDown={(event) => {
                        if (event.key.toLowerCase() !== "l" || event.ctrlKey || event.metaKey) return;
                        event.preventDefault();
                        event.stopPropagation();
                        controller.toggleTransitionLock(transition.id);
                      }}
                    >
                      {previewing ? <Icon name="headphones" size={12} /> : null}
                      <NoteFlag notes={notes.get(transition.id)} />
                      <span className="tl-change-kind">{KIND_LABEL[transition.kind]}</span>
                      {blockWidth >= 96 ? <span className="tl-change-bars">{transition.beats === 0 ? "on the bar" : barsText(transition.beats, bpb)}</span> : null}
                    </button>
                    <button
                      type="button" className="tl-lock" aria-pressed={transition.locked} aria-label={`Lock the ${transition.kind} into ${title}`}
                      data-hint={transition.locked ? "Locked: replanning keeps this change (L)" : "Lock this change so replanning keeps it (L)"}
                      onClick={() => controller.toggleTransitionLock(transition.id)}
                    ><Icon name={transition.locked ? "lock" : "unlock"} size={14} /></button>
                  </div>
                );
              })}
            </div>
          </div>
          <div className="tl-bands">
            {arrangement.transitions.map((transition) => (
              <span key={transition.id} className="tl-overlap" aria-hidden="true" data-selected={state.selected === transition.id || undefined}
                style={{ left: GUTTER + x(transition.at_beat, px), width: Math.max(2, x(transition.beats, px)) }} />
            ))}
            {rows.map((songs, row) => (
              <div key={row} className="tl-band" role="group" aria-label={`Row ${row + 1}`}>
                <div className="tl-row tl-songs">
                  <div className="tl-label">Songs<small>row {row + 1}</small></div>
                  <div className="tl-track">
                    {songs.map((song) => {
                      const { title, artist } = names(song);
                      const { at, beats } = shown(song);
                      const moving = drag?.song === song.id && drag.delta !== 0;
                      const blockWidth = x(beats, px);
                      return (
                        <div key={song.id} className="tl-song" style={{ left: x(at, px), width: blockWidth }} data-moving={moving || undefined}
                          data-locked={song.locked || undefined} data-user={song.origin === "user" || undefined}>
                          <span className="tl-edge" data-edge="start" aria-hidden="true" onPointerDown={(event) => startDrag(event, song, "start")} onPointerMove={moveDrag} onPointerUp={endDrag} onPointerCancel={() => setDrag(null)} />
                          <button
                            type="button" className="tl-song-body" data-item={song.id} aria-pressed={state.selected === song.id}
                            aria-roledescription="song block"
                            aria-label={`Song ${order.get(song.id)}, ${title}${artist ? ` by ${artist}` : ""}, ${barSpan(song.at_beat, song.beats, bpb)}${song.locked ? ", locked" : ""}${notesText(notes.get(song.id))}`}
                            aria-keyshortcuts="ArrowLeft ArrowRight Shift+ArrowLeft Shift+ArrowRight Alt+ArrowLeft Alt+ArrowRight Control+Alt+ArrowLeft Control+Alt+ArrowRight Delete L"
                            data-hint="Drag to move, drag an edge to trim; ←/→ move a bar, Alt+←/→ trim the end (Ctrl+Alt the start), L locks, Delete removes"
                            title={artist ? `${title} · ${artist}` : title}
                            onClick={() => controller.select(song.id)}
                            onPointerDown={(event) => startDrag(event, song, "move")} onPointerMove={moveDrag} onPointerUp={endDrag} onPointerCancel={() => setDrag(null)}
                            onKeyDown={(event) => songKeys(event, song)}
                          >
                            {blockWidth >= 96 ? <span className="tl-song-index">{order.get(song.id)}</span> : null}
                            <NoteFlag notes={notes.get(song.id)} />
                            <span className="tl-song-text">
                              <span className="tl-song-title">{title}</span>
                              {blockWidth > 160 ? <span className="tl-song-artist">{artist}</span> : null}
                            </span>
                            {moving ? <span className="tl-song-delta">{drag.mode === "move" ? `${drag.delta > 0 ? "+" : "−"}${barsText(Math.abs(drag.delta), bpb)}` : barsText(beats, bpb)}</span> : null}
                            {song.origin === "user" && blockWidth > 280 ? <span className="tl-song-mark">edited</span> : null}
                          </button>
                          {blockWidth >= 176 ? (
                            <button type="button" className="tl-lock" aria-pressed={song.locked} aria-label={`Lock ${title} in place`}
                              data-hint={song.locked ? "Locked: replanning keeps this song where it is (L)" : "Lock this song so replanning keeps it (L)"}
                              onClick={() => controller.toggleSongLock(song.id)}><Icon name={song.locked ? "lock" : "unlock"} size={14} /></button>
                          ) : null}
                          <span className="tl-edge" data-edge="end" aria-hidden="true" onPointerDown={(event) => startDrag(event, song, "end")} onPointerMove={moveDrag} onPointerUp={endDrag} onPointerCancel={() => setDrag(null)} />
                        </div>
                      );
                    })}
                  </div>
                </div>
                {STEM_NAMES.map((stem) => (
                  <div key={stem} className="tl-row tl-stem" data-stem={stem}>
                    <div className="tl-label"><span className="tl-swatch" aria-hidden="true" />{STEM_LABEL[stem]}</div>
                    <StemLane arrangement={arrangement} songs={songs} stem={stem} px={px} selected={state.selected} onSelect={(part) => controller.select(part.id)} />
                  </div>
                ))}
              </div>
            ))}
          </div>
          <div className="tl-playhead" ref={playhead} hidden aria-hidden="true" />
        </div>
      </div>
    </div>
  );
}

