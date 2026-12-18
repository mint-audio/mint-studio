import type { IDockviewPanelProps } from "dockview-react";
import { useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import type { DeckId } from "../../bridge/engine";
import { EngineGate } from "../../components/EngineGate";
import { Icon } from "../../components/Icon";
import { usePalette } from "../../components/palette";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore } from "../../services";
import { useHint } from "../../shell/hints";
import { useLaneDecks, useWorkspaceMode } from "../../workspace/useProfile";
import { Lane } from "./Lane";
import {
  COLOUR_MODES, MAX_BEATS, MIN_BEATS, boothStep, referenceBpm, shownBeats, zoomBy, zoomLabel, type ColourMode, type LaneLayout,
} from "./laneModel";

/** What the panel keeps in its dock parameters, so it is saved with the layout (DESIGN.md: colour modes are saved per layout). */
export interface WaveformsParams {
  /** The colour mode chosen per deck; absent decks use the default (three-band until stems exist, then stems). */
  readonly colours?: Readonly<Partial<Record<string, ColourMode>>>;
  readonly layout?: LaneLayout;
}

function readParams(params: unknown): WaveformsParams {
  if (typeof params !== "object" || params === null) return {};
  const raw = params as Record<string, unknown>;
  const colours = typeof raw.colours === "object" && raw.colours !== null
    ? Object.fromEntries(Object.entries(raw.colours as Record<string, unknown>).filter((entry): entry is [string, ColourMode] => COLOUR_MODES.includes(entry[1] as ColourMode)))
    : {};
  return { colours, ...(raw.layout === "stacked" || raw.layout === "parallel" ? { layout: raw.layout } : {}) };
}

/** Grid rows of each lane's parts: stacked keeps a lane's detail and overview together; parallel puts every detail view together. */
function laneRows(layout: LaneLayout, count: number, at: number) {
  if (layout === "parallel") return { rail: `${at + 1}`, detail: `${at + 1}`, overview: `${count + at + 1}`, tag: `${count + at + 1}` };
  return { rail: `${at * 2 + 1} / span 2`, detail: `${at * 2 + 1}`, overview: `${at * 2 + 2}`, tag: null };
}

/** Wheel notches (in `deltaY`) per Booth zoom step. */
const BOOTH_NOTCH = 100;

/**
 * The scrolling waveforms (DESIGN.md, Waveforms): one lane per visible deck, A B or A B C D top to bottom, on one time scale with the
 * playhead 40 % from the left. Studio zooms continuously and edits cues; Booth zooms in fixed steps and has no editing handles.
 */
