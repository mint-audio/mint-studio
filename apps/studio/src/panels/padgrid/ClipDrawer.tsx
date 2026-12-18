import { StateBlock } from "@mint-studio/ui";
import { useEffect, useMemo, useState } from "react";
import type { LibraryClip } from "../../bridge/library";
import { VirtualList } from "../../components/VirtualList";
import { useServices, useStore } from "../../services";
import { setClipDrag, usePadActions } from "./clipDrag";
import { PadIcon } from "./PadIcon";
import { beatsText } from "./padModel";
import { libraryLists, padView } from "./padView";

const matches = (clip: LibraryClip, words: readonly string[]) => {
  const text = `${clip.name} ${clip.origin} ${clip.colour ?? ""}`.toLowerCase();
  return words.every((word) => text.includes(word));
};

/**
 * The clip browser in the pad grid's side drawer (Studio): the library's clips with search. Drag one onto a pad, or press Enter (or Load)
 * to load it into the focused pad: the keyboard equivalent of the drag.
 */
export function ClipDrawer() {
  const { studio, library } = useServices();
  const actions = usePadActions();
  const view = padView(studio);
  const search = useStore(view, (state) => state.clipSearch);
  const focus = useStore(view, (state) => state.focus);
  const list = libraryLists(library).clips;
  const clips = useStore(list.state, (state) => state);
  const [active, setActive] = useState(0);
  useEffect(() => list.use(), [list]);

  const shown = useMemo(() => {
    if (clips.state !== "ready") return [];
    const words = search.toLowerCase().split(/\s+/).filter(Boolean);
    return clips.value.filter((clip) => matches(clip, words)).sort((a, b) => a.name.localeCompare(b.name));
  }, [clips, search]);
  const current = shown[Math.min(active, shown.length - 1)];
  const target = `row ${focus.row}, column ${focus.column}`;

  const body = () => {
    if (clips.state === "pending") {
      return <div className="pad-drawer-skeleton" role="status" aria-label="Loading clips">{[0, 1, 2, 3, 4].map((at) => <span key={at} className="studio-skeleton studio-skeleton-line" />)}</div>;
    }
    if (clips.state === "failed") {
      return (
        <StateBlock kind="failed" title="Clips could not be read" detail={`Library: ${clips.message}`}>
          <button type="button" className="studio-button" onClick={() => void list.reload()}>Retry</button>
        </StateBlock>
      );
    }
    if (clips.value.length === 0) return <StateBlock kind="empty" title="No clips yet" detail="Capture from a deck: press Capture above, then a pad." />;
    if (shown.length === 0) return <StateBlock kind="empty" title="No clips match" detail="Try another word, or clear the search." />;
    return (
      <VirtualList
        items={shown}
        label="Clips"
        rowId={(clip) => `pad-clip-${clip.uid}`}
        active={Math.min(active, shown.length - 1)}
        onActiveChange={setActive}
        onActivate={(index) => {
          const clip = shown[index];
          if (clip) actions.dropClip(focus, clip.uid);
        }}
        renderRow={(clip) => (
          <div
            className="pad-clip-row"
            draggable
            data-colour={clip.colour ?? undefined}
            onDragStart={(event) => setClipDrag(event.dataTransfer, clip.uid, clip.name)}
            title={clip.name}
          >
            <span className="pad-clip-swatch" aria-hidden="true" />
            <span className="pad-clip-name">{clip.name}</span>
            <span className="pad-clip-meta">{beatsText(clip.beats)} · {Math.round(clip.bpm)} BPM{clip.origin === "captured" ? " · captured" : ""}</span>
          </div>
        )}
      />
    );
  };

  return (
    <aside className="pad-drawer" aria-label="Clip browser">
      <div className="pad-drawer-head">
        <PadIcon name="clips" size={16} />
        <input
          className="studio-input pad-drawer-search"
          type="search"
          aria-label="Search clips"
          placeholder="Search clips"
          value={search}
          onChange={(event) => {
            setActive(0);
            view.update((state) => ({ ...state, clipSearch: event.target.value }));
          }}
        />
      </div>
      <div className="pad-drawer-list">{body()}</div>
      <div className="pad-drawer-foot">
        <span className="pad-drawer-target">To {target}</span>
        <button
          type="button"
          className="studio-button"
          disabled={!current}
          onClick={() => current && actions.dropClip(focus, current.uid)}
          aria-label={current ? `Load ${current.name} into ${target}` : "Load the selected clip"}
          data-hint="Loads the selected clip into the focused pad · Enter in the list"
        >
          Load
        </button>
      </div>
    </aside>
  );
}
