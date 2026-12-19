import { useEffect, useRef, useState } from "react";
import { LibraryError, type CrateNode, type ExportScope, type LibraryBridge, type Uid } from "../../bridge/library";

/** What an export scope holds: its distinct tracks, the crate entries behind them and how many have saved edits. */
export interface ScopeStats {
  /** Distinct tracks: what the library copies, once each. */
  readonly tracks: number;
  /** Crate and smart crate entries in the scope; above `tracks` when a track is in more than one chosen crate. */
  readonly entries: number;
  readonly withEdits: number;
}

export type ScopeStatsLoad = { readonly state: "pending" } | { readonly state: "ready"; readonly stats: ScopeStats } | { readonly state: "failed"; readonly message: string };

const PAGE = 500;

/** The crates and smart crates a node choice covers: the ticked ones and everything below a ticked folder. */
function coveredLists(nodes: readonly Uid[], tree: readonly CrateNode[]): CrateNode[] {
  const byParent = new Map<Uid | null, CrateNode[]>();
  for (const node of tree) byParent.set(node.parent, [...(byParent.get(node.parent) ?? []), node]);
  const out = new Map<Uid, CrateNode>();
  const walk = (node: CrateNode) => {
    if (node.kind !== "folder") out.set(node.uid, node);
    for (const child of byParent.get(node.uid) ?? []) walk(child);
  };
  for (const uid of nodes) {
    const node = tree.find((one) => one.uid === uid);
    if (node) walk(node);
  }
  return [...out.values()];
}

/**
 * Counts a scope the way club export reads it (docs/library.md: a folder scope is the distinct tracks of every crate below it, a set its
 * songs' tracks). A set song not in the library rejects, as the export would refuse it.
 */
export async function scopeStats(library: LibraryBridge, scope: ExportScope, tree: readonly CrateNode[]): Promise<ScopeStats> {
  if (scope === "all") {
    const [all, edits] = await Promise.all([
      library.tracksQuery({ limit: 1 }),
      library.tracksQuery({ limit: 1, filter: { match: "all", rules: [{ field: "has_edits", op: "is", value: true }] } }),
    ]);
    return { tracks: all.total, entries: all.total, withEdits: edits.total };
  }
  if ("tracks" in scope) {
    const { tracks } = await library.tracksGet(scope.tracks);
    return { tracks: tracks.length, entries: tracks.length, withEdits: tracks.filter((track) => track.flags.has_edits).length };
  }
  if ("set" in scope) {
    // As the library reads a set: each song's track by its source location, else its content hash; a song played twice is two entries.
    const { arrangement } = await library.setsGet(scope.set);
    const found = await Promise.all(arrangement.songs.map((song) =>
      library.tracksLookup(song.track).catch(() => library.tracksLookup({ content_hash: song.track_hash }))));
    const distinct = new Map(found.map((track) => [track.uid, track.flags.has_edits]));
    return { tracks: distinct.size, entries: found.length, withEdits: [...distinct.values()].filter(Boolean).length };
  }
  const edits = new Map<Uid, boolean>();
  for (const crate of scope.nodes) {
    let cursor: string | undefined;
    do {
      const page = await library.tracksQuery({ scope: { crate }, limit: PAGE, ...(cursor ? { cursor } : {}) });
      for (const track of page.tracks) edits.set(track.uid, track.flags.has_edits);
      cursor = page.next ?? undefined;
    } while (cursor);
  }
  const entries = coveredLists(scope.nodes, tree).reduce((sum, node) => sum + node.count, 0);
  return { tracks: edits.size, entries: Math.max(entries, edits.size), withEdits: [...edits.values()].filter(Boolean).length };
}

/** `scopeStats` for the form's current scope, recounted when the scope, the crate tree or the library's tracks change. */
export function useScopeStats(library: LibraryBridge, scope: ExportScope | null, tree: readonly CrateNode[] | null): ScopeStatsLoad | null {
  const [load, setLoad] = useState<ScopeStatsLoad | null>(null);
  const [revision, setRevision] = useState(0);
  useEffect(() => library.subscribe((event) => {
    if (event.type === "library.changed") setRevision((at) => at + 1);
  }), [library]);
  const key = scope === null ? null : JSON.stringify(scope);
  const counted = useRef<string | null>(null);
  useEffect(() => {
    if (key === null || tree === null) {
      counted.current = null;
      setLoad(null);
      return;
    }
    let live = true;
    // A new scope shows the pending state; a recount of the same scope after a library change keeps the last numbers until it lands.
    if (counted.current !== key) setLoad({ state: "pending" });
    counted.current = key;
    scopeStats(library, JSON.parse(key) as ExportScope, tree).then(
      (stats) => live && setLoad({ state: "ready", stats }),
      (error: unknown) => live && setLoad({ state: "failed", message: error instanceof LibraryError ? `${error.code}: ${error.message}` : String(error) }),
    );
    return () => { live = false; };
  }, [library, key, tree, revision]);
  return load;
}
