import { StateBlock } from "@mint-studio/ui";
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { ControlResponse } from "../../bridge/control";
import type { DeckId } from "../../bridge/engine";
import { LibraryError, type CrateNode, type HistorySession, type HistorySessionSummary, type LibraryTrack, type Uid } from "../../bridge/library";
import { DECK_LETTER, artistOrPlaceholder, formatTime } from "../../components/format";
import { Icon } from "../../components/Icon";
import { PanelBody } from "../../components/PanelBody";
import { useFrame } from "../../components/useFrame";
import { useServices, useStore, useStudio, type Services } from "../../services";
import { Store } from "../../state/store";
import {
  formatDate, formatDuration, formatTimeOfDay, searchPlays, sessionAsCsv, sessionAsText, sessionLabel, trackArtist, trackTitle, uniqueTracks,
  visiblePlays, type PlayRow,
} from "./historyText";

/** What the panel shows, kept outside it so a workspace switch or a closed tab keeps the selection and search (DESIGN.md, Switching). */
interface HistoryView {
  readonly selected: Uid | null;
  readonly search: string;
  readonly showUncounted: boolean;
}

const views = new WeakMap<Services, Store<HistoryView>>();
function historyView(services: Services): Store<HistoryView> {
  let view = views.get(services);
  if (!view) {
    view = new Store<HistoryView>({ selected: null, search: "", showUncounted: false });
    views.set(services, view);
  }
  return view;
}

type Load<T> = { readonly state: "pending" } | { readonly state: "ready"; readonly value: T } | { readonly state: "failed"; readonly code: string; readonly message: string };

const failure = (error: unknown): { code: string; message: string } =>
  error instanceof LibraryError ? { code: error.code, message: error.message } : { code: "internal", message: error instanceof Error ? error.message : String(error) };

const refusal = (response: ControlResponse): { code: string; message: string } | null =>
  response.ok ? null : { code: response.error.domain_code ?? response.error.code, message: response.error.message };

interface Detail {
  readonly session: HistorySession;
  readonly tracks: ReadonlyMap<Uid, LibraryTrack>;
}

interface Notice {
  readonly tone: "done" | "failed";
  readonly text: string;
}

const SESSION_LIMIT = 200;
const ALL_DECKS: readonly DeckId[] = [1, 2, 3, 4];

