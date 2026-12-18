import { HoldButton, StateBlock } from "@mint-studio/ui";
import { useEffect, useRef, useState, type DragEvent, type ReactNode, type RefObject } from "react";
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
import { DeckHeader } from "./DeckHeader";
import { DeckLoops } from "./DeckLoops";
import { DeckOverview } from "./DeckOverview";
import { DeckPads } from "./DeckPads";
import { DeckKey, DeckTempo, DeckTrim } from "./DeckTempo";
import { DeckToggles, DeckTransport, EjectButton } from "./DeckTransport";
import { useDeckView } from "./deckView";
import { CueEditor, GridStrip, TrackTools } from "./DeckStudioTools";
import { useDeckAnalysis, useStoredTrack, type DeckAnalysis, type Loadable, type StoredTrack } from "./useDeckData";

const STAGE_LABEL = { load: "Reading the song", split: "Splitting stems", encode: "Saving stems" } as const;

/** How much room the deck has: `l` puts transport, pads and tempo side by side, `m` stacks the transport, `s` stacks everything. */
export type DeckSize = "s" | "m" | "l";

const SIZE_STEPS: Readonly<Record<Workspace, readonly [m: number, l: number]>> = { studio: [380, 600], booth: [340, 470] };

function useDeckSize(root: RefObject<HTMLElement | null>, workspace: Workspace): DeckSize {
  const [width, setWidth] = useState(0);
  useEffect(() => {
    const element = root.current;
    if (!element || typeof ResizeObserver === "undefined") return undefined;
    const observer = new ResizeObserver(([entry]) => { if (entry) setWidth(Math.round(entry.contentRect.width)); });
    observer.observe(element);
    return () => observer.disconnect();
  }, [root]);
  const [m, l] = SIZE_STEPS[workspace];
  return width === 0 || width >= l ? "l" : width >= m ? "m" : "s";
}

/** A drop onto an audible deck waits here for a hold (DESIGN.md, Booth rules: Hold to confirm). */
type PendingDrop =
  | { readonly kind: "library"; readonly uid: Uid; readonly title: string }
  | { readonly kind: "source"; readonly pluginId: string; readonly track: Track };

