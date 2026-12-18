import type { CommandSpec, Workspace } from "../bridge/control";
import { allowedIn, REGISTRY } from "../commands/registry";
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
  | { readonly kind: "selection"; readonly name: string; readonly required: boolean; readonly from: "tracks" | "track" | "crate" };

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

/** What the palette can ask for a property schema; null for shapes only a panel can provide (positions, ramps, documents). */
function fieldOf(name: string, required: boolean, schema: Schema, base = "https://mint-studio.dev/schemas/control-command.schema.json"): ParamField | null {
  const ref = schema.$ref;
  if (typeof ref === "string") {
    const full = ref.startsWith("#") ? `${base}${ref}` : ref;
    if (full === DECK_REF) return { kind: "deck", name, required };
    if (full === UID_REF) return name === "crate" ? { kind: "selection", name, required, from: "crate" } : name === "track" || name === "uid" ? { kind: "selection", name, required, from: "track" } : null;
    const target = resolveRef(full, base);
    return target ? fieldOf(name, required, target, full.split("#")[0]) : null;
  }
  const alternatives = (schema.oneOf ?? schema.anyOf) as readonly Schema[] | undefined;
  if (alternatives) {
    const real = alternatives.filter((one) => one.type !== "null");
    if (real.length === 1) return fieldOf(name, required, real[0]!, base);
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
    const field = fieldOf(name, required.has(name), schema);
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

const GROUP_TITLES: Readonly<Record<string, string>> = {
  deck: "Deck", mixer: "Mixer", clock: "Clock", grid: "Pad grid", clip: "Clips", fx: "Effects", library: "Library", crate: "Crates", track: "Tracks",
  analysis: "Analysis", stems: "Stems", set: "Sets", export: "Export", view: "View", app: "App",
};

export const commandGroup = (spec: CommandSpec): string => GROUP_TITLES[spec.id.split(".")[0] ?? ""] ?? "App";

export const SCOPE_TITLES: Readonly<Record<CommandSpec["scope"], string>> = { engine: "Engine", library: "Library", app: "App" };

/**
 * A fuzzy match score of `query` in `text` (higher is better), or null when the letters do not appear in order. Word starts and runs of
 * consecutive letters score more, so "pp" finds "Play / pause" before "Stop all clips".
 */
export function fuzzyScore(query: string, text: string): number | null {
  const q = query.toLowerCase().replace(/\s+/g, "");
  if (q.length === 0) return 0;
  const t = text.toLowerCase();
  let score = 0;
  let from = 0;
  let previous = -2;
  for (const char of q) {
    const at = t.indexOf(char, from);
    if (at < 0) return null;
    const wordStart = at === 0 || /[\s./_-]/.test(t[at - 1]!);
    score += 1 + (wordStart ? 3 : 0) + (at === previous + 1 ? 2 : 0);
    previous = at;
    from = at + 1;
  }
  return score - t.length * 0.01;
}

/** The commands matching a query, best first; recently used ones first among equals, and first of all with no query. */
export function searchCommands(specs: readonly CommandSpec[], query: string, recent: readonly string[]): readonly CommandSpec[] {
  const rank = (id: string) => {
    const at = recent.indexOf(id);
    return at < 0 ? 0 : recent.length - at;
  };
  if (query.trim() === "") {
    const recents = recent.map((id) => specs.find((spec) => spec.id === id)).filter((spec): spec is CommandSpec => spec !== undefined);
    return [...recents, ...specs.filter((spec) => !recent.includes(spec.id))];
  }
  return specs
    .map((spec) => {
      const label = fuzzyScore(query, spec.label);
      const id = fuzzyScore(query, spec.id);
      const best = label === null ? id : id === null ? label : Math.max(label, id * 0.9);
      return { spec, score: best === null ? null : best + rank(spec.id) * 0.5 };
    })
    .filter((entry): entry is { spec: CommandSpec; score: number } => entry.score !== null)
    .sort((a, b) => b.score - a.score)
    .map((entry) => entry.spec);
}

const RECENT_LIMIT = 8;

/** Recently run palette commands, newest first, remembered across runs in the app's settings documents. */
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
