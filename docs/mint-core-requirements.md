# What Mint Studio needs from the Mint core team

Mint is not modified by this project. Mint Studio's Mint source plugin (`plugins/mint`) is built and tested against Mint's *current* `/api/v1` and OIDC surface, read from `services/mcp-rs/src/v1.rs`, `docs/sign-in-with-mint.md` and `docs/developer-api.md`. It has been tested against a mock only, never a live server. With the endpoint below, Studio can also play Mint audio.

## 1. Required: bearer-token audio endpoint

Studio resolves a track to audio with `GET <server>/<audio-url>`, sending `Authorization: Bearer <OAuth access token>` (scope `library.read`). Today no `/api/v1` route returns audio. `/api/player/audio/{id}` accepts only the web session cookie, and only when `MINT_API_BROWSER_AUDIO=1`.

Please provide **one** of:

- **A (preferred):** `GET /api/v1/tracks/{id}/audio`.
- **B:** accept the same bearer token on the existing `GET /api/player/audio/{id}`.

Requirements for either:

| Requirement | Why |
| --- | --- |
| Accept OAuth access tokens issued by `/oauth/token` to a public PKCE client with scope `library.read` (and `mnt_` personal tokens if that is Mint's convention) | Studio signs in with Sign in with Mint |
| Always enabled, not behind `MINT_API_BROWSER_AUDIO` | Studio is a normal client |
| `Range` requests: `206 Partial Content`, `Accept-Ranges: bytes`, `416` for bad ranges, correct `Content-Length` / `Content-Range` | Studio decodes while downloading and seeks |
| Original-quality, seekable bytes (the file as stored, or lossless) with a correct `Content-Type` | Beat grid, stem splitting and key analysis need clean audio, not a low bitrate stream |
| Same visibility rules as the library API: 404 for tracks the user cannot read, 401/403 for bad tokens | No leaks |
| Stable URL for a track id, no per-request signing required (a short-lived signed URL returned by a JSON call is acceptable if it also supports `Range`) | Studio caches and re-reads |

When this ships, the plugin adds the `resolve` capability and returns `{kind: "url", url, auth: "host-bearer"}`. It is a small change and needs no contract change in Studio.

## 2. Recommended

1. **Confirm the `/api/v1` response shapes** below, or publish an OpenAPI document. Studio's field names come from source reading:
   - `GET /me` -> `id`, `name`
   - `GET /me/likes?page=N`, `GET /search?query=&page=N` -> `tracks[]`, `nextPage`
   - `GET /me/playlists` -> `collections[].{id,title,folderId}`, `folders[].{id,title}`
   - `GET /playlists/{id}?page=N` -> `entries[].track`, `hasMore`
   - `GET /tracks?ids=` -> `items[].{id,title,artist,album,thumb,duration}` (only mounted with `MINT_API_BROWSER_AUDIO=1` today; please mount it always)
   - Track: `id`, `title`, `artist`, `album`, `durationSec`, `artworkUrl`, `explicit`
   - Errors: `{"error":{"status","code","message"}}`, with `Retry-After` on 429
2. **Artwork with a bearer token:** `GET /api/artwork/{id}` must accept the same bearer token (Studio's host fetches artwork for the UI).
3. **Optional analysis fields:** expose `bpm`, `key` and beat positions on tracks if Mint already stores them. Studio analyses locally when absent, so this is only an optimisation.
4. **Device-code flow** (RFC 8628) on the OAuth server, for machines without a browser. Today Studio uses a loopback redirect with PKCE and dynamic registration (`/oauth/register`), which works for desktops.
5. **CORS is not needed.** Studio's plugin host is not a browser.

## 3. Already fine (no change needed)

- Public clients with loopback redirects (port ignored when matching) and dynamic registration.
- Scopes `openid profile library.read`; 1 h access tokens; 90-day single-use refresh tokens with reuse revocation.

## 4. Licensing

Studio reuses Mint's `mix-rs` and ordering/arrangement code (ADR 0005). Before any public release, the Mint owners must confirm in that ADR the license under which the ported files can be redistributed. The Mint repository has no root `LICENSE` file.

## Evidence

- Source reading and the mock-server tests are in `spikes/oidc/REPORT.md` and `plugins/mint/README.md`.
- Nothing has been run against a live Mint server.