export function WaveformsPanel({ params, api }: Partial<IDockviewPanelProps<WaveformsParams>>) {
  const { studio, view, commands } = useServices();
  const hint = useHint();
  const palette = usePalette();
  const booth = useWorkspaceMode() === "booth";
  const lanes = useLaneDecks();
  const [settings, setSettings] = useState<WaveformsParams>(() => readParams(params));
  const layout: LaneLayout = booth ? "stacked" : settings.layout ?? "stacked";
  const zoomDeck = useStore(view, (state) => (state.focusDeck !== null && lanes.includes(state.focusDeck) ? state.focusDeck : lanes[0]!));
  const zoomBeats = useStore(view, (state) => state.zoomBeats[zoomDeck]);
  const beats = shownBeats(zoomBeats, booth);
  const body = useRef<HTMLDivElement>(null);

  const save = (next: WaveformsParams) => {
    setSettings(next);
    api?.updateParameters({ ...next });
  };

  const tempo = useCallback(() => {
    const state = studio.state.get();
    return referenceBpm(state.clock?.bpm ?? null, lanes.map((deck) => state.decks[deck].transport.bpm));
  }, [studio, lanes]);

  const setZoom = useCallback((next: number) => {
    void commands.run("view.waveform.zoom", { beats: next }).then((answer) => {
      if (!answer.ok) hint(answer.error.message);
    });
  }, [commands, hint]);

  /** One step in (`-1`) or out (`+1`): Booth's fixed steps, Studio's √2. */
  const step = useCallback((direction: -1 | 1) => {
    const current = view.get().zoomBeats[zoomDeck];
    const next = booth ? boothStep(current, direction) : zoomBy(current, direction > 0 ? Math.SQRT2 : Math.SQRT1_2);
    if (next === null || next === current) hint(direction < 0 ? "Zoomed in as far as it goes" : "Zoomed out as far as it goes");
    else setZoom(next);
  }, [booth, hint, setZoom, view, zoomDeck]);

  useEffect(() => {
    const element = body.current;
    if (!element) return;
    let notches = 0;
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      if (booth) {
        notches += event.deltaY;
        if (Math.abs(notches) < BOOTH_NOTCH) return;
        const direction = notches > 0 ? 1 : -1;
        notches = 0;
        step(direction);
        return;
      }
      const current = view.get().zoomBeats[zoomDeck];
      const next = zoomBy(current, 2 ** (event.deltaY / 400));
      if (next !== current) setZoom(next);
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, [booth, setZoom, step, view, zoomDeck]);

  const rowsTemplate = layout === "parallel"
    ? `repeat(${lanes.length}, minmax(0, 1fr)) repeat(${lanes.length}, var(--wave-overview))`
    : `repeat(${lanes.length}, minmax(0, 1fr) var(--wave-overview))`;

  return (
    <PanelBody label="Waveforms" className="waveforms">
      <EngineGate what="The waveforms" needsOutput={false}>
        <div ref={body} className="wave-body" data-workspace={booth ? "booth" : "studio"} data-layout={layout} data-lanes={lanes.length}>
          <div className="wave-lanes" style={{ gridTemplateRows: rowsTemplate } as CSSProperties}>
            {lanes.map((deck: DeckId, at) => (
              <Lane
                key={deck}
                deck={deck}
                booth={booth}
                palette={palette}
                beats={beats}
                referenceBpm={tempo}
                mode={settings.colours?.[deck]}
                onMode={(mode) => save({ ...settings, colours: { ...settings.colours, [deck]: mode } })}
                onZoom={step}
                rows={laneRows(layout, lanes.length, at)}
              />
            ))}
          </div>
          <div className="wave-controls" role="toolbar" aria-label="Waveform view" aria-orientation="vertical">
            <button
              type="button" className="studio-button studio-button-ghost wave-control" aria-label="Zoom in" data-hint="Zoom in: fewer beats across the lanes"
              disabled={booth ? boothStep(zoomBeats, -1) === null : zoomBeats <= MIN_BEATS} onClick={() => step(-1)}
            >
              <Icon name="zoomIn" size={18} />
            </button>
            <output className="wave-zoom" aria-label={`Zoom: ${zoomLabel(beats, booth)} across`}>{zoomLabel(beats, booth).replace(" ", "\n")}</output>
            <button
              type="button" className="studio-button studio-button-ghost wave-control" aria-label="Zoom out" data-hint="Zoom out: more beats across the lanes"
              disabled={booth ? boothStep(zoomBeats, 1) === null : zoomBeats >= MAX_BEATS} onClick={() => step(1)}
            >
              <Icon name="zoomOut" size={18} />
            </button>
            {booth ? null : (
              <button
                type="button" className="studio-button studio-button-ghost wave-control wave-layout" aria-pressed={layout === "parallel"}
                aria-label="Parallel lanes" data-hint={layout === "parallel" ? "Parallel: detail views together, overviews below. Press for stacked lanes" : "Stacked: each lane with its overview. Press for parallel lanes"}
                onClick={() => save({ ...settings, layout: layout === "parallel" ? "stacked" : "parallel" })}
              >
                <Icon name="layout" size={18} />
              </button>
            )}
          </div>
        </div>
      </EngineGate>
    </PanelBody>
  );
}
