import { HoldButton, Popover, SegmentedControl, Skeleton, StateBlock } from "@mint-studio/ui";
import { useEffect, useRef, useState } from "react";
import type { DeckId } from "../../bridge/engine";
import type { LibraryTrack, Uid } from "../../bridge/library";
import { SuggestError, type Boldness, type Direction, type Suggestion, type Suggestions } from "../../bridge/suggest";
import { DECK_LETTER } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useServices } from "../../services";
import { ArtistText } from "./cells";
import type { RowJob } from "./jobs";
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
  /** When the library last analysed the outgoing track (null: not analysed); a new analysis asks again. */
  readonly analysedAt: string | null;
}

type RailState =
  | { readonly kind: "idle" }
  | { readonly kind: "pending" }
  | { readonly kind: "unavailable"; readonly code: string; readonly message: string }
  | { readonly kind: "failed"; readonly code: string; readonly message: string }
  | { readonly kind: "ready"; readonly result: Suggestions; readonly rows: readonly Row[] };

interface Row {
  readonly suggestion: Suggestion;
  readonly track: LibraryTrack | null;
}

/** Energy direction: a short mark on the button, the words for its name and tooltip. */
const DIRECTIONS: readonly { readonly id: Direction; readonly mark: string; readonly label: string }[] = [
  { id: "any", mark: "Any", label: "Any energy" }, { id: "keep", mark: "→", label: "Keep the energy" },
  { id: "up", mark: "↑", label: "Energy up" }, { id: "down", mark: "↓", label: "Energy down" },
];
const BOLD: readonly { readonly id: Boldness; readonly label: string }[] = [{ id: "subtle", label: "Subtle" }, { id: "club", label: "Club" }, { id: "wild", label: "Wild" }];
const RELATION: Readonly<Record<string, string>> = {
  same: "same key", relative: "relative", adjacent: "next on the wheel", diagonal: "diagonal", energy_boost: "energy boost", far: "far key", unknown: "key unknown",
};
const UNAVAILABLE = new Set(["not_analyzed", "not_found"]);
const LIMIT = 10;
/** Asked for beyond LIMIT, in steps, so the rail still shows LIMIT after leaving out the tracks on a deck or played this session. */
const SPARE_STEP = 20;
const MAX_ASK = 200;
/** How long the rail leaves a just-loaded deck to start analysing its track before it asks the library to. */
const DECK_JOB_GRACE_MS = 2500;

const signed = (value: number, digits: number) => `${value > 0 ? "+" : value < 0 ? "−" : "±"}${Math.abs(value).toFixed(digits)}`;

/**
 * "Plays well next" (DESIGN.md, Library: Suggestions rail): automix's suggestions for the outgoing track with their reasons, recomputed
 * when the track, its pitch, the master deck, the scope or the options change, and at most once per 8 bars while it plays. While the
 * pointer or focus is inside, new results wait behind a pill instead of replacing the rows.
 */
