import { Slider, StateBlock } from "@mint-studio/ui";
import { useRef, useState, type DragEvent, type KeyboardEvent, type PointerEvent } from "react";
import { STEM_NAMES, type DeckId } from "../bridge/engine";
import type { Track } from "../bridge/host";
import { DECK_LETTER, STEM_LABEL, formatCamelot, formatClock, formatSigned, formatTempo, keysCompatible, ratioSemitones, shiftKey } from "../components/format";
import { Icon } from "../components/Icon";
import { Overview } from "../components/Overview";
import { HOT_CUE_COUNT } from "../components/palette";
import { PanelBody } from "../components/PanelBody";
import { useStemControl } from "../components/StemControls";
import { useFrame } from "../components/useFrame";
import { useServices, useStudio } from "../services";
import type { DeckSlot } from "../state/studio";
import { EngineGate } from "./EngineGate";

export const TRACK_MIME = "application/x-mint-studio-track";

export interface DraggedTrack {
  readonly pluginId: string;
  readonly track: Track;
}

const LOOP_SIZES = [0.125, 0.25, 0.5, 1, 2, 4, 8, 16, 32] as const;
const ROLLS = [0.125, 0.25, 0.5, 1] as const;
const TEMPO_RANGES = [0.08, 0.16, 0.5] as const;
const STAGE_LABEL = { load: "Reading the song", split: "Splitting stems", encode: "Saving stems" } as const;

export const beatsLabel = (beats: number): string => (beats >= 1 ? String(beats) : `1/${Math.round(1 / beats)}`);

/** Elapsed and remaining time, written every frame from the live clock. */
function DeckClock({ deck }: { deck: DeckId }) {
  const { studio } = useServices();
  const elapsed = useRef<HTMLSpanElement>(null);
  const remaining = useRef<HTMLSpanElement>(null);
  useFrame(() => {
    const { transport, stage } = studio.state.get().decks[deck];
    if (!elapsed.current || !remaining.current) return;
    if (stage !== "ready") {
      elapsed.current.textContent = "0:00.0";
      remaining.current.textContent = "−0:00.0";
      return;
    }
    const now = studio.livePosition(deck);
    const left = Math.max(0, transport.durationFrames / transport.sampleRate - now);
    elapsed.current.textContent = formatClock(now);
    remaining.current.textContent = `−${formatClock(left)}`;
    remaining.current.dataset.warn = String(left < 30);
  });
  return (
    <div className="deck-clock">
      <span ref={elapsed} className="deck-elapsed" />
      <span ref={remaining} className="deck-remaining" />
    </div>
  );
}

function HotcuePad({ deck, index, slot }: { deck: DeckId; index: number; slot: DeckSlot }) {
  const { studio } = useServices();
  const lit = useStudio((state) => state.controls[`deck.${deck}.hotcue.${index}.active`] === true);
  const held = useRef(false);
  const letter = DECK_LETTER[deck];
  const marked = slot.cues[index] !== undefined;
  const press = (event: PointerEvent | KeyboardEvent) => {
    if (event.shiftKey) {
      if (lit) void studio.command({ cmd: "deck.hotcue.clear", deck, index });
      return;
    }
    if (!lit) {
      void studio.setHotcue(deck, index);
      return;
    }
    held.current = true;
    void studio.command({ cmd: "deck.hotcue.trigger", deck, index, action: "press" });
  };
  const release = () => {
    if (!held.current) return;
    held.current = false;
    void studio.command({ cmd: "deck.hotcue.trigger", deck, index, action: "release" });
  };
  return (
    <button
      type="button"
      className="pad"
      data-cue={index}
      data-lit={lit || undefined}
      aria-pressed={lit}
      aria-label={lit ? `Hot cue ${index}, deck ${letter}. Shift+click clears it` : `Hot cue ${index}, deck ${letter}, empty: sets it here`}
      title={lit ? `Hot cue ${index}${marked ? ` at ${formatClock(slot.cues[index]!)}` : ""} · Shift+click clears` : `Set hot cue ${index} here`}
      onPointerDown={(event) => { if (event.button === 0) press(event); }}
      onPointerUp={release}
      onPointerLeave={release}
      onContextMenu={(event) => { event.preventDefault(); if (lit) void studio.command({ cmd: "deck.hotcue.clear", deck, index }); }}
      onKeyDown={(event) => { if ((event.key === "Enter" || event.key === " ") && !event.repeat) { event.preventDefault(); press(event); } }}
      onKeyUp={(event) => { if (event.key === "Enter" || event.key === " ") release(); }}
    >
      <span className="pad-index">{index}</span>
      {lit && marked ? <span className="pad-time">{formatClock(slot.cues[index]!)}</span> : null}
    </button>
  );
}

