import { SegmentedControl, StateBlock } from "@mint-studio/ui";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type RefObject } from "react";
import { QUANTIZE_VALUES, type Quantize } from "../../bridge/engine";
import { EngineGate } from "../../components/EngineGate";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore, useStudio } from "../../services";
import { gridQuantize, padKey } from "../../state/pads";
import { useHint } from "../../shell/hints";
import { useWorkspaceMode } from "../../workspace/useProfile";
import { CaptureStrip } from "./CaptureStrip";
import { ClipDrawer } from "./ClipDrawer";
import { usePadActions } from "./clipDrag";
import { PadGrid } from "./PadGrid";
import { PadIcon } from "./PadIcon";
import { KEY_MAP_LABEL, KEY_MAP_MODES, QUANTIZE_LABEL, type PadAt } from "./padModel";
import { PadSettings } from "./PadSettings";
import { padView } from "./padView";
import { PresetMenu } from "./PresetMenu";

/** A quantize choice's words; a narrow header keeps only the number of bars ("2" for "2 bars"). */
function QuantizeText({ value }: { value: Quantize }) {
  const text = QUANTIZE_LABEL[value];
  const space = text.indexOf(" ");
  if (space < 0) return <>{text}</>;
  return <>{text.slice(0, space)}<span className="pad-quantize-unit">{text.slice(space)}</span></>;
}

function QuantizeSelector() {
  const actions = usePadActions();
  const value = useStudio((state) => gridQuantize(state.controls));
  const booth = useWorkspaceMode() === "booth";
  return (
    <SegmentedControl
      label="Launch quantize"
      className="pad-quantize"
      size={booth ? "booth" : "compact"}
      command="grid.quantize"
      value={value}
      onChange={(one) => actions.quantize(one)}
      options={QUANTIZE_VALUES.map((one: Quantize) => ({
        value: one,
        label: <QuantizeText value={one} />,
        ariaLabel: QUANTIZE_LABEL[one],
        hint: `Launches and stops land on the next ${one === "off" ? "block (no quantize)" : QUANTIZE_LABEL[one].toLowerCase()}`,
      }))}
    />
  );
}

function Header({ studio: isStudio, captureAvailable, onSettings }: { studio: boolean; captureAvailable: boolean; onSettings: (pad: PadAt) => void }) {
  const { studio } = useServices();
  const actions = usePadActions();
  const say = useHint();
  const view = padView(studio);
  const keys = useStore(view, (state) => state.keys);
  const drawer = useStore(view, (state) => state.drawer);
  const nextKeys = KEY_MAP_MODES[(KEY_MAP_MODES.indexOf(keys) + 1) % KEY_MAP_MODES.length]!;
  const capturing = useStore(view, (state) => state.capturing);
  return (
    <div className="pad-header">
      <button type="button" className="pad-tool pad-stop-all" aria-label="Stop all pads" data-command="grid.stop_all" data-hint="Stop all pads · Ctrl+. in the grid" onClick={() => actions.stopAll()}>
        <PadIcon name="stop" size={12} />
        <span>Stop all</span>
      </button>
      <QuantizeSelector />
      <button
        type="button"
        className="pad-tool pad-capture-tool"
        aria-label="Capture from a deck"
        aria-pressed={capturing}
        aria-disabled={!captureAvailable || undefined}
        data-hint={captureAvailable ? "Capture from a deck into a pad · Alt+C on a pad" : "Capture from a deck"}
        data-hint-disabled="This engine cannot capture clips"
        onClick={() => (captureAvailable ? actions.armCapture(!capturing) : undefined)}
      >
        <PadIcon name="capture" size={16} />
        <span>Capture</span>
      </button>
      <span className="pad-header-space" />
      <button
        type="button"
        className="pad-tool pad-keys"
        aria-label={`Keyboard pad map: ${KEY_MAP_LABEL[keys]}`}
        data-hint={`Keys play pads while the grid has focus. Now ${KEY_MAP_LABEL[keys]}; press for ${KEY_MAP_LABEL[nextKeys]}`}
        onClick={() => view.update((state) => ({ ...state, keys: nextKeys }))}
      >
        <PadIcon name="keys" size={16} />
        <span>{KEY_MAP_LABEL[keys]}</span>
      </button>
      {isStudio ? (
        <button
          type="button"
          className="pad-tool"
          aria-label="Settings of the focused pad"
          data-hint="Name, colour, launch mode, tempo and gain of the focused pad · F2 or right-click on a pad"
          onClick={() => {
            const focus = view.get().focus;
            if (studio.state.get().pads[padKey(focus.row, focus.column)].state === "empty") say(`Row ${focus.row}, column ${focus.column} is empty: nothing to set`);
            else onSettings(focus);
          }}
        >
          <PadIcon name="more" size={16} />
          <span>Pad</span>
        </button>
      ) : null}
      {isStudio ? <PresetMenu /> : null}
      {isStudio ? (
        <button
          type="button"
          className="pad-tool"
          aria-pressed={drawer}
          aria-label="Clip browser"
          data-hint="Show the library's clips beside the grid"
          onClick={() => view.update((state) => ({ ...state, drawer: !state.drawer }))}
        >
          <PadIcon name="clips" size={16} />
          <span>Clips</span>
        </button>
      ) : null}
    </div>
  );
}

