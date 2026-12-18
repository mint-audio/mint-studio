import type { FacetField, LibraryQuery, MusicalKey, QueryScope, Rule, RuleGroup, TagCatalog, Uid } from "../../bridge/library";
import type { LibraryNode, LibraryUi } from "./model";
import { parseKey, parseSearch, type ParsedSearch } from "./search";

/** The master deck's track as the filters measure against it. */
export interface Reference {
  readonly key: MusicalKey | null;
  readonly bpm: number | null;
}

/** Within this share of the master tempo a song mixes without a big tempo change. */
export const BPM_NEAR_PCT = 6;

export const FIRST_PAGE = 100;
export const NEXT_PAGE = 300;
export const FACETS: readonly FacetField[] = ["colour", "key", "bpm"];

export function nodeScope(node: LibraryNode): QueryScope | undefined {
  switch (node.kind) {
    case "source": return { source: node.plugin };
    case "crate": return { crate: node.uid };
    case "history": return { history_session: node.session };
    default: return undefined;
  }
}

/** Views with an order of their own (a crate's, a session's) that "position" sorts by. */
export const ordered = (node: LibraryNode): boolean => node.kind === "history" || node.kind === "crate";

export interface BuiltQuery {
  /** Without `limit` and `cursor`: the paging hook adds them. */
  readonly query: Omit<LibraryQuery, "limit" | "cursor">;
  readonly search: ParsedSearch;
}

/** The library query for what the panel shows: scope from the tree, text and rules from the search, tag chips and facet chips. */
/** One rule, or an any-group of several. */
const anyOf = (rules: readonly (Rule | RuleGroup)[]): Rule | RuleGroup => (rules.length === 1 ? rules[0]! : { match: "any", rules });

/** A BPM facet value is a whole-number bucket (`floor(bpm)`, docs/library.md, Facets): at least it, below the next. */
export const bpmBucket = (bpm: number): RuleGroup => ({ match: "all", rules: [{ field: "bpm", op: "gte", value: bpm }, { field: "bpm", op: "lt", value: bpm + 1 }] });

export function buildQuery(ui: Pick<LibraryUi, "node" | "search" | "tags" | "keyFits" | "bpmNear" | "colours" | "bpms" | "keys" | "sort">, tags: TagCatalog | null, reference: Reference): BuiltQuery {
  const search = parseSearch(ui.search, tags);
  const rules: (Rule | RuleGroup)[] = [...search.rules];
  const byMode = (mode: "any" | "all" | "none") => Object.entries(ui.tags).filter(([, value]) => value === mode).map(([uid]) => uid as Uid);
  const any = byMode("any");
  const all = byMode("all");
  const none = byMode("none");
  if (any.length > 0) rules.push({ field: "tag", op: "has_any", value: any });
  if (all.length > 0) rules.push({ field: "tag", op: "has_all", value: all });
  if (none.length > 0) rules.push({ field: "tag", op: "has_none", value: none });
  if (ui.keyFits && reference.key) rules.push({ field: "key", op: "compatible_with", value: reference.key });
  if (ui.bpmNear && reference.bpm) rules.push({ field: "bpm", op: "near", value: { bpm: Math.round(reference.bpm * 100) / 100, pct: BPM_NEAR_PCT, half_double: true } });
  if (ui.colours.length > 0) rules.push({ field: "colour", op: "in", value: ui.colours });
  if (ui.bpms.length > 0) rules.push(anyOf(ui.bpms.map(bpmBucket)));
  const keys = ui.keys.map(parseKey).filter((key): key is MusicalKey => key !== null);
  if (keys.length > 0) rules.push(anyOf(keys.map((value): Rule => ({ field: "key", op: "is", value }))));
  const scope = nodeScope(ui.node);
  // Without a chosen order the library lists in the view's own: relevance with text, crate order in a crate, newest first elsewhere.
  const sort = ui.sort.filter((key) => (key.field !== "relevance" || search.text) && (key.field !== "position" || ordered(ui.node)));
  return {
    search,
    query: {
      ...(search.text ? { text: search.text } : {}),
      ...(rules.length > 0 ? { filter: { match: "all", rules } } : {}),
      ...(scope ? { scope } : {}),
      ...(sort.length > 0 ? { sort } : {}),
      facets: FACETS,
    },
  };
}

/** Whether any filter narrows the view (so an empty result is "No results", not an empty crate or source). */
export const filtered = (built: BuiltQuery): boolean => Boolean(built.query.text || built.query.filter || built.search.problems.length > 0);
