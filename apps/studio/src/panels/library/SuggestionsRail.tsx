import { HoldButton, Skeleton, StateBlock } from "@mint-studio/ui";
import { useEffect, useRef, useState } from "react";
import type { DeckId } from "../../bridge/engine";
import type { LibraryTrack, Uid } from "../../bridge/library";
import { SuggestError, type Boldness, type Direction, type Suggestion, type Suggestions } from "../../bridge/suggest";
import { DECK_LETTER } from "../../components/format";
import { useServices } from "../../services";
import type { RailOptions } from "./model";
import type { LibraryActions } from "./useLibraryActions";

/** The track suggestions are for, and what moves them. */
export interface Outgoing {
  readonly deck: DeckId;
  readonly track: Uid | null;
  readonly title: string | null;
  readonly playing: boolean;
  readonly pitch: number;
  readonly bpm: number | null;
  readonly beatsPerBar: number;
}

type RailState =
  | { readonly kind: "idle" }
  | { readonly kind: "pending" }
  | { readonly kind: "unavailable"; readonly message: string }
  | { readonly kind: "failed"; readonly code: string; readonly message: string }
  | { readonly kind: "ready"; readonly result: Suggestions; readonly rows: readonly Row[] };

interface Row {
  readonly suggestion: Suggestion;
  readonly track: LibraryTrack | null;
}

const DIRECTIONS: readonly { readonly id: Direction; readonly label: string }[] = [
  { id: "any", label: "Any" }, { id: "keep", label: "Keep" }, { id: "up", label: "Up" }, { id: "down", label: "Down" },
];
const BOLD: readonly { readonly id: Boldness; readonly label: string }[] = [{ id: "subtle", label: "Subtle" }, { id: "club", label: "Club" }, { id: "wild", label: "Wild" }];
const RELATION: Readonly<Record<string, string>> = {
  same: "same key", relative: "relative", adjacent: "next on the wheel", diagonal: "diagonal", energy_boost: "energy boost", far: "far key", unknown: "key unknown",
};
const UNAVAILABLE = new Set(["not_analyzed", "not_found"]);
const LIMIT = 10;

const signed = (value: number, digits: number) => `${value > 0 ? "+" : value < 0 ? "−" : "±"}${Math.abs(value).toFixed(digits)}`;

/**
 * "Plays well next" (DESIGN.md, Library: Suggestions rail): automix's suggestions for the outgoing track with their reasons, recomputed
 * when the track, its pitch, the master deck, the scope or the options change, and at most once per 8 bars while it plays. While the
 * pointer or focus is inside, new results wait behind a pill instead of replacing the rows.
 */