export function SuggestionsRail({ variant, outgoing, crate, options, onOptions, actions, audible, loadable, job, deckAnalysing, leaveOut }: {
  variant: "studio" | "booth";
  outgoing: Outgoing | null;
  /** The crate of the view, when the scope is "This view" and the view is a crate. */
  crate: Uid | null;
  options: RailOptions;
  onOptions: (options: RailOptions) => void;
  actions: LibraryActions;
  audible: ReadonlySet<DeckId>;
  loadable: (track: LibraryTrack) => string | null;
  /** The library's analysis job for the outgoing track, if one is queued, running or failed. */
  job: RowJob | undefined;
  /** A deck is analysing the track it loaded (that job may be the outgoing track's). */
  deckAnalysing: boolean;
  /** Tracks never offered: those loaded on any deck and those played this session, counted or not. */
  leaveOut: ReadonlySet<Uid>;
}) {
  const { suggest, library } = useServices();
  const [state, setState] = useState<RailState>({ kind: "idle" });
  const [waiting, setWaiting] = useState<RailState | null>(null);
  const [inside, setInside] = useState(false);
  const [previewing, setPreviewing] = useState<Uid | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [optionsAt, setOptionsAt] = useState<HTMLElement | null>(null);
  const lastRun = useRef<{ readonly at: number; readonly track: Uid | null }>({ at: 0, track: null });
  const insideRef = useRef(false);
  insideRef.current = inside;
  const stateRef = useRef(state);
  stateRef.current = state;
  const asked = useRef(new Set<Uid>());

  const scopeCrate = options.scope === "view" ? crate : null;
  const ask = Math.min(MAX_ASK, LIMIT + Math.ceil(leaveOut.size / SPARE_STEP) * SPARE_STEP);
  const key = outgoing?.track
    ? JSON.stringify([outgoing.track, Math.round(outgoing.pitch), outgoing.deck, scopeCrate, options.direction, options.bold, outgoing.analysedAt, attempt, ask])
    : null;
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
    const sameTrack = lastRun.current.track === track && stateRef.current.kind !== "idle";
    // Another outgoing track starts over: its old rows would answer the wrong question.
    if (!sameTrack) {
      setState({ kind: "pending" });
      setWaiting(null);
    }
    const show = (next: RailState) => {
      if (!live) return;
      // While the pointer or focus is inside, fresh rows wait behind the pill instead of moving the rows under it.
      if (insideRef.current && next.kind === "ready" && stateRef.current.kind === "ready") setWaiting(next);
      else {
        setWaiting(null);
        setState(next);
      }
    };
    const run = () => {
      lastRun.current = { at: Date.now(), track };
      if (stateRef.current.kind !== "ready") setState({ kind: "pending" });
      suggest.suggest({ track, limit: ask, direction: options.direction, bold: options.bold, ...(scopeCrate ? { crate: scopeCrate } : {}) }).then(async (result) => {
        const rows = await Promise.all(result.suggestions.map(async (suggestion) => ({
          suggestion, track: await library.tracksLookup(suggestion.track).catch(() => null),
        })));
        show({ kind: "ready", result, rows });
      }, (error: unknown) => {
        const code = error instanceof SuggestError ? error.code : "failed";
        const message = error instanceof Error ? error.message : String(error);
        show(UNAVAILABLE.has(code) ? { kind: "unavailable", code, message } : { kind: "failed", code, message });
      });
    };
    // At most once per 8 bars while the same track plays and has rows; a new track, or one without rows yet, asks at once.
    const wait = sameTrack && stateRef.current.kind === "ready" ? Math.max(0, lastRun.current.at + throttleMs - Date.now()) : 0;
    const timer = setTimeout(run, wait);
    return () => { live = false; clearTimeout(timer); };
  }, [ask, key, library, options.bold, options.direction, outgoing?.track, scopeCrate, suggest, throttleMs]);

  // A loaded outgoing track without analysis is analysed once, as a library job, so its row, badge and these suggestions follow. The
  // deck usually starts its own job just after the load: the rail waits a moment for it before asking.
  const notAnalysed = state.kind === "unavailable" && state.code === "not_analyzed" && outgoing?.track ? outgoing.track : null;
  const analysing = job?.state === "queued" || job?.state === "running" || deckAnalysing;
  useEffect(() => {
    if (!notAnalysed || analysing || job || asked.current.has(notAnalysed)) return undefined;
    const timer = setTimeout(() => {
      asked.current.add(notAnalysed);
      void actions.analyse([notAnalysed]);
    }, DECK_JOB_GRACE_MS);
    return () => clearTimeout(timer);
  }, [actions, analysing, job, notAnalysed]);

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
    if (!outgoing) return <StateBlock kind="empty" title="Load a track to get suggestions" detail="Songs that mix well after the master deck's track show here." />;
    if (!outgoing.track) return <Skeleton label={`Loading ${outgoing.title ?? "the track"} on deck ${DECK_LETTER[outgoing.deck]}`} lines={variant === "booth" ? 5 : 7} />;
    switch (state.kind) {
      case "idle":
      case "pending":
        return <Skeleton label="Finding songs that play well next" lines={variant === "booth" ? 5 : 7} />;
      case "unavailable":
        if (state.code === "not_analyzed" && (analysing || (!job && !asked.current.has(outgoing.track)))) {
          const label = job?.state === "running" ? `Analysing ${outgoing.title ?? "the outgoing track"} ${Math.round(job.fraction * 100)}%` : `Analysing ${outgoing.title ?? "the outgoing track"}`;
          return (
            <>
              <p className="lib-rail-note">{label}: suggestions follow when it is done.</p>
              <Skeleton label={label} lines={variant === "booth" ? 5 : 7} />
            </>
          );
        }
        if (state.code === "not_analyzed") {
          return (
            <StateBlock kind="unavailable" title="Outgoing track has no analysis" detail={job?.state === "failed" ? `Analysis failed: ${job.message}` : "Suggestions need its tempo, key and energy."}>
              <button type="button" className="studio-button" onClick={() => void actions.analyse([outgoing.track!], true)}>Analyse again</button>
            </StateBlock>
          );
        }
        return <StateBlock kind="unavailable" title="The outgoing track is not in the library" detail={state.message} />;
      case "failed":
        return (
          <StateBlock kind="failed" title={`Automix could not suggest: ${state.code}`} detail={state.message}>
            <button type="button" className="studio-button" onClick={() => setAttempt((now) => now + 1)}>Retry</button>
          </StateBlock>
        );
      case "ready": {
        const rows = offered(state.rows, leaveOut);
        if (rows.length === 0) {
          const left = state.rows.length > 0 ? " The songs on a deck or played this session are left out." : "";
          return scopeCrate
            ? <StateBlock kind="empty" title="Nothing in this view fits" detail={`Switch to the whole library, or loosen the options.${left}`} />
            : <StateBlock kind="empty" title="Nothing in the library fits" detail={`Analyse more tracks, or loosen the options.${left}`} />;
        }
        return (
          <ol className="lib-suggestions" aria-label={`Plays well after ${outgoing.title ?? "the outgoing track"}`}>
            {rows.map((row, at) => <SuggestionRow key={row.suggestion.track_hash} row={row} rank={at + 1} variant={variant} audible={audible} actions={actions} loadable={loadable} outgoing={outgoing.deck}
              previewing={previewing === row.track?.uid} onPreview={() => void preview(row)} />)}
          </ol>
        );
      }
    }
  };

  const size = variant === "booth" ? "booth" : "compact";
  const controls = (
    <>
      <SegmentedControl label="Suggest from" size={size} block value={options.scope} onChange={(scope) => onOptions({ ...options, scope })}
        options={[{ value: "view", label: "This view" }, { value: "library", label: "Whole library" }]} />
      <div className="lib-rail-options-row">
        <SegmentedControl label="Energy direction" size={size} block value={options.direction} onChange={(direction) => onOptions({ ...options, direction })}
          options={DIRECTIONS.map((direction) => ({ value: direction.id, label: <span aria-hidden="true">{direction.mark}</span>, ariaLabel: direction.label, hint: `Energy: ${direction.label}` }))} />
        <SegmentedControl label="How bold" size={size} block value={options.bold} onChange={(bold) => onOptions({ ...options, bold })}
          options={BOLD.map((bold) => ({ value: bold.id, label: bold.label }))} />
      </div>
    </>
  );
  const from = outgoing
    ? <><span className="deck-chip" data-deck={outgoing.deck}>{DECK_LETTER[outgoing.deck]}</span><span className="lib-rail-from-title">{outgoing.title}</span></>
    : <span className="lib-dim">No outgoing track</span>;
  // Booth's rail is short: the outgoing track and an Options button share one line, so the suggestions keep the height.
  const optionWords = `${options.scope === "view" ? "This view" : "Whole library"}, ${DIRECTIONS.find((one) => one.id === options.direction)!.label.toLowerCase()}, ${BOLD.find((one) => one.id === options.bold)!.label.toLowerCase()}`;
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
      {variant === "studio" ? (
        <>
          <div className="lib-rail-head">
            <h3 className="lib-rail-title">Plays well next</h3>
            <button type="button" className="studio-button studio-button-ghost lib-rail-collapse" aria-expanded={true} aria-label="Hide suggestions" title="Hide suggestions" onClick={() => onOptions({ ...options, open: false })}>
              <Icon name="right" size={14} />
            </button>
          </div>
          <p className="lib-rail-from" title={outgoing?.title ?? undefined}>{from}</p>
          <div className="lib-rail-options">{controls}</div>
        </>
      ) : (
        <div className="lib-rail-head">
          <h3 className="visually-hidden">Plays well next</h3>
          <p className="lib-rail-from" title={outgoing?.title ? `Plays well after ${outgoing.title}` : undefined}>{from}</p>
          <button type="button" className="studio-button lib-rail-options-button" aria-haspopup="true" aria-expanded={optionsAt !== null}
            aria-label={`Suggestion options: ${optionWords}`} title={optionWords} onClick={(event) => setOptionsAt(optionsAt ? null : event.currentTarget)}>
            <Icon name="settings" size={16} /> Options
          </button>
          {optionsAt ? (
            <Popover open anchor={optionsAt} role="group" label="Suggestion options" onClose={() => setOptionsAt(null)} className="lib-popover lib-layer lib-rail-options-popover" large>
              <div className="lib-rail-options">{controls}</div>
            </Popover>
          ) : null}
        </div>
      )}
      <div className="lib-rail-pill-line">
        {waiting ? (
          <button type="button" className="lib-pill" onClick={() => { setState(waiting); setWaiting(null); }}>New suggestions</button>
        ) : null}
      </div>
      <div className="lib-rail-body" role="group" aria-label="Suggestions">{body()}</div>
    </aside>
  );
}

