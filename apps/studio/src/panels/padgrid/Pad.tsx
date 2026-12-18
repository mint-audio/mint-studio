import { HoldRing, useHold } from "@mint-studio/ui";
import { memo, type DragEvent, type PointerEvent, type Ref } from "react";
import type { PadIndex } from "../../bridge/engine";
import type { LibraryClip } from "../../bridge/library";
import type { PadCell } from "../../state/pads";
import { PadIcon, type PadIconName } from "./PadIcon";
import { beatsText, clipName, clipStems, MODE_LABEL, nameLines, padLook, padName, type KeyCap } from "./padModel";
import type { Wave } from "./padView";

export interface PadProps {
  readonly row: PadIndex;
  readonly column: PadIndex;
  readonly cell: PadCell;
  readonly clip: LibraryClip | null;
  /** Undefined while the mini waveform is being read. */
  readonly wave: Wave | undefined;
  /** The clip catalog is still loading: the name shows a skeleton. */
  readonly naming: boolean;
  readonly tabbable: boolean;
  readonly keyLabel: KeyCap | null;
  /** A capture is writing into this pad. */
  readonly capturing: boolean;
  /** Bars left before a waiting capture fires into this pad; null when none waits. */
  readonly waitBars: number | null;
  /** Capture is armed: the pad is a target. */
  readonly armed: boolean;
  /** This loaded pad waits for a hold before it is replaced. */
  readonly staged: boolean;
  /** A hold on the keyboard (Delete in Booth) is running on this pad. */
  readonly holding: boolean;
  readonly draggable: boolean;
  readonly cellRef: Ref<HTMLDivElement>;
  readonly onPress: (row: PadIndex, column: PadIndex, event: PointerEvent<HTMLDivElement>) => void;
  readonly onRelease: (row: PadIndex, column: PadIndex) => void;
  readonly onFocusPad: (row: PadIndex, column: PadIndex) => void;
  readonly onConfirm: () => void;
  readonly onCancel: () => void;
  readonly onDrop: (row: PadIndex, column: PadIndex, event: DragEvent<HTMLDivElement>) => void;
  readonly onDragStart: (row: PadIndex, column: PadIndex, event: DragEvent<HTMLDivElement>) => void;
  readonly onSettings: ((row: PadIndex, column: PadIndex) => void) | null;
}

const MODE_ICON: Readonly<Record<string, PadIconName>> = { loop: "loop", retrigger: "retrigger", oneshot: "oneshot", gate: "gate" };

/** Bars of a captured clip's waveform, or the clip's beats as ticks when no waveform exists (an imported clip). */
function MiniWave({ wave, beats }: { readonly wave: Wave | undefined; readonly beats: number | null }) {
  if (wave === undefined) return <span className="pad-wave pad-wave-pending" aria-hidden="true" />;
  if (wave === null) {
    const ticks = Math.max(1, Math.min(16, Math.ceil(beats ?? 1)));
    return (
      <span className="pad-wave pad-wave-ticks" aria-hidden="true">
        {Array.from({ length: ticks }, (_, at) => <i key={at} data-bar={at % 4 === 0 || undefined} />)}
      </span>
    );
  }
  const width = wave.length * 3;
  return (
    <svg className="pad-wave" viewBox={`0 0 ${width} 20`} preserveAspectRatio="none" aria-hidden="true" focusable="false">
      <path d={wave.map((level, at) => {
        const height = Math.max(1, level * 18);
        return `M${at * 3 + 1} ${10 - height / 2}v${height}`;
      }).join("")} />
    </svg>
  );
}

function stateIcon(look: ReturnType<typeof padLook>): PadIconName | null {
  switch (look) {
    case "queued": return "queued";
    case "playing": return "playing";
    case "stopping": return "stopping";
    case "failed": return "failed";
    default: return null;
  }
}

/** The clip's name in at most two lines; a name with a separator keeps each side on its own line so near-twins stay apart. */
function PadName({ name }: { readonly name: string }) {
  const lines = nameLines(name);
  if (!lines) return <span className="pad-name-wrap">{name}</span>;
  return <><span className="pad-name-line">{lines[0]}</span><span className="pad-name-line">{lines[1]}</span></>;
}

/** The stems a partial capture holds, one dot each in its stem colour (the clip's name says them in words). */
function StemGlyph({ clip }: { readonly clip: LibraryClip | null }) {
  const stems = clipStems(clip);
  if (!stems) return null;
  return <span className="pad-stems">{stems.map((stem) => <i key={stem} data-stem={stem} />)}</span>;
}

/** A loaded pad's length: the number always, the unit when the pad is wide enough (CSS). */
function LengthText({ beats }: { readonly beats: number }) {
  const text = beatsText(beats);
  const space = text.indexOf(" ");
  return <>{text.slice(0, space)}<span className="pad-unit">{text.slice(space)}</span></>;
}

/**
 * One pad (DESIGN.md, Pad grid: pad states): every state has its own icon and words besides its colour. Progress, countdowns and the
 * blink are drawn by the grid's frame loop into `.pad-ring`, `.pad-status` and `.pad-count`, never by re-rendering.
 */