function StemToggle({ deck, stem }: { deck: DeckId; stem: (typeof STEM_NAMES)[number] }) {
  const { kill, solo, setKill, setSolo } = useStemControl(deck, stem);
  return (
    <button
      type="button"
      className="stem-toggle"
      data-stem={stem}
      aria-pressed={!kill}
      data-solo={solo || undefined}
      aria-label={`${STEM_LABEL[stem]}, deck ${DECK_LETTER[deck]}: ${kill ? "muted" : "playing"}${solo ? ", solo" : ""}. Shift+click solos`}
      onClick={(event) => (event.shiftKey ? setSolo(!solo) : setKill(!kill))}
    >
      <span className="stem-dot" aria-hidden="true" />
      {STEM_LABEL[stem]}
      {solo ? <span className="stem-solo" aria-hidden="true">S</span> : null}
    </button>
  );
}

function LoopSection({ deck, size, setSize }: { deck: DeckId; size: number; setSize: (beats: number) => void }) {
  const { studio } = useServices();
  const loop = useStudio((state) => state.decks[deck].transport.loop);
  const letter = DECK_LETTER[deck];
  const length = loop ? loop.endBeat - loop.startBeat : size;
  const at = LOOP_SIZES.indexOf(size as (typeof LOOP_SIZES)[number]);
  const resize = (factor: 0.5 | 2) => {
    const next = LOOP_SIZES[Math.max(0, Math.min(LOOP_SIZES.length - 1, at + (factor === 2 ? 1 : -1)))]!;
    setSize(next);
    if (loop) void studio.command({ cmd: "deck.loop.resize", deck, factor });
  };
  const toggle = () => {
    if (loop?.active) void studio.command({ cmd: "deck.loop.clear", deck });
    else void studio.command({ cmd: "deck.loop.set", deck, beats: size, enable: true });
  };
  const hold = (beats: number, on: boolean) => void studio.command({ cmd: "deck.loop.roll", deck, beats, on });
  return (
    <div className="loop-section">
      <div className="loop-row" role="group" aria-label={`Loop and beat jump, deck ${letter}`}>
        <button type="button" className="studio-button" aria-label={`Halve loop, deck ${letter}`} onClick={() => resize(0.5)}>½</button>
        <button type="button" className="studio-button loop-main" aria-pressed={loop?.active === true} aria-label={`${loop?.active ? "Exit" : "Start"} a ${beatsLabel(length)} beat loop, deck ${letter}`} onClick={toggle}>
          <Icon name="loop" size={16} />
          <span className="loop-size">{beatsLabel(length)}</span>
        </button>
        <button type="button" className="studio-button" aria-label={`Double loop, deck ${letter}`} onClick={() => resize(2)}>×2</button>
        <button type="button" className="studio-button" aria-label={`Move loop back one beat, deck ${letter}`} disabled={!loop} onClick={() => void studio.command({ cmd: "deck.loop.move", deck, beats: -1 })}><Icon name="left" size={14} /></button>
        <button type="button" className="studio-button" aria-label={`Move loop forward one beat, deck ${letter}`} disabled={!loop} onClick={() => void studio.command({ cmd: "deck.loop.move", deck, beats: 1 })}><Icon name="right" size={14} /></button>
        <span className="loop-gap" aria-hidden="true" />
        <button type="button" className="studio-button" aria-label={`Jump back ${beatsLabel(size)} beats, deck ${letter}`} title={`Jump back ${beatsLabel(size)} beats`} onClick={() => void studio.command({ cmd: "deck.seek", deck, to: { beat: -size }, relative: true })}><Icon name="back" size={14} /></button>
        <button type="button" className="studio-button" aria-label={`Jump forward ${beatsLabel(size)} beats, deck ${letter}`} title={`Jump forward ${beatsLabel(size)} beats`} onClick={() => void studio.command({ cmd: "deck.seek", deck, to: { beat: size }, relative: true })}><Icon name="forward" size={14} /></button>
      </div>
      <div className="loop-row" role="group" aria-label={`Loop roll, deck ${letter}: hold`}>
        <span className="row-label" aria-hidden="true">Roll</span>
        {ROLLS.map((beats) => (
          <button
            key={beats}
            type="button"
            className="studio-button roll"
            aria-label={`Hold to roll ${beatsLabel(beats)} beat, deck ${letter}`}
            onPointerDown={() => hold(beats, true)}
            onPointerUp={() => hold(beats, false)}
            onPointerLeave={(event) => { if (event.buttons === 1) hold(beats, false); }}
            onKeyDown={(event) => { if ((event.key === "Enter" || event.key === " ") && !event.repeat) { event.preventDefault(); hold(beats, true); } }}
            onKeyUp={(event) => { if (event.key === "Enter" || event.key === " ") hold(beats, false); }}
          >
            {beatsLabel(beats)}
          </button>
        ))}
        <span className="loop-gap" aria-hidden="true" />
        <KeyShift deck={deck} />
      </div>
    </div>
  );
}

