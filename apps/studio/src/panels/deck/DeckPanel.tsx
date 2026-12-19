import { BOOTH_SIZES } from "@mint-studio/theme";
import { HoldButton, StateBlock } from "@mint-studio/ui";
import type { DockviewPanelApi } from "dockview-react";
import { useEffect, useLayoutEffect, useRef, useState, type DragEvent, type FocusEvent, type ReactNode, type RefObject } from "react";
import type { Workspace } from "../../bridge/control";
import type { DeckId } from "../../bridge/engine";
import type { Track } from "../../bridge/host";
import type { Uid } from "../../bridge/library";
import { EngineGate } from "../../components/EngineGate";
import { DECK_LETTER } from "../../components/format";
import { LIBRARY_TRACKS_MIME, type DraggedLibraryTracks } from "../../components/libraryDrag";
import { PanelBody } from "../../components/PanelBody";
import { TRACK_MIME, type DraggedTrack } from "../../components/trackDrag";
import { useServices, useStore, useStudio } from "../../services";
import { deckAudible } from "../../shell/audible";
import { useHint } from "../../shell/hints";
import type { DeckSlot } from "../../state/studio";
import { useWorkspaceMode } from "../../workspace/useProfile";
import { useStemSetup } from "../set/stemSetup";
import { DeckIdent, DeckReadouts, DeckStatusLine, GainBadge } from "./DeckHeader";
import { DeckLoopStrip } from "./DeckLoops";
import { DeckOverview } from "./DeckOverview";
import { BoothModeSwitch, DeckPads, PadModeSelect } from "./DeckPads";
import { BendButton, KeylockButton, TempoButton, TempoFader } from "./DeckTempo";
import { DeckTransport, EjectButton, QuantizeButton, SlipButton } from "./DeckTransport";
import { refusalLabel, stemsState } from "./deckModel";
import { useDeckView } from "./deckView";
import { CueEditor, GridStrip, PrepTools } from "./DeckStudioTools";
import { useDeckAnalysis, useStoredTrack, type DeckAnalysis, type Loadable, type StoredTrack } from "./useDeckData";

const STAGE_LABEL = { load: "Reading the song", split: "Splitting stems", encode: "Saving stems" } as const;

/**
 * How much room the deck has, from the panel's width. Studio `l` puts the readouts beside the title and the tempo fader on the right;
 * Studio `s` stacks. Booth `l` (≥ 476 px, its seven pad modes across) puts transport, pads and tempo side by side; `m` (≥ 340) gives the transport its own row and
 * keeps the tempo beside the pads; `s` (the 252 px minimum) stacks with the mode as a select and the tempo as a row. Booth targets never
 * shrink: under 252 px the panel scrolls sideways instead (DESIGN.md, Layouts).
 */
export type DeckSize = "s" | "m" | "l";

function sizeOf(workspace: Workspace, width: number): DeckSize {
  if (width === 0) return "l";
  if (workspace === "studio") return width >= 620 ? "l" : "s";
  return width >= 476 ? "l" : width >= 340 ? "m" : "s";
}

function useDeckSize(root: RefObject<HTMLElement | null>, workspace: Workspace): DeckSize {
  const [width, setWidth] = useState(0);
  useEffect(() => {
    const element = root.current;
    if (!element || typeof ResizeObserver === "undefined") return undefined;
    const observer = new ResizeObserver(([entry]) => { if (entry) setWidth(Math.round(entry.contentRect.width)); });
    observer.observe(element);
    return () => observer.disconnect();
  }, [root]);
  return sizeOf(workspace, width);
}

/** DESIGN.md, Layouts: a Booth deck is at least four 56 px pads wide; Studio's narrow deck keeps its eight pads at 28 px. */
export const DECK_MIN_WIDTH: Readonly<Record<Workspace, number>> = { booth: BOOTH_SIZES.deck, studio: 280 };

/**
 * Tells the dock how much room the deck needs (DESIGN.md, Layouts: minimums are enforced by the dock): the header and the body's declared
 * height for its layout, never its state (every row is a fixed height), so the decks row grows once to fit and never moves when a song
 * loads; the library gives up the room. Studio's open editor declares a taller body (deck.css), so the row grows while it is open. The
 * deck itself fills whatever the row has. It follows the panel when the dock moves it to another group, and keeps the last minimum while
 * hidden.
 */