/** Sessions, then a session's plays (DESIGN.md, Per-panel requirements: History). Studio only. */
export function HistoryPanel() {
  const services = useServices();
  const { library, commands } = services;
  const viewStore = historyView(services);
  const view = useStore(viewStore, (state) => state);
  const [revision, setRevision] = useState(0);
  const [sessions, setSessions] = useState<Load<readonly HistorySessionSummary[]>>({ state: "pending" });
  const [detail, setDetail] = useState<Load<Detail>>({ state: "pending" });
  const [readOnly, setReadOnly] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  useEffect(() => library.subscribe((event) => {
    if (event.type !== "library.changed") return;
    const touched = event.external || event.areas?.includes("history") || (event.tracks?.removed.length ?? 0) > 0 || (event.merged?.length ?? 0) > 0;
    if (touched) setRevision((at) => at + 1);
  }), [library]);

  useEffect(() => {
    let live = true;
    library.historySessions({ limit: SESSION_LIMIT }).then(
      (answer) => live && setSessions({ state: "ready", value: answer.sessions }),
      (error: unknown) => live && setSessions({ state: "failed", ...failure(error) }),
    );
    return () => { live = false; };
  }, [library, revision]);

  const list = sessions.state === "ready" ? sessions.value : null;
  const selected = list?.find((one) => one.uid === view.selected) ?? list?.[0] ?? null;
  const selectedUid = selected?.uid ?? null;

  useEffect(() => {
    if (!selectedUid) return;
    let live = true;
    setDetail((before) => (before.state === "ready" && before.value.session.uid === selectedUid ? before : { state: "pending" }));
    (async () => {
      const session = await library.historyGet(selectedUid);
      const uids = [...new Set(session.plays.map((play) => play.track))];
      const { tracks } = uids.length > 0 ? await library.tracksGet(uids) : { tracks: [] };
      return { session, tracks: new Map(tracks.map((track) => [track.uid, track])) };
    })().then(
      (value) => live && setDetail({ state: "ready", value }),
      (error: unknown) => live && setDetail({ state: "failed", ...failure(error) }),
    );
    return () => { live = false; };
  }, [library, selectedUid, revision]);

  const select = useCallback((uid: Uid) => {
    viewStore.update((state) => ({ ...state, selected: uid }));
    setNotice(null);
  }, [viewStore]);

  /** Runs a write; `read_only` turns the panel's writes off and says why (DESIGN.md: unavailable, rename and delete disabled). */
  const write = useCallback(async (run: () => Promise<ControlResponse>, done: (response: ControlResponse) => string): Promise<boolean> => {
    const response = await run();
    const refused = refusal(response);
    if (refused?.code === "read_only") setReadOnly(true);
    setNotice(refused ? { tone: "failed", text: `Library: ${refused.code}. ${refused.message}` } : { tone: "done", text: done(response) });
    return !refused;
  }, []);

  const newest = list?.[0] ?? null;
  const showLive = !list || list.length === 0 || (selected !== null && selected.uid === newest?.uid && selected.ended_at === null);

  return (
    <PanelBody label="History" className="history">
      {sessions.state === "pending" ? <SessionsSkeleton /> : sessions.state === "failed" ? (
        <StateBlock kind="failed" title={`Library: ${sessions.code}`} detail={`The history could not be read. ${sessions.message}`}>
          <button type="button" className="studio-button" onClick={() => setRevision((at) => at + 1)}>Retry</button>
        </StateBlock>
      ) : sessions.value.length === 0 ? (
        <div className="history-empty">
          <StateBlock kind="empty" title="No plays yet" detail="A play is kept when a deck plays a track for 30 seconds or to its end. Load a song and press play." />
          <NowPlaying />
        </div>
      ) : (
        <div className="history-layout">
          <SessionList sessions={sessions.value} selected={selectedUid} onSelect={select} />
          <div className="history-detail">
            {readOnly ? (
              <StateBlock kind="unavailable" title="History is read-only" detail="Another Mint Studio has the library open for writing. Rename, delete and new crates come back when it closes." />
            ) : null}
            {selected ? (
              <SessionDetail
                key={selected.uid}
                summary={selected}
                detail={detail.state === "ready" && detail.value.session.uid === selected.uid ? detail : detail.state === "failed" ? detail : { state: "pending" }}
                view={view}
                viewStore={viewStore}
                readOnly={readOnly}
                notice={notice}
                live={showLive}
                write={write}
                say={setNotice}
                onRetry={() => setRevision((at) => at + 1)}
                onDeleted={() => {
                  const next = sessions.value.find((one) => one.uid !== selected.uid);
                  viewStore.update((state) => ({ ...state, selected: next?.uid ?? null }));
                }}
                commands={commands}
              />
            ) : null}
          </div>
        </div>
      )}
    </PanelBody>
  );
}

function SessionsSkeleton() {
  return (
    <div className="history-layout" role="status" aria-label="Loading the history" data-state="pending">
      <div className="history-sessions">
        {Array.from({ length: 5 }, (_, at) => <span key={at} className="studio-skeleton history-skeleton-session" aria-hidden="true" />)}
      </div>
      <div className="history-detail">
        {Array.from({ length: 8 }, (_, at) => <span key={at} className="studio-skeleton history-skeleton-play" aria-hidden="true" />)}
      </div>
    </div>
  );
}

