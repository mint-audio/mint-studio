import type { SortKey, TrackColour, Uid } from "../../bridge/library";
import type { Boldness, Direction } from "../../bridge/suggest";
import { Store } from "../../state/store";
import type { DocumentStore } from "../../storage/documentStore";
import { DEFAULT_COLUMNS, sanitizeColumns, type ColumnState } from "./columns";
import type { KeyNotation } from "./keys";

/** What the table lists: the whole library, a source, a crate (folder, crate or smart crate), a history session, or the clip store. */
export type LibraryNode =
  | { readonly kind: "all" }
  | { readonly kind: "source"; readonly plugin: string }
  | { readonly kind: "crate"; readonly uid: Uid }
  | { readonly kind: "history"; readonly session: Uid }
  | { readonly kind: "clips" };

export type TagMode = "any" | "all" | "none";

/** The order a tag chip cycles through on each click. */
export const NEXT_TAG_MODE: Readonly<Record<TagMode | "off", TagMode | "off">> = { off: "any", any: "all", all: "none", none: "off" };

export interface RailOptions {
  readonly open: boolean;
  readonly scope: "view" | "library";
  readonly direction: Direction;
  readonly bold: Boldness;
}

/**
 * The library panel's own view state. It lives outside the panel so a workspace switch, which remounts the panel, keeps the open crate,
 * the search text, the scroll and the selection (DESIGN.md, Switching).
 */
export interface LibraryUi {
  readonly node: LibraryNode;
  readonly search: string;
  readonly tags: Readonly<Record<Uid, TagMode>>;
  /** Facet filters: key compatible with the master deck, tempo near it, colours, and chosen facet values (whole BPMs, Camelot keys). */
  readonly keyFits: boolean;
  readonly bpmNear: boolean;
  readonly colours: readonly TrackColour[];
  readonly bpms: readonly number[];
  readonly keys: readonly string[];
  /** Empty: the view's natural order (relevance with text, crate order in a crate, newest first otherwise). */
  readonly sort: readonly SortKey[];
  readonly columns: readonly ColumnState[];
  readonly keyNotation: KeyNotation;
  readonly rail: RailOptions;
  /** The smart crate whose rules are open in the editor. */
  readonly editing: Uid | null;
  readonly expanded: readonly Uid[];
  readonly selected: readonly Uid[];
  readonly active: number;
  readonly scrollTop: number;
}

const initial = (): LibraryUi => ({
  node: { kind: "all" }, search: "", tags: {}, keyFits: false, bpmNear: false, colours: [], bpms: [], keys: [], sort: [], columns: DEFAULT_COLUMNS, keyNotation: "camelot",
  rail: { open: true, scope: "view", direction: "any", bold: "club" }, editing: null, expanded: [], selected: [], active: 0, scrollTop: 0,
});

/** The settings document that keeps the column set, key notation and rail options between runs. */
export const SETTINGS_NAME = "library";

interface Saved {
  readonly columns?: unknown;
  readonly keyNotation?: unknown;
  readonly rail?: Partial<RailOptions>;
}

const DIRECTIONS: readonly Direction[] = ["any", "keep", "up", "down"];
const BOLDNESS: readonly Boldness[] = ["subtle", "club", "wild"];

function restore(store: Store<LibraryUi>, documents: DocumentStore): Promise<void> {
  return documents.read("settings", SETTINGS_NAME).then((text) => {
    if (!text) return;
    let saved: Saved;
    try {
      saved = JSON.parse(text) as Saved;
    } catch {
      return;
    }
    store.update((ui) => ({
      ...ui,
      columns: sanitizeColumns(saved.columns),
      keyNotation: saved.keyNotation === "musical" ? "musical" : "camelot",
      rail: {
        ...ui.rail,
        ...(typeof saved.rail?.open === "boolean" ? { open: saved.rail.open } : {}),
        ...(saved.rail?.scope === "library" || saved.rail?.scope === "view" ? { scope: saved.rail.scope } : {}),
        ...(saved.rail?.direction && DIRECTIONS.includes(saved.rail.direction) ? { direction: saved.rail.direction } : {}),
        ...(saved.rail?.bold && BOLDNESS.includes(saved.rail.bold) ? { bold: saved.rail.bold } : {}),
      },
    }));
  }, () => undefined);
}

const stores = new WeakMap<DocumentStore, Store<LibraryUi>>();

/** The library view state of this window (one per document store, so tests stay apart). */
export function libraryUi(documents: DocumentStore): Store<LibraryUi> {
  let store = stores.get(documents);
  if (!store) {
    const created = new Store<LibraryUi>(initial());
    store = created;
    stores.set(documents, created);
    // Nothing is written until what was saved is read back, so an early change never overwrites it.
    let last: string | null = null;
    const saved = () => JSON.stringify({ columns: created.get().columns, keyNotation: created.get().keyNotation, rail: created.get().rail });
    void restore(created, documents).finally(() => { last = saved(); });
    created.subscribe(() => {
      if (last === null) return;
      const text = saved();
      if (text === last) return;
      last = text;
      void documents.write("settings", SETTINGS_NAME, text).catch(() => undefined);
    });
  }
  return store;
}

/** Every filter off (search text, tag chips, facets), as one change. */
export const NO_FILTERS = { search: "", tags: {}, keyFits: false, bpmNear: false, colours: [], bpms: [], keys: [] } as const satisfies Partial<LibraryUi>;

export const sameNode = (a: LibraryNode, b: LibraryNode): boolean => JSON.stringify(a) === JSON.stringify(b);