function useDockMinimum(dock: DockviewPanelApi | undefined, frame: RefObject<HTMLElement | null>, workspace: Workspace, size: DeckSize, editor: boolean) {
  useEffect(() => {
    const element = frame.current;
    const body = element?.parentElement;
    if (!dock || !element || !body || typeof ResizeObserver === "undefined") return undefined;
    let group = dock.group.api;
    let last = -1;
    const apply = () => {
      const header = element.querySelector<HTMLElement>(":scope > .deck-top");
      const content = element.querySelector<HTMLElement>(":scope > .deck-body");
      if (element.offsetHeight === 0 || !header || !content) return;
      // The group's height less the room the panel body gives the frame now, plus the room the frame needs.
      const style = getComputedStyle(body);
      const room = body.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom);
      const needs = header.offsetHeight + parseFloat(getComputedStyle(element).rowGap) + parseFloat(getComputedStyle(content).minHeight);
      const height = Math.ceil(group.height - room + needs);
      if (height === last) return;
      last = height;
      group.setConstraints({ minimumHeight: height, minimumWidth: DECK_MIN_WIDTH[workspace] });
    };
    const moved = dock.onDidGroupChange(() => {
      group.setConstraints({ minimumHeight: 0, minimumWidth: 0 });
      group = dock.group.api;
      last = -1;
      apply();
    });
    const resized = dock.onDidDimensionsChange(apply);
    const observer = new ResizeObserver(apply);
    observer.observe(element);
    return () => {
      observer.disconnect();
      moved.dispose();
      resized.dispose();
      group.setConstraints({ minimumHeight: 0, minimumWidth: 0 });
    };
  }, [dock, frame, workspace, size, editor]);
}

/**
 * Keeps keyboard focus in the deck when its body changes with its state (loading, preparing, ready, empty): the control that had focus is
 * found again by its name after the change, else the deck's panel takes focus, so focus never falls back to the page. Focus that left the
 * deck on purpose (a click or Tab elsewhere) is left alone.
 */
function useFocusKept(frame: RefObject<HTMLElement | null>, stage: DeckSlot["stage"]) {
  const name = useRef<string | null>(null);
  useLayoutEffect(() => {
    const element = frame.current;
    if (!element) return undefined;
    const onFocusIn = (event: globalThis.FocusEvent) => {
      name.current = event.target instanceof HTMLElement ? event.target.getAttribute("aria-label") : null;
    };
    const onFocusOut = (event: globalThis.FocusEvent) => {
      const to = event.relatedTarget;
      if (to instanceof Node && !element.contains(to)) name.current = null;
    };
    element.addEventListener("focusin", onFocusIn);
    element.addEventListener("focusout", onFocusOut);
    return () => {
      element.removeEventListener("focusin", onFocusIn);
      element.removeEventListener("focusout", onFocusOut);
    };
  }, [frame]);
  useLayoutEffect(() => {
    const element = frame.current;
    const active = document.activeElement;
    if (!element || name.current === null || (active && active !== document.body)) return;
    const same = [...element.querySelectorAll<HTMLElement>("[aria-label]")].find((one) => one.getAttribute("aria-label") === name.current && !one.matches(":disabled"));
    (same ?? element.closest<HTMLElement>("[data-panel-body]"))?.focus({ preventScroll: true });
  }, [frame, stage]);
}

/** A drop onto an audible deck waits here for a hold (DESIGN.md, Booth rules: Hold to confirm). */
type PendingDrop =
  | { readonly kind: "library"; readonly uid: Uid; readonly title: string }
  | { readonly kind: "source"; readonly pluginId: string; readonly track: Track };

/**
 * The deck's reserved status text (the end of the status line): no output device, a refusal, load progress, analysis progress or
 * failure, or where the stems came from.
 */
