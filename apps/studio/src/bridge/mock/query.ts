// Query evaluation for the mock library (docs/library.md, Queries and rules): search with relevance, `library-rule` trees, sort,
// keyset paging and facets, over plain `LibraryTrack` records.
import {
  camelot, LibraryError, primaryLocation, TRACK_COLOURS, type FacetField, type FacetValue, type LibraryPage, type LibraryQuery, type LibraryTrack, type MusicalKey,
  type Rule, type RuleGroup, type SortField, type SortKey, type Uid,
} from "../library";

const DAY = 86_400_000;
const MAX_DEPTH = 4;
const FACET_LIMIT = 200;

/** What rules need from the library beyond the track: tag and crate lookups and the clock. */
export interface RuleContext {
  readonly now: number;
  readonly tagNames: ReadonlyMap<Uid, string>;
  /** The tracks a crate or folder holds; `undefined` for an unknown uid, `"smart"` for a smart crate (refused in rules). */
  crateMembers(uid: Uid): ReadonlySet<Uid> | "smart" | undefined;
}

/** Lower case with diacritics removed, as FTS5's `remove_diacritics 2` folds. */
export const fold = (text: string) => text.normalize("NFKD").replace(/\p{M}/gu, "").toLowerCase();

const fileName = (track: LibraryTrack) => {
  const location = primaryLocation(track);
  return (location.file?.path ?? location.track_id).split(/[\\/]/).pop() ?? "";
};

const textOf = (track: LibraryTrack, field: string, context: RuleContext): string | null => {
  switch (field) {
    case "title": return track.meta.title;
    case "artist": return track.meta.artist;
    case "album": return track.meta.album ?? null;
    case "genre": return track.meta.genre ?? null;
    case "label": return track.meta.label ?? null;
    case "comment": return track.user.comment || track.meta.source_comment || null;
    case "file_name": return fileName(track);
    case "any_text":
      return [track.meta.title, track.meta.artist, track.meta.album, track.meta.genre, track.meta.label, track.user.comment, fileName(track),
        ...track.user.tags.map((tag) => context.tagNames.get(tag) ?? "")].filter(Boolean).join(" ");
    default: return null;
  }
};

const numberOf = (track: LibraryTrack, field: string): number | null => {
  switch (field) {
    case "bpm": return track.meta.bpm;
    case "energy": return track.analysis?.energy ?? null;
    case "loudness_lufs": return track.analysis?.loudness_lufs ?? null;
    case "duration_s": return track.meta.duration_ms === undefined ? null : track.meta.duration_ms / 1000;
    case "year": return track.meta.year ?? null;
    case "rating": return track.user.rating;
    case "play_count": return track.stats.play_count;
    default: return null;
  }
};

const sameKey = (a: MusicalKey, b: MusicalKey) => a.tonic % 12 === b.tonic % 12 && a.mode === b.mode;

/** Same key, Camelot ±1 in the same letter, or the same number in the other letter. */
export function compatibleKeys(a: MusicalKey, b: MusicalKey): boolean {
  const [na, la] = [Number.parseInt(camelot(a), 10), camelot(a).slice(-1)];
  const [nb, lb] = [Number.parseInt(camelot(b), 10), camelot(b).slice(-1)];
  if (na === nb) return true;
  const step = Math.min((na - nb + 12) % 12, (nb - na + 12) % 12);
  return la === lb && step === 1;
}

const isGroup = (rule: Rule | RuleGroup): rule is RuleGroup => "match" in rule;