function SessionList({ sessions, selected, onSelect }: { sessions: readonly HistorySessionSummary[]; selected: Uid | null; onSelect: (uid: Uid) => void }) {
  const list = useRef<HTMLUListElement>(null);
  const move = (event: KeyboardEvent<HTMLUListElement>) => {
    const at = sessions.findIndex((one) => one.uid === selected);
    const next = event.key === "ArrowDown" ? at + 1 : event.key === "ArrowUp" ? at - 1 : event.key === "Home" ? 0 : event.key === "End" ? sessions.length - 1 : null;
    if (next === null) return;
    event.preventDefault();
    const target = sessions[Math.max(0, Math.min(sessions.length - 1, next))];
    if (!target) return;
    onSelect(target.uid);
    list.current?.querySelector<HTMLElement>(`[data-uid="${target.uid}"]`)?.focus();
  };
  return (
    <div className="history-sessions">
      <h3 className="section-label" id="history-sessions-label">Sessions <span className="history-count">{sessions.length}</span></h3>
      <ul ref={list} className="history-session-list" role="listbox" aria-labelledby="history-sessions-label" onKeyDown={move}>
        {sessions.map((session) => {
          const open = session.ended_at === null;
          const label = sessionLabel(session);
          return (
            <li
              key={session.uid}
              role="option"
              data-uid={session.uid}
              aria-selected={session.uid === selected}
              tabIndex={session.uid === selected ? 0 : -1}
              className="history-session"
              title={label}
              onClick={() => onSelect(session.uid)}
            >
              <span className="history-session-name">{label}</span>
              <span className="history-session-meta">
                {session.name.trim() ? <span>{formatDate(session.started_at)}</span> : null}
                <span>{session.plays} {session.plays === 1 ? "play" : "plays"}</span>
                {open ? <span className="studio-badge studio-badge-accent history-open">Open</span> : null}
              </span>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

interface SessionDetailProps {
  readonly summary: HistorySessionSummary;
  readonly detail: Load<Detail>;
  readonly view: HistoryView;
  readonly viewStore: Store<HistoryView>;
  readonly readOnly: boolean;
  readonly notice: Notice | null;
  readonly live: boolean;
  readonly write: (run: () => Promise<ControlResponse>, done: (response: ControlResponse) => string) => Promise<boolean>;
  readonly say: (notice: Notice) => void;
  readonly onRetry: () => void;
  readonly onDeleted: () => void;
  readonly commands: Services["commands"];
}

function SessionDetail({ summary, detail, view, viewStore, readOnly, notice, live, write, say, onRetry, onDeleted, commands }: SessionDetailProps) {
  const [renaming, setRenaming] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [busy, setBusy] = useState(false);
  const renameButton = useRef<HTMLButtonElement>(null);
  const deleteButton = useRef<HTMLButtonElement>(null);
  const label = sessionLabel(summary);
  const open = summary.ended_at === null;
  const wasRenaming = useRef(false);
  useEffect(() => {
    if (wasRenaming.current && !renaming) renameButton.current?.focus();
    wasRenaming.current = renaming;
  }, [renaming]);
  const wasConfirming = useRef(false);
  useEffect(() => {
    if (wasConfirming.current && !confirmDelete) deleteButton.current?.focus();
    wasConfirming.current = confirmDelete;
  }, [confirmDelete]);

  const rows = useMemo(
    () => (detail.state === "ready" ? visiblePlays(detail.value.session, detail.value.tracks, view.showUncounted) : []),
    [detail, view.showUncounted],
  );
  const shown = useMemo(() => searchPlays(rows, view.search), [rows, view.search]);
  const hidden = detail.state === "ready" ? detail.value.session.plays.filter((play) => !play.counted).length : 0;
  const totalMs = rows.reduce((sum, row) => sum + row.play.played_ms, 0);

  const act = async (run: () => Promise<unknown>) => {
    setBusy(true);
    try { await run(); } finally { setBusy(false); }
  };

  const copy = (format: "text" | "csv") => act(async () => {
    if (detail.state !== "ready") return;
    const content = format === "text" ? sessionAsText(detail.value.session, rows) : sessionAsCsv(rows);
    try {
      await navigator.clipboard.writeText(content);
      say({ tone: "done", text: `Copied ${rows.length} ${rows.length === 1 ? "play" : "plays"} as ${format === "text" ? "text" : "CSV"}.` });
    } catch (error) {
      say({ tone: "failed", text: `The clipboard refused the copy. ${error instanceof Error ? error.message : String(error)}` });
    }
  });

  const makeCrate = () => act(async () => {
    const tracks = uniqueTracks(rows);
    const base = `Session ${label}`.slice(0, 120);
    let created: CrateNode | null = null;
    for (let n = 1; n <= 9 && !created; n += 1) {
      const name = n === 1 ? base : `${base} (${n})`;
      const response = await commands.run("crate.create", { name, kind: "crate", parent: null });
      if (response.ok) created = response.result as CrateNode;
      else if (response.error.domain_code !== "duplicate_name") {
        await write(async () => response, () => "");
        return;
      }
    }
    if (!created) {
      say({ tone: "failed", text: `Library: duplicate_name. Crates named “${base}” up to (9) exist already. Rename one first.` });
      return;
    }
    const crate = created;
    await write(() => commands.run("crate.add", { crate: crate.uid, tracks }), () => `Made crate “${crate.name}” with ${tracks.length} ${tracks.length === 1 ? "track" : "tracks"}.`);
  });

  return (
    <article className="history-session-detail" aria-label={label}>
      <header className="history-head">
        {renaming ? (
          <RenameForm
            initial={summary.name}
            placeholder={label}
            onCancel={() => setRenaming(false)}
            onSave={(name) => act(async () => {
              const saved = await write(() => commands.run("library.history.rename", { uid: summary.uid, name }), () => `Renamed the session to “${name}”.`);
              if (saved) setRenaming(false);
            })}
          />
        ) : (
          <div className="history-title-row">
            <div className="history-title">
              <h3 title={label}>{label}</h3>
              <p className="history-sub">
                <span>{formatDate(summary.started_at)}, {formatTimeOfDay(summary.started_at)}–{summary.ended_at ? formatTimeOfDay(summary.ended_at) : "now"}</span>
                <span>{summary.plays} counted {summary.plays === 1 ? "play" : "plays"}</span>
                {detail.state === "ready" ? <span>{formatDuration(totalMs)} played</span> : null}
                {open ? <span className="studio-badge studio-badge-accent">Open</span> : <span className="studio-badge">Ended</span>}
              </p>
            </div>
            <button type="button" ref={renameButton} className="studio-button studio-button-ghost" disabled={busy || readOnly} onClick={() => setRenaming(true)}>Rename</button>
            <button type="button" ref={deleteButton} className="studio-button studio-button-ghost studio-button-danger" disabled={busy || readOnly || confirmDelete} onClick={() => setConfirmDelete(true)}>
              Delete…
            </button>
          </div>
        )}
        <div className="history-actions" role="toolbar" aria-label="Session actions">
          <button type="button" className="studio-button" disabled={busy || detail.state !== "ready" || rows.length === 0 || readOnly} onClick={() => void makeCrate()}
            title={readOnly ? "The library is read-only" : "Make a crate of this session's tracks"}>
            <Icon name="plus" size={16} />Make crate
          </button>
          <button type="button" className="studio-button" disabled={busy || rows.length === 0} onClick={() => void copy("text")}>Copy text</button>
          <button type="button" className="studio-button" disabled={busy || rows.length === 0} onClick={() => void copy("csv")}>Copy CSV</button>
          {open ? (
            <button type="button" className="studio-button studio-button-ghost" disabled={busy || readOnly}
              onClick={() => void act(() => write(() => commands.run("library.history.end", {}), () => "Ended the session. The next counted play starts a new one."))}>
              End session
            </button>
          ) : null}
        </div>
      </header>

      {confirmDelete ? (
        <ConfirmDelete
          label={label}
          plays={detail.state === "ready" ? detail.value.session.plays.length : summary.plays}
          onKeep={() => setConfirmDelete(false)}
          onDelete={() => void act(async () => {
            const deleted = await write(() => commands.run("library.history.delete", { uid: summary.uid }), () => `Deleted the session “${label}”.`);
            setConfirmDelete(false);
            if (deleted) onDeleted();
          })}
        />
      ) : null}

      <p className={`history-notice${notice?.tone === "failed" ? " history-notice-failed" : ""}`} role="status" aria-live="polite">
        {notice ? <><Icon name={notice.tone === "failed" ? "warning" : "check"} size={14} />{notice.text}</> : null}
      </p>

      <div className="history-filters">
        <label className="history-search">
          <Icon name="search" size={16} />
          <span className="visually-hidden">Search plays</span>
          <input
            type="search"
            className="studio-input"
            placeholder="Search title or artist"
            value={view.search}
            onChange={(event) => { const search = event.target.value; viewStore.update((state) => ({ ...state, search })); }}
          />
        </label>
        <label className="history-toggle">
          <input type="checkbox" checked={view.showUncounted} onChange={(event) => { const showUncounted = event.target.checked; viewStore.update((state) => ({ ...state, showUncounted })); }} />
          Show uncounted{hidden > 0 ? ` (${hidden})` : ""}
        </label>
      </div>

      {live ? <NowPlaying /> : null}

      {detail.state === "pending" ? (
        <div role="status" aria-label="Loading plays" data-state="pending" className="history-plays-skeleton">
          {Array.from({ length: 8 }, (_, at) => <span key={at} className="studio-skeleton history-skeleton-play" aria-hidden="true" />)}
        </div>
      ) : detail.state === "failed" ? (
        <StateBlock kind="failed" title={`Library: ${detail.code}`} detail={`The plays of this session could not be read. ${detail.message}`}>
          <button type="button" className="studio-button" onClick={onRetry}>Retry</button>
        </StateBlock>
      ) : rows.length === 0 ? (
        <StateBlock kind="empty" title="No plays yet" detail={hidden > 0 ? `${hidden} short ${hidden === 1 ? "play is" : "plays are"} hidden: turn on Show uncounted to see them.` : "Plays appear here as decks play tracks."} />
      ) : shown.length === 0 ? (
        <StateBlock kind="empty" title="No matching plays" detail={`Nothing in this session matches “${view.search}”.`}>
          <button type="button" className="studio-button" onClick={() => viewStore.update((state) => ({ ...state, search: "" }))}>Clear search</button>
        </StateBlock>
      ) : (
        <PlayTable rows={shown} total={rows.length} />
      )}
    </article>
  );
}

function RenameForm({ initial, placeholder, onSave, onCancel }: { initial: string; placeholder: string; onSave: (name: string) => void; onCancel: () => void }) {
  const [name, setName] = useState(initial);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => { input.current?.focus(); input.current?.select(); }, []);
  const trimmed = name.trim();
  return (
    <form className="history-rename" onSubmit={(event) => { event.preventDefault(); if (trimmed) onSave(trimmed); }}>
      <label className="field field-grow">
        Session name
        <input ref={input} className="studio-input" value={name} maxLength={128} placeholder={placeholder}
          onChange={(event) => setName(event.target.value)} onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); onCancel(); } }} />
      </label>
      <button type="submit" className="studio-button studio-button-primary" disabled={!trimmed}>Save</button>
      <button type="button" className="studio-button studio-button-ghost" onClick={onCancel}>Cancel</button>
    </form>
  );
}

function ConfirmDelete({ label, plays, onDelete, onKeep }: { label: string; plays: number; onDelete: () => void; onKeep: () => void }) {
  const keep = useRef<HTMLButtonElement>(null);
  useEffect(() => keep.current?.focus(), []);
  return (
    <div className="history-confirm" role="group" aria-label="Confirm delete" onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); onKeep(); } }}>
      <Icon name="warning" size={18} />
      <p>Delete “{label}” and its {plays} {plays === 1 ? "play" : "plays"}? Play counts on the tracks stay. This cannot be undone.</p>
      <button type="button" className="studio-button studio-button-danger" onClick={onDelete}>Delete session</button>
      <button type="button" ref={keep} className="studio-button" onClick={onKeep}>Keep it</button>
    </div>
  );
}

