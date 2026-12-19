import { MenuButton, Slider, StateBlock, type MenuEntry } from "@mint-studio/ui";
import { useEffect, useRef } from "react";
import type { DeckId } from "../../bridge/engine";
import { Icon } from "../../components/Icon";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore, useStudio } from "../../services";
import { useHint } from "../../shell/hints";
import { useVisibleDecks, useWorkspaceMode } from "../../workspace/useProfile";
import { MasterPage, PadsPage } from "./DeskPages";
import { MixerMeter, padsPeak } from "./MixerMeter";
import { control, crossfaderText, isStripPage, mixerPages, numberOf, PAGES, xfadeSide, type MixerPage } from "./mixerModel";
import { Strip } from "./Strip";

/** The page switch: a menu button left of the crossfader, so every strip keeps its full height for the fader. */
function PageMenu({ page, onPage, large }: { page: MixerPage; onPage: (page: MixerPage) => void; large: boolean }) {
  const current = PAGES.find((one) => one.id === page) ?? PAGES[0]!;
  const items: MenuEntry[] = PAGES.map((one) => ({ id: one.id, label: one.title, checked: one.id === page, radio: true, hint: `Mixer page: ${one.title}`, onSelect: () => onPage(one.id) }));
  return (
    <MenuButton label={`Mixer page: ${current.title}`} items={items} className="mx-key mx-page-menu" placement="top-start" large={large} hint={`Mixer page: ${current.title}. Choose what the strips show`}>
      <span className="mx-page-menu-label">{current.label}</span>
      <Icon name="right" size={12} className="mx-page-menu-chevron" />
    </MenuButton>
  );
}

/**
 * The bus meters at the end of the bottom row, each named in words beside its bars: the master (both channels, with its clip lamp)
 * and the pad grid's rows (the loudest row; each row's own meter is on the Pads page).
 */
function BusMeters() {
  const hasPads = useStudio((state) => state.features.includes("pad_grid"));
  return (
    <div className="mx-bus" role="group" aria-label="Bus meters">
      <span className="mx-bus-meter" title="Master level, with the clip lamp">
        <span className="mx-bus-label">Master</span>
        <MixerMeter pick={(frame) => frame?.master} orientation="horizontal" className="mx-meter-master" />
      </span>
      {hasPads ? (
        <span className="mx-bus-meter" title="Pad grid rows (the loudest row)">
          <span className="mx-bus-label">Pads</span>
          <MixerMeter pick={padsPeak} channels={1} orientation="horizontal" className="mx-meter-pads" />
        </span>
      ) : null}
    </div>
  );
}

/**
 * The crossfader. Every deck starts through (the engine's default assign, docs/engine-protocol.md), so a crossfader with no loaded deck on
 * either side moves nothing: then it is marked, says so in its hint and spoken value, and a move says so in the hint bar.
 */
function Crossfader({ decks }: { decks: readonly DeckId[] }) {
  const { studio } = useServices();
  const hint = useHint();
  const value = useStudio((state) => numberOf(state.controls["mixer.crossfader"], 0));
  const unassigned = useStudio((state) => {
    const loaded = decks.filter((deck) => state.decks[deck].stage === "ready");
    return loaded.length > 0 && loaded.every((deck) => xfadeSide(state.controls[control(deck, "xfade")]) === "center");
  });
  const warning = "No deck is on the crossfader, so it changes nothing: put one deck on A and one on B under the channel faders";
  // Said when the crossfader moves (drag, keys, a mapping) while nothing is on it, not on every render.
  const said = useRef(value);
  useEffect(() => {
    if (value === said.current) return;
    said.current = value;
    if (unassigned) hint(warning);
  }, [value, unassigned, hint, warning]);
  return (
    <div className="mx-xfader" role="group" aria-label="Crossfader" data-unassigned={unassigned || undefined} data-hint={unassigned ? warning : "Crossfader"}>
      <span className="mx-xfader-side" aria-hidden="true">A</span>
      <Slider
        label="Crossfader"
        value={value}
        min={-1}
        max={1}
        step={0.01}
        defaultValue={0}
        variant="fader"
        valueText={unassigned ? `${crossfaderText(value)}. No deck is on the crossfader` : crossfaderText(value)}
        onChange={(next) => void studio.command({ cmd: "mixer.crossfader", value: next })}
      />
      <span className="mx-xfader-side" aria-hidden="true">B</span>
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
 * Without an output device nothing is heard, but every level still goes to the engine, so the mixer stays usable under this notice
 * and its button opens the audio settings.
 */
function NoOutputNotice() {
  const { commands } = useServices();
  return (
    <div className="mx-notice" role="status">
      <Icon name="warning" size={14} />
      <span className="mx-notice-text" title="No output device. Nothing is heard; the mixer still sets every level."><strong>No output device.</strong> Nothing is heard; the mixer still sets every level.</span>
      <button type="button" className="studio-button mx-notice-button" onClick={() => void commands.run("view.settings", {})}>Open audio settings</button>
    </div>
  );
}

/**
 * The mixer: one strip per visible deck in deck order, and below them the page switch (what the strips show beside their faders,
 * or the pad rows or the master section in their place), the crossfader and the bus meters. The engine owns every value shown; a
 * control sends a command and shows what the engine answers.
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
  } else {
    body = (
      <>
        {outputAvailable ? null : <NoOutputNotice />}
        <Desk decks={decks} page={page} />
        <div className="mx-bottom">
          <PageMenu page={page} onPage={setPage} large={workspace === "booth"} />
          <Crossfader decks={decks} />
          <BusMeters />
        </div>
      </>
    );
  }
  return (
    <PanelBody label="Mixer" className="mixer">
      <div className="mx" data-workspace={workspace} data-decks={decks.length} data-state={connection === "connected" ? "ready" : connection} data-output={outputAvailable ? undefined : "none"}>
        {body}
      </div>
    </PanelBody>
  );
}
