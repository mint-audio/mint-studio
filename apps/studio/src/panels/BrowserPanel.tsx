import { Skeleton, StateBlock } from "@mint-studio/ui";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { DeckId } from "../bridge/engine";
import { HostError, type PluginInfo, type SourceBrowse, type Track } from "../bridge/host";
import { formatCamelot, formatTime, keysCompatible } from "../components/format";
import { Icon } from "../components/Icon";
import { PanelBody } from "../components/PanelBody";
import { VirtualList } from "../components/VirtualList";
import { useServices, useStudio } from "../services";
import { masterDeck } from "../state/studio";
import { TRACK_MIME, type DraggedTrack } from "./DeckPanel";
import { usePlugins } from "./usePlugins";

const SEARCH_DEBOUNCE_MS = 200;
/** Within this share of the master tempo a song mixes without a big tempo change. */
const BPM_NEAR = 0.06;
const CONFIRM_MS = 3000;

type Result =
  | { readonly kind: "pending" }
  | { readonly kind: "unauthenticated"; readonly pluginName: string }
  | { readonly kind: "failed"; readonly pluginName: string; readonly message: string }
  | { readonly kind: "ready"; readonly browse: SourceBrowse };

type Column = "title" | "artist" | "bpm" | "key" | "duration";
const COLUMNS: readonly { readonly id: Column; readonly label: string }[] = [
  { id: "title", label: "Title" },
  { id: "artist", label: "Artist" },
  { id: "bpm", label: "BPM" },
  { id: "key", label: "Key" },
  { id: "duration", label: "Time" },
];

const canBrowse = (plugin: PluginInfo) => plugin.extensionPoints.includes("source") && (plugin.lifecycle === "ready" || plugin.lifecycle === "degraded");

function sortValue(track: Track, column: Column): string | number {
  switch (column) {
    case "title": return track.title.toLowerCase();
    case "artist": return track.artist.toLowerCase();
    case "bpm": return track.bpm ?? Number.POSITIVE_INFINITY;
    case "key": {
      const key = formatCamelot(track.key);
      const match = /^(\d+)([AB])$/.exec(key);
      return match ? Number(match[1]) * 2 + (match[2] === "B" ? 1 : 0) : Number.POSITIVE_INFINITY;
    }
    case "duration": return track.durationSec ?? Number.POSITIVE_INFINITY;
  }
}

/** Loading onto a deck that is playing out loud asks for a second press, so a live set is never cut by a slip. */
function useLoadGuard() {
  const { studio } = useServices();
  const [armed, setArmed] = useState<DeckId | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);
  const load = (deck: DeckId, pluginId: string, track: Track) => {
    const state = studio.state.get();
    const live = state.decks[deck].transport.playing && Number(state.controls[`deck.${deck}.fader`] ?? 1) > 0.05;
    if (live && armed !== deck) {
      setArmed(deck);
      studio.announce(`Deck ${deck === 1 ? "A" : "B"} is playing. Press again to replace it.`);
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => setArmed(null), CONFIRM_MS);
      return;
    }
    setArmed(null);
    void studio.loadTrack(deck, pluginId, track);
  };
  return { armed, load };
}

