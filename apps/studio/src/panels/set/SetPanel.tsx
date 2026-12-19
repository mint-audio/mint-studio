import { HoldButton, ProgressBar, SegmentedControl, Skeleton, StateBlock } from "@mint-studio/ui";
import { useEffect, useRef, useState, type DragEvent, type KeyboardEvent } from "react";
import type { LibraryTrack } from "../../bridge/library";
import { artistOrPlaceholder } from "../../components/format";
import { Icon } from "../../components/Icon";
import { PanelBody } from "../../components/PanelBody";
import { TRACK_MIME, type DraggedTrack } from "../../components/trackDrag";
import { useServices, useStore, useStudio } from "../../services";
import { parseSearch } from "../library/search";
import { useTagCatalog } from "../library/useLibraryData";
import { playsFullMix, unusableReason, type LineupSong } from "./facts";
import { Inspector } from "./Inspector";
import { blockingError, diagnosticTarget, hasUserEdits, songNumbers, stayText, type Arrangement, type SetOptions, type Song } from "./model";
import { SetChip } from "./SetChip";
import { setControllerFor, type SetController, type SetState } from "./setStore";
import { useStemSetup, type StemSetup } from "./stemSetup";
import { Timeline, type SongNames } from "./Timeline";

const VIBES: readonly { value: SetOptions["vibe"]; label: string; hint: string }[] = [
  { value: "smooth", label: "Smooth", hint: "Neighbours close in tempo and key" },
  { value: "build", label: "Build", hint: "Energy rises through the set" },
  { value: "party", label: "Party", hint: "High energy, bolder order" },
  { value: "wind", label: "Wind", hint: "Wind down: energy falls through the set" },
];
const BOLD: readonly { value: SetOptions["bold"]; label: string; hint: string }[] = [
  { value: "subtle", label: "Subtle", hint: "Long fades and swaps" },
  { value: "club", label: "Club", hint: "Swaps, drops, fades and teases" },
  { value: "wild", label: "Wild", hint: "Short, bold changes and cuts" },
];
const STAY_CHOICES: readonly { value: SetOptions["stay"]; label: string }[] = [{ value: "short", label: "Short" }, { value: "medium", label: "Medium" }, { value: "long", label: "Long" }];
const DECKS: readonly { value: number; label: string; hint: string }[] = [
  { value: 2, label: "2", hint: "Plays on decks A and B" },
  { value: 3, label: "3", hint: "May use deck C" },
  { value: 4, label: "4", hint: "May use decks C and D" },
];

function Choice<T extends string | number>({ label, value, options, onChange, note }: {
  label: string; value: T; options: readonly { value: T; label: string; hint: string }[]; onChange: (value: T) => void;
  /** What the chosen value means, shown under the choice. */
  note?: string;
}) {
  return (
    <div className="set-choice">
      <span className="set-choice-label" aria-hidden="true">{label}</span>
      <SegmentedControl label={label} value={value} options={options} onChange={onChange} block />
      {note ? <span className="set-choice-note">{note}</span> : null}
    </div>
  );
}

/**
 * A lineup row. `planned` is the song's number in the planned set (as the timeline numbers it), `null` when the plan left it out, and
 * `undefined` before any plan, when the row shows its place in the lineup.
 */
