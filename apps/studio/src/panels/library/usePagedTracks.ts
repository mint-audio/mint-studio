import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { LibraryError, type FacetField, type FacetValue, type LibraryBridge, type LibraryQuery, type LibraryTrack, type Uid } from "../../bridge/library";
import { FIRST_PAGE, NEXT_PAGE } from "./query";

export type PagedStatus =
  | { readonly kind: "pending" }
  | { readonly kind: "ready" }
  | { readonly kind: "failed"; readonly code: string; readonly message: string };

export interface PagedTracks {
  readonly status: PagedStatus;
  readonly total: number;
  /** Rows loaded so far, in order; rows past the end are still to come. */
  readonly rows: readonly LibraryTrack[];
  readonly facets: Partial<Readonly<Record<FacetField, readonly FacetValue[]>>>;
  /** Asks for rows up to `index` (keyset paging walks the pages in order). */
  readonly reach: (index: number) => void;
  readonly retry: () => void;
  /** The row of a track uid among the loaded ones, or -1. */
  readonly indexOf: (uid: Uid) => number;
}

interface Pages {
  readonly key: string;
  readonly rows: LibraryTrack[];
  readonly total: number;
  readonly next: string | null;
  readonly facets: Partial<Readonly<Record<FacetField, readonly FacetValue[]>>>;
}

const failure = (error: unknown): PagedStatus => ({
  kind: "failed", code: error instanceof LibraryError ? error.code : "failed", message: error instanceof Error ? error.message : String(error),
});

/**
 * Keyset paging over `tracks_query` (docs/library.md, Paging): the first page with facets, then pages on demand as the table scrolls,
 * walked in order. Library changes patch updated rows in place and reload the rest without dropping what is on screen.
 */
export function usePagedTracks(library: LibraryBridge, request: Omit<LibraryQuery, "limit" | "cursor"> | null): PagedTracks {
  // The query by value: a caller may rebuild an equal object on every render.
  const key = request ? JSON.stringify(request) : "";
  const query = useMemo(() => (key ? (JSON.parse(key) as Omit<LibraryQuery, "limit" | "cursor">) : null), [key]);
  const [pages, setPages] = useState<Pages | null>(null);
  const [status, setStatus] = useState<PagedStatus>({ kind: "pending" });
  const [attempt, setAttempt] = useState(0);
  const current = useRef<{ key: string; pages: Pages | null; loading: boolean; wanted: number; generation: number }>({ key: "", pages: null, loading: false, wanted: 0, generation: 0 });

  const fetchMore = useCallback(() => {
    const state = current.current;
    const loaded = state.pages;
    if (!query || state.loading || !loaded || loaded.key !== state.key || loaded.next === null || loaded.rows.length > state.wanted) return;
    state.loading = true;
    const generation = state.generation;
    library.tracksQuery({ ...query, limit: NEXT_PAGE, cursor: loaded.next }).then((page) => {
      if (current.current.generation !== generation) return;
      const next: Pages = { ...loaded, rows: [...loaded.rows, ...page.tracks], next: page.next, total: page.total };
      current.current.pages = next;
      current.current.loading = false;
      setPages(next);
      fetchMore();
    }, (error: unknown) => {
      if (current.current.generation !== generation) return;
      current.current.loading = false;
      // An expired cursor (the library moved on) restarts from the top; anything else is shown.
      if (error instanceof LibraryError && error.code === "invalid_cursor") setAttempt((value) => value + 1);
      else setStatus(failure(error));
    });
  }, [library, query]);

  // First page (and a reload after a change): the rows on screen stay until the new ones arrive.
  const load = useCallback((keepRows: number) => {
    if (!query) return;
    const state = current.current;
    state.generation += 1;
    state.loading = true;
    const generation = state.generation;
    const loadKey = key;
    const limit = Math.min(500, Math.max(FIRST_PAGE, keepRows));
    library.tracksQuery({ ...query, limit }).then((page) => {
      if (current.current.generation !== generation) return;
      const next: Pages = { key: loadKey, rows: [...page.tracks], total: page.total, next: page.next, facets: page.facets ?? {} };
      current.current.pages = next;
      current.current.loading = false;
      setPages(next);
      setStatus({ kind: "ready" });
      fetchMore();
    }, (error: unknown) => {
      if (current.current.generation !== generation) return;
      current.current.loading = false;
      setStatus(failure(error));
    });
  }, [fetchMore, key, library, query]);

  useEffect(() => {
    const state = current.current;
    const changedQuery = state.key !== key;
    state.key = key;
    if (changedQuery) {
      state.pages = null;
      state.wanted = 0;
      setPages(null);
      setStatus({ kind: "pending" });
    }
    load(changedQuery ? FIRST_PAGE : state.pages?.rows.length ?? FIRST_PAGE);
  }, [key, load, attempt]);

  useEffect(() => library.subscribe((event) => {
    if (event.type !== "library.changed") return;
    const loaded = current.current.pages;
    if (!loaded) return;
    const structural = (event.tracks && (event.tracks.added.length > 0 || event.tracks.removed.length > 0)) || (event.merged?.length ?? 0) > 0
      || (event.areas ?? []).some((area) => area === "crates" || area === "history" || area === "tags");
    if (structural || event.external) {
      load(loaded.rows.length);
      return;
    }
    const updated = new Set(event.tracks?.updated ?? []);
    const shown = loaded.rows.filter((row) => updated.has(row.uid)).map((row) => row.uid);
    if (shown.length === 0) return;
    const generation = current.current.generation;
    // An updated row is patched in place (rating, colour, tags, analysis): the list keeps its order and scroll.
    library.tracksGet(shown).then(({ tracks }) => {
      if (current.current.generation !== generation || !current.current.pages) return;
      const byUid = new Map(tracks.map((track) => [track.uid, track]));
      const next = { ...current.current.pages, rows: current.current.pages.rows.map((row) => byUid.get(row.uid) ?? row) };
      current.current.pages = next;
      setPages(next);
    }, () => undefined);
  }), [library, load]);

  const reach = useCallback((index: number) => {
    const state = current.current;
    if (index <= state.wanted) return;
    state.wanted = index;
    fetchMore();
  }, [fetchMore]);

  const retry = useCallback(() => setAttempt((value) => value + 1), []);
  const rows = pages?.rows ?? EMPTY;
  const indexOf = useCallback((uid: Uid) => rows.findIndex((row) => row.uid === uid), [rows]);

  return { status: query ? status : { kind: "ready" }, total: pages?.total ?? 0, rows, facets: pages?.facets ?? NO_FACETS, reach, retry, indexOf };
}

const EMPTY: readonly LibraryTrack[] = [];
const NO_FACETS = {};