export const Pad = memo(function Pad(props: PadProps) {
  const { row, column, cell, clip, wave, naming, tabbable, keyLabel, capturing, waitBars, armed, staged, holding, draggable, cellRef } = props;
  const look = padLook(cell);
  const hold = useHold({ required: staged, onConfirm: props.onConfirm, onCancel: props.onCancel });
  const waiting = waitBars !== null && look !== "pending";
  const name = `${padName({ row, column, cell, clip, beat: null, countdown: null }, capturing)}${waiting ? `, capture in ${waitBars} ${waitBars === 1 ? "bar" : "bars"}` : ""}`;
  const icon = stateIcon(look);
  const empty = cell.state === "empty" && look !== "pending";
  const handlers = staged ? hold.props : {
    onPointerDown: (event: PointerEvent<HTMLDivElement>) => props.onPress(row, column, event),
    onPointerUp: () => props.onRelease(row, column),
    onPointerCancel: () => props.onRelease(row, column),
  };
  return (
    <div
      ref={cellRef}
      role="gridcell"
      className="pad"
      tabIndex={tabbable ? 0 : -1}
      aria-label={name}
      aria-description={staged ? "Hold to replace" : undefined}
      data-row={row}
      data-column={column}
      data-look={look}
      data-colour={clip?.colour ?? undefined}
      data-armed={armed && !cell.pending ? (empty ? "empty" : "loaded") : undefined}
      data-staged={staged || undefined}
      data-holding={hold.holding || holding || undefined}
      data-wait={waiting || undefined}
      data-hint={
        waiting ? `Captures here when the deck has played ${waitBars} more ${waitBars === 1 ? "bar" : "bars"} · press to cancel`
          : look === "failed" && cell.failure ? `Failed: ${cell.failure}`
            : empty ? "Empty pad · drop a clip or capture from a deck"
              : staged ? "Hold to replace this pad"
                : `Launch ${clip?.name ?? "the pad"}${props.onSettings ? " · right-click or F2 for its settings" : ""}`
      }
      draggable={draggable}
      onFocus={() => props.onFocusPad(row, column)}
      onDragOver={(event) => {
        event.preventDefault();
        event.dataTransfer.dropEffect = event.dataTransfer.types.includes("application/x-mint-studio-pad") ? "move" : "copy";
      }}
      onDrop={(event) => props.onDrop(row, column, event)}
      onDragStart={(event) => props.onDragStart(row, column, event)}
      onContextMenu={props.onSettings ? (event) => {
        event.preventDefault();
        props.onSettings?.(row, column);
      } : undefined}
      {...handlers}
    >
      <svg className="pad-ring" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true" focusable="false">
        <rect x="1.5" y="1.5" width="97" height="97" rx="8" pathLength="100" />
      </svg>
      {look === "pending" ? (
        <span className="pad-pending" aria-hidden="true">
          <PadIcon name={capturing ? "capture" : "loading"} size={16} />
          <span className="pad-pending-word">{capturing ? "Capturing" : "Loading"}</span>
          <span className="studio-skeleton pad-skeleton" />
        </span>
      ) : waiting ? (
        <span className="pad-pending pad-waiting" aria-hidden="true">
          <PadIcon name="capture" size={16} />
          <span className="pad-pending-word">in {waitBars}<span className="pad-unit"> {waitBars === 1 ? "bar" : "bars"}</span></span>
        </span>
      ) : empty ? (
        <span className="pad-empty" aria-hidden="true">
          <PadIcon name={armed ? "capture" : look === "failed" ? "failed" : "plus"} size={armed ? 18 : 16} />
          {armed ? <span className="pad-empty-label">Capture</span> : look === "failed" ? <span className="pad-empty-label">Failed</span> : null}
        </span>
      ) : (
        <>
          <span className="pad-name" aria-hidden="true" title={clipName(cell, clip)}>
            {naming && cell.clip ? <span className="studio-skeleton pad-name-skeleton" /> : <PadName name={clipName(cell, clip)} />}
          </span>
          <span className="pad-band" aria-hidden="true">
            <MiniWave wave={wave} beats={cell.beats} />
            <span className="pad-foot">
              <StemGlyph clip={clip} />
              {cell.mode && !icon ? <span className="pad-mode" title={MODE_LABEL[cell.mode]}><PadIcon name={MODE_ICON[cell.mode]!} size={12} /></span> : null}
              {icon ? <PadIcon name={icon} size={11} className="pad-state-icon" /> : null}
              <span key={look} className="pad-status">
                {look === "failed" ? "Failed" : look === "loaded" && cell.beats ? <LengthText beats={cell.beats} /> : <><span className="pad-live" /><span className="pad-unit pad-live-of" /></>}
              </span>
              {cell.followTempo === false ? <span className="pad-flag" title="Plays at its own tempo, not the clock's">own</span> : null}
            </span>
          </span>
        </>
      )}
      {keyLabel ? <kbd className="pad-key" aria-hidden="true">{keyLabel.label}</kbd> : null}
      <span className="pad-count" aria-hidden="true"><span /></span>
      {staged || holding ? <HoldRing /> : null}
    </div>
  );
});
