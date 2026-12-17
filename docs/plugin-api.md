# Plugin API

Contract owner: `plugin-host`. Status: **Contract v1 (reviewed: no)**. Schemas: [`schemas/plugin-manifest.schema.json`](../schemas/plugin-manifest.schema.json) and [`schemas/source-plugin-rpc.schema.json`](../schemas/source-plugin-rpc.schema.json), with fixtures under `schemas/fixtures/`. Validate with `node scripts/contracts/check.mjs plugin` and `... source-plugin`. Where this text and a schema disagree, fix both before any consumer depends on them.

## Model

A plugin is a directory with a `manifest.json` and, for code plugins, an executable. Plugins run **out of process**; a crashing, hanging or misbehaving plugin is restarted or disabled and shown as failed, and never takes Studio or the audio down. Plugins are versioned, permissioned, installable and disable-able from the UI. Built-in features (Mint source, Local-files source, shipped mappings and themes) use the same API; there are no private host hooks.

Lessons from Mint's plugin model (`docs/plugins.md`, `examples/plugins/free-music` in the Mint repository): small JSON surface, relative resources, a failure leaves only that plugin's shelves empty. Studio differs in being stateful (auth, long-lived library sessions), so it uses JSON-RPC over stdio rather than stateless HTTP; a plugin may still be a remote HTTP service by declaring `entry.transport: "http"`.

## Manifest

The manifest is the file `manifest.json` at the root of the plugin directory (no other name is read).

```json
{
  "id": "org.mint.source.mint",
  "version": "1.0.0",
  "name": "Mint",
  "apiVersion": "1",
  "description": "Your Mint server library.",
  "entry": { "transport": "stdio", "command": ["node", "server.mjs"] },
  "extensionPoints": ["source"],
  "settings": [{ "key": "serverUrl", "type": "url", "label": "Server URL", "required": true }],
  "source": {
    "capabilities": ["browse", "search", "metadata", "likes.read"],
    "auth": { "kind": "oidc-pkce", "configurable": ["serverUrl"], "scopes": ["openid", "profile", "library.read"] }
  },
  "permissions": { "network": ["{serverUrl}"], "keychain": ["token"] }
}
```

Top-level fields (unknown fields are rejected):

| Field | Rule |
| --- | --- |
| `id` | Reverse-DNS, lowercase `a-z0-9-` segments, at least two (`org.mint.source.mint`). Permanent; changing it is a different plugin. |
| `version` | Semver. |
| `apiVersion` | `"1"`: the major version of this contract. The host refuses a plugin whose `apiVersion` it cannot speak. Required. |
| `name`, `description`, `license`, `homepage` | Display metadata. |
| `extensionPoints` | One or more of `source`, `mapping`, `effect`, `panel`, `theme`, `analyzer`, `stem-model`, `export-target`. |
| `entry` | `{transport: "stdio", command: [...]}` (relative to the plugin directory) or `{transport: "http", url}` (`https` with certificate validation; plain `http` only for a local entry at `127.0.0.1`). Required for `source`, `analyzer`, `export-target`; absent for data-only plugins. A plugin without `entry` may not request `network`. |
| `settings` | User-editable fields (`key`, `type` of `string`/`url`/`boolean`/`number`, `label`, `required`, `default`). Shown in Settings → Plugins and passed to `initialize` / `auth.configure`. |
| `permissions` | See below. |
| one section per extension point | Named after the point. A listed point requires its section; a section requires its point to be listed. |

### Extension point sections

Manifest level only for everything except `source`; runtime contracts for the others land in their own documents when the owning domain needs them.

| Point | Section | Contents |
| --- | --- | --- |
| `source` | `source` | `capabilities`, `auth` (below). Needs `entry`. Full RPC contract below. |
| `mapping` | `mapping` | `files: [{path, device?}]`, controller mapping files in the [mapping format](controller-mapping.md). Data only. |
| `theme` | `theme` | `file` (token file, [DESIGN.md](../DESIGN.md)), `mode: "dark" \| "light"`. Data only. |
| `effect` | `effect` | `effects: [{id, name, module}]`, `module` is a sandboxed `.wasm` DSP module. Data only; runs in the engine's effect host, never in the plugin process. |
| `panel` | `panel` | `panels: [{id, title, html, defaultDock?}]`, `html` is a bundled page shown in the docking workspace in a sandboxed frame. |
| `analyzer` | `analyzer` | `analyzers: [{id, name, produces}]`, `produces` from `bpm`, `beat-grid`, `key`, `waveform`, `cues`. Needs `entry`. |
| `stem-model` | `stem-model` | `models: [{id, name, file, sha256, stems}]`, an ONNX model with pinned hash and stem names. Data only. |
| `export-target` | `export-target` | `targets: [{id, name, formats?}]`, `formats` from `wav`, `flac`, `mp3`, `opus`. Needs `entry`. |

