import { HoldButton, HoldRing, SegmentedControl, useHold, type SegmentOption } from "@mint-studio/ui";
import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import type { DeckId } from "../bridge/engine";
import { isMac } from "../commands/keymap";
import { commandSpec, shortcutLabel } from "../commands/registry";
import { DECK_LETTER, formatClock } from "../components/format";
import { Icon } from "../components/Icon";
import { PANELS, panelFits } from "../panels/registry";
import { SetChip } from "../panels/set/SetChip";
import { useServices, useStudio } from "../services";
import { ClockDisplay } from "../shell/ClockDisplay";
import { EngineHealth } from "../shell/EngineHealth";
import { useHint } from "../shell/hints";
import { HELP_TRIGGER } from "./HelpSheet";
import type { DimLevel } from "./profiles";
import { useProfileSettings } from "./useProfile";
import { useWorkspace } from "./WorkspaceContext";

function Logo() {
  return (
    <svg className="logo" viewBox="0 0 32 32" aria-hidden="true">
      <path d="M16 3c6 4 9 9 9 14a9 9 0 0 1-18 0c0-5 3-10 9-14z" className="logo-leaf" />
      <path d="M16 9v18M16 15l-4-3M16 20l5-4" className="logo-vein" />
    </svg>
  );
}

const keyOf = (command: string): string => {
  const shortcut = commandSpec(command)?.shortcuts?.[0];
  return shortcut ? shortcutLabel(shortcut, isMac()) : "";
};

function RecordButton() {
  const { studio, commands } = useServices();
  const active = useStudio((state) => state.controls["record.active"] === true);
  const recording = useStudio((state) => state.recording);
  const connected = useStudio((state) => state.connection === "connected");
  const seconds = recording && active ? recording.frames / (studio.state.get().output?.sampleRate ?? 48000) : 0;
  return (
    <button
      type="button" className="record-button" aria-pressed={active} aria-disabled={!connected || undefined}
      aria-label={active ? `Stop recording, ${Math.floor(seconds)} seconds so far` : "Record the master output"}
      data-command="export.record.toggle"
      data-hint={recording?.path ? `${active ? "Recording to" : "Last recording:"} ${recording.path}` : "Record the master output to a WAV file"}
      data-hint-disabled="The audio engine is off"
      onClick={() => {
        if (!connected) return;
        void commands.run("export.record.toggle").then((response) => { if (!response.ok) studio.fail("Recorder", response.error.message); });
      }}
    >
      <Icon name="record" size={12} />
      <span>{active ? formatClock(seconds).slice(0, -2) : "REC"}</span>
      {recording?.state === "failed" ? <span className="record-failed">Failed</span> : null}
    </button>
  );
}

/** The Panels menu: each panel of this workspace, a check mark on the ones already open (choosing one of those brings it forward). */
/**
 * A top bar popover: closes on a click outside it and on Esc (focus back to its trigger); on opening, focus goes to the first element
 * matching `first`.
 */
function usePopover(first: string) {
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
    root.current?.querySelector<HTMLElement>(first)?.focus();
    return () => {
      window.removeEventListener("pointerdown", onPointer);
      window.removeEventListener("keydown", onKey);
    };
  }, [first, open]);
  return { open, setOpen, root, trigger };
}

