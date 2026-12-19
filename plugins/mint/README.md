# Mint source plugin

`org.mint.source.mint` — browse, search and metadata of a Mint library over `/api/v1`, with sign-in brokered by the host (OIDC + PKCE, scopes `openid profile library.read`). The plugin never sees a token: every request is `http.fetch` with `auth: "host-bearer"`.

Capabilities: `browse`, `search`, `metadata`, `resolve`, `likes.read`. `resolve` needs Mint's audio endpoint `GET /api/v1/tracks/{id}/audio`, which older servers lack (below). The plugin detects its absence and degrades to browse-only, as the manifest description says.

## Build and test

```
npm install
npm run build   # bundles src/ to dist/server.mjs (the manifest entry)
npm test        # typecheck + build + tests against a mock Mint through the plugin RPC
```

Tests spawn the built plugin over stdio, validate every message against the RPC schema, and answer `http.fetch` with a simulated host that does the real PKCE flow against `test/mock-mint.ts`. Fixtures in `test/fixtures` are fictional.

## Tree

`likes` (Liked Songs) · `playlists` (collections, `folder:<id>` folders, `playlist:<id>`) · `library` (all songs, via empty search). Track ids are Mint track UUIDs. Cursors are `<mint page>.<offset>`.

## Mint /api/v1 fields used

Errors: `{"error":{"status","code","message"}}`; 401 → `unauthenticated`, 403 → `permission_denied`, 404 → `not_found`, 429 → `rate_limited` (`Retry-After`), anything else, or an unreadable body → `unavailable`. `page` is zero-based and always sent.

| Endpoint | Fields |
|---|---|
| `GET /me` | `id`, `name` |
| `GET /me/likes?page=N` | `tracks[]`, `nextPage` |
| `GET /search?query=&page=N` | `tracks[]`, `nextPage` |
| `GET /me/playlists` | `collections[].id,title,folderId`, `folders[].id,title` |
| `GET /playlists/{id}?page=N` | `entries[].track`, `hasMore` |
| `GET /tracks?ids=` | `items[].id,title,artist,album,thumb,duration` (seconds) |

TrackView: `id`, `title`, `artist`, `album`, `durationSec`, `artworkUrl` (relative `/api/artwork/{id}`, made absolute), `explicit`, and for a host at plugin API revision 1 `year` (omitted when null) and `updatedAt` as `contentChangeToken`. Mint stores "Unknown Artist" (any case) when it has no artist; the plugin sends that as `artist: ""`, as the contract asks. Mint exposes no bpm, key, genre or label; the player items of `GET /tracks?ids=` carry neither year nor update stamp, so a track fetched that way has neither.

`GET /tracks?ids=` is mounted only when the server runs with `MINT_API_BROWSER_AUDIO=1`; without it, `track.get` for a track not seen while browsing is `not_found`. Artwork is the absolute `/api/artwork/{id}` URL; the host fetches it with the account's token, so it is only emitted for https servers (or http on 127.0.0.1).

## Audio (`resolve`)

`track.resolve` returns `{kind: "url", url: "<server>/api/v1/tracks/{id}/audio", auth: "host-bearer"}` (original quality for every `quality`); the host streams it with the bearer token and `Range`. The endpoint is specified in `docs/mint-core-requirements.md`.

Detection: the plugin asks the endpoint for `bytes=0-0` of one song in the member's library (first liked song, else first song). `200`/`206` means supported; `404`, `401` or `403` means the endpoint is missing, since the library itself just answered; any other answer is an error, not a "missing". The result is kept until sign-in, settings or account change.

When missing, `track.resolve` answers `unsupported` with a message saying the library can be browsed but songs cannot be loaded, and the plugin reports `status: degraded` with it. `initialize` drops `resolve` from its capabilities when it can tell (signed in, non-empty library); otherwise it keeps the manifest list, because capabilities cannot change after `initialize`.
