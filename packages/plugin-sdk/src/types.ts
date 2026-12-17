// Types of plugin API v1 (docs/plugin-api.md). test/contract.test.ts checks them against schemas/source-plugin-rpc.schema.json.

export type ErrorCode = "unauthenticated" | "permission_denied" | "not_found" | "unavailable" | "rate_limited" | "unsupported" | "invalid_params" | "internal";

export type Capability = "browse" | "search" | "metadata" | "resolve" | "likes.read";

export type SettingValue = string | number | boolean;
export type Settings = Record<string, SettingValue>;

export interface Track {
  id: string;
  title: string;
  artist: string;
  album?: string;
  durationSec?: number;
  artwork?: string;
  bpm?: number;
  key?: string;
  explicit?: boolean;
}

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
  settings: Settings;
  /** Absolute roots the user granted this plugin read access to; empty when none. */
  folders: string[];
  hostInfo: { name: string; version: string };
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
  initialize: [InitializeParams, { capabilities: Capability[] }];
  "auth.state": [Record<string, never>, AccountState];
  "auth.configure": [{ settings: Settings }, Record<string, never>];
  "library.list": [{ node?: string; cursor?: string; limit: number }, { nodes: TreeNode[]; next?: string }];
  "library.search": [{ query: string; kind?: string; cursor?: string; limit: number }, { tracks: Track[]; next?: string }];
  "track.get": [{ id: string }, Track];
  "track.resolve": [{ id: string; quality?: "original" | "high" | "low" }, Resolved];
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
  libraryChanged(node?: string): void;
}