function LineupRow({ song, index, count, planned, splitting, controller }: {
  song: LineupSong; index: number; count: number; planned: number | null | undefined; splitting: boolean; controller: SetController;
}) {
  const reason = splitting ? "Splitting stems…" : unusableReason(song);
  const note = !reason && playsFullMix(song) ? "Full mix: cuts and fades only" : null;
  const number = planned === undefined ? String(index + 1) : planned === null ? "–" : String(planned);
  const numberHint = planned === undefined ? `Song ${index + 1} in the lineup` : planned === null ? "Not placed in the planned set" : `Song ${planned} in the planned set`;
  return (
    <li className="set-lineup-row" data-unusable={reason ? true : undefined}>
      <span className="set-lineup-index" title={numberHint}>{number}</span>
      <span className="set-lineup-text">
        <span className="set-lineup-title" title={song.title}>{song.title}</span>
        <span className="set-lineup-meta">
          <span className="set-lineup-artist" title={song.artist || undefined} data-unknown={song.artist.trim() ? undefined : true}>{artistOrPlaceholder(song.artist)}</span>
          {reason ? <span className="set-flag" data-busy={splitting || undefined}><Icon name={splitting ? "stems" : "warning"} size={12} />{reason}</span> : null}
          {note ? <span className="set-flag" data-note>{note}</span> : null}
        </span>
      </span>
      <span className="set-lineup-facts" aria-label={`${song.bpm === null ? "no tempo" : `${song.bpm.toFixed(1)} BPM`}, key ${song.key ?? "unknown"}`}>
        <span>{song.bpm === null ? "—" : song.bpm.toFixed(1)}</span>
        <span>{song.key ?? "—"}</span>
      </span>
      <span className="set-lineup-actions">
        <button type="button" className="studio-button studio-button-ghost icon-button" aria-label={`Move ${song.title} up`} disabled={index === 0} onClick={() => controller.moveInLineup(song.uid, -1)}><Icon name="left" size={14} className="icon-up" /></button>
        <button type="button" className="studio-button studio-button-ghost icon-button" aria-label={`Move ${song.title} down`} disabled={index === count - 1} onClick={() => controller.moveInLineup(song.uid, 1)}><Icon name="right" size={14} className="icon-down" /></button>
        <button type="button" className="studio-button studio-button-ghost icon-button" aria-label={`Remove ${song.title} from the lineup`} onClick={() => controller.removeSong(song.uid)}><Icon name="x" size={14} /></button>
      </span>
    </li>
  );
}

const songs = (count: number) => `${count} ${count === 1 ? "song" : "songs"}`;

/** Lineup songs that play their full mix: a split lets automix mix them by stems. */
const stemless = (lineup: readonly LineupSong[]) => lineup.filter(playsFullMix).length;

/**
 * The stem split of the lineup's stemless songs: its action, its progress while it runs, and its failures with a retry. With no stem
 * model installed no split can succeed, so it says so and offers Setup's Stems step instead.
 */
function SplitStems({ controller, state, stems }: { controller: SetController; state: SetState; stems: StemSetup }) {
  const { splitting, splitFailure } = state;
  const waiting = stemless(state.lineup);
  if (stems.missing && !splitting) {
    return waiting > 0 ? (
      <StateBlock kind="unavailable" title="No stem model installed" detail={`${songs(waiting)} ${waiting === 1 ? "plays its" : "play their"} full mix, so automix can only cut and fade ${waiting === 1 ? "it" : "them"}. Install a stem model in Setup to split them.`}>
        <button type="button" className="studio-button" onClick={stems.open}><Icon name="stems" size={14} /> Set up stems</button>
      </StateBlock>
    ) : null;
  }
  if (splitting) {
    const progress = `${splitting.done} of ${songs(splitting.total)}${splitting.failed > 0 ? `, ${splitting.failed} failed` : ""}`;
    return (
      <div className="set-split" role="status">
        <ProgressBar label="Splitting stems" value={splitting.done / splitting.total} valueText={progress} showLabel size="thin" />
        <div className="set-split-row">
          <span className="set-split-now" title={splitting.title}>{splitting.stopping ? "Stopping after" : "Splitting"} {splitting.title}</span>
          <button type="button" className="studio-button studio-button-ghost" disabled={splitting.stopping} onClick={() => controller.stopSplitting()}
            data-hint="Stop after the song splitting now">Stop</button>
        </div>
      </div>
    );
  }
  return (
    <>
      {waiting > 0 ? (
        <button type="button" className="studio-button set-analyse" onClick={() => void controller.splitStems()}
          data-hint={state.revisions.length > 0 ? "Split them one at a time, then replan so they are placed" : "Split them one at a time so the plan can place them"}>
          <Icon name="stems" size={14} /> Split stems of {songs(waiting)}
        </button>
      ) : null}
      {splitFailure ? (
        <StateBlock kind="failed" title={splitFailure.title} detail={splitFailure.message}>
          {waiting > 0 ? <button type="button" className="studio-button" onClick={() => void controller.splitStems()}>Retry</button> : null}
          <button type="button" className="studio-button studio-button-ghost" onClick={() => controller.dismissSplitFailure()}>Dismiss</button>
        </StateBlock>
      ) : null}
    </>
  );
}