function DeckStatus({ slot, analysis, stored }: { slot: DeckSlot; analysis: DeckAnalysis; stored: Loadable<StoredTrack> }) {
  const output = useStudio((state) => state.outputAvailable);
  const connected = useStudio((state) => state.connection === "connected");
  const noModel = useStemSetup().missing;
  if (connected && !output && slot.stage !== "empty") {
    return (
      <span className="deck-status" data-kind="error" role="status" title="No output device: the deck plays silently. Choose an output in Setup.">
        <span className="deck-status-pill">No output</span>
        <span className="deck-status-text">Silent: choose an output in Setup</span>
      </span>
    );
  }
  if (slot.stage === "failed") {
    // The deck's body says why and what to do; the status line only marks it, so the sentence is said once.
    return (
      <span className="deck-status" data-kind="error" title={slot.failure?.message}>
        <span className="deck-status-pill">{slot.failure?.component ?? "Deck"}</span>
        <span className="deck-status-text">Could not load</span>
      </span>
    );
  }
  if (slot.stage === "preparing" || slot.stage === "loading") {
    const what = slot.stage === "loading" ? "Handing the song to the engine" : slot.splitStage ? STAGE_LABEL[slot.splitStage] : "Preparing stems";
    const percent = slot.stage === "preparing" && slot.jobId ? ` ${Math.round(slot.splitFraction * 100)}%` : "";
    return <span className="deck-status" data-kind="pending" role="status"><span className="deck-status-text">{what}{percent}…</span></span>;
  }
  if (slot.stage !== "ready") return <span className="deck-status" data-kind="idle" />;
  if (slot.error) {
    return (
      <span className="deck-status" data-kind="error" role="alert" title={`${slot.error.message} (${slot.error.code})`}>
        <span className="deck-status-pill">{refusalLabel(slot.error.code)}</span>
        <span className="deck-status-text">{slot.error.message}</span>
      </span>
    );
  }
  if (analysis.state === "pending") {
    return <span className="deck-status" data-kind="pending" role="status"><span className="deck-status-text">Analysing{analysis.fraction === null ? "…" : ` ${Math.round(analysis.fraction * 100)}%`}</span></span>;
  }
  const failed = analysis.state === "failed" ? { what: "Analysis", message: analysis.message } : stored.state === "failed" ? { what: "Library", message: stored.message } : null;
  if (failed) {
    return (
      <span className="deck-status" data-kind="error" role="alert" title={failed.message}>
        <span className="deck-status-pill">{failed.what}</span>
        <span className="deck-status-text">{failed.message}</span>
      </span>
    );
  }
  const { status, reason } = stemsState(slot, noModel);
  return <span className="deck-status" data-kind="idle"><span className="deck-status-text" title={reason ?? status}>{status}</span></span>;
}

/**
 * Questions that need an action over the overview, so nothing below moves: a drop onto an audible deck waits for a hold, and a deck
 * whose stems are not split offers Split.
 */
function DeckAlert({ deck, slot, pending, onLoad, onCancel }: { deck: DeckId; slot: DeckSlot; pending: PendingDrop | null; onLoad: () => void; onCancel: () => void }) {
  const { studio } = useServices();
  const say = useHint();
  const letter = DECK_LETTER[deck];
  if (pending) {
    const title = pending.kind === "library" ? pending.title : pending.track.title;
    return (
      <div className="deck-alert" role="group" aria-label={`Load onto deck ${letter}`}>
        <HoldButton className="studio-button deck-button" required onConfirm={onLoad} onCancel={() => say(`Hold to load onto deck ${letter}`)} aria-label={`Hold to load "${title}" onto deck ${letter}, which is playing`}>
          <span className="deck-alert-text">Hold to load “{title}”</span>
        </HoldButton>
        <button type="button" className="studio-button studio-button-ghost deck-button" onClick={onCancel}>Keep playing</button>
      </div>
    );
  }
  if (slot.error?.code === "stems_not_ready") {
    return (
      <div className="deck-alert" role="alert">
        <span className="deck-alert-text">Split stems first: {slot.error.message}</span>
        <button type="button" className="studio-button deck-button" onClick={() => void studio.retryLoad(deck)}>Split</button>
      </div>
    );
  }
  return null;
}

