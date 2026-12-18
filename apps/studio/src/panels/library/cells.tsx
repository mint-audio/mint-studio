import { useEffect, useRef, useState } from "react";
import { GRID_SURE } from "../../bridge/analysis";
import { primaryLocation, type LibraryTrack, type Rating, type TagCatalog, type TrackColour } from "../../bridge/library";
import { formatTime } from "../../components/format";
import { Icon } from "../../components/Icon";
import { ClockIcon } from "./icons";
import type { RowJob } from "./jobs";
import { FIT_WORDS, keyText, type KeyFit, type KeyNotation } from "./keys";

export const COLOUR_NAME: Readonly<Record<TrackColour, string>> = {
  pink: "Pink", red: "Red", orange: "Orange", yellow: "Yellow", green: "Green", aqua: "Aqua", blue: "Blue", purple: "Purple",
};

export function Swatch({ colour }: { colour: TrackColour | null }) {
  return <span className="lib-swatch" data-colour={colour ?? "none"} aria-hidden="true" />;
}

/** What a row's status says in words: missing file, jobs, stems, analysis. */
export function statusWords(track: LibraryTrack, analysis: RowJob | undefined, stems: RowJob | undefined): string {
  if (track.flags.missing || primaryLocation(track).status === "missing") return "File missing";
  if (stems?.state === "running") return `Splitting stems ${Math.round(stems.fraction * 100)}%`;
  if (stems?.state === "queued") return "Stems queued";
  if (analysis?.state === "running") return `Analysing ${Math.round(analysis.fraction * 100)}%`;
  if (analysis?.state === "queued") return "Analysis queued";
  if (stems?.state === "failed") return `Stem split failed: ${stems.message}`;
  if (analysis?.state === "failed") return `Analysis failed: ${analysis.message}`;
  if (track.flags.has_stems) return "Stems ready";
  if (track.analysis) return "Analysed, no stems";
  return "Not analysed";
}

/** The art-and-status cell: one icon per state, never colour alone, with its words for screen readers and the tooltip. */
export function StatusCell({ track, analysis, stems }: { track: LibraryTrack; analysis: RowJob | undefined; stems: RowJob | undefined }) {
  const words = statusWords(track, analysis, stems);
  const missing = track.flags.missing || primaryLocation(track).status === "missing";
  const running = stems?.state === "running" ? stems : analysis?.state === "running" ? analysis : null;
  const queued = stems?.state === "queued" || analysis?.state === "queued";
  const failed = stems?.state === "failed" || analysis?.state === "failed";
  const kind = missing ? "missing" : running ? "running" : queued ? "queued" : failed ? "failed" : track.flags.has_stems ? "stems" : track.analysis ? "analysed" : "raw";
  return (
    <span className="lib-status" data-kind={kind} title={words}>
      {running ? (
        <svg className="lib-ring" viewBox="0 0 20 20" aria-hidden="true">
          <circle cx="10" cy="10" r="8" pathLength="100" />
          <circle cx="10" cy="10" r="8" pathLength="100" className="lib-ring-fill" style={{ strokeDasharray: `${Math.round(running.fraction * 100)} 100` }} />
        </svg>
      ) : kind === "missing" || kind === "failed" ? <Icon name="warning" size={16} />
        : kind === "stems" ? <Icon name="stems" size={16} />
        : kind === "analysed" ? <Icon name="wave" size={16} />
        : kind === "queued" ? <ClockIcon />
        : <span className="lib-status-raw" aria-hidden="true" />}
      <span className="visually-hidden">{words}</span>
    </span>
  );
}

/** The analysis badge column: "no grid", "unsure grid" below trust 0.55, or the job. */
export function AnalysisBadge({ track, job }: { track: LibraryTrack; job: RowJob | undefined }) {
  if (job?.state === "running") return <span className="lib-badge" data-kind="running">{job.stage} {Math.round(job.fraction * 100)}%</span>;
  if (job?.state === "queued") return <span className="lib-badge">Queued</span>;
  if (job?.state === "failed") return <span className="lib-badge" data-kind="failed" title={job.message}>Failed: {job.code}</span>;
  if (!track.analysis) return <span className="lib-badge" data-kind="none">Not analysed</span>;
  if (track.analysis.grid_trust === null || track.meta.bpm === null) return <span className="lib-badge" data-kind="warn">No grid</span>;
  if (track.analysis.grid_trust < GRID_SURE) return <span className="lib-badge" data-kind="warn" title={`Grid trust ${track.analysis.grid_trust.toFixed(2)}`}>Unsure grid</span>;
  return <span className="lib-badge" data-kind="ok">Analysed</span>;
}

export function KeyCell({ track, notation, fit, against }: { track: LibraryTrack; notation: KeyNotation; fit: KeyFit | null; against: string | null }) {
  const text = keyText(track.meta.key, notation);
  if (!text) return <span className="lib-dim">{track.meta.key_hint ? <span title="From the file's tags, not analysed">{track.meta.key_hint}?</span> : null}</span>;
  return (
    <span className="lib-key" data-fit={fit ?? undefined} title={fit && against ? `Fits ${against}: ${FIT_WORDS[fit]}` : undefined}>
      {fit ? <span className="lib-fit" aria-hidden="true">{fit === "same" ? "=" : fit === "relative" ? "⇅" : "±"}</span> : null}
      {text}
      {fit && against ? <span className="visually-hidden">, fits {against}: {FIT_WORDS[fit]}</span> : null}
    </span>
  );
}