/** The rows the rail shows: at most LIMIT, without the tracks on a deck or played this session, in automix's order. */
export function offered<T extends { readonly suggestion: Suggestion; readonly track: LibraryTrack | null }>(rows: readonly T[], leaveOut: ReadonlySet<Uid>): readonly T[] {
  return rows.filter((row) => !row.track || !leaveOut.has(row.track.uid)).slice(0, LIMIT);
}

/**
 * The deck a suggestion loads onto: an empty one, else the other deck of the shown pair from the outgoing (master) one, which is the
 * deck the next track goes on in a mix. It is never the outgoing deck while another deck can take it, paused or not. It may be playing:
 * then the load is a hold, never refused.
 */
export function suggestionDeck(empty: DeckId | null, pair: readonly [DeckId, DeckId], outgoing: DeckId): DeckId {
  return empty ?? (pair[0] === outgoing ? pair[1] : pair[0]);
}

function SuggestionRow({ row, rank, variant, audible, actions, loadable, outgoing, previewing, onPreview }: {
  row: Row; rank: number; variant: "studio" | "booth"; audible: ReadonlySet<DeckId>; actions: LibraryActions; loadable: (track: LibraryTrack) => string | null; outgoing: DeckId;
  previewing: boolean; onPreview: () => void;
}) {
  const { suggestion, track } = row;
  const score = Math.round(suggestion.score * 100);
  const deck = suggestionDeck(actions.emptyDeck(), actions.pair(), outgoing);
  const blocker = track ? loadable(track) : "This track is not in the library.";
  const key = suggestion.key.relation === "unknown" ? "Key ?" : `${suggestion.key.from_camelot} → ${suggestion.key.to_camelot}`;
  const delta = suggestion.energy.delta;
  const energy = delta > 0.05 ? "↑" : delta < -0.05 ? "↓" : "→";
  const title = track?.meta.title ?? suggestion.track.track_id;
  return (
    <li className="lib-suggestion" title={variant === "booth" ? suggestion.transition.reason : undefined}>
      <span className="lib-suggestion-rank" aria-hidden="true">{rank}</span>
      <span className="lib-suggestion-names">
        <span className="lib-title" title={track?.meta.artist ? `${title} – ${track.meta.artist}` : title}>{title}</span>
        {track ? <ArtistText className="lib-subtitle" artist={track.meta.artist} /> : <span className="lib-subtitle" />}
      </span>
      <span className="lib-suggestion-actions">
        {variant === "studio" && track ? (
          <button type="button" className="studio-button studio-button-ghost lib-suggestion-preview" aria-pressed={previewing} onClick={onPreview}
            aria-label={`${previewing ? "Stop preview of" : "Preview transition into"} ${title}`} title={previewing ? "Stop the preview" : "Preview the transition on the cue output"}>
            <Icon name={previewing ? "pause" : "headphones"} size={14} />
          </button>
        ) : null}
        {track ? (
          <HoldButton
            required={audible.has(deck)}
            className="studio-button lib-suggestion-load"
            disabled={blocker !== null}
            title={blocker ?? (audible.has(deck) ? `Deck ${DECK_LETTER[deck]} is playing: hold to replace` : `Load to deck ${DECK_LETTER[deck]}`)}
            aria-label={`Load ${title} to deck ${DECK_LETTER[deck]}`}
            onConfirm={() => void actions.load(deck, track)}
            onCancel={() => actions.say(`Hold to load onto deck ${DECK_LETTER[deck]}`)}
          >
            {`Load ${DECK_LETTER[deck]}`}
          </HoldButton>
        ) : null}
      </span>
      <span className="lib-suggestion-facts">
        <span title={RELATION[suggestion.key.relation]}>{key}<span className="visually-hidden">, {RELATION[suggestion.key.relation]}</span></span>
        <span>{signed(suggestion.tempo.change_percent, 1)}%<span className="visually-hidden"> tempo</span></span>
        <span aria-label={`Energy ${delta > 0.05 ? "up" : delta < -0.05 ? "down" : "level"}`}><span aria-hidden="true">{energy}{signed(delta * 10, 1)}</span></span>
        <span className="lib-suggestion-kind">{suggestion.transition.kind}{suggestion.transition.bars ? ` · ${suggestion.transition.bars} bars` : ""}</span>
        <span className="lib-score" aria-label={`Score ${score} of 100`}>
          <span className="lib-score-bar" aria-hidden="true"><i style={{ width: `${score}%` }} /></span>
          <span aria-hidden="true">{score}</span>
        </span>
      </span>
      <p className="lib-suggestion-reason" title={suggestion.transition.reason}>{suggestion.transition.reason}</p>
    </li>
  );
}