function PlayTable({ rows, total }: { rows: readonly PlayRow[]; total: number }) {
  return (
    <div className="history-table-wrap">
      <table className="history-table">
        <caption className="visually-hidden">Plays{rows.length < total ? `, ${rows.length} of ${total} shown` : ""}</caption>
        <thead>
          <tr><th scope="col" className="history-col-time">Time</th><th scope="col" className="history-col-deck">Deck</th><th scope="col">Track</th><th scope="col" className="history-col-played">Played</th></tr>
        </thead>
        <tbody>
          {rows.map((row) => {
            const title = trackTitle(row);
            const artist = trackArtist(row);
            return (
              <tr key={row.play.uid} data-counted={row.play.counted || undefined} data-removed={row.track ? undefined : true}>
                <td className="history-col-time">{formatTimeOfDay(row.play.started_at)}</td>
                <td className="history-col-deck"><span className="deck-chip" data-deck={row.play.deck} aria-label={`Deck ${DECK_LETTER[row.play.deck]}`}>{DECK_LETTER[row.play.deck]}</span></td>
                <td title={artist ? `${title} — ${artist}` : title}>
                  <div className="history-track">
                    <span className="history-track-title">{title}</span>
                    {artist ? <span className="history-track-artist">{artist}</span> : null}
                    {row.play.edit_list ? <span className="studio-badge">Edit</span> : null}
                    {row.play.counted ? null : <span className="studio-badge history-uncounted">Not counted</span>}
                  </div>
                </td>
                <td className="history-col-played">{formatDuration(row.play.played_ms)}</td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

/** Tracks on the decks now: they join the session when the deck stops or ejects them; their position comes from the engine. */
function NowPlaying() {
  const { studio } = useServices();
  const decks = useStudio((state) => state.decks);
  const playing = ALL_DECKS.filter((deck) => decks[deck].transport.playing && decks[deck].track);
  const root = useRef<HTMLDivElement>(null);
  const times = useRef(new Map<DeckId, HTMLSpanElement>());
  useFrame(() => {
    for (const [deck, node] of times.current) {
      const text = formatTime(studio.livePosition(deck));
      if (node.textContent !== text) node.textContent = text;
    }
  }, root);
  if (playing.length === 0) return null;
  return (
    <div ref={root} className="history-live" aria-label="On the decks now">
      <span className="section-label"><span className="history-live-dot" aria-hidden="true" />On the decks now</span>
      <ul className="studio-list">
        {playing.map((deck) => {
          const track = decks[deck].track!;
          return (
            <li key={deck} className="history-live-row">
              <span className="deck-chip" data-deck={deck} aria-label={`Deck ${DECK_LETTER[deck]}`}>{DECK_LETTER[deck]}</span>
              <span className="history-track-title" title={track.title}>{track.title}</span>
              <span className="history-track-artist" title={track.artist || undefined} data-unknown={track.artist.trim() ? undefined : true}>{artistOrPlaceholder(track.artist)}</span>
              <span className="history-live-time">at <span ref={(node) => { if (node) times.current.set(deck, node); else times.current.delete(deck); }}>{formatTime(studio.livePosition(deck))}</span></span>
            </li>
          );
        })}
      </ul>
      <p className="history-live-note">Added to the session when the deck stops, counted after 30 seconds.</p>
    </div>
  );
}
