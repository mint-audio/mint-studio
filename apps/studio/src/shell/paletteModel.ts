import type { CommandShortcut, CommandSpec, Workspace } from "../bridge/control";
import type { DeckId } from "../bridge/engine";
import { allowedIn, REGISTRY } from "../commands/registry";
import { KEY_BINDINGS, type KeyBinding } from "../commands/keymap";
import type { DocumentStore } from "../storage/documentStore";
import controlCommand from "../../../../schemas/control-command.schema.json";
import engineCommand from "../../../../schemas/engine-command.schema.json";
import libraryTrack from "../../../../schemas/library-track.schema.json";

type Schema = Readonly<Record<string, unknown>>;

/** The schemas whose `$defs` registry params refer to; a ref elsewhere is a shape the palette does not ask for. */
const SCHEMAS: Readonly<Record<string, Schema>> = Object.fromEntries(
  [controlCommand, engineCommand, libraryTrack].map((schema) => [(schema as Schema).$id as string, schema as Schema]),
);

const DECK_REF = "https://mint-studio.dev/schemas/engine-command.schema.json#/$defs/deck";
const UID_REF = "https://mint-studio.dev/schemas/library-track.schema.json#/$defs/uid";
const PATH_REF = "https://mint-studio.dev/schemas/control-command.schema.json#/$defs/path";

/** A value of a choice field: what is sent and what the button says. */
export interface ChoiceOption {
  readonly value: string | number | boolean;
  readonly label: string;
}

/** One inline field of the palette's argument form, from the command's params schema. */
export type ParamField =
  | { readonly kind: "deck"; readonly name: string; readonly required: boolean }
  | { readonly kind: "choice"; readonly name: string; readonly required: boolean; readonly options: readonly ChoiceOption[] }
  | { readonly kind: "number"; readonly name: string; readonly required: boolean; readonly min: number | null; readonly max: number | null; readonly integer: boolean; readonly notZero: boolean }
  | { readonly kind: "boolean"; readonly name: string; readonly required: boolean }
  | { readonly kind: "text"; readonly name: string; readonly required: boolean; readonly maxLength: number | null }
  | { readonly kind: "selection"; readonly name: string; readonly required: boolean; readonly from: "tracks" | "track" | "crate" | "set" }
  /** A file or folder, chosen with the system picker: `folder` for a target, `file` to read, `save` to write (named `defaultName`). */
  | { readonly kind: "path"; readonly name: string; readonly required: boolean; readonly pick: "folder" | "file" | "save"; readonly defaultName: string };

/** What a field is called in the palette: what it is to a DJ, never a schema name like "uid". */
export function paramLabel(field: ParamField): string {
  if (field.kind === "selection") return { tracks: "Tracks", track: "Track", crate: "Crate", set: "Set" }[field.from];
  if (field.kind === "path") return { folder: "Folder or drive", file: "File", save: "Save as" }[field.pick];
  return field.name.replace(/_/g, " ").replace(/^./, (first) => first.toUpperCase());
}

/** The file name a save picker suggests for a command's output. */
const SAVE_NAMES: Readonly<Record<string, string>> = {
  "export.set": "set.wav", "export.track": "track.wav", "export.record": "mix.wav", "library.export_rekordbox": "mint-studio-collection.xml",
};

const DECK_OPTIONS: readonly ChoiceOption[] = [1, 2, 3, 4].map((deck) => ({ value: deck, label: "ABCD"[deck - 1]! }));

function resolveRef(ref: string, base: string): Schema | null {
  const [file, pointer] = ref.startsWith("#") ? [base, ref.slice(1)] : ref.split("#") as [string, string | undefined];
  const schema = SCHEMAS[file];
  if (!schema) return null;
  if (!pointer) return schema;
  let at: unknown = schema;
  for (const part of pointer.split("/").filter(Boolean)) at = (at as Schema | undefined)?.[part];
  return (at as Schema | undefined) ?? null;
}

const optionLabel = (value: unknown): string =>
  typeof value === "string" ? value.replace(/_/g, " ").replace(/^(\d)bars$/, "$1 bars") : typeof value === "boolean" ? (value ? "On" : "Off") : String(value);