export function BpmCell({ track, near }: { track: LibraryTrack; near: boolean }) {
  if (track.meta.bpm === null) return <span className="lib-dim" title={track.meta.bpm_hint ? "From the file's tags, not analysed" : undefined}>{track.meta.bpm_hint ? `${track.meta.bpm_hint}?` : ""}</span>;
  const bpm = track.meta.bpm;
  return (
    <span className="lib-bpm" data-near={near || undefined}>
      {near ? <span className="lib-fit" aria-hidden="true">≈</span> : null}
      {bpm.toFixed(bpm % 1 === 0 ? 0 : 1)}
      {near ? <span className="visually-hidden">, near the master tempo</span> : null}
    </span>
  );
}

export function EnergyCell({ energy }: { energy: number | null }) {
  if (energy === null) return <span className="lib-dim" />;
  const level = Math.max(1, Math.min(10, Math.round(energy * 10)));
  return (
    <span className="lib-energy" aria-label={`Energy ${level} of 10`}>
      <span className="lib-energy-bar" aria-hidden="true"><i style={{ width: `${level * 10}%` }} /></span>
      <span aria-hidden="true">{level}</span>
    </span>
  );
}

/** Five stars, each a button; pressing the current rating clears it. The cell shows the library's answer, not the click. */
export function RatingCell({ rating, title, onRate }: { rating: Rating; title: string; onRate: ((rating: Rating) => void) | null }) {
  const stars = [1, 2, 3, 4, 5] as const;
  if (!onRate) {
    return <span className="lib-stars" aria-label={rating === 0 ? "Unrated" : `${rating} of 5 stars`}>{stars.map((n) => <span key={n} aria-hidden="true" data-on={n <= rating || undefined}>★</span>)}</span>;
  }
  return (
    <span className="lib-stars" role="group" aria-label={`Rating of ${title}: ${rating === 0 ? "unrated" : `${rating} of 5`}`}>
      {stars.map((n) => (
        <button
          key={n}
          type="button"
          tabIndex={-1}
          className="lib-star"
          data-on={n <= rating || undefined}
          aria-label={n === rating ? `Clear rating of ${title}` : `Rate ${title} ${n} ${n === 1 ? "star" : "stars"}`}
          onClick={(event) => { event.stopPropagation(); onRate(n === rating ? 0 : n); }}
        >
          ★
        </button>
      ))}
    </span>
  );
}

export function ColourCell({ colour, title, onOpen }: { colour: TrackColour | null; title: string; onOpen: ((anchor: HTMLElement) => void) | null }) {
  const body = (
    <>
      <Swatch colour={colour} />
      <span className="lib-colour-name">{colour ? COLOUR_NAME[colour] : onOpen ? "None" : ""}</span>
    </>
  );
  if (!onOpen) return <span className="lib-colour">{body}</span>;
  return (
    <button type="button" tabIndex={-1} className="lib-colour lib-cell-button" aria-label={`Colour of ${title}: ${colour ? COLOUR_NAME[colour] : "none"}`} onClick={(event) => { event.stopPropagation(); onOpen(event.currentTarget); }}>
      {body}
    </button>
  );
}

export function TagsCell({ track, catalog, title, onOpen }: { track: LibraryTrack; catalog: TagCatalog | null; title: string; onOpen: ((anchor: HTMLElement) => void) | null }) {
  const names = new Map(catalog?.categories.flatMap((category) => category.tags.map((tag) => [tag.uid, tag.name] as const)) ?? []);
  const tags = track.user.tags.map((uid) => names.get(uid)).filter((name): name is string => Boolean(name));
  const chips = tags.length === 0 ? <span className="lib-dim">{onOpen ? "Add tags" : ""}</span> : tags.map((name) => <span key={name} className="lib-tag">{name}</span>);
  if (!onOpen) return <span className="lib-tags" title={tags.join(", ")}>{chips}</span>;
  return (
    <button type="button" tabIndex={-1} className="lib-tags lib-cell-button" title={tags.join(", ")} aria-label={`Tags of ${title}: ${tags.length > 0 ? tags.join(", ") : "none"}`} onClick={(event) => { event.stopPropagation(); onOpen(event.currentTarget); }}>
      {chips}
    </button>
  );
}

/** The comment, edited in place: Enter saves, Escape leaves it as the library has it. */
export function CommentEditor({ value, title, onSave, onDone }: { value: string; title: string; onSave: (comment: string) => void; onDone: () => void }) {
  const [text, setText] = useState(value);
  const input = useRef<HTMLInputElement>(null);
  const finished = useRef(false);
  const finish = (save: boolean) => {
    if (finished.current) return;
    finished.current = true;
    if (save && text !== value) onSave(text);
    onDone();
  };
  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);
  return (
    <input
      ref={input}
      className="lib-comment-input"
      aria-label={`Comment of ${title}`}
      value={text}
      maxLength={1024}
      onChange={(event) => setText(event.target.value)}
      onClick={(event) => event.stopPropagation()}
      onKeyDown={(event) => {
        event.stopPropagation();
        if (event.key === "Enter") finish(true);
        else if (event.key === "Escape") finish(false);
      }}
      onBlur={() => finish(true)}
    />
  );
}

const DATE = new Intl.DateTimeFormat(undefined, { year: "numeric", month: "short", day: "numeric" });
export const shortDate = (iso: string | null): string => (iso ? DATE.format(new Date(iso)) : "");
export const duration = (track: LibraryTrack): string => (track.meta.duration_ms ? formatTime(track.meta.duration_ms / 1000) : "");
