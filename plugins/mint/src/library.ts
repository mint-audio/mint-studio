import { PluginError } from "@mint-studio/plugin-sdk";
import type { Track, TreeNode } from "@mint-studio/plugin-sdk";
import { MintClient } from "./client.ts";
import { list, nextPage, record, text, trackFromItem, trackFromView } from "./wire.ts";

const LIKES = "likes";
const PLAYLISTS = "playlists";
const LIBRARY = "library";
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const SEEN_TRACKS = 2000;

interface Fetched<T> {
  items: T[];
  next?: number;
}

/**
 * Mint pages are numbered from 0 and hold 100 songs. A cursor is `<page>.<offset>`, so a request for fewer than 100 songs
 * resumes inside a page instead of skipping or repeating songs.
 */
async function paged<T>(cursor: string | undefined, limit: number, fetchPage: (page: number) => Promise<Fetched<T>>): Promise<{ items: T[]; next?: string }> {
  const at = cursor === undefined ? [0, 0] : /^(\d+)\.(\d+)$/.exec(cursor)?.slice(1).map(Number);
  if (!at) throw new PluginError("invalid_params", "The cursor is not one this plugin issued.");
  const [page = 0, offset = 0] = at;
  const fetched = await fetchPage(page);
  const items = fetched.items.slice(offset, offset + limit);
  if (offset + limit < fetched.items.length) return { items, next: `${page}.${offset + limit}` };
  return fetched.next === undefined ? { items } : { items, next: `${fetched.next}.0` };
}

const trackNode = (track: Track): TreeNode => ({ id: track.id, kind: "track", title: track.title, track });

export class MintLibrary {
  readonly #client: MintClient;
  /** Tracks browse and search have shown, so `track.get` for them needs no request. */
  readonly #seen = new Map<string, Track>();

  constructor(client: MintClient) {
    this.#client = client;
  }

  forget() {
    this.#seen.clear();
  }

  #remember(tracks: Track[]): Track[] {
    for (const track of tracks) {
      this.#seen.delete(track.id);
      this.#seen.set(track.id, track);
    }
    for (const id of this.#seen.keys()) {
      if (this.#seen.size <= SEEN_TRACKS) break;
      this.#seen.delete(id);
    }
    return tracks;
  }

  async list(node: string | undefined, cursor: string | undefined, limit: number): Promise<{ nodes: TreeNode[]; next?: string }> {
    if (node === undefined) {
      return {
        nodes: [
          { id: LIKES, kind: "playlist", title: "Liked Songs" },
          { id: PLAYLISTS, kind: "folder", title: "Playlists" },
          { id: LIBRARY, kind: "folder", title: "All songs" },
        ],
      };
    }
    if (node === LIKES) return this.#tracks(cursor, limit, (page) => this.#likes(page));
    if (node === LIBRARY) return this.#tracks(cursor, limit, (page) => this.#search("", page));
    if (node === PLAYLISTS) return this.#playlists(undefined, cursor, limit);
    const [kind, id] = node.split(":", 2);
    if (id !== undefined && UUID.test(id)) {
      if (kind === "folder") return this.#playlists(id, cursor, limit);
      if (kind === "playlist") return this.#tracks(cursor, limit, (page) => this.#playlist(id, page));
    }
    throw new PluginError("not_found", "That is not a place in your Mint library.");
  }

  async search(query: string, cursor: string | undefined, limit: number): Promise<{ tracks: Track[]; next?: string }> {
    const { items, next } = await paged(cursor, limit, (page) => this.#search(query, page));
    return { tracks: this.#remember(items), ...(next ? { next } : {}) };
  }

  /** The id of some song in the member's library, or none when it is empty; used to test what the server can do. */
  async sampleTrackId(): Promise<string | undefined> {
    const liked = (await this.#likes(0)).items[0];
    if (liked) return liked.id;
    return (await this.#search("", 0)).items[0]?.id;
  }

  async get(id: string): Promise<Track> {
    const seen = this.#seen.get(id);
    if (seen) return seen;
    if (!UUID.test(id)) throw new PluginError("not_found", "Mint has no song with that id.");
    const body = record(await this.#client.get("/tracks", { ids: id }), "track list");
    const [item] = list(body.items, "track list");
    if (item === undefined) throw new PluginError("not_found", "Mint has no song with that id.");
    return this.#remember([trackFromItem(this.#client.base, item)])[0] as Track;
  }

  async #tracks(cursor: string | undefined, limit: number, fetchPage: (page: number) => Promise<Fetched<Track>>) {
    const { items, next } = await paged(cursor, limit, fetchPage);
    return { nodes: this.#remember(items).map(trackNode), ...(next ? { next } : {}) };
  }

  async #likes(page: number): Promise<Fetched<Track>> {
    const body = record(await this.#client.get("/me/likes", { page }), "likes page");
    return { items: list(body.tracks, "likes page").map((t) => trackFromView(this.#client.base, t)), next: nextPage(body.nextPage) };
  }

  async #search(query: string, page: number): Promise<Fetched<Track>> {
    const body = record(await this.#client.get("/search", { query, page }), "search page");
    return { items: list(body.tracks, "search page").map((t) => trackFromView(this.#client.base, t)), next: nextPage(body.nextPage) };
  }

  async #playlist(id: string, page: number): Promise<Fetched<Track>> {
    const body = record(await this.#client.get(`/playlists/${id}`, { page }), "playlist page");
    const items = list(body.entries, "playlist page").map((entry) => trackFromView(this.#client.base, record(entry, "playlist entry").track));
    return { items, next: body.hasMore === true ? page + 1 : undefined };
  }

  /** Playlists and folders of playlists, one level at a time: `folder` is a folder id, or none for the top. */
  async #playlists(folder: string | undefined, cursor: string | undefined, limit: number): Promise<{ nodes: TreeNode[]; next?: string }> {
    const body = record(await this.#client.get("/me/playlists"), "playlist list");
    const folders: TreeNode[] =
      folder === undefined
        ? list(body.folders, "folder list").map((f) => ({ id: `folder:${text(record(f, "folder").id, "folder id")}`, kind: "folder", title: text(record(f, "folder").title, "folder title") }))
        : [];
    const playlists: TreeNode[] = list(body.collections, "playlist list")
      .map((c) => record(c, "playlist"))
      .filter((c) => (c.folderId ?? undefined) === folder)
      .map((c) => ({ id: `playlist:${text(c.id, "playlist id")}`, kind: "playlist", title: text(c.title, "playlist title") }));
    const { items, next } = await paged(cursor, limit, async () => ({ items: [...folders, ...playlists] }));
    return { nodes: items, ...(next ? { next } : {}) };
  }
}
