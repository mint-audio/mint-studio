import { useEffect, useRef, useState } from "react";
import { GRID_SURE, KEY_UNSURE } from "../../bridge/analysis";
import { primaryLocation, type LibraryTrack, type Rating, type TagCatalog, type TrackColour } from "../../bridge/library";
import { UNKNOWN_ARTIST, formatTime } from "../../components/format";
import { Icon } from "../../components/Icon";
import { ClockIcon, StemsIcon } from "./icons";
import type { RowJob } from "./jobs";
import { FIT_WORDS, keyText, type KeyFit, type KeyNotation } from "./keys";
import { parseKey } from "./search";

export const COLOUR_NAME: Readonly<Record<TrackColour, string>> = {
  pink: "Pink", red: "Red", orange: "Orange", yellow: "Yellow", green: "Green", aqua: "Aqua", blue: "Blue", purple: "Purple",
};

/** An artist name, or the placeholder in italics so it does not read as a real artist called "Unknown artist". */
export function ArtistText({ artist, className }: { artist: string | undefined; className: string }) {
  return artist ? <span className={className} title={artist}>{artist}</span> : <span className={className} data-unknown="">{UNKNOWN_ARTIST}</span>;
}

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

/** A stable small number from text, for the generated art tile. */
const hashOf = (text: string): number => {
  let hash = 0;
  for (let at = 0; at < text.length; at += 1) hash = (hash * 31 + text.charCodeAt(at)) | 0;
  return Math.abs(hash);
};

/** The tile a track without artwork gets: its initial on one of six theme-derived fills, the same for every track of the album. */
export function ArtTile({ track }: { track: LibraryTrack }) {
  const seed = track.meta.album || track.meta.artist || track.meta.title;
  const initial = [...(track.meta.title.trim() || "?")][0]!.toUpperCase();
  return <span className="lib-art-tile" data-hue={hashOf(seed) % 6} aria-hidden="true">{initial}</span>;
}

/**
 * The art-and-status cell: the source's artwork (or a generated tile), with the state as a corner badge (one icon per state, never
 * colour alone) and its words for screen readers and the tooltip. A track with nothing to report has no badge.
 */
