import { useEffect, useRef, useState } from "react";
import type { DeckId } from "../bridge/engine";
import { DECK_LETTER, formatClock } from "../components/format";
import { Icon } from "../components/Icon";
import { useFrame } from "../components/useFrame";
import { beatAt } from "../components/waveDraw";
import { useServices, useStudio } from "../services";
import { DECK_IDS, masterDeck } from "../state/studio";
import { PANELS } from "./layout";
import { useWorkspace } from "./WorkspaceContext";

function Logo() {
  return (
    <svg className="logo" viewBox="0 0 32 32" aria-hidden="true">
      <path d="M16 3c6 4 9 9 9 14a9 9 0 0 1-18 0c0-5 3-10 9-14z" className="logo-leaf" />
      <path d="M16 9v18M16 15l-4-3M16 20l5-4" className="logo-vein" />
    </svg>
  );
}

function DeckSummary({ deck }: { deck: DeckId }) {
  const { studio } = useServices();
  const slot = useStudio((state) => state.decks[deck]);
  const time = useRef<HTMLSpanElement>(null);
  useFrame(() => {
    const { transport, stage } = studio.state.get().decks[deck];
    if (!time.current) return;
    time.current.textContent = stage === "ready" ? `−${formatClock(Math.max(0, transport.durationFrames / transport.sampleRate - studio.livePosition(deck)))}` : "";
  });
  const ready = slot.stage === "ready";
  return (
    <div className="summary" data-deck={deck} data-playing={slot.transport.playing || undefined}>
      <span className="deck-chip" data-deck={deck}>{DECK_LETTER[deck]}</span>
      <span className="summary-text">
        <span className="summary-title">{slot.track?.title ?? "Empty"}</span>
        <span className="summary-meta">{ready ? `${slot.transport.bpm.toFixed(1)} BPM` : slot.stage === "empty" ? "No song" : slot.stage}</span>
      </span>
      <span className="summary-time" ref={time} />
    </div>
  );
}

function MasterTempo() {
  const { studio } = useServices();
  const master = useStudio(masterDeck);
  const bpm = useStudio((state) => (master ? state.decks[master].transport.bpm : null));
  const dots = useRef<HTMLSpanElement>(null);
  useFrame(() => {
    if (!dots.current) return;
    const slot = master ? studio.state.get().decks[master] : null;
    if (!master || !slot?.grid || !slot.transport.playing) {
      dots.current.dataset.beat = "";
      return;
    }
    const beat = Math.floor(beatAt(slot.grid, studio.livePosition(master)) - slot.grid.downbeat_index);
    const perBar = slot.grid.beats_per_bar ?? 4;
    dots.current.dataset.beat = String(((beat % perBar) + perBar) % perBar);
  });
  return (
    <div className="master-tempo" title={master ? `Tempo of deck ${DECK_LETTER[master]}, the deck the others follow` : "No deck is playing"}>
      <span className="master-bpm">{bpm ? bpm.toFixed(2) : "—.—"}</span>
      <span className="master-unit">BPM {master ? DECK_LETTER[master] : ""}</span>
      <span className="lane-beats" ref={dots} aria-hidden="true"><i /><i /><i /><i /></span>
    </div>
  );
}

function OutputStatus() {
  const { engine } = useServices();
  const connection = useStudio((state) => state.connection);
  const output = useStudio((state) => state.output);
  const available = useStudio((state) => state.outputAvailable);
  const xruns = useStudio((state) => state.xruns);
  const reason = useStudio((state) => state.disconnectReason);
  const text = connection === "connecting" ? "Connecting…"
    : connection === "disconnected" ? "Audio engine off"
    : !available || !output ? "No output device"
    : `${output.host.toUpperCase()} · ${Math.round(output.sampleRate / 100) / 10} kHz · ${output.bufferFrames} · ${output.reportedLatencyMs.toFixed(1)} ms`;
  const state = connection !== "connected" ? connection : available ? "ok" : "unavailable";
  return (
    <div className="status-pill" data-state={state} title={`${engine.label}${output?.fallback ? ` · fell back: ${output.fallback}` : ""}`}>
      <span className="status-dot" aria-hidden="true" />
      <span>{text}</span>
      {connection === "disconnected" && reason ? <span className="status-reason" title={reason}>{reason}</span> : null}
      {connection === "disconnected" ? <button type="button" className="studio-button studio-button-ghost" onClick={() => engine.reconnect()}>Retry</button> : null}
      {xruns > 0 ? <span className="studio-badge studio-badge-danger" title="Audio dropouts since the output opened">{xruns} dropout{xruns === 1 ? "" : "s"}</span> : null}
    </div>
  );
}