/** Refuses what the contract calls `invalid_rule`: too deep, an inverted `between`, an unknown tag or crate, a smart crate in a rule. */
export function validateRules(group: RuleGroup, context: RuleContext, depth = 1): void {
  if (depth > MAX_DEPTH) throw new LibraryError("invalid_rule", `Rule groups nest at most ${MAX_DEPTH} deep.`);
  for (const rule of group.rules) {
    if (isGroup(rule)) {
      validateRules(rule, context, depth + 1);
      continue;
    }
    if (rule.op === "between" && rule.value[0] > rule.value[1]) throw new LibraryError("invalid_rule", `"between" needs the low value first (${rule.value.join(" > ")}).`);
    if (rule.field === "tag") {
      const unknown = rule.value.find((tag) => !context.tagNames.has(tag));
      if (unknown) throw new LibraryError("invalid_rule", `No tag ${unknown}.`);
    }
    if (rule.field === "crate") {
      const members = context.crateMembers(rule.value);
      if (members === undefined) throw new LibraryError("invalid_rule", `No crate ${rule.value}.`);
      if (members === "smart") throw new LibraryError("invalid_rule", "A rule cannot name a smart crate.");
    }
  }
}

const localDay = (iso: string) => {
  const date = new Date(iso);
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
};

function matchRule(track: LibraryTrack, rule: Rule, context: RuleContext): boolean {
  if (rule.op === "is_empty" || rule.op === "is_not_empty") {
    const empty =
      rule.field === "key" ? track.meta.key === null
      : rule.field === "colour" ? track.user.colour === null
      : rule.field === "year" || rule.field === "bpm" || rule.field === "energy" ? numberOf(track, rule.field) === null
      : !textOf(track, rule.field, context);
    return rule.op === "is_empty" ? empty : !empty;
  }
  switch (rule.field) {
    case "title": case "artist": case "album": case "genre": case "label": case "comment": case "file_name": case "any_text": {
      if (!("value" in rule) || typeof rule.value !== "string") return false;
      const have = fold(textOf(track, rule.field, context) ?? "");
      const want = fold(rule.value);
      switch (rule.op) {
        case "contains": return have.includes(want);
        case "not_contains": return !have.includes(want);
        case "is": return have === want;
        case "is_not": return have !== want;
        case "starts_with": return have.startsWith(want);
        default: return false;
      }
    }
    case "tag": {
      const has = (tag: Uid) => track.user.tags.includes(tag);
      if (rule.op === "has_any") return rule.value.some(has);
      if (rule.op === "has_all") return rule.value.every(has);
      return !rule.value.some(has);
    }
    case "colour":
      if (rule.op !== "in" && rule.op !== "not_in") return false;
      return rule.op === "in" ? track.user.colour !== null && rule.value.includes(track.user.colour) : track.user.colour === null || !rule.value.includes(track.user.colour);
    case "key": {
      if (rule.op !== "is" && rule.op !== "is_not" && rule.op !== "compatible_with") return false;
      if (!track.meta.key) return false;
      if (rule.op === "is") return sameKey(track.meta.key, rule.value);
      if (rule.op === "is_not") return !sameKey(track.meta.key, rule.value);
      return compatibleKeys(track.meta.key, rule.value);
    }
    case "date_added": case "last_played": {
      const at = rule.field === "date_added" ? track.added_at : track.stats.last_played_at;
      if (!at) return rule.op === "not_in_last_days";
      if (rule.op === "in_last_days") return Date.parse(at) >= context.now - rule.value * DAY;
      if (rule.op === "not_in_last_days") return Date.parse(at) < context.now - rule.value * DAY;
      if (rule.op === "before") return localDay(at) < rule.value;
      return localDay(at) > rule.value;
    }
    case "has_stems": return track.flags.has_stems === rule.value;
    case "has_cues": return track.flags.has_cues === rule.value;
    case "has_edits": return track.flags.has_edits === rule.value;
    case "grid_locked": return track.flags.grid_locked === rule.value;
    case "missing": return track.flags.missing === rule.value;
    case "analyzed": return (track.analysis !== null) === rule.value;
    case "source": {
      const has = track.locations.some((location) => location.plugin_id === rule.value);
      return rule.op === "is" ? has : !has;
    }
    case "crate": {
      const members = context.crateMembers(rule.value);
      const has = members instanceof Set && members.has(track.uid);
      return rule.op === "in" ? has : !has;
    }
    default: {
      const value = numberOf(track, rule.field);
      if (value === null) return false;
      if (rule.op === "near") {
        const { bpm, pct, half_double } = rule.value;
        const near = (target: number) => Math.abs(value - target) <= (target * pct) / 100;
        return near(bpm) || (half_double && (near(bpm / 2) || near(bpm * 2)));
      }
      if (rule.op === "between") return value >= rule.value[0] && value <= rule.value[1];
      if (!("value" in rule) || typeof rule.value !== "number") return false;
      switch (rule.op) {
        case "eq": return value === rule.value;
        case "ne": return value !== rule.value;
        case "lt": return value < rule.value;
        case "lte": return value <= rule.value;
        case "gt": return value > rule.value;
        case "gte": return value >= rule.value;
        default: return false;
      }
    }
  }
}

