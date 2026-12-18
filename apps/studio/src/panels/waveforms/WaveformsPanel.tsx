import type { IDockviewPanelProps } from "dockview-react";
import { useCallback, useEffect, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import type { DeckId } from "../../bridge/engine";
import { EngineGate } from "../../components/EngineGate";
import { Icon } from "../../components/Icon";
import { usePalette } from "../../components/palette";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore, useStudio } from "../../services";
import { useHint } from "../../shell/hints";
import { useLaneDecks, useWorkspaceMode } from "../../workspace/useProfile";
import { preferencesFor } from "../settings/preferences";
import { Lane } from "./Lane";
import {
  COLOUR_MODES, MAX_BEATS, MIN_BEATS, boothStep, laneGrid, referenceBpm, shownBeats, zoomBy, zoomLabel, type ColourMode, type LaneLayout, type LaneSize,
} from "../../components/laneModel";

/** What the panel keeps in its dock parameters, so it is saved with the layout (DESIGN.md: colour modes are saved per layout). */
export interface WaveformsParams {
  /** The colour mode chosen per deck; absent decks use the default (three-band until stems exist, then stems). */
  readonly colours?: Readonly<Partial<Record<string, ColourMode>>>;
  readonly layout?: LaneLayout;
  /** Studio: the focused deck's lane takes the row and the others shrink to strips (for checking a beat grid against the kicks). */
  readonly focusLane?: boolean;
}

function readParams(params: unknown): WaveformsParams {
  if (typeof params !== "object" || params === null) return {};
  const raw = params as Record<string, unknown>;
  const colours = typeof raw.colours === "object" && raw.colours !== null
    ? Object.fromEntries(Object.entries(raw.colours as Record<string, unknown>).filter((entry): entry is [string, ColourMode] => COLOUR_MODES.includes(entry[1] as ColourMode)))
    : {};
  return {
    colours,
    ...(raw.layout === "stacked" || raw.layout === "parallel" ? { layout: raw.layout } : {}),
    ...(raw.focusLane === true ? { focusLane: true } : {}),
  };
}

/**
 * Each lane's size. Booth reserves equal lanes per deck count, loaded or not, so loading or ejecting a deck mid-mix moves nothing
 * (DESIGN.md, Fixed positions). Studio prepares: an empty deck is a one-line drop strip, a lane with a song grows, and the focused deck's
 * lane gets three times the height of the others or, with Focus lane on, all of it while the others shrink to strips.
 */
function laneSizes(lanes: readonly DeckId[], loaded: string, focused: DeckId, booth: boolean, focusLane: boolean): readonly LaneSize[] {
  if (booth) return lanes.map(() => ({ strip: false, weight: 1 }));
  const full = lanes.filter((_, at) => loaded[at] === "1").length;
  return lanes.map((deck, at) => {
    if (loaded[at] !== "1") return { strip: true, weight: 0 };
    if (full < 2) return { strip: false, weight: 1 };
    if (focusLane) return { strip: deck !== focused, weight: 1 };
    return { strip: false, weight: deck === focused ? 3 : 1 };
  });
}

/** Wheel notches (in `deltaY`) per Booth zoom step. */
const BOOTH_NOTCH = 100;

/**
 * The scrolling waveforms (DESIGN.md, Waveforms): one lane per visible deck, A B or A B C D top to bottom, on one time scale with the
 * playhead 40 % from the left. Studio zooms continuously and edits cues; Booth zooms in fixed steps and has no editing handles.
 */
