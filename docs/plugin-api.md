# Plugin API

Contract owner: `plugin-host`. Status: **Contract v1, revision 1 (reviewed: no)**. Revision 1 ([ADR 0007](adr/0007-studio-and-booth-hybrid.md)) adds Track metadata, embedded artwork, the `index` and `locate` capabilities and panel `workspaces`, additively. Schemas: [`schemas/plugin-manifest.schema.json`](../schemas/plugin-manifest.schema.json) and [`schemas/source-plugin-rpc.schema.json`](../schemas/source-plugin-rpc.schema.json), with fixtures under `schemas/fixtures/`. Validate with `node scripts/contracts/check.mjs plugin` and `... source-plugin`. Where this text and a schema disagree, fix both before any consumer depends on them.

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
| `panel` | `panel` | `panels: [{id, title, html, defaultDock?, workspaces?}]`, `html` is a bundled page shown in the docking workspace in a sandboxed frame. `workspaces` (revision 1): non-empty, unique, from `studio`, `booth`; absent means `["studio"]`. A panel is **Booth-capable** iff it lists `booth`, and then must follow the Booth rules of [DESIGN.md](../DESIGN.md); the host refuses to place a panel in a workspace it does not list (from a saved layout too: the panel is left out and the hint bar says so). `["booth"]` alone is allowed. |
| `analyzer` | `analyzer` | `analyzers: [{id, name, produces}]`, `produces` from `bpm`, `beat-grid`, `key`, `waveform`, `cues`. Needs `entry`. |
| `stem-model` | `stem-model` | `models: [{id, name, file, sha256, stems}]`, an ONNX model with pinned hash and stem names. Data only. |
| `export-target` | `export-target` | `targets: [{id, name, formats?}]`, `formats` from `wav`, `flac`, `mp3`, `opus`. Needs `entry`. |

All file paths are relative to the plugin directory with no `..`, absolute or drive-letter forms.

### Capabilities (`source.capabilities`)