export function StatusCell({ track, analysis, stems }: { track: LibraryTrack; analysis: RowJob | undefined; stems: RowJob | undefined }) {
  const words = statusWords(track, analysis, stems);
  const missing = track.flags.missing || primaryLocation(track).status === "missing";
  const running = stems?.state === "running" ? stems : analysis?.state === "running" ? analysis : null;
  const queued = stems?.state === "queued" || analysis?.state === "queued";
  const failed = stems?.state === "failed" || analysis?.state === "failed";
  const kind = missing ? "missing" : running ? "running" : queued ? "queued" : failed ? "failed" : track.flags.has_stems ? "stems" : track.analysis ? "analysed" : "raw";
  const artwork = track.meta.artwork;
  return (
    <span className="lib-art" title={words}>
      <ArtTile track={track} />
      {artwork ? <img className="lib-art-image" src={artwork} alt="" loading="lazy" decoding="async" draggable={false} onError={(event) => { event.currentTarget.hidden = true; }} /> : null}
      {kind === "raw" ? null : (
        <span className="lib-status" data-kind={kind}>
          {running ? (
            <svg className="lib-ring" viewBox="0 0 20 20" aria-hidden="true">
              <circle cx="10" cy="10" r="8" pathLength="100" />
              <circle cx="10" cy="10" r="8" pathLength="100" className="lib-ring-fill" style={{ strokeDasharray: `${Math.round(running.fraction * 100)} 100` }} />
            </svg>
          ) : kind === "missing" || kind === "failed" ? <Icon name="warning" size={10} />
            : kind === "stems" ? <StemsIcon size={10} />
            : kind === "analysed" ? <Icon name="wave" size={10} />
            : <ClockIcon />}
        </span>
      )}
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

/** Words for a value read from the file's tags (the library has not analysed the track): the tooltip and what screen readers hear. */
export const TAG_WORDS = "from the file's tags, not analysed";

export function KeyCell({ track, notation, fit, against }: { track: LibraryTrack; notation: KeyNotation; fit: KeyFit | null; against: string | null }) {
  const text = keyText(track.meta.key, notation);
  if (!text) {
    const hint = track.meta.key_hint ? keyText(parseKey(track.meta.key_hint), notation) || track.meta.key_hint : "";
    if (!hint) {
      // Analysed, but no key stood out: the same "?" the CLI prints, never a blank that reads as "not analysed".
      return track.analysis ? <span className="lib-key" data-unsure title="No key stood out in the analysis"><span aria-hidden="true">?</span><span className="visually-hidden">No key found</span></span> : <span className="lib-key" />;
    }
    return <span className="lib-key" data-source="tags" title={`Key ${hint}, ${TAG_WORDS}`}>{hint}<span className="visually-hidden">, {TAG_WORDS}</span></span>;
  }
  // An analysed key below KEY_UNSURE is a guess (DESIGN.md, Deck: key confidence); a key the user set is never unsure.
  const confidence = track.analysis?.key_confidence ?? null;
  const unsure = !track.overrides.includes("key") && confidence !== null && confidence < KEY_UNSURE;
  const title = [fit && against ? `Fits ${against}: ${FIT_WORDS[fit]}` : null, unsure ? `Key unsure: ${Math.round(confidence * 100)} % confidence` : null].filter(Boolean).join(". ");
  return (
    <span className="lib-key" data-fit={fit ?? undefined} data-unsure={unsure || undefined} title={title || undefined}>
      {fit ? <span className="lib-fit" aria-hidden="true">{fit === "same" ? "=" : fit === "relative" ? "⇅" : "±"}</span> : null}
      {text}
      {unsure ? <span className="lib-key-unsure" aria-hidden="true">?</span> : null}
      {unsure ? <span className="visually-hidden">, unsure</span> : null}
      {fit && against ? <span className="visually-hidden">, fits {against}: {FIT_WORDS[fit]}</span> : null}
    </span>
  );
}

export function BpmCell({ track, near }: { track: LibraryTrack; near: boolean }) {
  if (track.meta.bpm === null) {
    const hint = track.meta.bpm_hint;
    if (!hint) return <span className="lib-bpm" />;
    return <span className="lib-bpm" data-source="tags" title={`${hint} BPM, ${TAG_WORDS}`}>{hint}<span className="visually-hidden"> BPM, {TAG_WORDS}</span></span>;
  }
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

/**
 * Five stars, each a button; pressing the current rating clears it. The cell shows the library's answer, not the click. A set star is ★ and
 * an unset one ☆, so the rating reads by shape where colours are forced.
 */
export function RatingCell({ rating, title, onRate }: { rating: Rating; title: string; onRate: ((rating: Rating) => void) | null }) {
  const stars = [1, 2, 3, 4, 5] as const;
  if (!onRate) {
    return <span className="lib-stars" aria-label={rating === 0 ? "Unrated" : `${rating} of 5 stars`}>{stars.map((n) => <span key={n} aria-hidden="true" data-on={n <= rating || undefined}>{n <= rating ? "★" : "☆"}</span>)}</span>;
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
          {n <= rating ? "★" : "☆"}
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

const TAGS_SHOWN = 2;

export function TagsCell({ track, catalog, title, onOpen }: { track: LibraryTrack; catalog: TagCatalog | null; title: string; onOpen: ((anchor: HTMLElement) => void) | null }) {
  const names = new Map(catalog?.categories.flatMap((category) => category.tags.map((tag) => [tag.uid, tag.name] as const)) ?? []);
  const tags = track.user.tags.map((uid) => names.get(uid)).filter((name): name is string => Boolean(name));
  // Two chips and a count of the rest, so a cell never ends in a chip cut mid-word; the full list is in the tooltip and the name.
  const shown = tags.slice(0, TAGS_SHOWN);
  const chips = tags.length === 0 ? <span className="lib-dim">{onOpen ? "Add tags" : ""}</span> : (
    <>
      {shown.map((name) => <span key={name} className="lib-tag">{name}</span>)}
      {tags.length > shown.length ? (
        <span className="lib-tag-more"><span aria-hidden="true">+{tags.length - shown.length}</span><span className="visually-hidden">, {tags.slice(TAGS_SHOWN).join(", ")}</span></span>
      ) : null}
    </>
  );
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