export function WaveformsPanel({ params, api }: Partial<IDockviewPanelProps<WaveformsParams>>) {
  const services = useServices();
  const { studio, view, commands } = services;
  // A lane without its own choice draws in the profile's default colour mode (Settings, Play); "auto" is the built-in default.
  const colourDefault = useStore(preferencesFor(services).state, (state) => state.preferences.waveformColour);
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
  const toolbar = useRef<HTMLDivElement>(null);
  const [toolIndex, setToolIndex] = useState(0);
  const loaded = useStudio((state) => lanes.map((deck) => (state.decks[deck].stage === "empty" ? "0" : "1")).join(""));
  const focusLane = !booth && settings.focusLane === true;
  const grid = laneGrid(layout, laneSizes(lanes, loaded, zoomDeck, booth, focusLane));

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

  /** The toolbar is one Tab stop: arrows, Home and End move between its enabled buttons (roving tabindex). */
  const tools = () => [...(toolbar.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
  const onToolKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const keys: Readonly<Record<string, number>> = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 };
    const buttons = tools();
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (at < 0 || buttons.length === 0) return;
    let next: number;
    if (event.key in keys) next = (at + keys[event.key]! + buttons.length) % buttons.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = buttons.length - 1;
    else return;
    event.preventDefault();
    buttons[next]!.focus();
  };
  const toolProps = (index: number) => ({
    tabIndex: index === toolIndex ? 0 : -1,
    onFocus: () => setToolIndex(index),
  });

  // The roving stop never rests on a disabled button (zoom in at its limit): it moves to the first enabled one.
  useEffect(() => {
    const buttons = [...(toolbar.current?.querySelectorAll<HTMLButtonElement>("button") ?? [])];
    if (buttons[toolIndex]?.disabled) {
      const first = buttons.findIndex((button) => !button.disabled);
      if (first >= 0) setToolIndex(first);
    }
  });

  return (
    <PanelBody label="Waveforms" className="waveforms">
      <EngineGate what="The waveform view" needsOutput={false}>
        <div ref={body} className="wave-body" data-workspace={booth ? "booth" : "studio"} data-layout={layout} data-lanes={lanes.length}>
          <div className="wave-lanes" style={{ gridTemplateRows: grid.template } as CSSProperties}>
            {lanes.map((deck: DeckId, at) => (
              <Lane
                key={deck}
                deck={deck}
                booth={booth}
                palette={palette}
                beats={beats}
                referenceBpm={tempo}
                mode={settings.colours?.[deck] ?? (colourDefault === "auto" ? undefined : colourDefault)}
                onMode={(mode) => save({ ...settings, colours: { ...settings.colours, [deck]: mode } })}
                onZoom={step}
                rows={grid.rows[at]!}
              />
            ))}
          </div>
          <div ref={toolbar} className="wave-controls" role="toolbar" aria-label="Waveform view" aria-orientation="vertical" onKeyDown={onToolKey}>
            <button
              type="button" className="studio-button studio-button-ghost wave-control" aria-label="Zoom in" data-hint="Zoom in: fewer beats across the lanes" {...toolProps(0)}
              disabled={booth ? boothStep(zoomBeats, -1) === null : zoomBeats <= MIN_BEATS} onClick={() => step(-1)}
            >
              <Icon name="zoomIn" size={18} />
            </button>
            <output className="wave-zoom" aria-label={`Zoom: ${zoomLabel(beats, booth)} across`}>{zoomLabel(beats, booth)}</output>
            <button
              type="button" className="studio-button studio-button-ghost wave-control" aria-label="Zoom out" data-hint="Zoom out: more beats across the lanes" {...toolProps(1)}
              disabled={booth ? boothStep(zoomBeats, 1) === null : zoomBeats >= MAX_BEATS} onClick={() => step(1)}
            >
              <Icon name="zoomOut" size={18} />
            </button>
            {booth ? null : (
              <button
                type="button" className="studio-button studio-button-ghost wave-control" aria-pressed={focusLane} {...toolProps(2)}
                aria-label="Focus lane" data-hint={focusLane ? "Focus lane: the focused deck's lane takes the row. Press to show every lane" : "Focus lane: give the focused deck's lane the whole row, to check its grid against the kicks"}
                onClick={() => save({ ...settings, focusLane: !focusLane })}
              >
                <Icon name="wave" size={18} />
              </button>
            )}
            {booth ? null : (
              <button
                type="button" className="studio-button studio-button-ghost wave-control" aria-pressed={layout === "parallel"} {...toolProps(3)}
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