export function SuggestionsRail({ variant, outgoing, crate, options, onOptions, actions, audible, loadable }: {
  variant: "studio" | "booth";
  outgoing: Outgoing | null;
  /** The crate of the view, when the scope is "This view" and the view is a crate. */
  crate: Uid | null;
  options: RailOptions;
  onOptions: (options: RailOptions) => void;
  actions: LibraryActions;
  audible: ReadonlySet<DeckId>;
  loadable: (track: LibraryTrack) => string | null;
}) {
  const { suggest, library } = useServices();
  const [state, setState] = useState<RailState>({ kind: "idle" });
  const [waiting, setWaiting] = useState<RailState | null>(null);
  const [inside, setInside] = useState(false);
  const [previewing, setPreviewing] = useState<Uid | null>(null);
  const [attempt, setAttempt] = useState(0);
  const lastRun = useRef(0);
  const insideRef = useRef(false);
  insideRef.current = inside;

  const scopeCrate = options.scope === "view" ? crate : null;
  const key = outgoing?.track ? JSON.stringify([outgoing.track, Math.round(outgoing.pitch), outgoing.deck, scopeCrate, options.direction, options.bold, attempt]) : null;
  const barMs = outgoing?.bpm ? (outgoing.beatsPerBar * 60_000) / outgoing.bpm : 0;
  const throttleMs = outgoing?.playing ? barMs * 8 : 0;

  useEffect(() => {
    if (!key || !outgoing?.track) {
      setState({ kind: "idle" });
      setWaiting(null);
      return;
    }
    let live = true;
    const track = outgoing.track;
    const show = (next: RailState) => {
      if (!live) return;
      if (insideRef.current && next.kind === "ready") setWaiting(next);
      else {
        setWaiting(null);
        setState(next);
      }
    };
    const run = () => {
      lastRun.current = Date.now();
      if (!insideRef.current) setState((now) => (now.kind === "ready" ? now : { kind: "pending" }));
      suggest.suggest({ track, limit: LIMIT, direction: options.direction, bold: options.bold, ...(scopeCrate ? { crate: scopeCrate } : {}) }).then(async (result) => {
        const rows = await Promise.all(result.suggestions.map(async (suggestion) => ({
          suggestion, track: await library.tracksLookup(suggestion.track).catch(() => null),
        })));
        show({ kind: "ready", result, rows });
      }, (error: unknown) => {
        const code = error instanceof SuggestError ? error.code : "failed";
        const message = error instanceof Error ? error.message : String(error);
        show(UNAVAILABLE.has(code) ? { kind: "unavailable", message } : { kind: "failed", code, message });
      });
    };
    const wait = Math.max(0, lastRun.current + throttleMs - Date.now());
    const timer = setTimeout(run, wait);
    return () => { live = false; clearTimeout(timer); };
  }, [key, library, options.bold, options.direction, outgoing?.track, scopeCrate, suggest, throttleMs]);

  const preview = async (row: Row) => {
    if (!outgoing?.track || !row.track) return;
    if (previewing === row.track.uid) {
      setPreviewing(null);
      await suggest.stopPreview().catch(() => undefined);
      return;
    }
    try {
      await suggest.preview({ from: outgoing.track, to: row.track.uid, kind: row.suggestion.transition.kind });
      setPreviewing(row.track.uid);
      actions.say(`Previewing into ${row.track.meta.title} on the cue output`);
    } catch (error) {
      actions.say(error instanceof Error ? error.message : String(error));
    }
  };

  const body = () => {
    if (!outgoing?.track) return <StateBlock kind="empty" title="Load a track to get suggestions" detail="Songs that mix well after the master deck's track show here." />;
    switch (state.kind) {
      case "idle":
      case "pending":
        return <Skeleton label="Finding songs that play well next" lines={variant === "booth" ? 5 : 7} />;
      case "unavailable":
        return (
          <StateBlock kind="unavailable" title="Outgoing track has no analysis" detail="Suggestions need its tempo, key and energy: analyse it first.">
            <button type="button" className="studio-button" onClick={() => void actions.analyse([outgoing.track!])}>Analyse it</button>
          </StateBlock>
        );
      case "failed":
        return (
          <StateBlock kind="failed" title={`Automix could not suggest: ${state.code}`} detail={state.message}>
            <button type="button" className="studio-button" onClick={() => setAttempt((now) => now + 1)}>Retry</button>
          </StateBlock>
        );
      case "ready":
        if (state.rows.length === 0) {
          return scopeCrate
            ? <StateBlock kind="empty" title="Nothing in this view fits" detail="Switch to the whole library, or loosen the options." />
            : <StateBlock kind="empty" title="Nothing in the library fits" detail="Analyse more tracks, or loosen the options." />;
        }
        return (
          <ol className="lib-suggestions" aria-label={`Plays well after ${outgoing.title ?? "the outgoing track"}`}>
            {state.rows.map((row) => <SuggestionRow key={row.suggestion.track_hash} row={row} variant={variant} audible={audible} actions={actions} loadable={loadable}
              previewing={previewing === row.track?.uid} onPreview={() => void preview(row)} />)}
          </ol>
        );
    }
  };

  return (
    <aside
      className="lib-rail"
      data-variant={variant}
      aria-label="Plays well next"
      onPointerEnter={() => setInside(true)}
      onPointerLeave={() => setInside(false)}
      onFocus={() => setInside(true)}
      onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setInside(false); }}
    >
      <div className="lib-rail-head">
        <h3 className="lib-rail-title">Plays well next</h3>
        <span className="lib-rail-from" title={outgoing?.title ?? undefined}>
          {outgoing?.track ? <><span className="deck-chip" data-deck={outgoing.deck}>{DECK_LETTER[outgoing.deck]}</span> {outgoing.title}</> : null}
        </span>
        {variant === "studio" ? (
          <button type="button" className="studio-button studio-button-ghost lib-rail-collapse" aria-expanded={true} aria-label="Hide suggestions" title="Hide suggestions" onClick={() => onOptions({ ...options, open: false })}>›</button>
        ) : null}
      </div>
      <div className="lib-rail-options">
        <div className="lib-seg" role="radiogroup" aria-label="Suggest from">
          {(["view", "library"] as const).map((scope) => (
            <button key={scope} type="button" role="radio" aria-checked={options.scope === scope} className="lib-seg-item" onClick={() => onOptions({ ...options, scope })}>
              {scope === "view" ? "This view" : "Whole library"}
            </button>
          ))}
        </div>
        <div className="lib-seg" role="radiogroup" aria-label="Energy direction">
          {DIRECTIONS.map((direction) => (
            <button key={direction.id} type="button" role="radio" aria-checked={options.direction === direction.id} className="lib-seg-item" onClick={() => onOptions({ ...options, direction: direction.id })}>
              {direction.label}
            </button>
          ))}
        </div>
        <div className="lib-seg" role="radiogroup" aria-label="How bold">
          {BOLD.map((bold) => (
            <button key={bold.id} type="button" role="radio" aria-checked={options.bold === bold.id} className="lib-seg-item" onClick={() => onOptions({ ...options, bold: bold.id })}>
              {bold.label}
            </button>
          ))}
        </div>
      </div>
      <div className="lib-rail-pill-line">
        {waiting ? (
          <button type="button" className="lib-pill" onClick={() => { setState(waiting); setWaiting(null); }}>New suggestions</button>
        ) : null}
      </div>
      <div className="lib-rail-body">{body()}</div>
    </aside>
  );
}

