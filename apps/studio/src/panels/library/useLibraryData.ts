import { useEffect, useMemo, useRef, useState } from "react";
import type { AuthState, HostBridge, PluginInfo } from "../../bridge/host";
import { LibraryError, type CrateTree, type HistorySessionSummary, type LibraryArea, type LibraryBridge, type LibraryClip, type TagCatalog, type Uid } from "../../bridge/library";

export type Loaded<T> =
  | { readonly kind: "pending" }
  | { readonly kind: "ready"; readonly value: T }
  | { readonly kind: "failed"; readonly code: string; readonly message: string };

/** A library read, done again whenever one of `areas` changes (library.changed). */
function useLibraryRead<T>(library: LibraryBridge, read: () => Promise<T>, areas: readonly LibraryArea[], onTracks: boolean, attempt: number): Loaded<T> {
  const [state, setState] = useState<Loaded<T>>({ kind: "pending" });
  // The latest reader: a fresh closure each render; the areas, the bridge and the attempt decide when to read again.
  const reader = useRef(read);
  reader.current = read;
  const areasKey = areas.join(",");
  useEffect(() => {
    let live = true;
    const fetch = () => reader.current().then(
      (value) => live && setState({ kind: "ready", value }),
      (error: unknown) => live && setState({ kind: "failed", code: error instanceof LibraryError ? error.code : "failed", message: error instanceof Error ? error.message : String(error) }),
    );
    void fetch();
    const watched = areasKey.split(",");
    const off = library.subscribe((event) => {
      if (event.type !== "library.changed") return;
      const tracks = onTracks && event.tracks && (event.tracks.added.length > 0 || event.tracks.removed.length > 0);
      if (event.external || tracks || (event.areas ?? []).some((area) => watched.includes(area))) void fetch();
    });
    return () => { live = false; off(); };
  }, [library, areasKey, onTracks, attempt]);
  return state;
}

export function useCrateTree(library: LibraryBridge, attempt = 0): Loaded<CrateTree> {
  return useLibraryRead(library, () => library.cratesTree(), ["crates"], true, attempt);
}

export function useTagCatalog(library: LibraryBridge): Loaded<TagCatalog> {
  return useLibraryRead(library, () => library.tagsCatalog(), ["tags"], false, 0);
}

export function useHistorySessions(library: LibraryBridge): Loaded<readonly HistorySessionSummary[]> {
  return useLibraryRead(library, async () => (await library.historySessions({ limit: 12 })).sessions, ["history"], false, 0);
}

/** The tracks of the open history session (the DJ's session now), counted plays or not; empty when no session is open. */
export function useSessionPlayed(library: LibraryBridge): ReadonlySet<Uid> {
  const read = useLibraryRead(library, async () => {
    const [latest] = (await library.historySessions({ limit: 1 })).sessions;
    if (!latest || latest.ended_at !== null) return [];
    return (await library.historyGet(latest.uid)).plays.map((play) => play.track);
  }, ["history"], false, 0);
  const key = read.kind === "ready" ? read.value.join(",") : "";
  return useMemo(() => new Set(key ? key.split(",") : []), [key]);
}

export function useClips(library: LibraryBridge, attempt = 0): Loaded<readonly LibraryClip[]> {
  return useLibraryRead(library, async () => (await library.clipsList()).clips, ["clips"], false, attempt);
}

/**
 * Whether a source signs in to an account (auth `oidc-pkce` or `token`). A folder or no-auth source has no account, so its sign-in state
 * means nothing: the host answers "signed-out" for Local files. A plugin that does not say its auth kind is asked, as it may have one.
 */
export const hasAccount = (plugin: PluginInfo): boolean => plugin.auth?.kind !== "folder" && plugin.auth?.kind !== "none";

/** Sign-in state of each running source that has an account, kept current with plugin changes. */
export function useSourceAuth(host: HostBridge, sources: readonly PluginInfo[], attempt: number): Readonly<Record<string, AuthState>> {
  const [auth, setAuth] = useState<Readonly<Record<string, AuthState>>>({});
  const key = sources.filter((plugin) => hasAccount(plugin) && (plugin.lifecycle === "ready" || plugin.lifecycle === "degraded")).map((plugin) => `${plugin.id}:${plugin.lifecycle}`).join(",");
  useEffect(() => {
    let live = true;
    const ids = key ? key.split(",").map((entry) => entry.slice(0, entry.lastIndexOf(":"))) : [];
    for (const id of ids) {
      host.authState(id).then((state) => live && setAuth((now) => ({ ...now, [id]: state })), () => undefined);
    }
    return () => { live = false; };
  }, [host, key, attempt]);
  return auth;
}