/** Whether a track matches a rule tree (`match: all` ANDs, `any` ORs; an empty group matches everything). */
export function matches(track: LibraryTrack, group: RuleGroup, context: RuleContext): boolean {
  if (group.rules.length === 0) return true;
  const test = (rule: Rule | RuleGroup) => (isGroup(rule) ? matches(track, rule, context) : matchRule(track, rule, context));
  return group.match === "all" ? group.rules.every(test) : group.rules.some(test);
}

/** Search terms: words AND-ed, the last a prefix, `"…"` a phrase. */
function terms(text: string): { readonly phrase: boolean; readonly prefix: boolean; readonly value: string }[] {
  const out: { phrase: boolean; prefix: boolean; value: string }[] = [];
  for (const match of fold(text).matchAll(/"([^"]+)"|(\S+)/g)) {
    if (match[1]) out.push({ phrase: true, prefix: false, value: match[1].trim() });
    else if (match[2]) out.push({ phrase: false, prefix: false, value: match[2] });
  }
  const last = out[out.length - 1];
  if (last && !last.phrase) last.prefix = true;
  return out.filter((term) => term.value.length > 0);
}

const WEIGHTS: readonly (readonly [number, (track: LibraryTrack, context: RuleContext) => string])[] = [
  [4, (track) => track.meta.title],
  [3, (track) => track.meta.artist],
  [1, (track, context) => [track.meta.album, track.meta.genre, track.meta.label, track.user.comment, fileName(track), ...track.user.tags.map((tag) => context.tagNames.get(tag) ?? "")].filter(Boolean).join(" ")],
];

/** Folded column texts and their words, by the raw text: a search reads every track, and most column texts repeat between searches. */
const searchable = new Map<string, { readonly column: string; readonly words: readonly string[] }>();
const SEARCHABLE_LIMIT = 250_000;