function PanelsMenu({ openPanels }: { openPanels: ReadonlySet<string> }) {
  const workspace = useWorkspace();
  const { workspace: mode, decks, boothLocked } = useProfileSettings();
  const panels = PANELS.filter((panel) => panelFits(panel, mode, decks));
  const locked = mode === "booth" && boothLocked;
  const { open, setOpen, root, trigger } = usePopover("[role=menuitem]");
  const moveFocus = (event: ReactKeyboardEvent) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    const items = [...(root.current?.querySelectorAll<HTMLElement>("[role=menuitem]:not(:disabled)") ?? [])];
    const at = items.indexOf(document.activeElement as HTMLElement);
    items[(at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]?.focus();
  };
  const choose = (run: () => void) => {
    setOpen(false);
    run();
  };
  return (
    <div className="menu" ref={root}>
      <button
        ref={trigger} type="button" className="studio-button studio-button-ghost icon-button" aria-label="Panels" aria-haspopup="menu" aria-expanded={open}
        data-hint={`Open a panel in ${mode === "booth" ? "Booth" : "Studio"}`} onClick={() => setOpen(!open)}
      >
        <Icon name="layout" size={18} />
      </button>
      {open ? (
        <div className="menu-popover" role="menu" aria-label={`${mode === "booth" ? "Booth" : "Studio"} panels`} onKeyDown={moveFocus}>
          {panels.map((panel) => {
            const shown = openPanels.has(panel.id);
            return (
              <button
                key={panel.id} type="button" role="menuitem" className="menu-item" data-open={shown || undefined}
                aria-description={shown ? "Open: brings it forward" : undefined} onClick={() => choose(() => workspace.openPanel(panel.id))}
              >
                <span className="menu-item-check" aria-hidden="true">{shown ? <Icon name="check" size={14} /> : null}</span>
                <span className="menu-item-title">{panel.title}</span>
                {panel.sheet ? <span className="menu-item-note">Sheet</span> : null}
              </button>
            );
          })}
          <hr className="menu-rule" />
          <button
            type="button" role="menuitem" className="menu-item" disabled={locked} data-hint="Restore this workspace's default layout"
            data-hint-disabled="Unlock the Booth layout first" onClick={() => choose(() => workspace.resetLayout())}
          ><span className="menu-item-check" aria-hidden="true" /><span className="menu-item-title">Reset layout</span></button>
        </div>
      ) : null}
    </div>
  );
}

const DIMS: readonly SegmentOption<DimLevel>[] = [
  { value: 100, label: "100 %", hint: "Dimmer off: chrome at full brightness" }, { value: 70, label: "70 %", hint: "Dim chrome and labels to 70 %" },
  { value: 45, label: "45 %", hint: "Dim chrome and labels to 45 %; decks stay bright" },
];

/** Booth's dimmer, `Dim 100 % | 70 % | 45 %`. */
function DimSwitch() {
  const workspace = useWorkspace();
  const { dim } = useProfileSettings();
  return (
    <span className="topbar-field">
      <span className="topbar-label" aria-hidden="true">Dim</span>
      <SegmentedControl label="Dimmer" value={dim} options={DIMS} onChange={workspace.setDim} command="view.dim" size="booth" />
    </span>
  );
}

function DeckCountField() {
  return (
    <span className="topbar-field">
      <span className="topbar-label" aria-hidden="true">Decks</span>
      <DeckCountSwitch />
    </span>
  );
}

/**
 * Booth below 1680 px wide: the deck count and dimmer sit under one button that shows both values, so the bar keeps the clock's source
 * and engine health in words (DESIGN.md, Top bar). At 1680 and wider they sit in the bar and this button is hidden.
 */
function BoothViewMenu() {
  const { decks, dim } = useProfileSettings();
  const { open, setOpen, root, trigger } = usePopover("[role=radio][tabindex='0']");
  return (
    <div className="menu booth-view-menu" ref={root}>
      <button
        ref={trigger} type="button" className="studio-button studio-button-ghost topbar-button booth-view-trigger" aria-haspopup="true" aria-expanded={open}
        aria-label={`Decks ${decks}, dimmer ${dim} %`} data-hint="Deck count and dimmer" onClick={() => setOpen(!open)}
      >
        <span className="topbar-label">Decks</span><strong>{decks}</strong>
        <span className="topbar-label">Dim</span><strong>{dim} %</strong>
      </button>
      {open ? (
        <div className="menu-popover booth-view-popover" role="group" aria-label="Deck count and dimmer">
          <DeckCountField />
          <DimSwitch />
        </div>
      ) : null}
    </div>
  );
}

/** The decks the two-deck layout hides. */
const HIDDEN: readonly DeckId[] = [3, 4];
const toDecks = (ids: string): readonly DeckId[] => [...ids].map((id) => Number(id) as DeckId);

/**
 * `Decks 2 | 4`. Going to two is refused while deck C or D plays and needs a hold while one is loaded (DESIGN.md, Decks); it never
 * touches the engine, which always has four decks.
 */
