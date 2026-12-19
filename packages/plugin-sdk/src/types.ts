// Types of plugin API v1, revision 1 (docs/plugin-api.md). test/contract.test.ts checks them against schemas/source-plugin-rpc.schema.json.

export type ErrorCode = "unauthenticated" | "permission_denied" | "not_found" | "unavailable" | "rate_limited" | "unsupported" | "invalid_params" | "internal";

/** `index` and `locate` are revision 1; `serve` withholds them from a host at revision 0. */
export type Capability = "browse" | "search" | "metadata" | "resolve" | "likes.read" | "index" | "locate";

export type SettingValue = string | number | boolean;
export type Settings = Record<string, SettingValue>;

export interface Track {
  id: string;
  title: string;
  /** `""` when the source has none; never a placeholder such as "Unknown artist". */
  artist: string;
  album?: string;
  durationSec?: number;
  artwork?: string;
  bpm?: number;
  key?: string;
  explicit?: boolean;
  // Revision 1 fields; `serve` leaves them out for a host at revision 0.
  /** One genre string as tagged; at most 256 characters. */
  genre?: string;
  /** Release year, 1 to 9999. */
  year?: number;
  label?: string;
  /** At most 4096 characters. */
  comment?: string;
  remixer?: string;
  trackNumber?: number;
  /** RFC 3339: when the track entered the source. */
  dateAdded?: string;
  /** Bytes of the original file. */
  fileSize?: number;
  /** Lowercase container or codec name such as "flac". */
  format?: string;
  /** kbit/s, the average for variable bit rate. */
  bitrate?: number;
  /** Hz. */
  sampleRate?: number;
  /** The cover is inside the audio file; the host asks for it with `track.artwork`. Never together with `artwork`. */
  artworkEmbedded?: true;
  /** Opaque, 1 to 128 characters; changes whenever the track's audio or metadata changes. */
  contentChangeToken?: string;
}

/** A track in `library.scan` results. */
export type IndexedTrack = Track & { contentChangeToken: string };

export interface TreeNode {
  id: string;
  kind: "folder" | "playlist" | "album" | "track";
  title: string;
  /** Present exactly when `kind` is "track". */
  track?: Track;
}

export type Resolved =
  | { kind: "file"; path: string; format?: string }
  | {
      kind: "url";
      url: string;
      auth?: "none" | "host-bearer";
      /** Never Authorization, Cookie or Proxy-Authorization; the host adds credentials. */
      headers?: Record<string, string>;
      /** RFC 3339; the host re-resolves after it. */
      expiresAt?: string;
      format?: string;
      sizeBytes?: number;
    };

export interface AccountState {
  state: "signed-out" | "signed-in" | "expired";
  account?: { id: string; name: string };
}

export interface InitializeParams {
  apiVersion: "1";
  /** The host's revision; absent from a host at revision 0. */
  apiRevision?: number;
  settings: Settings;
  /** Absolute roots the user granted this plugin read access to; empty when none. */
  folders: string[];
  hostInfo: { name: string; version: string };
}

export interface InitializeResult {
  capabilities: Capability[];
  /**
   * The agreed revision. A handler may set it to the plugin's own revision when that is below API_REVISION; `serve`
   * answers the lower of that and the host's, and only when the host sent one.
   */
  apiRevision?: number;
}

export interface ArtworkResult {
  mime: "image/jpeg" | "image/png" | "image/webp";
  /** Base64 of at most 4 MiB of image bytes; build it with `artworkResult`. */
  data: string;
}

export interface LibraryScanParams {
  cursor?: string;
  /** A watermark from an earlier completed scan: answer only what changed after it, or `reset` if it is unknown. */
  since?: string;
  limit: number;
}

/** Exactly one of `next` and `watermark`: `next` on every page but the last. */
export type LibraryScanResult = { tracks: IndexedTrack[]; removed?: string[]; reset?: true } & ({ next: string; watermark?: never } | { watermark: string; next?: never });

/** `library.changed`: with id lists (revision 1, `index` plugins, at most 1000 unique ids each) or bare. */
export interface LibraryChangedParams {
  node?: string;
  added?: string[];
  changed?: string[];
  removed?: string[];
}

export interface HttpFetchParams {
  url: string;
  httpMethod?: "GET" | "HEAD" | "POST";
  headers?: Record<string, string>;
  body?: string;
  auth?: "none" | "host-bearer";
  maxBytes?: number;
  timeoutMs?: number;
}

export interface HttpFetchResult {
  status: number;
  headers: Record<string, string>;
  body: string;
}

/** Host to plugin requests: `[params, result]` per method. */
export interface Methods {
  initialize: [InitializeParams, InitializeResult];
  "auth.state": [Record<string, never>, AccountState];
  "auth.configure": [{ settings: Settings }, Record<string, never>];
  "library.list": [{ node?: string; cursor?: string; limit: number }, { nodes: TreeNode[]; next?: string }];
  "library.search": [{ query: string; kind?: string; cursor?: string; limit: number }, { tracks: Track[]; next?: string }];
  "track.get": [{ id: string }, Track];
  "track.resolve": [{ id: string; quality?: "original" | "high" | "low" }, Resolved];
  /** Revision 1: the embedded cover of a track with `artworkEmbedded`; `not_found` when there is none. */
  "track.artwork": [{ id: string }, ArtworkResult];
  /** Revision 1, capability `locate`: the track id of the file at an absolute path inside a granted root. */
  "track.locate": [{ path: string }, { id: string }];
  /** Revision 1, capability `index`. */
  "library.scan": [LibraryScanParams, LibraryScanResult];
  shutdown: [Record<string, never>, Record<string, never>];
}

export type Method = keyof Methods;

export type Handlers = {
  [M in Method]?: (params: Methods[M][0]) => Methods[M][1] | Promise<Methods[M][1]>;
} & {
  initialize: (params: InitializeParams) => Methods["initialize"][1] | Promise<Methods["initialize"][1]>;
  /** Notification after the user signs in or out through the host. */
  "auth.changed"?: (params: AccountState) => void | Promise<void>;
  /** Notification with the full new list of granted folders. */
  "folders.changed"?: (params: { folders: string[] }) => void | Promise<void>;
};

export interface LogParams {
  level: "debug" | "info" | "warn" | "error";
  message: string;
}

export interface StatusParams {
  state: "ready" | "degraded" | "failed";
  /** Required unless `state` is "ready". */
  message?: string;
}

/** What the host offers a running plugin. */
export interface Host {
  /** The host performs the request and enforces permissions.network; credentials never reach the plugin. */
  fetch(params: HttpFetchParams): Promise<HttpFetchResult>;
  log(params: LogParams): void;
  status(params: StatusParams): void;
  /** A browse node id, or the payload with id lists; the lists are left out for a host at revision 0. */
  libraryChanged(change?: string | LibraryChangedParams): void;
  /** The revision agreed in `initialize` (0 until it completes). */
  readonly apiRevision: number;
}