type Search = { readonly state: "idle" } | { readonly state: "pending" } | { readonly state: "failed"; readonly message: string } | { readonly state: "ready"; readonly tracks: readonly LibraryTrack[] };

/** The library's add button, named in the empty state's help too. */
const ADD_SELECTED = "Add selected";

function AddSongs({ controller, lineup }: { controller: SetController; lineup: readonly LineupSong[] }) {
  const { library, view } = useServices();
  const selection = useStore(view, (state) => state.selection.tracks);
  const catalog = useTagCatalog(library);
  const tags = catalog.kind === "ready" ? catalog.value : null;
  const [text, setText] = useState("");
  const [search, setSearch] = useState<Search>({ state: "idle" });
  const have = new Set(lineup.map((song) => song.uid));
  const fresh = selection.filter((uid) => !have.has(uid));
  // The library's own search language: field prefixes (bpm:124-128, key:8A~, tag:…) become rules, the rest is full text.
  const parsed = parseSearch(text.trim(), tags);
  const queryKey = JSON.stringify([parsed.text, parsed.rules]);
  const searchable = parsed.text !== "" || parsed.rules.length > 0;

  useEffect(() => {
    if (!searchable) {
      setSearch({ state: "idle" });
      return;
    }
    const [query, rules] = JSON.parse(queryKey) as [string, typeof parsed.rules];
    setSearch({ state: "pending" });
    let live = true;
    const timer = setTimeout(() => {
      library.tracksQuery({ ...(query ? { text: query } : {}), limit: 8, filter: { match: "all", rules: [{ field: "missing", op: "is", value: false }, ...rules] } }).then(
        (page) => { if (live) setSearch({ state: "ready", tracks: page.tracks }); },
        (error: unknown) => { if (live) setSearch({ state: "failed", message: error instanceof Error ? error.message : String(error) }); },
      );
    }, 180);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [library, queryKey, searchable]);

  return (
    <div className="set-add">
      <div className="set-add-row">
        <label className="set-search">
          <Icon name="search" size={14} />
          <span className="visually-hidden">Find songs to add</span>
          <input className="studio-input" type="search" value={text} placeholder="Find songs" onChange={(event) => setText(event.target.value)}
            onKeyDown={(event) => { if (event.key === "Escape" && text) { event.stopPropagation(); setText(""); } }} />
        </label>
        <button type="button" className="studio-button" disabled={fresh.length === 0} onClick={() => void controller.addTracks(fresh)}
          data-hint={fresh.length === 0 ? "Select songs in the library to add them here" : "Add the songs selected in the library"}>
          <Icon name="plus" size={14} /> {ADD_SELECTED}{fresh.length > 0 ? ` (${fresh.length})` : ""}
        </button>
      </div>
      {parsed.problems.length > 0 ? <p className="set-muted" role="status">{parsed.problems.join(" · ")}</p> : null}
      {search.state === "pending" ? <Skeleton lines={2} label="Searching the library" /> : null}
      {search.state === "failed" ? <StateBlock kind="failed" title="Library search failed" detail={search.message} /> : null}
      {search.state === "ready" && search.tracks.length === 0 ? <p className="set-muted">No songs match “{text.trim()}”.</p> : null}
      {search.state === "ready" && search.tracks.length > 0 ? (
        <ul className="set-results" aria-label="Search results">
          {search.tracks.map((track) => (
            <li key={track.uid}>
              <span className="set-result-text"><span title={track.meta.title}>{track.meta.title}</span><small title={track.meta.artist || undefined} data-unknown={track.meta.artist.trim() ? undefined : true}>{artistOrPlaceholder(track.meta.artist)}</small></span>
              <span className="set-result-bpm">{track.meta.bpm === null ? "" : track.meta.bpm.toFixed(0)}</span>
              <button type="button" className="studio-button studio-button-ghost icon-button" aria-label={`Add ${track.meta.title} to the lineup`} disabled={have.has(track.uid)}
                onClick={() => void controller.addTracks([track.uid])}><Icon name={have.has(track.uid) ? "check" : "plus"} size={14} /></button>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}

function SetsMenu({ controller, sets }: { controller: SetController; sets: SetState["sets"] }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    void controller.refreshSets();
    const onPointer = (event: PointerEvent) => { if (!root.current?.contains(event.target as Node)) setOpen(false); };
    document.addEventListener("pointerdown", onPointer);
    return () => document.removeEventListener("pointerdown", onPointer);
  }, [controller, open]);
  return (
    <div className="set-menu" ref={root} onKeyDown={(event) => {
      if (event.key !== "Escape" || !open) return;
      event.stopPropagation();
      setOpen(false);
      root.current?.querySelector<HTMLButtonElement>("button")?.focus();
    }}>
      <button type="button" className="studio-button" aria-expanded={open} aria-haspopup="true" onClick={() => setOpen(!open)}><Icon name="folder" size={14} /> Sets</button>
      {open ? (
        <div className="set-menu-pop" role="region" aria-label="Saved sets">
          {sets.state === "pending" ? <Skeleton lines={3} label="Loading saved sets" /> : null}
          {sets.state === "failed" ? <StateBlock kind="failed" title="Saved sets did not load" detail={sets.message}><button type="button" className="studio-button" onClick={() => void controller.refreshSets()}>Retry</button></StateBlock> : null}
          {sets.state === "ready" && sets.sets.length === 0 ? <StateBlock kind="empty" title="No saved sets" detail="Plan a set, name it and press Save." /> : null}
          {sets.state === "ready" && sets.sets.length > 0 ? (
            <ul className="set-menu-list">
              {sets.sets.map((set) => (
                <li key={set.uid}>
                  <button type="button" className="set-menu-open" onClick={() => { setOpen(false); void controller.open(set.uid); }}>
                    <span title={set.name}>{set.name}</span><small>{new Date(set.updated_at).toLocaleDateString()}</small>
                  </button>
                  <HoldButton required className="studio-button studio-button-ghost studio-button-danger icon-button" aria-label={`Delete the set ${set.name}`}
                    data-hint="Hold to delete this saved set" onConfirm={() => void controller.deleteSet(set.uid)}><Icon name="x" size={14} /></HoldButton>
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

function Diagnostics({ arrangement, controller }: { arrangement: Arrangement; controller: SetController }) {
  if (arrangement.diagnostics.length === 0) return <p className="set-diagnostics-none"><Icon name="check" size={14} /> Automix found nothing to fix.</p>;
  return (
    <ul className="set-diagnostics" aria-label="Automix notes">
      {arrangement.diagnostics.map((one, at) => {
        const target = one.ref !== undefined && arrangement.parts.some((part) => part.id === one.ref) ? one.ref : diagnosticTarget(arrangement, one);
        const body = (
          <>
            <span className="set-severity" data-severity={one.severity}><Icon name={one.severity === "info" ? "help" : "warning"} size={12} />{one.severity}</span>
            <span className="set-diagnostic-text" title={`${one.message} (${one.code})`}>{one.message}</span>
          </>
        );
        return (
          <li key={`${one.code}-${at}`}>
            {target ? <button type="button" className="set-diagnostic" data-hint="Select what this is about" onClick={() => controller.select(target)}>{body}</button> : <div className="set-diagnostic">{body}</div>}
          </li>
        );
      })}
    </ul>
  );
}

const minutes = (seconds: number) => `${Math.round(seconds / 60)} min`;

export function SetPanel() {
  const services = useServices();
  const controller = setControllerFor(services);
  const state = useStore(controller.state, (value) => value);
  const connection = useStudio((value) => value.connection);
  const arrangement = state.revisions[state.current]?.arrangement ?? null;
  const usable = state.lineup.filter((song) => unusableReason(song) === null);
  const unanalysed = state.lineup.filter((song) => !song.analysed && !song.missing);
  const blocked = arrangement ? blockingError(arrangement) : null;
  const playable = arrangement !== null && !blocked && connection === "connected" && state.busy === null;
  const edited = arrangement ? hasUserEdits(arrangement) : false;
  const totalSeconds = state.lineup.reduce((sum, song) => sum + song.seconds, 0);
  const waiting = stemless(state.lineup);
  const planning = state.busy !== null || state.splitting !== null;
  const stems = useStemSetup();
  const numbers = arrangement ? songNumbers(arrangement) : null;
  /** A lineup song's number in the planned set (undefined before a plan, null when the plan left it out). */
  const plannedNumber = (song: LineupSong): number | null | undefined => {
    if (!arrangement || !numbers) return undefined;
    const placed = arrangement.songs.find((one) => one.track.track_id === song.track_id && one.track.plugin_id === song.plugin_id);
    return placed ? numbers.get(placed.id) ?? null : null;
  };
  const tempos = state.lineup.flatMap((song) => (song.bpm === null ? [] : [song.bpm]));
  const lineupBpm = tempos.length > 0 ? tempos.reduce((sum, bpm) => sum + bpm, 0) / tempos.length : null;

  const names = (song: Song): SongNames => {
    const found = state.lineup.find((one) => one.track_id === song.track.track_id && one.plugin_id === song.track.plugin_id);
    const scene = arrangement?.scenes.find((one) => one.song === song.id)?.title;
    return found ? { title: found.title, artist: found.artist } : { title: scene ?? song.track.track_id, artist: "" };
  };

  /** A source song dragged from a listing joins the lineup (and is placed by the next plan). */
  const dropTracks = (data: DataTransfer): boolean => {
    const raw = data.getData(TRACK_MIME);
    if (!raw) return false;
    const dragged = JSON.parse(raw) as DraggedTrack;
    void controller.addRefs([{ plugin_id: dragged.pluginId, track_id: dragged.track.id }]);
    return true;
  };
  const onLineupDrop = (event: DragEvent<HTMLElement>) => { if (dropTracks(event.dataTransfer)) event.preventDefault(); };

  const onKeys = (event: KeyboardEvent<HTMLElement>) => {
    if (!(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "z" || event.target instanceof HTMLInputElement) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.shiftKey) controller.redo();
    else controller.undo();
  };

  const planButton = (
    <HoldButton required={edited} className={`studio-button${arrangement ? "" : " studio-button-primary"}`} disabled={usable.length === 0 || planning}
      data-hint={state.splitting ? "Stems are splitting: the set replans when they are done" : usable.length === 0 ? "Add songs that are analysed first" : edited ? "Hold to plan from scratch: your edits and locks are dropped" : "Plan a set from the lineup"}
      onConfirm={() => void controller.plan("fresh")}>
      <Icon name="automix" size={16} /> {arrangement ? "Plan again" : "Plan the set"}
    </HoldButton>
  );
  const planButtons = (
    <div className="set-plan-actions">
      <button type="button" className="studio-button" disabled={!arrangement || planning} onClick={() => void controller.plan("take")}
        data-hint="A different plan with a new seed; locked songs and changes stay">Another take</button>
      <button type="button" className="studio-button" disabled={!arrangement || planning} onClick={() => void controller.plan("replan")}
        data-hint="Plan again around your edits, keeping everything locked">Replan</button>
    </div>
  );

  let main;
  if (arrangement) {
    main = (
      <div className="set-work">
        <Timeline controller={controller} arrangement={arrangement} state={state} names={names} onDropTracks={dropTracks} fitKey={state.revisions[0]?.at ?? 0} />
        <div className="set-foot">
          <Inspector controller={controller} arrangement={arrangement} state={state} names={names} />
          <div className="set-notes">
            <p className="section-label">Automix notes
              <span className="set-notes-actions">
                {waiting > 0 && !state.splitting && arrangement.diagnostics.some((one) => one.code === "stems_missing") ? (
                  stems.missing ? (
                    <button type="button" className="studio-button studio-button-ghost" onClick={stems.open}
                      data-hint="No stem model is installed: open Setup on its Stems step"><Icon name="stems" size={14} /> Set up stems</button>
                  ) : (
                    <button type="button" className="studio-button studio-button-ghost" onClick={() => void controller.splitStems()}
                      data-hint="Split them one at a time, then replan so they mix by stems"><Icon name="stems" size={14} /> Split {songs(waiting)}</button>
                  )
                ) : null}
                <span className="set-count">{arrangement.diagnostics.length}</span>
              </span>
            </p>
            <Diagnostics arrangement={arrangement} controller={controller} />
          </div>
        </div>
      </div>
    );
  } else if (state.busy) {
    main = (
      <div className="set-pending" aria-busy="true">
        <StateBlock kind="pending" title={`${state.busy}…`} detail="Automix is ordering the songs and choosing each change." />
        <div className="set-skeleton" aria-hidden="true">{Array.from({ length: 6 }, (_, at) => <span key={at} style={{ marginLeft: `${at * 14}%` }} />)}</div>
      </div>
    );
  } else if (state.failure && state.lineup.length > 0) {
    main = (
      <StateBlock kind="failed" title={state.failure.title} detail={`${state.failure.message} (${state.failure.code})`}>
        <button type="button" className="studio-button" onClick={() => void controller.plan("fresh")}>Retry</button>
      </StateBlock>
    );
  } else if (state.lineup.length === 0) {
    main = (
      <StateBlock kind="empty" title="Add songs to start" detail={`Find songs on the left, drag songs from a source here, or select songs in the Library tab and add them with ${ADD_SELECTED}. Then plan the set.`} />
    );
  } else if (usable.length === 0) {
    main = (
      <StateBlock kind="unavailable" title="No song in the lineup can be placed yet"
        detail="Automix needs each song analysed (beat grid, energy). Songs without split stems play their full mix.">
        {unanalysed.length > 0 ? <button type="button" className="studio-button" onClick={() => void controller.analyse()}>Analyse {songs(unanalysed.length)}</button> : null}
      </StateBlock>
    );
  } else {
    main = (
      <StateBlock kind="empty" title="Ready to plan"
        detail={`${usable.length} of ${songs(state.lineup.length)} can be placed.${waiting > 0 ? ` ${waiting} ${waiting === 1 ? "plays its" : "play their"} full mix (cuts and fades only) until ${waiting === 1 ? "its" : "their"} stems are split${stems.missing ? ", which needs a stem model (Set up stems, on the left)" : " (on the left)"}.` : ""} Choose a vibe on the left, then press Plan the set above.`} />
    );
  }

  return (
    <PanelBody label="Set" className="set-panel">
      <div className="set-layout" onKeyDown={onKeys}>
        <header className="set-bar">
          <label className="set-name">
            <span className="visually-hidden">Set name</span>
            <input className="studio-input" value={state.name} placeholder="Untitled set" maxLength={128} onChange={(event) => controller.setName(event.target.value)} />
          </label>
          <button type="button" className="studio-button" disabled={!arrangement || !state.name.trim() || state.busy !== null || (!state.dirty && state.saved !== null)}
            data-hint={!state.name.trim() ? "Name the set to save it" : "Save the set in the library"} onClick={() => void controller.save()}>
            {state.saved && !state.dirty ? <><Icon name="check" size={14} /> Saved</> : "Save"}
          </button>
          <SetsMenu controller={controller} sets={state.sets} />
          <button type="button" className="studio-button studio-button-ghost" onClick={() => controller.newSet()} disabled={!arrangement && !state.name}
            data-hint="Start a new set from the same lineup">New</button>
          <span className="set-bar-spacer" />
          <SetChip />
          {planButton}
          {blocked ? <span className="set-blocked" role="status" title={blocked.message}><Icon name="warning" size={14} /><span>Can’t play: {blocked.message}</span></span> : null}
          {state.playing?.active ? (
            <button type="button" className="studio-button" onClick={() => void controller.stop()} data-hint="Stop the set’s changes; what plays keeps playing">
              <Icon name="pause" size={14} /> Stop set
            </button>
          ) : (
            <button type="button" className="studio-button studio-button-primary" disabled={!playable} onClick={() => void controller.play()}
              data-hint={blocked ? `Can’t play: ${blocked.message}` : connection !== "connected" ? "The engine is not connected" : "Play the set from its first song"}>
              <Icon name="play" size={14} /> Play set
            </button>
          )}
        </header>

        <aside className="set-side" aria-label="Lineup and automix" onDragOver={(event) => { if (event.dataTransfer.types.includes(TRACK_MIME)) event.preventDefault(); }} onDrop={onLineupDrop}>
          <div className="set-section">
            <p className="section-label">Lineup <span className="set-count">{state.lineup.length} {state.lineup.length === 1 ? "song" : "songs"}{totalSeconds > 0 ? ` · ${minutes(totalSeconds)}` : ""}</span></p>
            {state.lineup.length === 0 && state.adding === 0 ? <p className="set-muted">No songs yet. Find them below or drag them here.</p> : null}
            {state.lineup.length > 0 ? (
              <ol className="set-lineup" aria-label="Lineup">
                {state.lineup.map((song, index) => (
                  <LineupRow key={song.uid} song={song} index={index} count={state.lineup.length} planned={plannedNumber(song)} splitting={state.splitting?.uid === song.uid} controller={controller} />
                ))}
              </ol>
            ) : null}
            {state.adding > 0 ? <Skeleton lines={Math.min(3, state.adding)} label="Adding songs" /> : null}
            {unanalysed.length > 0 && usable.length > 0 ? (
              <button type="button" className="studio-button studio-button-ghost set-analyse" onClick={() => void controller.analyse()}>
                <Icon name="wave" size={14} /> Analyse {songs(unanalysed.length)}
              </button>
            ) : null}
            <SplitStems controller={controller} state={state} stems={stems} />
            <AddSongs controller={controller} lineup={state.lineup} />
          </div>

          <div className="set-section">
            <p className="section-label">Automix</p>
            <Choice label="Vibe" value={state.options.vibe} options={VIBES} onChange={(vibe) => controller.setOptions({ vibe })} />
            <Choice label="Changes" value={state.options.bold} options={BOLD} onChange={(bold) => controller.setOptions({ bold })} />
            <Choice label="Time per song" value={state.options.stay} options={STAY_CHOICES.map((one) => ({ ...one, hint: stayText(one.value, lineupBpm) }))}
              onChange={(stay) => controller.setOptions({ stay })} note={stayText(state.options.stay, lineupBpm)} />
            <Choice label="Decks" value={state.options.max_decks} options={DECKS} onChange={(max_decks) => controller.setOptions({ max_decks })} />
            <label className="set-check">
              <input type="checkbox" checked={state.options.lead} onChange={(event) => controller.setOptions({ lead: event.target.checked })} />
              <span>Keep the first song first</span>
            </label>
            {planButtons}
          </div>

          <div className="set-section">
            <p className="section-label">Revisions
              <span className="set-history-actions">
                <button type="button" className="studio-button studio-button-ghost" disabled={state.current <= 0} onClick={() => controller.undo()} aria-keyshortcuts="Control+Z">Undo</button>
                <button type="button" className="studio-button studio-button-ghost" disabled={state.current >= state.revisions.length - 1} onClick={() => controller.redo()} aria-keyshortcuts="Control+Shift+Z">Redo</button>
              </span>
            </p>
            {state.revisions.length === 0 ? <p className="set-muted">Each plan and edit is kept here; pick one to go back to it.</p> : (
              <ol className="set-revisions" aria-label="Revisions">
                {state.revisions.map((one, index) => (
                  <li key={`${one.arrangement.revision}-${index}`}>
                    <button type="button" className="set-revision" aria-current={index === state.current ? "true" : undefined} onClick={() => controller.showRevision(index)}>
                      <span className="set-revision-number">r{one.arrangement.revision}</span>
                      <span className="set-revision-label" title={one.label}>{one.label}</span>
                      <span className="set-revision-time">{new Date(one.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</span>
                    </button>
                  </li>
                ))}
              </ol>
            )}
          </div>
        </aside>

        <div className="set-main">
          {state.busy && arrangement ? <div className="set-line" role="status"><StateBlock kind="pending" title={`${state.busy}…`} /></div> : null}
          {state.failure && (arrangement || state.lineup.length === 0) ? (
            <div className="set-line">
              <StateBlock kind="failed" title={state.failure.title} detail={`${state.failure.message} (${state.failure.code})`}>
                <button type="button" className="studio-button" onClick={() => controller.dismissFailure()}>Dismiss</button>
              </StateBlock>
            </div>
          ) : null}
          {main}
        </div>
      </div>
    </PanelBody>
  );
}