/** The deck's reserved status text (in the header's third line): a refusal, analysis progress or failure, or where the stems came from. */
function DeckStatus({ slot, analysis, stored }: { slot: DeckSlot; analysis: DeckAnalysis; stored: Loadable<StoredTrack> }) {
  if (slot.stage !== "ready") return <span className="deck-status" data-kind="idle" />;
  if (slot.error) {
    return (
      <span className="deck-status" data-kind="error" role="alert" title={slot.error.message}>
        <span className="deck-status-pill">{slot.error.code}</span>
        <span className="deck-status-text">{slot.error.message}</span>
      </span>
    );
  }
  if (analysis.state === "pending") {
    return <span className="deck-status" data-kind="pending" role="status">Analysing{analysis.fraction === null ? "…" : ` ${Math.round(analysis.fraction * 100)}%`}</span>;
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
  const stems = slot.run ? `Stems ${slot.cached ? "from cache" : `split on ${slot.run.provider.toUpperCase()}`}` : slot.transport.stems ? "Stems ready" : "Mix only";
  return <span className="deck-status" data-kind="idle">{stems}</span>;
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
  const studioMode = workspace === "studio";
  const gridless = slot.grid || slot.transport.bpm !== null ? null : "No beat grid on this deck: beat features need one";
  const cues = stored.state === "ready" ? stored.value.cues : [];
  return (
    <>
      <div className="deck-overview-area">
        <DeckOverview deck={deck} slot={slot} analysis={analysis} stored={cues} />
        {alert}
      </div>
      <div className="deck-perform">
        <DeckTransport deck={deck} slot={slot} gridless={gridless} />
        <DeckPads deck={deck} slot={slot} stored={cues} workspace={workspace} gridless={gridless} />
        <div className="deck-side">
          <DeckLoops deck={deck} slot={slot} gridless={gridless} />
          <DeckToggles deck={deck} slot={slot} gridless={gridless} />
        </div>
        <DeckTempo deck={deck} slot={slot} orientation={size === "s" ? "horizontal" : "vertical"} />
        <div className="deck-tools">
          {studioMode ? <GridStrip deck={deck} slot={slot} stored={stored} /> : null}
          <DeckKey deck={deck} slot={slot} analysis={analysis} />
          {studioMode ? <div className="deck-cluster" role="group" aria-label={`Track, deck ${DECK_LETTER[deck]}`}><TrackTools deck={deck} slot={slot} /></div> : null}
        </div>
      </div>
      {studioMode && view.cueEditor ? <CueEditor deck={deck} slot={slot} stored={stored} /> : null}
    </>
  );
}

/** Deck A–D (DESIGN.md, Deck): the Studio variant prepares (grid, cue names), the Booth variant performs with large targets. */
export function DeckPanel({ deck }: { deck: DeckId }) {
  const { studio, commands, view } = useServices();
  const workspace = useWorkspaceMode();
  const slot = useStudio((state) => state.decks[deck]);
  const audible = useStudio((state) => deckAudible(state, deck));
  const focused = useStore(view, (state) => state.focusDeck === deck);
  const stored = useStoredTrack(slot.stage === "empty" ? null : slot.trackUid);
  const analysis = useDeckAnalysis(deck);
  const root = useRef<HTMLDivElement>(null);
  const size = useDeckSize(root, workspace);
  const [over, setOver] = useState(false);
  const [pending, setPending] = useState<PendingDrop | null>(null);
  const say = useHint();
  const letter = DECK_LETTER[deck];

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

  const body = () => {
    switch (slot.stage) {
      case "empty":
        return <StateBlock kind="empty" title="Load a song" detail={`Drop a track here, or select one in the library and press Enter to load it to deck ${letter}.`} />;
      case "preparing": {
        const title = slot.splitStage ? STAGE_LABEL[slot.splitStage] : "Preparing stems";
        const eta = slot.etaSeconds !== null && slot.etaSeconds > 0 ? ` · about ${Math.ceil(slot.etaSeconds)} s left` : "";
        return <StateBlock kind="pending" title={title} progress={slot.jobId ? Math.round(slot.splitFraction * 100) : undefined} detail={slot.run ? `${slot.run.provider.toUpperCase()} · ${slot.run.device}${eta}` : undefined} />;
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
            <ReadyDeck
              deck={deck} slot={slot} workspace={workspace} size={size} analysis={analysis} stored={stored}
              alert={<DeckAlert deck={deck} slot={slot} pending={pending} onLoad={() => { if (pending) load(pending); }} onCancel={() => setPending(null)} />}
            />
          </EngineGate>
        );
    }
  };

  return (
    <PanelBody label={`Deck ${letter}`} className="deck">
      <div
        ref={root}
        className="deck-frame"
        data-deck={deck}
        data-workspace={workspace}
        data-size={size}
        data-playing={slot.transport.playing || undefined}
        data-over={over || undefined}
        data-focused={focused || undefined}
        onFocus={() => { if (!focused) view.update((state) => ({ ...state, focusDeck: deck })); }}
        onDragOver={(event) => { if (accepts(event)) { event.preventDefault(); setOver(true); } }}
        onDragLeave={() => setOver(false)}
        onDrop={onDrop}
      >
        <DeckHeader deck={deck} slot={slot} analysis={analysis} stored={stored} root={root} status={<DeckStatus slot={slot} analysis={analysis} stored={stored} />}
          actions={slot.stage === "empty" ? null : <>{slot.stage === "ready" ? <DeckTrim deck={deck} slot={slot} analysis={analysis} /> : null}<EjectButton deck={deck} /></>}
        />
        <EngineGate what={`Deck ${letter}`} needsOutput={false}>{body()}</EngineGate>
      </div>
    </PanelBody>
  );
}