function DeckCountSwitch() {
  const workspace = useWorkspace();
  const say = useHint();
  const { decks, workspace: shown } = useProfileSettings();
  // Selectors answer strings ("34"), so an unchanged answer keeps its identity.
  const playing = toDecks(useStudio((state) => HIDDEN.filter((deck) => state.decks[deck].transport.playing).join("")));
  const loaded = toDecks(useStudio((state) => HIDDEN.filter((deck) => state.decks[deck].stage !== "empty").join("")));
  const names = (list: readonly DeckId[]) => list.map((deck) => DECK_LETTER[deck]).join(" and ");
  const needsHold = decks === 4 && playing.length === 0 && loaded.length > 0;
  const two = useHold({
    required: needsHold,
    onConfirm: () => {
      if (playing.length > 0) return say(`Deck ${names(playing)} is playing. Stop it before showing two decks.`);
      if (decks !== 2) workspace.setDecks(2);
    },
    onCancel: () => say(`Hold to hide deck ${names(loaded)}: it stays loaded`),
  });
  const twoHint = playing.length > 0 ? `Deck ${names(playing)} is playing: stop it to show two decks`
    : needsHold ? `Hold to show two decks; deck ${names(loaded)} stays loaded` : "Show decks A and B";
  const onKey = (event: ReactKeyboardEvent<HTMLButtonElement>, to: 2 | 4) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const other = to === 2 ? 4 : 2;
    (event.currentTarget.parentElement?.querySelector<HTMLElement>(`[data-count="${other}"]`))?.focus();
    if (other === 4) workspace.setDecks(4);
    else if (needsHold) say(`Hold 2 to hide deck ${names(loaded)}`);
    else if (playing.length > 0) say(twoHint);
    else workspace.setDecks(2);
  };
  return (
    <div className="studio-segmented" data-size={shown === "booth" ? "booth" : "studio"} role="radiogroup" aria-label="Decks shown">
      <button
        type="button" role="radio" className="studio-segment studio-hold" data-count="2" aria-label="2 decks" aria-checked={decks === 2} tabIndex={decks === 2 ? 0 : -1}
        aria-description={needsHold ? "Hold to confirm" : undefined} data-hint={twoHint} data-command="view.decks" data-holding={two.holding || undefined}
        {...two.props} onKeyDown={(event) => { two.props.onKeyDown(event); onKey(event, 2); }}
      >2{needsHold ? <HoldRing /> : null}</button>
      <button
        type="button" role="radio" className="studio-segment" data-count="4" aria-label="4 decks" aria-checked={decks === 4} tabIndex={decks === 4 ? 0 : -1}
        data-hint="Show decks C, A, B and D" data-command="view.decks" onClick={() => workspace.setDecks(4)} onKeyDown={(event) => onKey(event, 4)}
      >4</button>
    </div>
  );
}

/** With two decks shown, a loaded deck C or D stays loaded and shows here; a click shows four decks again. */
function HiddenDecks() {
  const workspace = useWorkspace();
  const { decks } = useProfileSettings();
  const deckC = useStudio((state) => state.decks[3]);
  const deckD = useStudio((state) => state.decks[4]);
  if (decks === 4) return null;
  const hidden = ([[3, deckC], [4, deckD]] as const).filter(([, slot]) => slot.stage !== "empty");
  if (hidden.length === 0) return null;
  return (
    <div className="hidden-decks">
      {hidden.map(([deck, slot]) => (
        <button
          key={deck} type="button" className="hidden-deck" data-deck={deck} data-playing={slot.transport.playing || undefined}
          data-hint={`Deck ${DECK_LETTER[deck]} is loaded but hidden: show four decks`} onClick={() => workspace.setDecks(4)}
        >
          <span className="deck-chip" data-deck={deck}>{DECK_LETTER[deck]}</span>
          <span className="hidden-deck-title">{slot.track?.title ?? "Loading"}</span>
          {slot.transport.playing ? <Icon name="play" size={10} /> : null}
        </button>
      ))}
    </div>
  );
}

/** "Music is playing · Hold to quit", in place of the bar's right side for five seconds (DESIGN.md, Booth rules: Quit). */
function QuitAsk({ onQuit, onCancel }: { onQuit: () => void; onCancel: () => void }) {
  const say = useHint();
  const button = useRef<HTMLButtonElement>(null);
  useEffect(() => button.current?.focus(), []);
  return (
    <div className="quit-ask" role="alert">
      <Icon name="warning" size={16} />
      <span className="quit-ask-text">Music is playing</span>
      <HoldButton
        ref={button} required className="studio-button quit-hold" onConfirm={onQuit} onCancel={() => say("Hold to quit: music is playing")}
        data-hint="Hold to quit while music is playing"
      >Hold to quit</HoldButton>
      <button type="button" className="studio-button studio-button-ghost" onClick={onCancel}>Keep playing</button>
    </div>
  );
}