export function BrowserPanel() {
  const { host, studio } = useServices();
  const plugins = usePlugins();
  const sources = plugins?.filter((plugin) => plugin.extensionPoints.includes("source")) ?? [];
  const [chosen, setChosen] = useState<string | null>(null);
  const source = sources.find((plugin) => plugin.id === chosen) ?? sources.find(canBrowse) ?? sources[0];
  const [query, setQuery] = useState("");
  const [term, setTerm] = useState("");
  const [result, setResult] = useState<Result>({ kind: "pending" });
  const [active, setActive] = useState(0);
  const [attempt, setAttempt] = useState(0);
  const [sort, setSort] = useState<{ column: Column; descending: boolean } | null>(null);
  const search = useRef<HTMLInputElement>(null);
  const { armed, load } = useLoadGuard();
  const [enabling, setEnabling] = useState<{ id: string; error: string | null } | null>(null);
  const enable = (id: string) => {
    setEnabling({ id, error: null });
    host.setPluginEnabled(id, true).then(
      () => setEnabling(null),
      (error: unknown) => setEnabling({ id, error: error instanceof Error ? error.message : String(error) }),
    );
  };
  const reference = useStudio((state) => {
    const deck = masterDeck(state);
    return deck ? state.decks[deck] : null;
  });
  const referenceBpm = reference?.transport.bpm ?? null;
  const referenceKey = reference?.track?.key;

  useEffect(() => {
    const timer = setTimeout(() => setTerm(query.trim()), SEARCH_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [query]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
        event.preventDefault();
        search.current?.focus();
        search.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const sourceId = source && canBrowse(source) ? source.id : null;
  const sourceName = source?.name ?? "";
  useEffect(() => {
    if (!sourceId) return;
    let live = true;
    setResult({ kind: "pending" });
    setActive(0);
    host.search(sourceId, term).then(
      (browse) => live && setResult({ kind: "ready", browse }),
      (error: unknown) => {
        if (!live) return;
        if (error instanceof HostError && error.code === "unauthenticated") setResult({ kind: "unauthenticated", pluginName: error.pluginName });
        else setResult({ kind: "failed", pluginName: error instanceof HostError ? error.pluginName : sourceName, message: error instanceof Error ? error.message : String(error) });
      },
    );
    return () => { live = false; };
  }, [host, sourceId, sourceName, term, attempt]);

  const signIn = useCallback(async () => {
    if (!sourceId) return;
    try {
      await host.signIn(sourceId);
      setAttempt((value) => value + 1);
    } catch (error) {
      setResult({ kind: "failed", pluginName: sourceName, message: error instanceof Error ? error.message : String(error) });
    }
  }, [host, sourceId, sourceName]);

  const listed = result.kind === "ready" ? result.browse.tracks : null;
  const tracks = useMemo(() => {
    if (!listed) return [];
    if (!sort) return listed;
    const sign = sort.descending ? -1 : 1;
    return [...listed].sort((a, b) => {
      const x = sortValue(a, sort.column);
      const y = sortValue(b, sort.column);
      return x < y ? -sign : x > y ? sign : 0;
    });
  }, [listed, sort]);
  const selected = tracks[active];
  const browseOnly = source ? !source.capabilities?.includes("resolve") : false;
  const canLoad = Boolean(selected && source && !browseOnly);

  const loadTo = (deck: DeckId, track = selected) => {
    if (track && source && !browseOnly) load(deck, source.id, track);
  };
  /** Enter loads onto the deck that is free: an empty one, else one that is not playing, else asks to replace deck A. */
  const smartDeck = (): DeckId => {
    const { decks } = studio.state.get();
    const free = ([1, 2] as const).find((deck) => decks[deck].stage === "empty") ?? ([1, 2] as const).find((deck) => !decks[deck].transport.playing);
    return free ?? 1;
  };

  const toggleSort = (column: Column) => setSort((now) => (now?.column !== column ? { column, descending: false } : now.descending ? null : { column, descending: true }));

  const body = () => {
    if (plugins === null) return <Skeleton label="Loading sources" lines={6} />;
    if (!source) return <StateBlock kind="unavailable" title="No song source" detail="Enable a source plugin in Plugins to browse songs." />;
    if (!sourceId) {
      if (source.lifecycle === "failed" || source.lifecycle === "degraded") {
        return <StateBlock kind="failed" title={`${source.name} is not working`} detail={source.statusMessage} />;
      }
      if (source.lifecycle === "installed" || source.lifecycle === "disabled") {
        const attempt = enabling?.id === source.id ? enabling : null;
        return (
          <StateBlock kind={attempt?.error ? "failed" : "unavailable"} title={attempt?.error ? `${source.name} could not be turned on` : `${source.name} is off`} detail={attempt?.error ?? `Turn it on to browse its songs. It only reads what you allow in Plugins.`}>
            <button type="button" className="studio-button studio-button-primary" disabled={attempt !== null && attempt.error === null} onClick={() => enable(source.id)}>
              {attempt !== null && attempt.error === null ? `Turning on ${source.name}…` : `Turn on ${source.name}`}
            </button>
          </StateBlock>
        );
      }
      return <Skeleton label={`Starting ${source.name}`} lines={6} />;
    }
    switch (result.kind) {
      case "pending": return <Skeleton label={`Loading songs from ${source.name}`} lines={8} />;
      case "unauthenticated":
        return (
          <StateBlock kind="unavailable" title={`Sign in to ${result.pluginName}`} detail="This source needs an account before it can list songs.">
            <button type="button" className="studio-button studio-button-primary" onClick={() => void signIn()}>Sign in</button>
          </StateBlock>
        );
      case "failed":
        return (
          <StateBlock kind="failed" title={`${result.pluginName} could not list songs`} detail={result.message}>
            <button type="button" className="studio-button" onClick={() => setAttempt((value) => value + 1)}>Retry</button>
          </StateBlock>
        );
      case "ready":
        if (tracks.length === 0) {
          return term
            ? <StateBlock kind="empty" title={`No results for “${term}”`} detail="Check the spelling or search for something else." />
            : <StateBlock kind="empty" title={`${source.name} has no songs`} detail="Add songs to this source, then come back." />;
        }
        return (
          <>
            {result.browse.truncated ? <p className="browser-note" role="status">Showing the first {tracks.length} songs. Search to find others.</p> : null}
            {browseOnly ? <p className="browser-note" role="status">{source.name} is browse-only here: its songs cannot be loaded on a deck yet.</p> : null}
            <div className="track-head" role="presentation">
              <span className="track-art" />
              {COLUMNS.map((column) => (
                <button
                  key={column.id}
                  type="button"
                  className={`track-col track-col-${column.id}`}
                  aria-label={`Sort by ${column.label}${sort?.column === column.id ? (sort.descending ? ", descending" : ", ascending") : ""}`}
                  data-sorted={sort?.column === column.id ? (sort.descending ? "desc" : "asc") : undefined}
                  onClick={() => toggleSort(column.id)}
                >
                  {column.label}
                </button>
              ))}
              <span className="track-col track-col-actions">Load</span>
            </div>
            <VirtualList
              items={tracks}
              label={`Songs from ${source.name}`}
              rowId={(track) => `song-${source.id}-${track.id}`}
              active={active}
              onActiveChange={setActive}
              onActivate={(index) => loadTo(smartDeck(), tracks[index])}
              onRowKey={(event, index) => {
                if (!event.shiftKey || (event.key !== "ArrowLeft" && event.key !== "ArrowRight")) return false;
                loadTo(event.key === "ArrowLeft" ? 1 : 2, tracks[index]);
                return true;
              }}
              renderRow={(track) => {
                const bpmNear = referenceBpm !== null && track.bpm !== undefined && Math.abs(track.bpm / referenceBpm - 1) <= BPM_NEAR;
                const keyMatch = referenceKey !== undefined && keysCompatible(track.key, referenceKey);
                const ready = result.browse.stemReady.has(track.id);
                return (
                  <div
                    className="track"
                    draggable={!browseOnly}
                    onDragStart={(event) => { event.dataTransfer.setData(TRACK_MIME, JSON.stringify({ pluginId: source.id, track } satisfies DraggedTrack)); }}
                  >
                    <span className="track-art" aria-hidden="true" data-ready={ready || undefined}><Icon name={ready ? "stems" : "wave"} size={14} /></span>
                    <span className="track-title" title={track.title}>{track.title}</span>
                    <span className="track-artist" title={track.artist}>{track.artist}</span>
                    <span className="track-bpm" data-near={bpmNear || undefined}>{track.bpm ? track.bpm.toFixed(track.bpm % 1 === 0 ? 0 : 1) : ""}</span>
                    <span className="track-key" data-match={keyMatch || undefined} title={keyMatch ? "Mixes harmonically with the playing deck" : undefined}>{formatCamelot(track.key)}</span>
                    <span className="track-time">{track.durationSec ? formatTime(track.durationSec) : ""}</span>
                    <span className="track-actions">
                      {ready ? <span className="visually-hidden">Stems ready.</span> : null}
                      {browseOnly ? <span className="studio-badge">Browse only</span> : (
                        <>
                          <button type="button" className="mini-load" data-deck={1} tabIndex={-1} aria-label={`Load ${track.title} to Deck A`} onClick={(event) => { event.stopPropagation(); loadTo(1, track); }}>A</button>
                          <button type="button" className="mini-load" data-deck={2} tabIndex={-1} aria-label={`Load ${track.title} to Deck B`} onClick={(event) => { event.stopPropagation(); loadTo(2, track); }}>B</button>
                        </>
                      )}
                    </span>
                  </div>
                );
              }}
            />
          </>
        );
    }
  };

  const count = result.kind === "ready" ? tracks.length : null;
  return (
    <PanelBody label="Browser" className="browser">
      <div className="browser-bar">
        <div className="source-tabs" role="radiogroup" aria-label="Source">
          {plugins === null ? null : sources.map((plugin) => (
            <button key={plugin.id} type="button" role="radio" className="source-tab" aria-checked={plugin.id === source?.id} data-lifecycle={plugin.lifecycle} onClick={() => setChosen(plugin.id)} title={`${plugin.name}: ${plugin.lifecycle}`}>
              <span className="source-dot" aria-hidden="true" />
              {plugin.name}
              <span className="visually-hidden">, {plugin.lifecycle}</span>
            </button>
          ))}
        </div>
        <label className="search">
          <Icon name="search" size={16} />
          <span className="visually-hidden">Search</span>
          <input ref={search} className="search-input" type="search" value={query} onChange={(event) => setQuery(event.target.value)} disabled={!sourceId} placeholder="Search title or artist" />
          <kbd className="search-hint" aria-hidden="true">Ctrl F</kbd>
        </label>
        {count !== null ? <span className="browser-count">{count.toLocaleString()} {count === 1 ? "song" : "songs"}</span> : null}
      </div>
      <div className="browser-list">{body()}</div>
      <div className="browser-actions">
        <span className="browser-hint" aria-hidden="true"><kbd>Enter</kbd> free deck · <kbd>Shift ←</kbd> A · <kbd>Shift →</kbd> B · drag onto a deck</span>
        <button type="button" className="studio-button" data-deck={1} disabled={!canLoad} aria-pressed={armed === 1 ? true : undefined} onClick={() => loadTo(1)}>{armed === 1 ? "Replace playing A?" : "Load to Deck A"}</button>
        <button type="button" className="studio-button" data-deck={2} disabled={!canLoad} aria-pressed={armed === 2 ? true : undefined} onClick={() => loadTo(2)}>{armed === 2 ? "Replace playing B?" : "Load to Deck B"}</button>
        <button type="button" className="studio-button" disabled={!canLoad} onClick={() => selected && source && studio.enqueue(source.id, selected)}><Icon name="plus" size={14} /> Add to arrangement</button>
      </div>
    </PanelBody>
  );
}