function SuggestionRow({ row, variant, audible, actions, loadable, previewing, onPreview }: {
  row: Row; variant: "studio" | "booth"; audible: ReadonlySet<DeckId>; actions: LibraryActions; loadable: (track: LibraryTrack) => string | null; previewing: boolean; onPreview: () => void;
}) {
  const { suggestion, track } = row;
  const score = Math.round(suggestion.score * 100);
  const deck = actions.freeDeck();
  const blocker = track ? loadable(track) : "This track is not in the library.";
  const key = suggestion.key.relation === "unknown" ? "Key ?" : `${suggestion.key.from_camelot} → ${suggestion.key.to_camelot}`;
  const delta = suggestion.energy.delta;
  const energy = delta > 0.05 ? "↑" : delta < -0.05 ? "↓" : "→";
  const title = track?.meta.title ?? suggestion.track.track_id;
  return (
    <li className="lib-suggestion">
      <div className="lib-suggestion-top">
        <span className="lib-suggestion-rank" aria-hidden="true">{suggestion.rank}</span>
        <span className="lib-suggestion-names">
          <span className="lib-title" title={title}>{title}</span>
          <span className="lib-subtitle" title={track?.meta.artist}>{track?.meta.artist ?? ""}</span>
        </span>
        <span className="lib-score" aria-label={`Score ${score} of 100`}>
          <span className="lib-score-bar" aria-hidden="true"><i style={{ width: `${score}%` }} /></span>
          <span aria-hidden="true">{score}</span>
        </span>
      </div>
      <div className="lib-suggestion-facts">
        <span title={RELATION[suggestion.key.relation]}>{key}<span className="visually-hidden">, {RELATION[suggestion.key.relation]}</span></span>
        <span>{signed(suggestion.tempo.change_percent, 1)}%<span className="visually-hidden"> tempo</span></span>
        <span aria-label={`Energy ${delta > 0.05 ? "up" : delta < -0.05 ? "down" : "level"}`}><span aria-hidden="true">{energy} {signed(delta * 10, 1)}</span></span>
        <span className="lib-suggestion-kind">{suggestion.transition.kind}{suggestion.transition.bars ? ` · ${suggestion.transition.bars} bars` : ""}</span>
      </div>
      <p className="lib-suggestion-reason">{suggestion.transition.reason}</p>
      <div className="lib-suggestion-actions">
        {track ? (
          <HoldButton
            required={deck !== null && audible.has(deck)}
            className="studio-button lib-suggestion-load"
            disabled={deck === null || blocker !== null}
            title={blocker ?? (deck === null ? "Every deck is playing" : undefined)}
            aria-label={deck === null ? `Load ${title}: every deck is playing` : `Load ${title} to deck ${DECK_LETTER[deck]}`}
            onConfirm={() => { if (deck !== null) void actions.load(deck, track); }}
            onCancel={() => deck !== null && actions.say(`Hold to load onto deck ${DECK_LETTER[deck]}`)}
          >
            {deck === null ? "Load" : `Load ${DECK_LETTER[deck]}`}
          </HoldButton>
        ) : null}
        {variant === "studio" && track ? (
          <button type="button" className="studio-button" aria-pressed={previewing} onClick={onPreview} aria-label={`${previewing ? "Stop preview of" : "Preview transition into"} ${title}`}>
            {previewing ? "Stop" : "Preview"}
          </button>
        ) : null}
      </div>
    </li>
  );
}