function TempoColumn({ deck }: { deck: DeckId }) {
  const { studio } = useServices();
  const transport = useStudio((state) => state.decks[deck].transport);
  const [range, setRange] = useState<(typeof TEMPO_RANGES)[number]>(0.08);
  const letter = DECK_LETTER[deck];
  const shown = Math.max(1 - range, Math.min(1 + range, transport.tempoRatio));
  return (
    <div className="tempo" role="group" aria-label={`Tempo, deck ${letter}`}>
      <button type="button" className="studio-button studio-button-ghost tempo-range" aria-label={`Tempo range ±${range * 100}%, deck ${letter}: change`} onClick={() => setRange(TEMPO_RANGES[(TEMPO_RANGES.indexOf(range) + 1) % TEMPO_RANGES.length]!)}>
        ±{range * 100}
      </button>
      <Slider
        label={`Tempo, deck ${letter}`}
        value={shown}
        min={1 - range}
        max={1 + range}
        step={range / 800}
        defaultValue={1}
        variant="center"
        orientation="vertical"
        inverted
        className="tempo-fader"
        valueText={`Tempo ${formatTempo(transport.tempoRatio)}, ${transport.bpm.toFixed(2)} BPM`}
        onChange={(ratio) => void studio.command({ cmd: "deck.tempo", deck, ratio })}
      />
      <span className="tempo-value">{formatTempo(transport.tempoRatio)}</span>
      <button type="button" className="studio-button studio-button-ghost" aria-pressed={transport.keylock} aria-label={`Key lock, deck ${letter}`} title="Key lock: keep the key when the tempo changes" onClick={() => void studio.command({ cmd: "deck.keylock", deck, on: !transport.keylock })}>
        <Icon name="keylock" size={16} />
      </button>
    </div>
  );
}

function KeyShift({ deck }: { deck: DeckId }) {
  const { studio } = useServices();
  const pitch = useStudio((state) => Number(state.controls[`deck.${deck}.pitch`] ?? 0));
  const letter = DECK_LETTER[deck];
  const set = (semitones: number) => void studio.command({ cmd: "deck.pitch", deck, semitones: Math.max(-12, Math.min(12, semitones)) });
  return (
    <div className="key-shift" role="group" aria-label={`Key shift, deck ${letter}`}>
      <button type="button" className="studio-button studio-button-ghost" aria-label={`Key down a semitone, deck ${letter}`} onClick={() => set(pitch - 1)}><Icon name="minus" size={14} /></button>
      <button type="button" className="studio-button studio-button-ghost key-shift-value" aria-label={`Key shift ${formatSigned(pitch, 0)} semitones, deck ${letter}: reset`} onClick={() => set(0)}>{formatSigned(pitch, 0)}</button>
      <button type="button" className="studio-button studio-button-ghost" aria-label={`Key up a semitone, deck ${letter}`} onClick={() => set(pitch + 1)}><Icon name="plus" size={14} /></button>
    </div>
  );
}