function searchableOf(raw: string): { readonly column: string; readonly words: readonly string[] } {
  let found = searchable.get(raw);
  if (!found) {
    const column = fold(raw);
    found = { column, words: column.split(/[^\p{L}\p{N}']+/u) };
    if (searchable.size >= SEARCHABLE_LIMIT) searchable.clear();
    searchable.set(raw, found);
  }
  return found;
}

/** The relevance of a track for search text (0: no match): every term must hit a column, title 4, artist 3, the rest 1. */
export function relevance(track: LibraryTrack, text: string, context: RuleContext): number {
  const wanted = terms(text);
  if (wanted.length === 0) return 1;
  const columns = WEIGHTS.map(([weight, read]) => [weight, searchableOf(read(track, context))] as const);
  let score = 0;
  for (const term of wanted) {
    let best = 0;
    for (const [weight, { column, words }] of columns) {
      const hit = term.phrase ? column.includes(term.value) : words.some((word) => (term.prefix ? word.startsWith(term.value) : word === term.value));
      if (hit) best = Math.max(best, weight * (words[0]?.startsWith(term.value) ? 1.25 : 1));
    }
    if (best === 0) return 0;
    score += best;
  }
  return score;
}

type SortValue = string | number | null;

const sortValue = (track: LibraryTrack, field: SortField, extra: { readonly relevance: number; readonly position: number }): SortValue => {
  switch (field) {
    case "relevance": return extra.relevance;
    case "position": return extra.position;
    case "title": case "artist": return searchableOf(track.meta[field]).column;
    case "album": case "genre": case "label": return track.meta[field] ? searchableOf(track.meta[field]!).column : null;
    case "year": return track.meta.year ?? null;
    case "bpm": return track.meta.bpm;
    case "key": {
      if (!track.meta.key) return null;
      const code = camelot(track.meta.key);
      return Number.parseInt(code, 10) * 2 + (code.endsWith("B") ? 1 : 0);
    }
    case "energy": return track.analysis?.energy ?? null;
    case "loudness_lufs": return track.analysis?.loudness_lufs ?? null;
    case "rating": return track.user.rating;
    case "colour": return track.user.colour === null ? null : TRACK_COLOURS.indexOf(track.user.colour);
    case "duration_s": return numberOf(track, "duration_s");
    case "date_added": return Date.parse(track.added_at);
    case "last_played": return track.stats.last_played_at ? Date.parse(track.stats.last_played_at) : null;
    case "play_count": return track.stats.play_count;
  }
};

/** Compares two sort values in a direction; nulls always last. */
function compareValue(a: SortValue, b: SortValue, dir: "asc" | "desc"): number {
  if (a === b) return 0;
  if (a === null) return 1;
  if (b === null) return -1;
  const order = typeof a === "string" && typeof b === "string" ? a.localeCompare(b) : (a as number) - (b as number);
  return dir === "asc" ? order : -order;
}

interface Row {
  readonly track: LibraryTrack;
  readonly uid: string;
  readonly key: readonly SortValue[];
}

const compareRows = (sort: readonly SortKey[]) => (a: { key: readonly SortValue[]; uid: string }, b: { key: readonly SortValue[]; uid: string }) => {
  for (let at = 0; at < sort.length; at += 1) {
    const order = compareValue(a.key[at] ?? null, b.key[at] ?? null, sort[at]!.dir);
    if (order !== 0) return order;
  }
  return a.uid < b.uid ? -1 : a.uid > b.uid ? 1 : 0;
};

const queryHash = (query: LibraryQuery) => {
  const { cursor: _cursor, limit: _limit, facets: _facets, ...rest } = query;
  let h = 2166136261;
  for (const char of JSON.stringify(rest)) h = Math.imul(h ^ char.charCodeAt(0), 16777619);
  return (h >>> 0).toString(36);
};

const encodeCursor = (hash: string, key: readonly SortValue[], uid: string) => btoa(JSON.stringify({ q: hash, k: key, u: uid }));

function decodeCursor(cursor: string, hash: string): { key: readonly SortValue[]; uid: string } {
  try {
    const parsed = JSON.parse(atob(cursor)) as { q?: unknown; k?: unknown; u?: unknown };
    if (parsed.q !== hash) throw new LibraryError("invalid_cursor", "This cursor belongs to another query; start from the first page.");
    if (!Array.isArray(parsed.k) || typeof parsed.u !== "string") throw new Error("shape");
    return { key: parsed.k as SortValue[], uid: parsed.u };
  } catch (error) {
    if (error instanceof LibraryError) throw error;
    throw new LibraryError("invalid_cursor", "The cursor is not one this library made.");
  }
}

function facetValues(tracks: readonly LibraryTrack[], field: FacetField): FacetValue[] {
  const counts = new Map<string | number | null, number>();
  const add = (value: string | number | null) => counts.set(value, (counts.get(value) ?? 0) + 1);
  for (const track of tracks) {
    switch (field) {
      case "artist": add(track.meta.artist); break;
      case "genre": add(track.meta.genre ?? null); break;
      case "label": add(track.meta.label ?? null); break;
      case "year": add(track.meta.year ?? null); break;
      case "bpm": add(track.meta.bpm === null ? null : Math.floor(track.meta.bpm)); break;
      case "key": add(track.meta.key ? camelot(track.meta.key) : null); break;
      case "rating": add(track.user.rating); break;
      case "colour": add(track.user.colour); break;
      case "tag": for (const tag of track.user.tags) add(tag); break;
      case "source": for (const plugin of new Set(track.locations.map((location) => location.plugin_id))) add(plugin); break;
    }
  }
  return [...counts]
    .map(([value, count]) => ({ value, count }))
    .sort((a, b) => b.count - a.count || String(a.value).localeCompare(String(b.value)))
    .slice(0, FACET_LIMIT);
}

/** A query's matching rows in order: what every page of it slices, so a caller may keep it while the library is unchanged. */
export interface SortedQuery {
  readonly rows: readonly Row[];
  readonly hash: string;
  readonly order: ReturnType<typeof compareRows>;
}

/**
 * Filters and sorts `rows` (the scope already applied, in scope order) for a query, ignoring its cursor, limit and facets. `defaultSort` is
 * the scope's order when the query gives none (`position` for a crate, `date_added desc` elsewhere, `relevance` with text).
 */
export function sortQuery(rows: readonly LibraryTrack[], query: LibraryQuery, context: RuleContext, defaultSort: readonly SortKey[]): SortedQuery {
  if (query.filter) validateRules(query.filter, context);
  const text = query.text?.trim() ?? "";
  const sort: readonly SortKey[] = query.sort && query.sort.length > 0 ? query.sort : text ? [{ field: "relevance", dir: "desc" }] : defaultSort;
  if (sort.some((key) => key.field === "relevance") && !text) throw new LibraryError("invalid_query", "Sorting by relevance needs search text.");
  const positions = new Map(rows.map((track, at) => [track.uid, at]));
  const found: Row[] = [];
  for (const track of rows) {
    const score = text ? relevance(track, text, context) : 1;
    if (score === 0) continue;
    if (query.filter && !matches(track, query.filter, context)) continue;
    found.push({ track, uid: track.uid, key: sort.map((key) => sortValue(track, key.field, { relevance: score, position: positions.get(track.uid) ?? 0 })) });
  }
  const order = compareRows(sort);
  return { rows: found.sort(order), hash: queryHash(query), order };
}

/** One page of a sorted query: the rows after the cursor (found by binary search), the next cursor and, on the first page, the facets. */
export function pageQuery(sorted: SortedQuery, query: LibraryQuery, revision: number): LibraryPage {
  if (!Number.isInteger(query.limit) || query.limit < 1 || query.limit > 500) throw new LibraryError("invalid_query", "limit is 1 to 500.");
  const { rows, hash, order } = sorted;
  let from = 0;
  if (query.cursor) {
    const anchor = decodeCursor(query.cursor, hash);
    let high = rows.length;
    while (from < high) {
      const middle = (from + high) >> 1;
      if (order(rows[middle]!, anchor) > 0) high = middle;
      else from = middle + 1;
    }
  }
  const page = rows.slice(from, from + query.limit);
  const last = page[page.length - 1];
  const next = last && from + query.limit < rows.length ? encodeCursor(hash, last.key, last.uid) : null;
  const facets = !query.cursor && query.facets?.length
    ? Object.fromEntries(query.facets.map((field) => [field, facetValues(rows.map((row) => row.track), field)]))
    : undefined;
  return { revision, total: rows.length, tracks: page.map((row) => row.track), next, ...(facets ? { facets } : {}) };
}

/** Runs a query over `rows` in one step: `sortQuery`, then `pageQuery`. */
export function runQuery(rows: readonly LibraryTrack[], query: LibraryQuery, context: RuleContext, revision: number, defaultSort: readonly SortKey[]): LibraryPage {
  if (!Number.isInteger(query.limit) || query.limit < 1 || query.limit > 500) throw new LibraryError("invalid_query", "limit is 1 to 500.");
  return pageQuery(sortQuery(rows, query, context, defaultSort), query, revision);
}