/**
 * Below this width (in rem) the Studio grid with all its row controls and the clip browser do not fit side by side: the row controls then
 * fold to the stop alone while the browser is open, so no pad is ever scrolled out of view.
 */
const FOLD_BELOW_REM = 47;

/** Whether an element is narrower than `rem` root ems, kept current as it resizes. */
function useNarrower(ref: RefObject<HTMLElement | null>, rem: number, watch: boolean): boolean {
  const [narrow, setNarrow] = useState(false);
  useEffect(() => {
    const element = ref.current;
    if (!watch || !element || typeof ResizeObserver === "undefined") return undefined;
    const measure = () => {
      const root = Number.parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
      setNarrow(element.clientWidth < rem * root);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref, rem, watch]);
  return watch && narrow;
}

/** Where the settings popover sits: beside its pad inside the panel, flipped left when the pad is near the right edge. */
function anchorStyle(container: HTMLElement | null, pad: HTMLElement | null): CSSProperties {
  if (!container || !pad) return { top: 0, left: 0 };
  const box = container.getBoundingClientRect();
  const at = pad.getBoundingClientRect();
  const width = 280;
  const right = at.right - box.left + 6;
  const left = right + width > box.width ? Math.max(4, at.left - box.left - width - 6) : right;
  return { top: Math.max(4, Math.min(at.top - box.top, box.height - 340)), left };
}

/**
 * The pad grid (DESIGN.md, Pad grid): Studio prepares (settings, presets, the clip drawer, moving pads); Booth performs with 56 px pads and
 * nothing that edits stored data. Engine state only: every pad shows its latest `clip.state`.
 */
export function PadGridPanel() {
  const { studio } = useServices();
  const workspace = useWorkspaceMode();
  const isStudio = workspace === "studio";
  const connection = useStudio((state) => state.connection);
  const features = useStudio((state) => state.features);
  const view = padView(studio);
  const capturing = useStore(view, (state) => state.capturing);
  const drawer = useStore(view, (state) => state.drawer) && isStudio;
  const settings = useStore(view, (state) => state.settings);
  const waiting = useStore(view, (state) => state.wait !== null);
  // The grid's empty state: no clip on any pad, none on its way, and no capture armed or waiting for its bars.
  const empty = useStudio((state) => Object.values(state.pads).every((cell) => cell.state === "empty" && !cell.pending)) && !capturing && !waiting;
  const container = useRef<HTMLDivElement>(null);
  const [popoverAt, setPopoverAt] = useState<CSSProperties>({});
  const folded = useNarrower(container, FOLD_BELOW_REM, drawer);

  const padElement = useCallback((pad: PadAt) => container.current?.querySelector<HTMLElement>(`[role=gridcell][data-row="${pad.row}"][data-column="${pad.column}"]`) ?? null, []);
  const openSettings = useCallback((pad: PadAt, focusName: boolean) => {
    view.update((state) => ({ ...state, settings: { ...pad, focusName } }));
  }, [view]);
  const closeSettings = useCallback(() => view.update((state) => ({ ...state, settings: null })), [view]);
  const onEmptyPad = useCallback((pad: PadAt) => {
    view.update((state) => ({ ...state, drawer: true, focus: pad }));
    studio.announce(`Choose a clip for row ${pad.row}, column ${pad.column} in the clip browser.`);
  }, [studio, view]);

  useLayoutEffect(() => {
    if (settings) setPopoverAt(anchorStyle(container.current, padElement(settings)));
  }, [padElement, settings]);

  const supported = features.includes("pad_grid");
  const captureAvailable = features.includes("clip_capture");
  const label = isStudio ? "Pad grid" : "Pad grid, performance";

  return (
    <PanelBody label={label} className={`pad-panel pad-panel-${workspace}`}>
      <EngineGate needsOutput={false} what="The pad grid">
        {connection === "connected" && !supported ? (
          <StateBlock kind="unavailable" title="This engine does not support the pad grid" detail="The pad grid needs engine protocol 1.2 with the pad_grid feature. Update the engine to play clips." />
        ) : (
          <div ref={container} className="pad-layout" data-drawer={drawer || undefined}>
            <div className="pad-main" data-variant={workspace} data-folded={folded || undefined} data-capturing={capturing || undefined} data-empty={empty || undefined}>
              <Header studio={isStudio} captureAvailable={captureAvailable} onSettings={(pad) => openSettings(pad, false)} />
              <PadGrid studio={isStudio} onSettings={openSettings} onEmptyPad={onEmptyPad} captureAvailable={captureAvailable} folded={folded} />
              {capturing ? <CaptureStrip /> : null}
              {empty ? (
                <p className="pad-empty-note" role="status">
                  <span className="visually-hidden">All 64 pads are empty. Drop a clip or capture from a deck.</span>
                  <strong aria-hidden="true">Capture or drop a clip</strong>
                  <span aria-hidden="true">Press Capture, then a pad</span>
                </p>
              ) : null}
            </div>
            {drawer ? <ClipDrawer /> : null}
            {isStudio && settings ? (
              <div className="pad-popover-anchor" style={popoverAt}>
                <PadSettings
                  key={padKey(settings.row, settings.column)}
                  pad={settings}
                  focusName={settings.focusName}
                  returnFocus={() => padElement(settings)}
                  onClose={closeSettings}
                />
              </div>
            ) : null}
          </div>
        )}
      </EngineGate>
    </PanelBody>
  );
}