function DeckHeader({ deck, slot }: { deck: DeckId; slot: DeckSlot }) {
  const other: DeckId = deck === 1 ? 2 : 1;
  const otherSlot = useStudio((state) => state.decks[other]);
  const pitch = useStudio((state) => Number(state.controls[`deck.${deck}.pitch`] ?? 0));
  const otherPitch = useStudio((state) => Number(state.controls[`deck.${other}.pitch`] ?? 0));
  const { track, transport } = slot;
  const ready = slot.stage === "ready";
  const heard = (s: DeckSlot, semis: number) => shiftKey(s.track?.key, semis + (s.transport.keylock ? 0 : ratioSemitones(s.transport.tempoRatio))) ?? formatCamelot(s.track?.key);
  const key = track?.key ? heard(slot, pitch) : null;
  const original = formatCamelot(track?.key);
  const match = ready && otherSlot.stage === "ready" && key && keysCompatible(key, heard(otherSlot, otherPitch) ?? undefined);
  return (
    <header className="deck-head">
      <span className="deck-chip deck-chip-lg" data-deck={deck}>{DECK_LETTER[deck]}</span>
      <div className="deck-meta">
        <p className="deck-title" title={track?.title}>{track?.title ?? "No song loaded"}</p>
        <p className="deck-artist" title={track?.artist}>
          {track?.artist ?? "Drop a song here or load one from the browser"}
          {ready && slot.run ? <span className="deck-stems"> · stems {slot.cached ? "from cache" : `split on ${slot.run.provider.toUpperCase()}`}</span> : null}
        </p>
      </div>
      <div className="deck-numbers">
        <div className="deck-key" data-match={match || undefined} title={match ? "Harmonic match with the other deck" : undefined}>
          <span className="deck-label">Key</span>
          <span className="deck-number">{key ?? "—"}</span>
          {key && key !== original ? <span className="deck-sub">from {original}</span> : match ? <span className="deck-sub">match</span> : null}
        </div>
        <div className="deck-bpm">
          <span className="deck-label">BPM</span>
          <span className="deck-number">{ready ? transport.bpm.toFixed(2) : "—"}</span>
          {ready && transport.sync !== "off" ? <span className="deck-sub" data-on={transport.syncLocked || undefined}>sync {transport.sync}</span> : ready ? <span className="deck-sub">{formatTempo(transport.tempoRatio)}</span> : null}
        </div>
        <DeckClock deck={deck} />
      </div>
    </header>
  );
}

function Transport({ deck, slot }: { deck: DeckId; slot: DeckSlot }) {
  const { studio } = useServices();
  const { transport } = slot;
  const letter = DECK_LETTER[deck];
  return (
    <div className="transport" role="group" aria-label={`Transport, deck ${letter}`}>
      <button
        type="button"
        className="round-button cue-button"
        aria-label={`Cue, deck ${letter}: hold to preview`}
        onPointerDown={() => void studio.command({ cmd: "deck.cue", deck, action: "press" })}
        onPointerUp={() => void studio.command({ cmd: "deck.cue", deck, action: "release" })}
        onKeyDown={(event) => { if ((event.key === "Enter" || event.key === " ") && !event.repeat) { event.preventDefault(); void studio.command({ cmd: "deck.cue", deck, action: "press" }); } }}
        onKeyUp={(event) => { if (event.key === "Enter" || event.key === " ") void studio.command({ cmd: "deck.cue", deck, action: "release" }); }}
      >
        CUE
      </button>
      <button
        type="button"
        className="round-button play-button"
        aria-pressed={transport.playing}
        aria-label={transport.playing ? `Pause deck ${letter}` : `Play deck ${letter}`}
        onClick={() => void studio.command({ cmd: transport.playing ? "deck.pause" : "deck.play", deck })}
      >
        <Icon name={transport.playing ? "pause" : "play"} size={26} />
      </button>
      <div className="transport-side">
        <button
          type="button"
          className="studio-button sync-button"
          aria-pressed={transport.sync !== "off"}
          aria-label={`Sync deck ${letter} ${transport.sync === "off" ? "on" : "off"}`}
          title="Sync tempo and phase to the other deck"
          onClick={() => void studio.command({ cmd: "deck.sync", deck, mode: transport.sync === "off" ? "phase" : "off" })}
        >
          <Icon name="sync" size={15} /> Sync
        </button>
        <button type="button" className="studio-button studio-button-ghost" aria-label={`Eject deck ${letter}`} title="Eject" onClick={() => void studio.eject(deck)}>
          <Icon name="eject" size={15} />
        </button>
      </div>
    </div>
  );
}