`browse`, `search`, `metadata`, `resolve`, `likes.read`, `index` (revision 1, see [Index](#index)), `locate` (revision 1, see [Locate](#locate); only for `auth.kind: folder` sources, and the manifest schema refuses it on any other source). A missing capability hides the feature; it is not an error. The `initialize` result may narrow the manifest's list at runtime (for example after learning what a server supports); it may never add to it.

**A source without `resolve` is browse-only**: the UI shows its library and metadata, but its tracks cannot be loaded onto a deck, and `track.resolve` is not called. If called anyway the plugin answers `unsupported`. The Mint source is browse-only against Mint servers without the audio endpoint (see [Audio from Mint](#audio-from-mint)).

### Permissions

Requested in the manifest, shown to the user at install, and enforced by the host. Anything not declared fails with `permission_denied`. Unknown permission names are a manifest error.

| Permission | Meaning |
| --- | --- |
| `network` | Hostnames (with optional `:port`) the plugin may reach, or a `{setting}` template resolved from a `settings` key (`{serverUrl}` becomes that URL's host and port). No wildcards: a template or an explicit host. Templated hosts are shown to the user once resolved. The host enforces this for the plugin's own sockets and for fetches it makes on the plugin's behalf. |
| `folders` | `user-selected` (exactly the folders the user picks through an `auth.kind: folder` flow, read only) and `plugin-data` (a private writable directory, see below). |
| `keychain` | Named OS keychain slots (`^[a-z][a-z0-9-]{0,31}$`) scoped to the plugin id. Used for host-held credentials; the plugin never reads them directly. |

**The plugin-data folder.** A plugin that declares `plugin-data` finds the folder's path in the environment variable `MINT_STUDIO_PLUGIN_DATA` of its process. The host creates the folder before it starts the process (failing to create it fails the start). It is named after the plugin id, so it survives restarts and updates, and only that plugin is granted it. A plugin without `plugin-data` gets no such variable. The host starts the process with a cleared environment: besides `MINT_STUDIO_PLUGIN_DATA` it passes only `PATH`, `LANG` and the temporary-directory and Windows system variables (`TEMP`, `TMP`, `TMPDIR`, `SystemRoot`, `windir`) that are set on the host.

### Settings templates

`{key}` in `permissions.network` and `auth.configurable` must name a `settings` key; the host validates this at install (JSON Schema cannot).

## SourcePlugin (JSON-RPC 2.0, newline-delimited over stdio)

Messages are UTF-8 JSON objects, one per line. Requests carry `jsonrpc: "2.0"`, `id`, `method`, `params` (always an object, `{}` when empty); responses carry `result` or `error`; notifications omit `id`. `source-plugin-rpc.schema.json` validates one **exchange** per document (`{method, params, result}` or `{method, params, error}`; notifications `{method, params}`), as a `oneOf` over method names. The host sends no request before `initialize` completes and nothing after `shutdown`. For `transport: "http"` the same objects are POSTed to the entry URL, under the same `https` rule (loopback `http` only at `127.0.0.1`).

Host → plugin requests:

| Method | Params | Result |
| --- | --- | --- |
| `initialize` | `{ apiVersion, apiRevision?, settings, folders, hostInfo }` | `{ capabilities, apiRevision? }` (see [Revisions](#revisions)) |
| `auth.state` | `{}` | `{ state: "signed-out" \| "signed-in" \| "expired", account?: {id, name} }` |
| `auth.configure` | `{ settings }` (for example the server URL) | `{}` |
| `library.list` | `{ node?, cursor?, limit }` (`limit` 1–500) | `{ nodes: Node[], next? }`, the browse tree (playlists, albums, folders); no `node` is the root |
| `library.search` | `{ query, kind?, cursor?, limit }` (`query` is non-empty; an empty query is invalid, not list-all, so listing everything is `library.list`) | `{ tracks: Track[], next? }` |
| `track.get` | `{ id }` | `Track` |
| `track.resolve` | `{ id, quality? }` (`original`, `high`, `low`) | `Resolved` |
| `track.artwork` | `{ id }` | `{ mime: "image/jpeg" \| "image/png" \| "image/webp", data }`, base64 of at most 4 MiB. Revision 1; only for a track with `artworkEmbedded: true` |
| `track.locate` | `{ path }` (absolute) | `{ id }`, the source track id of the file at `path`. Revision 1, capability `locate` (see [Locate](#locate)) |
| `library.scan` | `{ cursor?, since?, limit }` (`limit` 1–500) | `{ tracks: IndexedTrack[], removed?: id[], reset?: true, next? \| watermark }`. Revision 1, capability `index` |
| `shutdown` | `{}` | `{}` |

Plugin → host request: `http.fetch` (`{ url, httpMethod?: GET|HEAD|POST, headers?, body?, auth?: "none" | "host-bearer", maxBytes?, timeoutMs? }` → `{ status, headers, body }`). The **host** performs the request, so credentials never enter plugin code. It checks the URL against `permissions.network` (`permission_denied` otherwise), requires `https` (plain `http` only to `127.0.0.1`) and validates certificates, attaches the signed-in account's access token when `auth` is `host-bearer`, follows redirects only to hosts allowed by `permissions.network` (re-checked on every hop; the token is never sent to a different host), strips plugin-set `Authorization`/`Cookie`/`Proxy-Authorization` headers (the schema rejects them), and enforces limits (`maxBytes` default 8 MiB and at most 32 MiB; `timeoutMs` default 15 s and at most 60 s). A `401` after one host-side refresh becomes `unauthenticated`. Plugin → host notifications: `log` (`{level, message}`), `status` (`{state: ready|degraded|failed, message}`; `message` required unless `ready`), `library.changed` (`{node?, added?, changed?, removed?}`, see [Index](#index)). Host → plugin notifications: `auth.changed` (same payload as `auth.state`) and `folders.changed` (`{folders}`, the full new list).

```ts
type Track = { id: string; title: string; artist: string; album?: string; durationSec?: number; artwork?: string; bpm?: number; key?: string; explicit?: boolean;
  // revision 1
  genre?: string; year?: number; label?: string; comment?: string; remixer?: string; trackNumber?: number;
  dateAdded?: string; fileSize?: number; format?: string; bitrate?: number; sampleRate?: number;
  artworkEmbedded?: true; contentChangeToken?: string };
type IndexedTrack = Track & { contentChangeToken: string };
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

For `auth.kind: folder` the host owns the picker and the grant. A grant comes from the picker or from a scripted command that names the folder; either way the host grants only an existing folder given by an absolute path (anything else is `permission_denied`) and saves it like a picked one. It passes the granted **absolute roots** to the plugin as `folders: string[]` in `initialize` (empty when none are granted yet) and sends `folders.changed` with the full new list when the user adds or removes one. Plugins must not keep a folder list in `settings`. Access is read-only and limited to those roots (and their descendants, resolved without following links out of a root); anything else is `permission_denied`. `Resolved.file.path` and `file:` artwork must lie inside a granted root or `plugin-data`.

### Track metadata

Only `id`, `title` and `artist` are required. `artist` is the empty string when the source has none: plugins never fill in a placeholder such as "Unknown artist", because the host stores what they send as real metadata and copies it into exports; the UI and exporters render their own placeholder for an empty artist. `bpm` and `key` are optional and may be absent (for example for Mint); the host analyses tracks and treats a plugin-supplied value as a hint, not as truth.

`artwork` is an `https` URL (or `http` to `127.0.0.1`), or a `file:///` URI inside a granted folder. The UI never fetches artwork itself. The host fetches it as it does `http.fetch`: only from hosts in `permissions.network`, with `host-bearer` credentials attached when the source's auth is `oidc-pkce` or `token` and the URL's host is the signed-in server, and an anonymous fetch otherwise. Fetched art is cached by `(plugin id, URL)`. Plugins therefore never need to inline or proxy authenticated art. Fetched art must be a JPEG, PNG or WebP image of at most 4 MiB (recognised by its bytes); anything else is `unavailable`. HTTP `401` (after one host-side refresh) is `unauthenticated`, `403`/`410` `permission_denied`, `404` `not_found`, `429` `rate_limited`. The host checks a `file:` `artwork` in every Track result (`track.get`, `library.search`, `library.list`, `library.scan`) before passing it on, and drops it from the Track when it is not a file inside a granted root or `plugin-data`; fetching such a URI anyway is `permission_denied`, and a missing file is `not_found`.

Revision 1 fields (all optional; the host shows them and copies them into its library index, and the user's own edits in the library win over them):

| Field | Rule |
| --- | --- |
| `genre`, `label`, `remixer` | Strings, at most 256 characters. One genre string as tagged; the host does not split it. |
| `comment` | At most 4096 characters. |
| `year` | Integer 1–9999 (release year). |
| `trackNumber` | Integer ≥ 1. |
| `dateAdded` | RFC 3339. When the track entered the source: the server's added time for Mint; the time the plugin first saw the file for Local files (not the file's creation time, which copies reset). |
| `fileSize` | Bytes of the original file, integer ≥ 0. |
| `format` | Lowercase container or codec name, `^[a-z0-9]{1,16}$`: `mp3`, `flac`, `wav`, `aiff`, `m4a`, `ogg`, `opus`. |
| `bitrate` | kbit/s, integer ≥ 1; the average for variable bit rate. |
| `sampleRate` | Hz, integer 8000–768000. |
| `artworkEmbedded` | `true` when the cover is inside the audio file's tags. Excludes `artwork` (both is invalid). |
| `contentChangeToken` | Opaque, 1–128 characters; changes whenever the track's audio or metadata changes, and is compared for equality only. Local files use `<mtime in ns>-<size in bytes>-r<tag reader version>` (the version changes when what the plugin reads from tags changes, so every track is sent again once); Mint uses the server's update stamp. Required on every `library.scan` track. |

**Embedded artwork.** A local plugin does not extract covers to disk. It sets `artworkEmbedded: true`, and the host calls `track.artwork {id}` when it needs the image. The answer is the image bytes as they are in the tags (JPEG, PNG or WebP; anything else is converted by the plugin or answered `not_found`), at most 4 MiB decoded. A larger cover is answered `not_found`; an oversized or malformed result is a protocol violation. `not_found` also means the track has no embedded cover. The host caches the image by `(plugin id, track id, contentChangeToken)`, or by `(plugin id, track id)` when there is no token, and never calls `track.artwork` for a track without `artworkEmbedded`. A loose cover file next to the audio (`cover.jpg`) stays a `file:///` `artwork` URI inside a granted root.

### Index

Capability `index` (revision 1) lets the host keep its own library index of everything a source holds, incrementally. The library database itself is the `library` domain's ([docs/library.md](library.md)); this section is only what the plugin answers.

`library.scan {cursor?, since?, limit}` pages through tracks:

- **Full scan** (no `since`): every track the source holds, each once, in plugin-chosen order. Each page carries `next` (pass it back as `cursor` with the same `since`) except the last, which carries `watermark` instead. Exactly one of `next` and `watermark` is present on every page.
- **Incremental scan** (`since` = a `watermark` from an earlier completed scan): only tracks added or changed after that watermark, and `removed` ids (at most 1000 per page) of tracks gone since. Ends with a new `watermark` the same way.
- **Reset**: a plugin that cannot answer `since` (an unknown or expired watermark) sets `reset: true` on the first page and returns a full scan. The host then treats any indexed track not in the scan as removed.
- The plugin takes the watermark at the **start** of the scan, so a change during the scan shows up in the next incremental scan (possibly twice; the host is idempotent by `(id, contentChangeToken)`).
- An unknown or stale `cursor` is `invalid_params`; the host restarts that scan without `cursor`. Every track carries `contentChangeToken`; the host skips re-indexing a track whose token it already has.
- A page holds at most `limit` tracks (and never more than 500); a page with more is a protocol violation.
- Watermarks and cursors are opaque strings (watermark at most 512 characters). The host stores the last watermark per plugin; the plugin keeps whatever it needs to answer it, in `plugin-data`.

`library.changed` from an `index` plugin may carry `added`, `changed` and `removed` id lists (unique, at most 1000 each). The host drops `removed`, calls `track.get` for `added` and `changed`, and leaves its stored watermark where it was, so the next incremental scan may repeat them harmlessly. A `library.changed` without lists (or with `node` only) makes the host run `library.scan {since}`; a plugin with more than 1000 changes sends it bare. The host runs one scan per plugin at a time and coalesces notifications that arrive during it into one follow-up scan. A host caller that starts a scan of a source while another is running gets `unavailable` ("a scan of this source is already running") from the host, without the plugin being called; it retries after the running scan ends. A plugin without `index` keeps today's meaning (`node?`: refresh that browse node); the host ignores id lists from it.

### Locate

Capability `locate` (revision 1) turns a file path the host already knows (for example from a rekordbox import, [docs/library.md](library.md)) into this source's track id, so the host can link the file to the source's track instead of keeping a bare file location.

- `path` is absolute (`/…` or `X:\…`), as the host's import read it. The plugin resolves it against its granted roots exactly as `Resolved.file.path` is checked (descendants only, links not followed out of a root, case sensitivity as the file system's).
- Result `{ id }`: the same id `track.get`, `track.resolve` and `library.scan` use for that file. The host then calls `track.get {id}` for the Track; `track.locate` returns no metadata.
- `permission_denied`: `path` lies outside every granted root. The host checks this first and does not call the plugin for such a path; a plugin that receives one answers `permission_denied` all the same. A path under a granted root whose volume is offline (nothing of it resolves) is compared as written, with no `..`, and is not outside; the plugin answers `not_found` or `unavailable` for it.
- `not_found`: inside a root but no such file, or a file the source does not hold as a track (not audio, unsupported format, excluded). The host keeps its own file location for it.
- `unsupported`: the plugin did not declare `locate` (or narrowed it away in `initialize`).
- Read-only and idempotent; it may index the file on demand, and a track it creates that way appears in the next incremental `library.scan` as added.

### Errors

JSON-RPC `error` objects carry `code` and a user-readable `message` (shown with the plugin's name), and optionally `data.retryAfterSec` for `rate_limited`. "Empty" (a successful result with no nodes) and "failed" (an error) are always different responses.

| `code` | Meaning |
| --- | --- |
| `unauthenticated` | Not signed in or the session expired; the host offers sign-in. |
| `permission_denied` | Undeclared permission or path outside granted folders. Also raised by the host. |
| `not_found` | Unknown node or track id. |
| `unavailable` | Server unreachable or failing; browsing shows an error state, not an empty library. Also raised by the host for a `library.scan` started while another scan of that source is running (see [Index](#index)). |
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

### Audio from Mint

Mint serves a song's audio to apps at `GET /api/v1/tracks/{id}/audio`, which accepts the bearer token with `library.read` and honours `Range`. Older Mint servers lack it; their only audio route, `GET /api/player/audio/{trackId}`, takes the web session cookie, and using a cookie would put credentials in plugin code, so it is not supported.

The Mint source's manifest declares `resolve`, and the plugin narrows it at runtime:

- It finds out whether the server has the endpoint by asking, through `http.fetch` with `auth: "host-bearer"`, for the first byte (`Range: bytes=0-0`) of one song from the library. `2xx` means yes; `401`, `403` or `404` mean the endpoint is missing (the library itself just answered); any other status is `unavailable`, not a "no". The answer is kept until the settings or the sign-in change.
- In `initialize`, when the answer is "missing", it leaves `resolve` out of its capabilities and reports `degraded` with a message telling the user to update Mint. The source is then browse-only (see Capabilities).
- When the answer cannot be known at `initialize` (signed out, empty library, server unreachable), it keeps `resolve`. If the server later turns out to lack the endpoint, `track.resolve` answers `unsupported` with that message and the plugin reports `degraded`. Capabilities cannot grow after `initialize`, so `resolve` comes back only when the plugin is restarted against a server that has the endpoint.
- Otherwise `track.resolve` answers `{ "kind": "url", "url": "<server>/api/v1/tracks/{id}/audio", "auth": "host-bearer" }`; the host attaches the bearer token and the plugin never handles it. An id that is not a Mint track id is `not_found`.

## Lifecycle

`installed → enabled → starting → ready ⇄ degraded → failed → disabled`

- `starting`: process spawned, `initialize` pending. `ready`/`degraded` follow the plugin's `status` notifications (or `ready` once `initialize` succeeds). `degraded` still serves requests.
- `failed`: the process exited, hung past its timeout, wrote a protocol violation, or reported `failed`. The host restarts it with backoff and stops after repeated failures, leaving it `failed` with the last `status` message in Settings → Plugins. Other plugins and the audio are unaffected.
- `disabled`: by the user; no process runs. Data-only plugins go `installed → enabled → ready` without a process.
- Runtime: `["node", …]` entries run on the Node.js the host provides, not whatever is on the user's `PATH`. Release builds bundle a Node.js runtime (22 or newer); development builds look for `node` on `PATH`. The host checks the version once (`node --version`); a missing or older runtime leaves the plugin `failed` with a message naming the path looked at or the version found, and is not restarted. Plugins therefore target Node.js 22 and ship built JavaScript (no TypeScript at run time).
- Saved state: the host keeps each plugin's enabled flag, the settings the user changed (not defaults) and its granted folders in one versioned file in the app's data folder, written atomically. It never holds secrets; those stay in the OS keychain. On start the host restores enabled plugins, and turns on the built-in Local files source the first time it is found (no saved choice yet: it needs no account, only a folder); after that the user's choice stands; a saved setting the manifest no longer declares is dropped, one of the wrong type falls back to its default, and a saved folder that is no longer available is reported but kept until the user revokes it. An unreadable file is set aside (renamed, not deleted) and reported, and a file written by a newer host is left alone and refused.
- Every failure reaches the user with the plugin's name and a reason.
- Updates keep settings and permissions unless the new manifest requests more, in which case the user is asked again and the plugin stays disabled until they agree.

## Host integration

Tools that run without the plugin runtime, such as the `mint` command line and its MCP server, read the folders the user granted to a plugin with `mint_studio_plugin_host::state::granted_roots(app_data, plugin_id)`. It reads the saved state file (`state::STATE_FILE_NAME`, `plugins.json`, in the app's data folder) and returns the plugin's granted `user-selected` roots as absolute paths. It starts no plugin and writes nothing:

- a missing state file or a plugin with no record has no roots;
- roots are returned as saved, so one on a drive that is not connected is still listed and the caller reports it when it cannot be read;
- an unreadable file (`StateError::Unreadable`) or one from a newer host (`StateError::Newer`) is an error and is left as it is; only the app sets an unreadable file aside.

Callers apply the same rule as the host: read only inside those roots, resolving links without leaving a root.

## Versioning

`apiVersion` bumps only on breaking changes; additive changes (new optional fields, new capabilities, a new `auth.kind`, new extension points) keep `"1"`. Manifests and exchanges are validated strictly against the schemas of the declared `apiVersion`; an additive change extends those schemas, and a host at an older minor revision rejects what it does not know rather than guessing. The SDK (`packages/plugin-sdk`) provides types and a test harness. Plugin `version` follows semver independently.

### Revisions

Additive changes within `apiVersion: "1"` are numbered by `apiRevision` (integer; absent means 0, the original contract; current is **1**). Negotiation:

- The host sends `apiRevision` (its own) in `initialize`. A host that omits it is at revision 0.
- The plugin answers `apiRevision` = the lower of its own and the host's, and includes the field only if the host sent one. Absent means 0.
- Both sides then use only what the agreed revision defines: at 0 the plugin sends no revision-1 Track fields, no id lists in `library.changed`, and no `index` or `locate` capability; the host never calls `track.artwork`, `library.scan` or `track.locate`. A message using a feature above the agreed revision is a protocol violation.
- Permissions are unchanged by revision 1: `library.scan`, `track.artwork` and `track.locate` read only what `folders` already grants, and `plugin-data` holds any scan state.
- Manifests are not negotiated: a manifest that lists `index` or `locate`, or a panel with `workspaces`, is refused by a revision-0 host as unknown (the manifest error the user sees names it). Built-in plugins ship with their host.