function ReadyDeck({ deck, slot, workspace, size, analysis, stored, alert }: {
  deck: DeckId; slot: DeckSlot; workspace: Workspace; size: DeckSize; analysis: DeckAnalysis; stored: Loadable<StoredTrack>; alert: ReactNode;
}) {
  const [view] = useDeckView(deck);
  const gridless = slot.grid || slot.transport.bpm !== null ? null : "No beat grid on this deck: beat features need one";
  const cues = stored.state === "ready" ? stored.value.cues : [];
  const pads = <DeckPads deck={deck} slot={slot} stored={cues} analysis={analysis} workspace={workspace} gridless={gridless} />;
  const transport = <DeckTransport deck={deck} slot={slot} gridless={gridless} />;
  const q = <QuantizeButton deck={deck} slot={slot} gridless={gridless} />;
  const slip = <SlipButton deck={deck} slot={slot} />;
  const keylock = <KeylockButton deck={deck} slot={slot} />;
  const loops = <DeckLoopStrip deck={deck} slot={slot} gridless={gridless} />;
  const letter = DECK_LETTER[deck];

  if (workspace === "booth") {

    if (size === "s") {
      return (
        <div className="deck-play" data-layout="booth-s">
          {transport}
          <div className="deck-modebar">
            <PadModeSelect deck={deck} workspace={workspace} />
            {q}{slip}{keylock}
          </div>
          {pads}
          <div className="deck-loops">{loops}</div>
          <div className="deck-tempo" data-orientation="horizontal" role="group" aria-label={`Tempo, deck ${letter}`}>
            <BendButton deck={deck} direction={-1} />
            <TempoButton deck={deck} slot={slot} />
            <TempoFader deck={deck} slot={slot} orientation="horizontal" />
            <BendButton deck={deck} direction={1} />
          </div>
        </div>
      );
    }
    // The fader takes the whole height of its column, the bends beside it (Booth m has no room for key lock on the loop strip: it ends
    // the pad mode row instead).
    const tempo = (
      <div className="deck-tempo" data-orientation="vertical" role="group" aria-label={`Tempo, deck ${letter}`}>
        <TempoFader deck={deck} slot={slot} orientation="vertical" />
        <div className="deck-bends"><BendButton deck={deck} direction={1} /><BendButton deck={deck} direction={-1} /></div>
      </div>
    );
    return size === "l" ? (
      <div className="deck-play" data-layout="booth-l">
        <BoothModeSwitch deck={deck} />
        {transport}
        {pads}
        {tempo}
        <div className="deck-loops">{loops}<div className="deck-cluster">{q}{slip}{keylock}</div></div>
      </div>
    ) : (
      <div className="deck-play" data-layout="booth-m">
        <div className="deck-transport-row">{transport}{q}{slip}</div>
        <BoothModeSwitch deck={deck} compact after={keylock} />
        {pads}
        {tempo}
        <div className="deck-loops">{loops}</div>
      </div>
    );
  }

  const editor = view.editor === "cues" ? <CueEditor deck={deck} slot={slot} stored={stored} />
    : view.editor === "grid" ? <GridStrip deck={deck} slot={slot} stored={stored} /> : null;
  const modebar = <div className="deck-modebar"><PadModeSelect deck={deck} workspace={workspace} />{q}{slip}{size === "s" ? keylock : null}</div>;
  const prep = <PrepTools deck={deck} slot={slot} />;
  const tempoTools = (
    <div className="deck-tempo" data-orientation={size === "l" ? "vertical" : "horizontal"} role="group" aria-label={`Tempo, deck ${letter}`}>
      <TempoButton deck={deck} slot={slot} />
      <TempoFader deck={deck} slot={slot} orientation={size === "l" ? "vertical" : "horizontal"} />
      {size === "l" ? keylock : null}
    </div>
  );
  // Studio l: the overview over transport and modes, pads, the loop strip with the prep tools; the tempo on the right. Studio s (the
  // narrow decks of four): no overview (the waveform lanes have one), one row of eight pads, the prep tools beside the tempo.
  return size === "l" ? (
    <div className="deck-play" data-layout="studio-l" data-editor={editor ? true : undefined}>
      <div className="deck-overview-area">
        <DeckOverview deck={deck} slot={slot} analysis={analysis} stored={cues} workspace={workspace} />
        {alert}
      </div>
      <div className="deck-transport-row">{transport}{modebar}</div>
      {editor ?? <>{pads}<div className="deck-loops">{loops}{prep}</div></>}
      {tempoTools}
    </div>
  ) : (
    <div className="deck-play" data-layout="studio-s" data-editor={editor ? true : undefined}>
      <div className="deck-transport-row">{transport}{alert}</div>
      {modebar}
      {editor ?? <>{pads}<div className="deck-loops">{loops}</div></>}
      <div className="deck-tools">{tempoTools}{prep}</div>
    </div>
  );
}