export function DeckPanel({ deck }: { deck: DeckId }) {
  const { studio } = useServices();
  const slot = useStudio((state) => state.decks[deck]);
  const [over, setOver] = useState(false);
  const [loopSize, setLoopSize] = useState(4);
  const letter = DECK_LETTER[deck]!;

  const onDrop = (event: DragEvent) => {
    event.preventDefault();
    setOver(false);
    const raw = event.dataTransfer.getData(TRACK_MIME);
    if (!raw) return;
    const { pluginId, track: dropped } = JSON.parse(raw) as DraggedTrack;
    void studio.loadTrack(deck, pluginId, dropped);
  };

  const body = () => {
    switch (slot.stage) {
      case "empty":
        return <StateBlock kind="empty" title="Load a song" detail={`Choose one in the browser and press “Load to Deck ${letter}”, or drop it here.`} />;
      case "preparing": {
        const percent = Math.round(slot.splitFraction * 100);
        const title = slot.splitStage ? `${STAGE_LABEL[slot.splitStage]}` : "Preparing stems";
        const eta = slot.etaSeconds !== null && slot.etaSeconds > 0 ? ` · about ${Math.ceil(slot.etaSeconds)} s left` : "";
        return <StateBlock kind="pending" title={title} progress={slot.jobId ? percent : undefined} detail={slot.run ? `${slot.run.provider.toUpperCase()} · ${slot.run.device}${eta}` : undefined} />;
      }
      case "loading":
        return <StateBlock kind="pending" title="Loading track" detail="Handing the song to the engine." />;
      case "failed":
        return (
          <StateBlock kind="failed" title={`${slot.failure?.component ?? "Deck"} could not load the song`} detail={slot.failure?.message}>
            <button type="button" className="studio-button" onClick={() => void studio.retryLoad(deck)}>Retry</button>
            <button type="button" className="studio-button" onClick={() => void studio.eject(deck)}>Clear deck</button>
          </StateBlock>
        );
      case "ready":
        return (
          <EngineGate what={`Deck ${letter}`}>
            <Overview deck={deck} />
            <div className="deck-body">
              <div className="deck-controls">
                <div className="pads" role="group" aria-label={`Hot cues, deck ${letter}`}>
                  {Array.from({ length: HOT_CUE_COUNT }, (_, at) => <HotcuePad key={at} deck={deck} index={at + 1} slot={slot} />)}
                </div>
                <LoopSection deck={deck} size={loopSize} setSize={setLoopSize} />
                <div className="stem-toggles" role="group" aria-label={`Stems, deck ${letter}`}>
                  {STEM_NAMES.map((stem) => <StemToggle key={stem} deck={deck} stem={stem} />)}
                </div>
                <Transport deck={deck} slot={slot} />
              </div>
              <TempoColumn deck={deck} />
            </div>
          </EngineGate>
        );
    }
  };

  return (
    <PanelBody label={`Deck ${letter}`} className={`deck${over ? " deck-over" : ""}`}>
      <div
        className="deck-frame"
        data-deck={deck}
        data-playing={slot.transport.playing || undefined}
        onDragOver={(event) => { if (event.dataTransfer.types.includes(TRACK_MIME)) { event.preventDefault(); setOver(true); } }}
        onDragLeave={() => setOver(false)}
        onDrop={onDrop}
      >
        <DeckHeader deck={deck} slot={slot} />
        <EngineGate what={`Deck ${letter}`} needsOutput={false}>{body()}</EngineGate>
      </div>
    </PanelBody>
  );
}