function RecordButton() {
  const { studio } = useServices();
  const active = useStudio((state) => state.controls["record.active"] === true);
  const recording = useStudio((state) => state.recording);
  const connected = useStudio((state) => state.connection === "connected");
  const seconds = recording && active ? recording.frames / (studio.state.get().output?.sampleRate ?? 48000) : 0;
  return (
    <button
      type="button"
      className="record-button"
      aria-pressed={active}
      disabled={!connected}
      aria-label={active ? `Stop recording, ${Math.floor(seconds)} seconds so far` : "Record the master output"}
      title={recording?.path ? `${active ? "Recording to" : "Last recording:"} ${recording.path}` : "Record the master output to a WAV file"}
      onClick={() => void studio.toggleRecord()}
    >
      <Icon name="record" size={12} />
      <span>{active ? formatClock(seconds).slice(0, -2) : "REC"}</span>
      {recording?.state === "failed" ? <span className="visually-hidden">The last recording failed.</span> : null}
    </button>
  );
}

function PanelsMenu() {
  const workspace = useWorkspace();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    const onPointer = (event: PointerEvent) => { if (!root.current?.contains(event.target as Node)) setOpen(false); };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setOpen(false);
        trigger.current?.focus();
      }
    };
    window.addEventListener("pointerdown", onPointer);
    window.addEventListener("keydown", onKey);
    root.current?.querySelector<HTMLElement>("[role=menuitem]")?.focus();
    return () => {
      window.removeEventListener("pointerdown", onPointer);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);
  const choose = (run: () => void) => {
    setOpen(false);
    run();
  };
  return (
    <div className="menu" ref={root}>
      <button ref={trigger} type="button" className="studio-button studio-button-ghost" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name="layout" size={16} /> Panels
      </button>
      {open ? (
        <div className="menu-popover" role="menu" aria-label="Panels">
          {PANELS.map((panel) => (
            <button key={panel.id} type="button" role="menuitem" className="menu-item" onClick={() => choose(() => workspace.openPanel(panel.id))}>{panel.title}</button>
          ))}
          <hr className="menu-rule" />
          <button type="button" role="menuitem" className="menu-item" onClick={() => choose(() => workspace.resetLayout())}>Reset layout</button>
        </div>
      ) : null}
    </div>
  );
}

export function TopBar({ onHelp }: { onHelp: () => void }) {
  const workspace = useWorkspace();
  return (
    <header className="topbar">
      <div className="brand">
        <Logo />
        <h1 className="brand-name">Mint <span>Studio</span></h1>
      </div>
      <div className="topbar-decks">
        <DeckSummary deck={DECK_IDS[0]!} />
        <MasterTempo />
        <DeckSummary deck={DECK_IDS[1]!} />
      </div>
      <div className="topbar-tools">
        <OutputStatus />
        <RecordButton />
        <PanelsMenu />
        <button type="button" className="studio-button studio-button-ghost icon-button" aria-label="Keyboard shortcuts" title="Keyboard shortcuts (?)" onClick={onHelp}><Icon name="help" size={18} /></button>
        <button type="button" className="studio-button studio-button-ghost icon-button" aria-label="Settings" title="Settings" onClick={() => workspace.openPanel("settings")}><Icon name="settings" size={18} /></button>
      </div>
    </header>
  );
}