/**
 * What the palette can ask for a property schema of command `id`; null for shapes only a panel can provide (positions, ramps, documents).
 * A `uid` of a set command is the open set; a path is picked with the system picker, never typed.
 */
function fieldOf(id: string, name: string, required: boolean, schema: Schema, base = "https://mint-studio.dev/schemas/control-command.schema.json"): ParamField | null {
  const ref = schema.$ref;
  if (typeof ref === "string") {
    const full = ref.startsWith("#") ? `${base}${ref}` : ref;
    if (full === DECK_REF) return { kind: "deck", name, required };
    if (full === UID_REF) {
      if (name === "crate") return { kind: "selection", name, required, from: "crate" };
      if (name === "uid" && (id.startsWith("set.") || id === "export.set")) return { kind: "selection", name, required, from: "set" };
      return name === "track" || name === "uid" ? { kind: "selection", name, required, from: "track" } : null;
    }
    if (full === PATH_REF) {
      const pick = /import|relocate/.test(id) ? "file" : name === "target" ? "folder" : "save";
      return { kind: "path", name, required, pick, defaultName: SAVE_NAMES[id] ?? "export.wav" };
    }
    const target = resolveRef(full, base);
    return target ? fieldOf(id, name, required, target, full.split("#")[0]) : null;
  }
  const alternatives = (schema.oneOf ?? schema.anyOf) as readonly Schema[] | undefined;
  if (alternatives) {
    const real = alternatives.filter((one) => one.type !== "null");
    if (real.length === 1) return fieldOf(id, name, required, real[0]!, base);
    const options: ChoiceOption[] = [];
    for (const one of real) {
      if ("const" in one) options.push({ value: one.const as string, label: optionLabel(one.const) });
      else if (one.$ref === DECK_REF || (typeof one.$ref === "string" && `${base}${one.$ref}` === DECK_REF)) options.push(...DECK_OPTIONS);
      else return null;
    }
    return { kind: "choice", name, required, options };
  }
  if (Array.isArray(schema.enum)) return { kind: "choice", name, required, options: (schema.enum as (string | number)[]).map((value) => ({ value, label: optionLabel(value) })) };
  if (schema.type === "boolean") return { kind: "boolean", name, required };
  if (schema.type === "integer" || schema.type === "number") {
    return {
      kind: "number", name, required, integer: schema.type === "integer",
      min: typeof schema.minimum === "number" ? schema.minimum : null, max: typeof schema.maximum === "number" ? schema.maximum : null,
      notZero: (schema.not as Schema | undefined)?.const === 0,
    };
  }
  if (schema.type === "string") return { kind: "text", name, required, maxLength: typeof schema.maxLength === "number" ? schema.maxLength : null };
  if (schema.type === "array") {
    const items = schema.items as Schema | undefined;
    const itemRef = typeof items?.$ref === "string" ? items.$ref : null;
    if (itemRef === UID_REF && name !== "remove" && name !== "add") return { kind: "selection", name, required, from: "tracks" };
  }
  return null;
}

/** How the palette runs a command: its fields, or why it has to be run from a panel. */
export interface CommandForm {
  readonly fields: readonly ParamField[];
  /** A required param the palette cannot ask for (a position, a document): the command runs from its panel. */
  readonly blocked: string | null;
}

const forms = new Map<string, CommandForm>();

export function commandForm(spec: CommandSpec): CommandForm {
  const known = forms.get(spec.id);
  if (known) return known;
  const required = new Set(spec.params.required ?? []);
  const fields: ParamField[] = [];
  let blocked: string | null = null;
  for (const [name, schema] of Object.entries(spec.params.properties ?? {})) {
    const field = fieldOf(spec.id, name, required.has(name), schema);
    if (field) fields.push(field);
    else if (required.has(name)) blocked = name;
  }
  const form = { fields, blocked };
  forms.set(spec.id, form);
  return form;
}

/** Commands that open a Studio sheet: absent from Booth's palette (DESIGN.md, What each shows). */
const SHEET_COMMANDS = new Set(["view.settings", "view.theme"]);

/**
 * What the palette lists in a workspace: commands a person runs by name. Left out: reads (they answer data, not an action), momentary
 * commands (they need a held key or pad), the palette itself and scripts; in Booth, anything not marked for Booth and the sheet commands.
 */