All file paths are relative to the plugin directory with no `..`, absolute or drive-letter forms.

### Capabilities (`source.capabilities`)

`browse`, `search`, `metadata`, `resolve`, `likes.read`. A missing capability hides the feature; it is not an error. The `initialize` result may narrow the manifest's list at runtime (for example after learning what a server supports); it may never add to it.

**A source without `resolve` is browse-only**: the UI shows its library and metadata, but its tracks cannot be loaded onto a deck, and `track.resolve` is not called. If called anyway the plugin answers `unsupported`. This is the interim behaviour for the Mint source until the upstream audio change below.

### Permissions

Requested in the manifest, shown to the user at install, and enforced by the host. Anything not declared fails with `permission_denied`. Unknown permission names are a manifest error.

| Permission | Meaning |
| --- | --- |
| `network` | Hostnames (with optional `:port`) the plugin may reach, or a `{setting}` template resolved from a `settings` key (`{serverUrl}` becomes that URL's host and port). No wildcards: a template or an explicit host. Templated hosts are shown to the user once resolved. The host enforces this for the plugin's own sockets and for fetches it makes on the plugin's behalf. |
| `folders` | `user-selected` (exactly the folders the user picks through an `auth.kind: folder` flow, read only) and `plugin-data` (a private writable directory). |
| `keychain` | Named OS keychain slots (`^[a-z][a-z0-9-]{0,31}$`) scoped to the plugin id. Used for host-held credentials; the plugin never reads them directly. |

### Settings templates

`{key}` in `permissions.network` and `auth.configurable` must name a `settings` key; the host validates this at install (JSON Schema cannot).

## SourcePlugin (JSON-RPC 2.0, newline-delimited over stdio)

Messages are UTF-8 JSON objects, one per line. Requests carry `jsonrpc: "2.0"`, `id`, `method`, `params` (always an object, `{}` when empty); responses carry `result` or `error`; notifications omit `id`. `source-plugin-rpc.schema.json` validates one **exchange** per document (`{method, params, result}` or `{method, params, error}`; notifications `{method, params}`), as a `oneOf` over method names. The host sends no request before `initialize` completes and nothing after `shutdown`. For `transport: "http"` the same objects are POSTed to the entry URL, under the same `https` rule (loopback `http` only at `127.0.0.1`).

Host → plugin requests:

| Method | Params | Result |
| --- | --- | --- |
| `initialize` | `{ apiVersion, settings, folders, hostInfo }` | `{ capabilities }` |
| `auth.state` | `{}` | `{ state: "signed-out" \| "signed-in" \| "expired", account?: {id, name} }` |
| `auth.configure` | `{ settings }` (for example the server URL) | `{}` |
| `library.list` | `{ node?, cursor?, limit }` (`limit` 1–500) | `{ nodes: Node[], next? }`, the browse tree (playlists, albums, folders); no `node` is the root |
| `library.search` | `{ query, kind?, cursor?, limit }` (`query` is non-empty; an empty query is invalid, not list-all, so listing everything is `library.list`) | `{ tracks: Track[], next? }` |
| `track.get` | `{ id }` | `Track` |
| `track.resolve` | `{ id, quality? }` (`original`, `high`, `low`) | `Resolved` |
| `shutdown` | `{}` | `{}` |

Plugin → host request: `http.fetch` (`{ url, httpMethod?: GET|HEAD|POST, headers?, body?, auth?: "none" | "host-bearer", maxBytes?, timeoutMs? }` → `{ status, headers, body }`). The **host** performs the request, so credentials never enter plugin code. It checks the URL against `permissions.network` (`permission_denied` otherwise), requires `https` (plain `http` only to `127.0.0.1`) and validates certificates, attaches the signed-in account's access token when `auth` is `host-bearer`, follows redirects only to hosts allowed by `permissions.network` (re-checked on every hop; the token is never sent to a different host), strips plugin-set `Authorization`/`Cookie`/`Proxy-Authorization` headers (the schema rejects them), and enforces limits (`maxBytes` default 8 MiB and at most 32 MiB; `timeoutMs` default 15 s and at most 60 s). A `401` after one host-side refresh becomes `unauthenticated`. Plugin → host notifications: `log` (`{level, message}`), `status` (`{state: ready|degraded|failed, message}`; `message` required unless `ready`), `library.changed` (`{node?}`). Host → plugin notifications: `auth.changed` (same payload as `auth.state`) and `folders.changed` (`{folders}`, the full new list).

```ts
type Track = { id: string; title: string; artist: string; album?: string; durationSec?: number; artwork?: string; bpm?: number; key?: string; explicit?: boolean };
type Node = { id: string; kind: "folder" | "playlist" | "album" | "track"; title: string; track?: Track }; // track present iff kind === "track"
type Resolved =
  | { kind: "file"; path: string; format?: string }
  | { kind: "url"; url: string;              // http(s) only
      auth?: "none" | "host-bearer";         // host-bearer: the host adds Authorization from the brokered token
      headers?: Record<string, string>;      // never Authorization, Cookie, Proxy-Authorization
      expiresAt?: string;                    // RFC 3339; when present the host re-resolves after it
      format?: string; sizeBytes?: number };
```

`file.path` must lie inside a granted `user-selected` or `plugin-data` folder. For `url` the host downloads the audio into a local cache file and hands that file to the stem and analysis pipeline; plugins never touch the engine. The download:

- follows the `http.fetch` network rules: `permissions.network`, `https` (plain `http` only to `127.0.0.1`), redirects re-checked on every hop, and the bearer token only ever sent to the original host. Plugin `headers` may not set `Range` or `If-Range` either; the host owns them.
- uses HTTP `Range` (the server should answer `206`; Mint's audio route does). An interrupted download resumes from the bytes already on disk, with `If-Range` (strong `ETag`, else `Last-Modified`) so a changed file restarts from the beginning instead of being spliced. A `200` to a ranged request restarts, a `416` discards the partial file and starts over, and a stall of 30 s counts as an interruption. Partial files survive a restart of the app.
- is limited in size (2 GiB by default, set by the app). A `sizeBytes` over the limit is refused before any request, and a body that grows past it is aborted and discarded.
- re-resolves the track when `expiresAt` has passed, or when the server answers `403`/`410` to a link that carries `expiresAt`.
- for `host-bearer`, refreshes the access token once on a `401` and retries; a second `401`, or no signed-in account, is `unauthenticated`. `403`/`410` (after any re-resolve) is `permission_denied`, `404` is `not_found`, `429` is `rate_limited` (with `retryAfterSec` from `Retry-After`) and other failures are `unavailable`.

The cache is keyed by `(plugin id, track id, quality)` and lives in the app's data folder; a complete entry is reused without asking the plugin again, and removing the plugin deletes its entries. The file name carries the extension from `format` (or the response `Content-Type`) because decoders use it as a hint.

### Granted folders

For `auth.kind: folder` the host owns the picker and the grant. It passes the granted **absolute roots** to the plugin as `folders: string[]` in `initialize` (empty when none are granted yet) and sends `folders.changed` with the full new list when the user adds or removes one. Plugins must not keep a folder list in `settings`. Access is read-only and limited to those roots (and their descendants, resolved without following links out of a root); anything else is `permission_denied`. `Resolved.file.path` and `file:` artwork must lie inside a granted root or `plugin-data`.

### Track metadata

Only `id`, `title` and `artist` are required. `bpm` and `key` are optional and may be absent (for example for Mint); the host analyses tracks and treats a plugin-supplied value as a hint, not as truth.

`artwork` is an `https` URL (or `http` to `127.0.0.1`), or a `file:///` URI inside a granted folder. The UI never fetches artwork itself. The host fetches it as it does `http.fetch`: only from hosts in `permissions.network`, with `host-bearer` credentials attached when the source's auth is `oidc-pkce` or `token` and the URL's host is the signed-in server, and an anonymous fetch otherwise. Fetched art is cached by `(plugin id, URL)`. Plugins therefore never need to inline or proxy authenticated art.

### Errors

JSON-RPC `error` objects carry `code` and a user-readable `message` (shown with the plugin's name), and optionally `data.retryAfterSec` for `rate_limited`. "Empty" (a successful result with no nodes) and "failed" (an error) are always different responses.

| `code` | Meaning |
| --- | --- |
| `unauthenticated` | Not signed in or the session expired; the host offers sign-in. |
| `permission_denied` | Undeclared permission or path outside granted folders. Also raised by the host. |
| `not_found` | Unknown node or track id. |
| `unavailable` | Server unreachable or failing; browsing shows an error state, not an empty library. |
| `rate_limited` | Back off; honour `retryAfterSec`. |
| `unsupported` | Capability or quality not offered (for example `track.resolve` without `resolve`). |
| `invalid_params` | Request did not match the schema. |
| `internal` | Plugin bug. Repeated occurrences degrade the plugin. |

A malformed message, a missing response within the host's per-request timeout, or exit counts as a plugin failure (Lifecycle).

## Auth

The plugin declares `source.auth`; the host performs it so **plugins never see refresh tokens or passwords**. Secrets live in the OS keychain.

| `auth.kind` | Behaviour |
| --- | --- |
| `oidc-pkce` | `configurable` (setting keys, normally `serverUrl`) and `scopes`. Host-run OIDC with PKCE, below. |
| `token` | User pastes a personal token; stored in the keychain. Used where there is no browser. |
| `folder` | User picks folders (`multiple?`); the host grants read access to exactly those paths. |
| `none` | No sign-in. |
| `device-code` | **Planned, not in v1.** Will be added (an additive, non-breaking change) for browserless machines once a provider supports it; Mint does not. |

Mint's server is an OAuth 2 / OIDC provider (`/.well-known/openid-configuration`, `/oauth/authorize`, `/oauth/token`, `/oauth/revoke`, `/oauth/register`). Studio signs in as a **public client** (`token_endpoint_auth_method: none`) with **PKCE S256** and a **loopback redirect**: the host listens on `127.0.0.1:<random port>` (that interface only; `localhost` is a different host to Mint), registers `http://127.0.0.1/callback` (Mint ignores the port when matching loopback addresses), checks `state` and the `iss` parameter, and exchanges the code. The host registers the client once per server via `/oauth/register` (dynamic registration, RFC 7591; limited to 60 per hour server-wide) or the user pastes a client ID created in Settings → Apps & API → New app with "It runs on a server" off, and stores the `client_id` with the server URL. The host uses the discovery endpoints rather than guessing paths and warns on non-https, non-loopback servers. Scope: `openid profile library.read`. Accounts are matched on `sub`, never email.

Access tokens last 1 hour; refresh tokens last 90 days, **rotate on every use**, and a reused one revokes the connection, so the host saves the new refresh token before using the new access token and serialises refreshes per server. Plugins never receive access tokens either: they call `http.fetch` with `auth: "host-bearer"` and the host attaches the token (and, for resolved audio, `Resolved.auth: "host-bearer"`). Tokens are dropped when the plugin is disabled or removed, and sign-out revokes them at the server. Device-code is not offered by Mint; browserless machines use `auth.kind: token` with a read-only personal token. Sign-in is started by the user from Settings → Plugins; the host tells the plugin via `auth.changed`.

### Audio from Mint: the bearer gap

Mint's `/api/v1` has **no audio endpoint**. The real route, `GET /api/player/audio/{trackId}`, accepts only the web session cookie and is only mounted when the server sets `MINT_API_BROWSER_AUDIO=1`. Using a cookie would put credentials in plugin code, so it is not supported. We cannot modify Mint, so this is an upstream request: accept `Authorization: Bearer mnto_…` with `library.read` on `/api/player/audio/{id}` (or add `GET /api/v1/tracks/{id}/audio`), always enabled, with `Range` support.

Until Mint supports it, the Mint source **omits `resolve`** and is browse-only (see Capabilities). Once it does, the plugin adds `resolve` and answers `track.resolve` with `{ "kind": "url", "url": ".../audio", "auth": "host-bearer", "expiresAt"?, "format"? }`; the host attaches the bearer token and the plugin never handles it. This needs no change to the contract.

## Lifecycle

`installed → enabled → starting → ready ⇄ degraded → failed → disabled`

- `starting`: process spawned, `initialize` pending. `ready`/`degraded` follow the plugin's `status` notifications (or `ready` once `initialize` succeeds). `degraded` still serves requests.
- `failed`: the process exited, hung past its timeout, wrote a protocol violation, or reported `failed`. The host restarts it with backoff and stops after repeated failures, leaving it `failed` with the last `status` message in Settings → Plugins. Other plugins and the audio are unaffected.
- `disabled`: by the user; no process runs. Data-only plugins go `installed → enabled → ready` without a process.
- Runtime: `["node", …]` entries run on the Node.js the host provides, not whatever is on the user's `PATH`. Release builds bundle a Node.js runtime (22 or newer); development builds look for `node` on `PATH`. The host checks the version once (`node --version`); a missing or older runtime leaves the plugin `failed` with a message naming the path looked at or the version found, and is not restarted. Plugins therefore target Node.js 22 and ship built JavaScript (no TypeScript at run time).
- Saved state: the host keeps each plugin's enabled flag, the settings the user changed (not defaults) and its granted folders in one versioned file in the app's data folder, written atomically. It never holds secrets; those stay in the OS keychain. On start the host restores enabled plugins; a saved setting the manifest no longer declares is dropped, one of the wrong type falls back to its default, and a saved folder that is no longer available is reported but kept until the user revokes it. An unreadable file is set aside (renamed, not deleted) and reported, and a file written by a newer host is left alone and refused.
- Every failure reaches the user with the plugin's name and a reason.
- Updates keep settings and permissions unless the new manifest requests more, in which case the user is asked again and the plugin stays disabled until they agree.

## Versioning

`apiVersion` bumps only on breaking changes; additive changes (new optional fields, new capabilities, a new `auth.kind`, new extension points) keep `"1"`. Manifests and exchanges are validated strictly against the schemas of the declared `apiVersion`; an additive change extends those schemas, and a host at an older minor revision rejects what it does not know rather than guessing. The SDK (`packages/plugin-sdk`) provides types and a test harness. Plugin `version` follows semver independently.