/** A quit waiting for a hold: the bar's right side asks for it in place of its controls. */
export interface QuitPrompt {
  readonly onQuit: () => void;
  readonly onCancel: () => void;
}

export interface TopBarProps {
  readonly onHelp: () => void;
  readonly quit?: QuitPrompt | null;
  /** Panels and the sheet on screen now (the Panels menu marks them). */
  readonly openPanels?: ReadonlySet<string>;
}

/**
 * The 48 px bar over every layout: workspace switch (with Booth's chip for a playing set), the clock in the middle, then the deck count, Booth's dimmer and lock, engine health,
 * record, the palette, panels, help and settings.
 */
export function TopBar({ onHelp, quit = null, openPanels = new Set() }: TopBarProps) {
  const workspace = useWorkspace();
  const { commands } = useServices();
  const say = useHint();
  const settings = useProfileSettings();
  const booth = settings.workspace === "booth";
  return (
    <header className="topbar">
      <div className="topbar-start">
        <div className="brand" aria-label="Mint Studio">
          <Logo />
          <span className="brand-name" aria-hidden="true">Mint</span>
        </div>
        <SegmentedControl
          label="Workspace" value={settings.workspace} command="view.workspace.toggle" className="workspace-switch" size={booth ? "booth" : "studio"}
          options={[{ value: "studio", label: "Studio", hint: "Studio: prepare your library, grids, cues and sets" }, { value: "booth", label: "Booth", hint: "Booth: perform with large fixed decks" }]}
          onChange={workspace.setWorkspace}
        />
        <HiddenDecks />
        {booth ? <SetChip booth /> : null}
      </div>
      <ClockDisplay />
      <div className="topbar-end">
        {quit ? <QuitAsk onQuit={quit.onQuit} onCancel={quit.onCancel} /> : (
          <>
            {booth ? (
              <>
                <span className="booth-view-inline">
                  <DeckCountField />
                  <DimSwitch />
                </span>
                <BoothViewMenu />
                <button
                  type="button" className="studio-button studio-button-ghost icon-button lock-button" aria-pressed={settings.boothLocked}
                  aria-label="Lock Booth layout" data-command="view.booth.lock"
                  data-hint={settings.boothLocked ? "Booth layout locked: unlock to move, resize or close panels" : "Booth layout unlocked: lock it so nothing moves"}
                  onClick={() => workspace.setBoothLocked(!settings.boothLocked)}
                ><Icon name={settings.boothLocked ? "lock" : "unlock"} size={16} /></button>
              </>
            ) : <DeckCountField />}
            <span className="topbar-divider" aria-hidden="true" />
            <EngineHealth />
            <RecordButton />
            <span className="topbar-divider" aria-hidden="true" />
            <button
              type="button" className="studio-button studio-button-ghost topbar-button" aria-label="Commands" data-command="view.palette" data-hint="Find and run any command"
              onClick={() => void commands.run("view.palette")}
            >
              <Icon name="search" size={16} /><kbd className="topbar-kbd" aria-hidden="true">{keyOf("view.palette")}</kbd>
            </button>
            <PanelsMenu openPanels={openPanels} />
            <button
              type="button" className="studio-button studio-button-ghost icon-button" aria-label="Keyboard shortcuts" data-command="view.help" data-hint="Keyboard shortcuts"
              {...{ [HELP_TRIGGER]: "" }} onClick={onHelp}
            ><Icon name="help" size={18} /></button>
            {/* In both workspaces, so the right cluster keeps its shape; Booth opens no sheets (DESIGN.md, What each shows), so there it is disabled. */}
            <button
              type="button" className="studio-button studio-button-ghost icon-button" aria-label="Settings" aria-disabled={booth || undefined} data-command="view.settings"
              data-hint="Settings" data-hint-disabled="Settings open in Studio" onClick={() => (booth ? say("Settings open in Studio") : void commands.run("view.settings"))}
            >
              <Icon name="settings" size={18} />
            </button>
          </>
        )}
      </div>
    </header>
  );
}
