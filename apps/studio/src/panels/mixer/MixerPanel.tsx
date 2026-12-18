import { Slider, StateBlock } from "@mint-studio/ui";
import { useRef, type KeyboardEvent } from "react";
import type { DeckId } from "../../bridge/engine";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore, useStudio } from "../../services";
import { useVisibleDecks, useWorkspaceMode } from "../../workspace/useProfile";
import { MasterPage, PadsPage } from "./DeskPages";
import { MixerMeter, padsPeak } from "./MixerMeter";
import { crossfaderText, isStripPage, mixerPages, numberOf, PAGES, type MixerPage } from "./mixerModel";
import { Strip } from "./Strip";

function PageBar({ page, onPage }: { page: MixerPage; onPage: (page: MixerPage) => void }) {
  const bar = useRef<HTMLDivElement>(null);
  const onKeyDown = (event: KeyboardEvent) => {
    const at = PAGES.findIndex((one) => one.id === page);
    const moves: Record<string, number> = { ArrowRight: at + 1, ArrowDown: at + 1, ArrowLeft: at - 1, ArrowUp: at - 1, Home: 0, End: PAGES.length - 1 };
    if (!(event.key in moves)) return;
    event.preventDefault();
    const next = PAGES[(moves[event.key]! + PAGES.length) % PAGES.length]!;
    onPage(next.id);
    bar.current?.querySelector<HTMLElement>(`[data-page="${next.id}"]`)?.focus();
  };
  return (
    <div ref={bar} className="mx-pages" role="radiogroup" aria-label="Mixer page" onKeyDown={onKeyDown}>
      {PAGES.map((one) => (
        <button
          key={one.id}
          type="button"
          role="radio"
          className="mx-pages-option"
          aria-checked={page === one.id}
          aria-label={one.title}
          data-short={one.short}
          tabIndex={page === one.id ? 0 : -1}
          data-page={one.id}
          data-hint={`Mixer page: ${one.title}`}
          onClick={() => onPage(one.id)}
        >
          <span className="mx-pages-label">{one.label}</span>
        </button>
      ))}
    </div>
  );
}

/** The always-visible bus meters: master (with its clip lamp) and the pad grid's rows. */
function BusMeters() {
  const hasPads = useStudio((state) => state.features.includes("pad_grid"));
  return (
    <div className="mx-bus" role="group" aria-label="Bus meters">
      <span className="mx-bus-meter" title="Master level">
        <span className="mx-bus-label" aria-hidden="true">Mst</span>
        <MixerMeter pick={(frame) => frame?.master} orientation="horizontal" className="mx-meter-master" />
      </span>
      {hasPads ? (
        <span className="mx-bus-meter" title="Pad grid rows (the loudest row)">
          <span className="mx-bus-label" aria-hidden="true">Pads</span>
          <MixerMeter pick={padsPeak} channels={1} orientation="horizontal" className="mx-meter-pads" />
        </span>
      ) : null}
    </div>
  );
}

function Crossfader() {
  const { studio } = useServices();
  const value = useStudio((state) => numberOf(state.controls["mixer.crossfader"], 0));
  return (
    <div className="mx-bottom">
      <div className="mx-xfader" role="group" aria-label="Crossfader">
        <span className="mx-xfader-side" aria-hidden="true">A</span>
        <Slider
          label="Crossfader"
          value={value}
          min={-1}
          max={1}
          step={0.01}
          defaultValue={0}
          variant="fader"
          valueText={crossfaderText(value)}
          onChange={(next) => void studio.command({ cmd: "mixer.crossfader", value: next })}
        />
        <span className="mx-xfader-side" aria-hidden="true">B</span>
      </div>
      <BusMeters />
    </div>
  );
}

function Desk({ decks, page }: { decks: readonly DeckId[]; page: MixerPage }) {
  if (!isStripPage(page)) {
    return <div className="mx-desk mx-desk-page" data-page={page}>{page === "pads" ? <PadsPage /> : <MasterPage />}</div>;
  }
  return (
    <div className="mx-desk" data-strips={decks.length}>
      {decks.map((deck) => <Strip key={deck} deck={deck} page={page} />)}
    </div>
  );
}

/**
 * The mixer: one strip per visible deck in deck order, a page bar that swaps what the strips show beside their faders (or swaps the
 * strips for the pad rows or the master section), and the crossfader with the bus meters. The engine owns every value shown; a control
 * sends a command and shows what the engine answers.
 */
export function MixerPanel() {
  const { engine } = useServices();
  const workspace = useWorkspaceMode();
  const decks = useVisibleDecks();
  const page = useStore(mixerPages, (pages) => pages[workspace]);
  const connection = useStudio((state) => state.connection);
  const reason = useStudio((state) => state.disconnectReason);
  const outputAvailable = useStudio((state) => state.outputAvailable);
  const setPage = (next: MixerPage) => mixerPages.update((pages) => ({ ...pages, [workspace]: next }));

  let body;
  if (connection === "connecting") {
    body = <StateBlock kind="pending" title="Connecting to the engine" detail="The mixer appears when the engine answers." />;
  } else if (connection === "disconnected") {
    body = (
      <StateBlock kind="failed" title="Audio engine disconnected" detail={reason ?? "The engine stopped answering."}>
        <button type="button" className="studio-button" onClick={() => engine.reconnect()}>Retry</button>
      </StateBlock>
    );
  } else if (!outputAvailable) {
    body = <StateBlock kind="unavailable" title="No output device" detail="The engine runs without a device, so nothing is heard. Choose an output in Setup." />;
  } else {
    body = (
      <>
        <PageBar page={page} onPage={setPage} />
        <Desk decks={decks} page={page} />
        <Crossfader />
      </>
    );
  }
  return (
    <PanelBody label="Mixer" className="mixer">
      <div className="mx" data-workspace={workspace} data-decks={decks.length} data-state={connection === "connected" && outputAvailable ? "ready" : connection}>
        {body}
      </div>
    </PanelBody>
  );
}
