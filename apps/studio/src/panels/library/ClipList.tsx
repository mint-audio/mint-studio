import { Skeleton, StateBlock } from "@mint-studio/ui";
import { useState, type KeyboardEvent } from "react";
import { PAD_INDICES } from "../../bridge/engine";
import type { LibraryClip } from "../../bridge/library";
import { CLIP_MIME, type DraggedClip } from "../../components/libraryDrag";
import { useServices } from "../../services";
import { padKey } from "../../state/pads";
import { Swatch } from "./cells";
import type { Loaded } from "./useLibraryData";
import type { LibraryActions } from "./useLibraryActions";

const seconds = (clip: LibraryClip) => clip.frames / clip.sample_rate;

/** "1 beat", "16 beats", "1/2 beat" (a fraction of one beat is read as a part of a beat). */
export function beatWords(beats: number): string {
  if (beats > 0 && beats < 1) return `1/${Math.round(1 / beats)} beat`;
  const shown = Math.round(beats * 100) / 100;
  return `${shown} ${shown === 1 ? "beat" : "beats"}`;
}

/** Where a clip came from, in words. */
export function clipOrigin(clip: LibraryClip): string {
  if (clip.origin !== "captured") return "Imported";
  const stems = clip.source?.stems;
  if (!stems || stems === "mix") return "Captured mix";
  return stems.length === 1 ? `Captured ${stems[0]}` : `Captured, ${stems.length} stems`;
}

/**
 * The clip store (DESIGN.md, Library: "Clips"): clips drag onto pads (`clip.load`); Enter or Ctrl+Enter sends the focused clip to the
 * first empty pad, the keyboard's way of dragging.
 */
export function ClipList({ clips, search, onRetry, variant, actions }: {
  clips: Loaded<readonly LibraryClip[]>; search: string; onRetry: () => void; variant: "studio" | "booth"; actions: LibraryActions;
}) {
  const { studio } = useServices();
  const [active, setActive] = useState(0);
  if (clips.kind === "pending") return <Skeleton label="Loading clips" lines={8} />;
  if (clips.kind === "failed") {
    return (
      <StateBlock kind="failed" title={`The library could not list clips: ${clips.code}`} detail={clips.message}>
        <button type="button" className="studio-button" onClick={onRetry}>Retry</button>
      </StateBlock>
    );
  }
  if (clips.value.length === 0) return <StateBlock kind="empty" title="No clips yet" detail="Capture from a deck in the pad grid, and the clip lands here." />;
  const words = search.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const list = words.length === 0 ? clips.value : clips.value.filter((clip) => words.every((word) => clip.name.toLowerCase().includes(word)));
  if (list.length === 0) return <StateBlock kind="empty" title="No results" detail={`No clip name has “${search.trim()}”.`} />;

  const toPad = async (clip: LibraryClip) => {
    if (!studio.has("pad_grid")) return actions.say("This engine does not support the pad grid");
    const pads = studio.state.get().pads;
    const free = PAD_INDICES.flatMap((row) => PAD_INDICES.map((column) => ({ row, column }))).find(({ row, column }) => {
      const pad = pads[padKey(row, column)];
      return pad.state === "empty" && !pad.pending;
    });
    if (!free) return actions.say("Every pad holds a clip: drop the clip on one to replace it");
    const response = await actions.run("Pad grid", "clip.load", { row: free.row, column: free.column, clip: clip.uid });
    if (response.ok) actions.say(`${clip.name} is on pad ${free.row}.${free.column}`);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const move = (to: number) => {
      event.preventDefault();
      setActive(Math.max(0, Math.min(list.length - 1, to)));
    };
    if (event.key === "ArrowDown") return move(active + 1);
    if (event.key === "ArrowUp") return move(active - 1);
    if (event.key === "Home") return move(0);
    if (event.key === "End") return move(list.length - 1);
    if (event.key === "Enter" && list[active]) {
      event.preventDefault();
      void toPad(list[active]!);
    }
  };

  return (
    <div className="lib-clips" data-variant={variant} role="listbox" aria-label="Clips" tabIndex={0} aria-activedescendant={list[active] ? `clip-${list[active]!.uid}` : undefined} onKeyDown={onKeyDown}>
      {list.map((clip, at) => (
        <div
          key={clip.uid}
          id={`clip-${clip.uid}`}
          role="option"
          aria-selected={at === active}
          className="lib-clip"
          draggable
          onClick={() => setActive(at)}
          onDoubleClick={() => void toPad(clip)}
          onDragStart={(event) => {
            event.dataTransfer.effectAllowed = "copy";
            event.dataTransfer.setData(CLIP_MIME, JSON.stringify({ clip: clip.uid } satisfies DraggedClip));
            event.dataTransfer.setData("text/plain", clip.name);
          }}
        >
          <Swatch colour={clip.colour} />
          <span className="lib-title" title={clip.name}>{clip.name}</span>
          <span className="lib-num">{clip.bpm.toFixed(1)} BPM</span>
          <span className="lib-num">{beatWords(clip.beats)}</span>
          <span className="lib-num">{seconds(clip).toFixed(1)} s</span>
          <span className="lib-text lib-clip-origin">{clipOrigin(clip)}</span>
          <button type="button" tabIndex={-1} className="studio-button lib-clip-send" aria-label={`Send ${clip.name} to the first empty pad`} onClick={(event) => { event.stopPropagation(); void toPad(clip); }}>To pad</button>
        </div>
      ))}
    </div>
  );
}
