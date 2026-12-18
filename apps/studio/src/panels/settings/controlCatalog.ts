import source from "../../../../../schemas/fixtures/engine-control-paths/valid/catalog.json";

type Placeholder = { readonly type: "integer"; readonly min: number; readonly max: number } | { readonly type: "enum"; readonly values: readonly string[] };

/** One catalog entry (`engine-control-paths`): a path template, its type and access. */
export interface CatalogControl {
  readonly path: string;
  readonly type: string;
  readonly access: "ro" | "rw" | "wo";
  readonly description: string;
  readonly range?: readonly [number, number];
  readonly values?: readonly string[];
}

interface Catalog {
  readonly placeholders: Readonly<Record<string, Placeholder>>;
  readonly controls: readonly CatalogControl[];
}

const CATALOG = source as unknown as Catalog;

/** The engine's control catalog, the one list of control names (docs/controller-mapping.md). */
export const CONTROLS: readonly CatalogControl[] = CATALOG.controls;

/** Controls a mapping input may write: `wo` and `rw` (docs/controller-mapping.md, Inputs). */
export const WRITABLE: readonly CatalogControl[] = CONTROLS.filter((control) => control.access !== "ro");

const PLACEHOLDER = /\{([a-z_]+)\}/g;

/** The placeholders of a template, in order (`deck.{deck}.stem.{stem}.gain` → deck, stem). */
export const placeholdersOf = (template: string): readonly string[] => [...template.matchAll(PLACEHOLDER)].map((match) => match[1]!);

/** The values one placeholder takes. */
export function placeholderValues(name: string): readonly string[] {
  const spec = CATALOG.placeholders[name];
  if (!spec) return [];
  if (spec.type === "enum") return spec.values;
  return Array.from({ length: spec.max - spec.min + 1 }, (_, at) => String(spec.min + at));
}

/** A concrete path from a template and a value per placeholder (a missing value keeps the first allowed one). */
export function concretePath(template: string, values: Readonly<Record<string, string>>): string {
  return template.replace(PLACEHOLDER, (_, name: string) => values[name] ?? placeholderValues(name)[0] ?? name);
}

/** The group a path belongs to in the picker: its first segment, named. */
const GROUP_NAME: Readonly<Record<string, string>> = {
  deck: "Decks", mixer: "Mixer", clock: "Master clock", clip: "Pad grid", row: "Pad grid", column: "Pad grid", grid: "Pad grid", fx: "Master effects",
  record: "Recording",
};
export const groupOf = (template: string): string => GROUP_NAME[template.split(".")[0]!] ?? "Other";

const DECK_LETTER: Readonly<Record<string, string>> = { 1: "A", 2: "B", 3: "C", 4: "D" };

/** A concrete path in words for the picker's summary: `deck.2.stem.drums.gain` → "Deck B · stem drums · gain". */
export function pathWords(path: string): string {
  const parts = path.split(".");
  const out: string[] = [];
  for (let at = 0; at < parts.length; at += 1) {
    const part = parts[at]!;
    const next = parts[at + 1];
    if (part === "deck" && next && DECK_LETTER[next]) {
      out.push(`Deck ${DECK_LETTER[next]}`);
      at += 1;
    } else if (part === "clip" && next !== undefined && parts[at + 2] !== undefined) {
      out.push(`Pad row ${next}, column ${parts[at + 2]}`);
      at += 2;
    } else if (next !== undefined && /^\d+$/.test(next) && ["hotcue", "fx", "param", "row", "column", "clip", "saved", "master"].includes(part)) {
      out.push(`${part === "hotcue" ? "hot cue" : part} ${next}`);
      at += 1;
    } else out.push(part.replace(/_/g, " "));
  }
  return out.join(" · ");
}

/** Writable templates whose path, description or group matches every word of `text`. */
export function searchControls(text: string): readonly CatalogControl[] {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return WRITABLE;
  return WRITABLE.filter((control) => {
    const hay = `${control.path} ${control.description} ${groupOf(control.path)}`.toLowerCase();
    return words.every((word) => hay.includes(word));
  });
}
