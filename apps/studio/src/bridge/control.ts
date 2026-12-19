// Typed mirror of docs/control.md (control-command, control-registry, control-request, control-response, control-error-code schemas).

export type Workspace = "studio" | "booth";
export type CommandScope = "engine" | "library" | "app";
export type ShortcutMod = "primary" | "shift" | "alt";

/** A params value bound by a key that the UI fills when the key fires. */
export interface BoundFrom {
  readonly $from: "selection.tracks" | "selection.crate" | "focus.deck";
}

export interface CommandShortcut {
  /** `KeyboardEvent.code`: physical, so every layout uses the same hands. */
  readonly code: string;
  /** The US label. */
  readonly key: string;
  readonly mods?: readonly ShortcutMod[];
  readonly params?: Readonly<Record<string, unknown>>;
}

/** A JSON Schema 2020-12 fragment, always `type: object` (control-command `params_schema`). */
export interface ParamsSchema {
  readonly type: "object";
  readonly additionalProperties: false;
  readonly properties?: Readonly<Record<string, Readonly<Record<string, unknown>>>>;
  readonly required?: readonly string[];
  readonly oneOf?: readonly Readonly<Record<string, unknown>>[];
  readonly anyOf?: readonly Readonly<Record<string, unknown>>[];
}

/** `control-command`: one registry entry. */
export interface CommandSpec {
  readonly id: string;
  readonly label: string;
  readonly scope: CommandScope;
  readonly effect: "read" | "write";
  readonly undoable: boolean;
  readonly headless: boolean;
  readonly heavy: boolean;
  readonly stops_music: boolean;
  readonly workspaces: readonly Workspace[];
  readonly params: ParamsSchema;
  readonly result?: Readonly<Record<string, unknown>>;
  readonly momentary?: true;
  readonly job?: true;
  readonly paths?: readonly { readonly param: string; readonly access: "read" | "write" }[];
  readonly calls: readonly string[];
  readonly shortcuts?: readonly CommandShortcut[];
  readonly since: number;
}

/** A key of a pad grid keyboard map: it runs `clip.launch` on the pad at `row`, `column` (docs/control.md, Pad keys). */
export interface PadKey {
  readonly code: string;
  readonly key: string;
  readonly mods?: readonly ShortcutMod[];
  readonly row: number;
  readonly column: number;
}

/** `control-registry`. */
export interface Registry {
  readonly schema_version: 1;
  readonly revision: number;
  /** The pad grid's keyboard maps. `4x4`: row and column inside the 4 × 4 block that holds the focused pad; `8x8`: the pad itself. */
  readonly pad_keymaps: { readonly "4x4": readonly PadKey[]; readonly "8x8": readonly PadKey[] };
  readonly commands: readonly CommandSpec[];
}

export type ControlErrorCode =
  | "unknown_command" | "invalid_params" | "not_headless" | "no_app" | "auth_failed" | "version_mismatch" | "refused_read_only" | "refused_live"
  | "refused_path" | "refused_workspace" | "script_invalid" | "script_rolled_back" | "nothing_to_undo" | "unknown_job" | "too_many_clients"
  | "message_too_large" | "timeout" | "cancelled" | "failed" | "internal";
export type ControlDomain = "engine" | "library" | "analysis" | "stems" | "automix" | "app";

/** `control-request`. */
export interface ControlRequest {
  readonly v?: 1;
  readonly id?: string | number;
  readonly command: string;
  readonly params?: Readonly<Record<string, unknown>>;
  readonly dry_run?: boolean;
  readonly detach?: boolean;
}

export interface ControlFailure {
  readonly code: ControlErrorCode;
  readonly message: string;
  readonly domain?: ControlDomain;
  readonly domain_code?: string;
  readonly param?: string;
  readonly line?: number;
}

/** `control-response`. */
export type ControlResponse =
  | { readonly id?: string | number; readonly ok: true; readonly command: string; readonly result: unknown; readonly undo?: boolean; readonly job?: string; readonly ran?: "headless" | "attached" }
  | { readonly id?: string | number; readonly ok: false; readonly command?: string; readonly error: ControlFailure };

/** A remote client attached over the control channel (CLI or MCP); `allow_live` ones show the "Remote control" indicator. */
export interface RemoteClient {
  readonly kind: "cli" | "mcp";
  readonly name: string;
  readonly allow_write: boolean;
  readonly allow_live: boolean;
  /** RFC 3339 UTC with milliseconds: when the channel welcomed it. */
  readonly connected_at: string;
}

/**
 * A request run in the UI: its answer, and what runs once that answer is delivered (`answered`): an action that ends the window, such as
 * `app.quit`, waits for it so the remote client hears the answer before the app goes.
 */
export interface LocalRun {
  readonly response: ControlResponse;
  readonly answered?: () => void;
}

/** Runs a request in the UI: the app-scope commands the executor needs the window for (workspace, panels, browse, live inspect parts). */
export type LocalRunner = (request: ControlRequest) => Promise<LocalRun>;

/**
 * The app's command executor (docs/control.md). The UI runs most commands itself (src/commands); it sends here what the Rust executor owns:
 * undoable commands (one undo stack shared with remote clients), jobs, and commands of domains the UI cannot reach (offline render, sets,
 * scripts, inspect). It also serves remote clients' app-scope requests back to the UI and learns which workspace the UI shows.
 */
export interface ControlBridge {
  run(request: ControlRequest): Promise<ControlResponse>;
  /** Registers the UI's runner for app-scope commands that arrive from remote clients. Returns an unregister. */
  serve(runner: LocalRunner): () => void;
  /** Tells the executor the workspace on screen (Booth rules apply to remote clients while it is `booth`). */
  setWorkspace(workspace: Workspace): Promise<void>;
  /** The attached remote clients, pushed on every change. Returns an unsubscribe. */
  onClients(listener: (clients: readonly RemoteClient[]) => void): () => void;
}