/** While the song is on its way to the engine: the transport in place (refusing, with the reason) and the progress where the pads go. */
function PendingDeck({ deck, slot, title, detail, progress }: { deck: DeckId; slot: DeckSlot; title: string; detail?: string | undefined; progress?: number | undefined }) {
  return (
    <div className="deck-play" data-layout="pending">
      <DeckTransport deck={deck} slot={slot} gridless={null} pending={`${title}: play works as soon as the engine has the song`} />
      <StateBlock kind="pending" title={title} progress={progress} detail={detail} />
    </div>
  );
}

/** Deck A–D (DESIGN.md, Deck): the Studio variant prepares (grid, cue names), the Booth variant performs with large targets. */
export function DeckPanel({ deck, dock }: { deck: DeckId; dock?: DockviewPanelApi | undefined }) {
  const { studio, commands, view } = useServices();
  const workspace = useWorkspaceMode();
  const slot = useStudio((state) => state.decks[deck]);
  const audible = useStudio((state) => deckAudible(state, deck));
  const focused = useStore(view, (state) => state.focusDeck === deck);
  const stored = useStoredTrack(slot.stage === "empty" ? null : slot.trackUid);
  const analysis = useDeckAnalysis(deck);
  const root = useRef<HTMLDivElement>(null);
  const size = useDeckSize(root, workspace);
  // Studio's open editor (grid, cue names) asks the dock for its rows, so its controls show without scrolling a sliver of the deck.
  const editing = useDeckView(deck)[0].editor !== null && workspace === "studio" && slot.stage === "ready";
  useDockMinimum(dock, root, workspace, size, editing);
  useFocusKept(root, slot.stage);
  const [over, setOver] = useState(false);
  const [pending, setPending] = useState<PendingDrop | null>(null);
  const say = useHint();
  const letter = DECK_LETTER[deck];
  const stemSetup = useStemSetup();

  const load = (drop: PendingDrop) => {
    setPending(null);
    if (drop.kind === "library") void commands.run("deck.load", { deck, track: drop.uid }).then((response) => { if (!response.ok) studio.fail(`Deck ${letter}`, response.error.message); });
    else void studio.loadTrack(deck, drop.pluginId, drop.track);
  };

  const accepts = (event: DragEvent) => event.dataTransfer.types.includes(LIBRARY_TRACKS_MIME) || event.dataTransfer.types.includes(TRACK_MIME);
  const onDrop = (event: DragEvent) => {
    event.preventDefault();
    setOver(false);
    const library = event.dataTransfer.getData(LIBRARY_TRACKS_MIME);
    const source = event.dataTransfer.getData(TRACK_MIME);
    let drop: PendingDrop | null = null;
    if (library) {
      const uid = (JSON.parse(library) as DraggedLibraryTracks).tracks[0];
      if (uid) drop = { kind: "library", uid, title: event.dataTransfer.getData("text/plain").split("\n")[0] ?? "the track" };
    } else if (source) {
      const { pluginId, track } = JSON.parse(source) as DraggedTrack;
      drop = { kind: "source", pluginId, track };
    }
    if (!drop) return;
    if (audible) {
      setPending(drop);
      say(`Hold to load onto deck ${letter}: it is playing`);
    } else load(drop);
  };

  const alert = <DeckAlert deck={deck} slot={slot} pending={pending} onLoad={() => { if (pending) load(pending); }} onCancel={() => setPending(null)} />;
  const edited = stored.state === "ready" && stored.value.grid !== null;
  /** The narrow Booth deck shows the tempo percent by its fader, so the key, BPM and time keep their size in the readouts row. */
  const narrowBooth = workspace === "booth" && size === "s";
  /** A control that takes focus is scrolled into the panel's view, so keyboard focus never lands on something hidden. */
  const reveal = (event: FocusEvent<HTMLElement>) => {
    if (!focused) view.update((state) => ({ ...state, focusDeck: deck }));
    if (event.target !== event.currentTarget) event.target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  };

  const body = () => {
    switch (slot.stage) {
      case "empty":
        // The one call to action for an empty deck (the waveform lane only says it is a drop target): it puts the cursor in the library
        // search, where Enter on a song loads it onto a free deck.
        return (
          <StateBlock kind="empty" title="Load a song" detail="Drop a track here, or select one in the library and press Enter.">
            <button
              type="button"
              className="studio-button deck-button"
              data-command="view.search"
              onClick={() => void commands.run("view.search")}
            >
              Find a song
            </button>
          </StateBlock>
        );
      case "preparing": {
        const title = slot.splitStage ? STAGE_LABEL[slot.splitStage] : "Preparing stems";
        const eta = slot.etaSeconds !== null && slot.etaSeconds > 0 ? ` · about ${Math.ceil(slot.etaSeconds)} s left` : "";
        return <PendingDeck deck={deck} slot={slot} title={title} progress={slot.jobId ? Math.round(slot.splitFraction * 100) : undefined} detail={slot.run ? `${slot.run.provider.toUpperCase()} · ${slot.run.device}${eta}` : undefined} />;
      }
      case "loading":
        return <PendingDeck deck={deck} slot={slot} title="Loading track" detail="Handing the song to the engine." />;
      case "failed":
        // Without a stem model a retry would fail the same way: the way out is Setup.
        return stemSetup.missing ? (
          <StateBlock kind="failed" title="No stem model installed" detail={`Deck ${letter} cannot split “${slot.track?.title ?? "the song"}” until a stem model is installed.`}>
            <button type="button" className="studio-button" onClick={stemSetup.open}>Open stem setup</button>
            <button type="button" className="studio-button" onClick={() => void studio.eject(deck)}>Eject</button>
          </StateBlock>
        ) : (
          <StateBlock kind="failed" title={`${slot.failure?.component ?? "Deck"} could not load the song`} detail={slot.failure?.message}>
            <button type="button" className="studio-button" onClick={() => void studio.retryLoad(deck)}>Retry</button>
            <button type="button" className="studio-button" onClick={() => void studio.eject(deck)}>Eject</button>
          </StateBlock>
        );
      case "ready":
        return (
          <ReadyDeck deck={deck} slot={slot} workspace={workspace} size={size} analysis={analysis} stored={stored} alert={workspace === "studio" ? alert : null} />
        );
    }
  };

  return (
    <PanelBody label={`Deck ${letter}`} className={`deck deck-${workspace}`}>
      <div
        ref={root}
        className="deck-frame"
        data-deck={deck}
        data-workspace={workspace}
        data-size={size}
        data-ready={slot.stage === "ready" || undefined}
        data-editor={editing || undefined}
        data-playing={slot.transport.playing || undefined}
        data-over={over || undefined}
        data-focused={focused || undefined}
        onFocus={reveal}
        onDragOver={(event) => { if (accepts(event)) { event.preventDefault(); setOver(true); } }}
        onDragLeave={() => setOver(false)}
        onDrop={onDrop}
      >
        <header className="deck-top">
          <DeckIdent deck={deck} slot={slot} stored={stored} />
          <DeckReadouts
            deck={deck} slot={slot} analysis={analysis} root={root} edited={edited} percentInBox={workspace === "studio"}
            tempo={workspace === "booth" && !narrowBooth ? <TempoButton deck={deck} slot={slot} /> : null}
          />
          <DeckStatusLine deck={deck} slot={slot} gain={<GainBadge slot={slot} analysis={analysis} />} status={<DeckStatus slot={slot} analysis={analysis} stored={stored} />} />
          <div className="deck-actions"><EjectButton deck={deck} empty={slot.stage === "empty"} /></div>
          {workspace === "booth" ? <div className="deck-alert-host">{alert}</div> : null}
        </header>
        <div className="deck-body"><EngineGate what={`Deck ${letter}`} needsOutput={false}>{body()}</EngineGate></div>
      </div>
    </PanelBody>
  );
}