export function paletteCommands(workspace: Workspace): readonly CommandSpec[] {
  return REGISTRY.commands.filter((spec) =>
    allowedIn(spec, workspace) && spec.effect === "write" && !spec.momentary && spec.id !== "view.palette" && spec.id !== "app.script"
    && !(workspace === "booth" && SHEET_COMMANDS.has(spec.id)));
}

/**
 * One row of the palette: a command, and for a command that acts on one deck, the deck. Such commands get a row per shown deck
 * ("Sync on / off · Deck A"), so no row leaves its target unsaid.
 */
export interface PaletteEntry {
  /** Unique per row: the command id, plus `@deck` for a deck's row. Recents remember it. */
  readonly key: string;
  readonly spec: CommandSpec;
  readonly deck: DeckId | null;
  readonly label: string;
}

const LETTER: Readonly<Record<DeckId, string>> = { 1: "A", 2: "B", 3: "C", 4: "D" };

/** Whether the command needs a deck and the palette can name it. */
const deckScoped = (spec: CommandSpec): boolean => commandForm(spec).fields.some((field) => field.kind === "deck" && field.name === "deck" && field.required);

/** The palette's rows in a workspace with these decks shown: deck commands once per deck, A to D. */
export function paletteEntries(workspace: Workspace, decks: readonly DeckId[]): readonly PaletteEntry[] {
  const shown = [...decks].sort((a, b) => a - b);
  return paletteCommands(workspace).flatMap((spec): PaletteEntry[] => deckScoped(spec)
    ? shown.map((deck) => ({ key: `${spec.id}@${deck}`, spec, deck, label: `${spec.label} · Deck ${LETTER[deck]}` }))
    : [{ key: spec.id, spec, deck: null, label: spec.label }]);
}

/** The key of a row among the keys in use: for a deck's row, the key bound to that deck (none when only another deck has one). */
export function entryShortcut(entry: PaletteEntry, bindings: readonly KeyBinding[] = KEY_BINDINGS): CommandShortcut | null {
  const shortcuts = bindings.filter((binding) => binding.spec.id === entry.spec.id).map((binding) => binding.shortcut);
  if (entry.deck === null) return shortcuts[0] ?? null;
  return shortcuts.find((shortcut) => shortcut.params?.deck === entry.deck) ?? shortcuts.find((shortcut) => shortcut.params?.deck === undefined) ?? null;
}

const GROUP_TITLES: Readonly<Record<string, string>> = {
  deck: "Deck", mixer: "Mixer", clock: "Clock", grid: "Pad grid", clip: "Clips", fx: "Effects", library: "Library", crate: "Crates", track: "Tracks",
  analysis: "Analysis", stems: "Stems", set: "Sets", export: "Export", view: "View", app: "App",
};

export const commandGroup = (spec: CommandSpec): string => GROUP_TITLES[spec.id.split(".")[0] ?? ""] ?? "App";

export const SCOPE_TITLES: Readonly<Record<CommandSpec["scope"], string>> = { engine: "Engine", library: "Library", app: "App" };

/** Scores at or above this are word matches: every typed letter falls in a run that starts a word. Below it are scattered letters. */
export const WORD_MATCH = 50;

const WORD_BREAK = /[\s./_·:()-]+/;

/**
 * The fewest runs `q` splits into where each run starts a word of `words`, in order (words may be skipped), and whether the first run
 * starts the first word; null when no such split exists. "sync b" → "sync" + "b" in "Sync · Deck B"; "rate" never matches "crate".
 */
function wordRuns(q: string, words: readonly string[]): { readonly runs: number; readonly first: boolean } | null {
  const memo = new Map<string, number>();
  const fewest = (from: number, word: number): number => {
    if (from === q.length) return 0;
    const key = `${from}:${word}`;
    const known = memo.get(key);
    if (known !== undefined) return known;
    let best = Number.POSITIVE_INFINITY;
    for (let at = word; at < words.length; at += 1) {
      const text = words[at]!;
      for (let take = Math.min(text.length, q.length - from); take > 0; take -= 1) {
        if (text.startsWith(q.slice(from, from + take))) best = Math.min(best, 1 + fewest(from + take, at + 1));
      }
    }
    memo.set(key, best);
    return best;
  };
  const runs = fewest(0, 0);
  if (!Number.isFinite(runs)) return null;
  // Whether a split with that few runs can begin in the first word.
  let fromFirst = Number.POSITIVE_INFINITY;
  const head = words[0] ?? "";
  for (let take = Math.min(head.length, q.length); take > 0; take -= 1) {
    if (head.startsWith(q.slice(0, take))) fromFirst = Math.min(fromFirst, 1 + fewest(take, 1));
  }
  return { runs, first: fromFirst === runs };
}

