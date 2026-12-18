import { camelot as wheelOf } from "../../components/format";
import { camelot, TRACK_COLOURS, type MusicalKey, type NumberField, type Rule, type TagCatalog, type TextField, type TrackColour, type Uid } from "../../bridge/library";

/** What the search box means: free text for the library's full-text match, plus rules from field prefixes. */
export interface ParsedSearch {
  readonly text: string;
  readonly rules: readonly Rule[];
  /** Prefixes that could not be read, in words ("bpm: needs a number"). Their text is left out of the search. */
  readonly problems: readonly string[];
}

/** The prefixes the search box understands, for its help line. */
export const SEARCH_PREFIXES = [
  "artist:", "title:", "album:", "genre:", "label:", "comment:", "bpm:120-126", "key:8A", "key:8A~", "year:>2015", "rating:>=4", "energy:>6",
  "plays:0", "tag:", "colour:red", "has:stems", "no:grid", "is:missing",
] as const;

const TEXT_FIELDS: Readonly<Record<string, TextField>> = {
  artist: "artist", title: "title", album: "album", genre: "genre", label: "label", comment: "comment", file: "file_name",
};
const NUMBER_FIELDS: Readonly<Record<string, NumberField>> = { bpm: "bpm", year: "year", rating: "rating", energy: "energy", plays: "play_count", lufs: "loudness_lufs" };
const FLAGS = { stems: "has_stems", cues: "has_cues", edits: "has_edits", analysis: "analyzed", analysed: "analyzed", analyzed: "analyzed", missing: "missing", locked: "grid_locked" } as const;

const ALL_KEYS: readonly MusicalKey[] = Array.from({ length: 24 }, (_, at) => ({ tonic: at % 12, mode: at < 12 ? "major" : "minor" }));

/** "8A", "08b", "Am", "F#m", "Bb" into a stored key; null when it is not one. */
export function parseKey(text: string): MusicalKey | null {
  const found = wheelOf(text);
  if (!found) return null;
  return ALL_KEYS.find((key) => camelot(key) === `${found.number}${found.letter}`) ?? null;
}

const tokens = (input: string) => [...input.matchAll(/(\S+?):"([^"]*)"?|"([^"]*)"?|(\S+)/g)];

function numberRule(field: NumberField, raw: string, scale: number): Rule | string {
  const range = /^(-?\d+(?:\.\d+)?)\s*-\s*(-?\d+(?:\.\d+)?)$/.exec(raw);
  if (range) {
    const low = Number(range[1]) * scale;
    const high = Number(range[2]) * scale;
    return low <= high ? { field, op: "between", value: [low, high] } : "the lower number goes first";
  }
  const compare = /^(>=|<=|>|<|=|!=)?\s*(-?\d+(?:\.\d+)?)$/.exec(raw);
  if (!compare) return "needs a number, a range (120-126) or a comparison (>=4)";
  const value = Number(compare[2]) * scale;
  const op = ({ ">=": "gte", "<=": "lte", ">": "gt", "<": "lt", "!=": "ne" } as const)[compare[1] as ">=" | "<=" | ">" | "<" | "!="];
  if (op) return { field, op, value };
  // A bare whole BPM means that tempo as shown, so 124 finds 124.0 to 124.99.
  if (field === "bpm" && Number.isInteger(value)) return { field, op: "between", value: [value, value + 0.99] };
  return { field, op: "eq", value };
}

/** Reads field prefixes (`artist:`, `bpm:120-126`, `key:8A~`, `tag:`, `has:stems`, …) out of the search text; the rest is full text. */
export function parseSearch(input: string, tags: TagCatalog | null): ParsedSearch {
  const rules: Rule[] = [];
  const problems: string[] = [];
  const free: string[] = [];
  for (const match of tokens(input)) {
    const [whole, quotedPrefix, quotedValue, phrase, bare] = match;
    if (phrase !== undefined) {
      if (phrase.trim()) free.push(`"${phrase}"`);
      continue;
    }
    const colon = bare === undefined ? -1 : bare.indexOf(":");
    const prefix = (quotedPrefix ?? (colon > 0 ? bare!.slice(0, colon) : "")).toLowerCase();
    const value = quotedValue ?? (colon > 0 ? bare!.slice(colon + 1) : "");
    if (!prefix) {
      free.push(whole);
      continue;
    }
    const result = prefixRule(prefix, value, tags);
    if (result === null) free.push(whole);
    else if (typeof result === "string") problems.push(`${prefix}: ${result}`);
    else rules.push(result);
  }
  return { text: free.join(" ").trim(), rules, problems };
}

function prefixRule(prefix: string, value: string, tags: TagCatalog | null): Rule | string | null {
  const textField = TEXT_FIELDS[prefix];
  if (textField) return value.trim() ? { field: textField, op: "contains", value: value.trim() } : "needs some text";
  const numberField = NUMBER_FIELDS[prefix];
  if (numberField) return numberRule(numberField, value.trim(), numberField === "energy" ? 0.1 : 1);
  switch (prefix) {
    case "key": {
      const compatible = value.endsWith("~");
      const key = parseKey(compatible ? value.slice(0, -1) : value);
      if (!key) return "needs a key such as 8A or Am";
      return { field: "key", op: compatible ? "compatible_with" : "is", value: key };
    }
    case "colour":
    case "color": {
      const colour = TRACK_COLOURS.find((one) => one === value.toLowerCase()) as TrackColour | undefined;
      return colour ? { field: "colour", op: "in", value: [colour] } : `is one of ${TRACK_COLOURS.join(", ")}`;
    }
    case "tag": {
      const wanted = value.toLowerCase();
      const found: Uid[] = [];
      for (const category of tags?.categories ?? []) {
        for (const tag of category.tags) {
          if (tag.name.toLowerCase() === wanted || `${category.name}/${tag.name}`.toLowerCase() === wanted) found.push(tag.uid);
        }
      }
      return found.length > 0 ? { field: "tag", op: "has_any", value: found } : `no tag is called “${value}”`;
    }
    case "has":
    case "is":
    case "no": {
      const word = value.toLowerCase();
      if (word === "grid") return prefix === "no" ? { field: "bpm", op: "is_empty" } : { field: "bpm", op: "is_not_empty" };
      const flag = FLAGS[word as keyof typeof FLAGS] as (typeof FLAGS)[keyof typeof FLAGS] | undefined;
      if (!flag) return `knows ${Object.keys(FLAGS).join(", ")} and grid`;
      return { field: flag, op: "is", value: prefix !== "no" };
    }
    default:
      return null;
  }
}