/**
 * How well `query` matches `text` (higher is better), or null when its letters do not appear in order. A word match (every run of typed
 * letters starts a word: "pp" → "Play / pause", "crossfader center") scores at least `WORD_MATCH`, more for fewer runs, a match from the
 * first word and a prefix of the whole text. Letters scattered inside words ("xfadr" in "mixer.crossfader") score below it.
 */
export function fuzzyScore(query: string, text: string): number | null {
  const q = query.toLowerCase().replace(/\s+/g, "");
  if (q.length === 0) return 0;
  const t = text.toLowerCase();
  const words = t.split(WORD_BREAK).filter(Boolean);
  const length = t.length * 0.01;
  const matched = wordRuns(q, words);
  if (matched) {
    const prefix = t.replace(/\s+/g, "").startsWith(q) ? 20 : 0;
    return WORD_MATCH + 30 - Math.min(25, (matched.runs - 1) * 5) + (matched.first ? 5 : 0) + prefix - length;
  }
  let score = 0;
  let from = 0;
  let previous = -2;
  for (const char of q) {
    const at = t.indexOf(char, from);
    if (at < 0) return null;
    score += 1 + (at === previous + 1 ? 2 : 0);
    previous = at;
    from = at + 1;
  }
  return Math.min(WORD_MATCH - 1, score) - length;
}

/**
 * The rows matching a query, best first; recently used ones first among equals, and first of all with no query. When any row matches
 * by words, rows whose letters only appear scattered are left out ("rate" lists Rate, not Reorder crate).
 */
export function searchCommands(entries: readonly PaletteEntry[], query: string, recent: readonly string[]): readonly PaletteEntry[] {
  const rank = (key: string) => {
    const at = recent.indexOf(key);
    return at < 0 ? 0 : recent.length - at;
  };
  if (query.trim() === "") {
    const recents = recent.map((key) => entries.find((entry) => entry.key === key)).filter((entry): entry is PaletteEntry => entry !== undefined);
    return [...recents, ...entries.filter((entry) => !recent.includes(entry.key))];
  }
  const scored = entries
    .map((entry) => {
      const label = fuzzyScore(query, entry.label);
      const id = fuzzyScore(query, entry.spec.id.replace(/_/g, " "));
      const best = label === null ? id : id === null ? label : Math.max(label, id - 1);
      return { entry, best };
    })
    .filter((one): one is { entry: PaletteEntry; best: number } => one.best !== null);
  const words = scored.some((one) => one.best >= WORD_MATCH);
  return scored
    .filter((one) => !words || one.best >= WORD_MATCH)
    .map((one) => ({ entry: one.entry, score: one.best + rank(one.entry.key) * 0.5 }))
    .sort((a, b) => b.score - a.score)
    .map((one) => one.entry);
}

const RECENT_LIMIT = 8;

/** Recently run palette rows (entry keys), newest first, remembered across runs in the app's settings documents. */
export class PaletteRecents {
  private ids: readonly string[] = [];

  constructor(private readonly documents: DocumentStore) {}

  get list(): readonly string[] {
    return this.ids;
  }

  async load(): Promise<void> {
    const text = await this.documents.read("settings", "palette");
    const raw: unknown = text === null ? null : JSON.parse(text);
    const ids = (raw as { recent?: unknown } | null)?.recent;
    this.ids = Array.isArray(ids) ? ids.filter((id): id is string => typeof id === "string").slice(0, RECENT_LIMIT) : [];
  }

  async used(id: string): Promise<void> {
    this.ids = [id, ...this.ids.filter((one) => one !== id)].slice(0, RECENT_LIMIT);
    await this.documents.write("settings", "palette", JSON.stringify({ v: 1, recent: this.ids }));
  }
}
