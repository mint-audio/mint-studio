# Spike: Sign in with Mint from a desktop app (OIDC + PKCE, loopback)

`node spikes/oidc/client.mjs` runs end to end against **`mock-mint.mjs` (MOCK)**. Node 22, no dependencies. Tokens stay in memory and are never printed. `MINT_URL=https://… node client.mjs` points the same client at a real server (prints the authorize URL instead of automating the browser).

## Real vs mock

| Item | Status |
| --- | --- |
| Running a real Mint | **Not done.** Mint is ~15 Rust services (api, mcp, media, worker, …) plus Postgres/Redis, bootstrapped by its private-repo launcher. Building and wiring it did not fit the 30–40 min budget, and its consent page is an SPA needing a browser. |
| Mint's OAuth rules, endpoints, lifetimes, scopes | **Read from source** (`services/mcp-rs/src/oauth.rs`, `docs/sign-in-with-mint.md`, `v1.rs`, `api-rs/src/lib.rs`). The mock copies them. Not exercised against a live server. |
| Client flow (discovery, PKCE S256, loopback listener, state/iss check, code exchange, replay rejection, rotating refresh, bearer reads, revoke) | **Proven against the mock only.** |
| `/api/v1` JSON response shapes | **Assumed.** Paths come from `v1.rs`. Bodies are "documents returned unchanged" from `/api/music/*` and not verified. |
| Audio via bearer | **Mock only. Real Mint does not support it** (see Gaps). |

## What Mint does (from source)

- **Public client + loopback: yes.** `token_endpoint_auth_methods_supported` includes `none`. Clients without a secret must use PKCE S256, the only method supported. Redirect URIs may be `https`, `http` on `127.0.0.1`, `[::1]` or `localhost`, or a reverse-domain scheme (`com.example.app:/done`). **Loopback matching ignores the port**: register `http://127.0.0.1/callback`, then use any port at run time. The path must match exactly.
- **Registration:** dynamic (`POST /oauth/register`, RFC 7591, `token_endpoint_auth_method: "none"`, up to 10 redirect URIs, 60 registrations/hour server-wide) or manually (Settings → Apps & API → New app, with "It runs on a server" off). Dynamically registered apps show as "unchecked" on the consent page. Unused ones are deleted after a day. Up to 20 manual apps per member.
- **Scopes:** `openid profile library.read` (add `offline_access` for compatibility, but every app gets a refresh token anyway). `library.write` implies read. No admin rights, ever. `prompt=none` is refused, so the user sees consent every first sign-in.
- **Lifetimes:** access token (`mnto_…`) 1 hour; refresh token (`mntr_…`) 90 days, **single use and rotating**. Reuse of a spent one after 30 s revokes the whole connection, so persist the new refresh token atomically before using it. Code lives 5 minutes and is single use. Response carries `iss` (RFC 9207), so check it.
- **Revoke:** `/oauth/revoke`; the user can also disconnect under Connected apps.
- **Device code: not supported.** Grants are only `authorization_code` and `refresh_token`.
- **Rate limit:** 180 requests/min per member. Matters when a library scan hits the API.
- **`/api/v1` for sources:** `GET /me/playlists`, `GET /playlists/{id}` (entries have `entryId`), `GET /tracks?ids=` (≤100), `/tracks/{id}` (codec, duration, size, MusicBrainz ids), `GET /search?query=&page=`, `GET /me/likes?page=`. Errors are `{"error":{status,code,message}}`.

## Gaps Studio needs (blockers first)

1. **Audio is not reachable with a bearer token (blocker).** `/api/v1` has no stream or download endpoint. The real audio route is `GET /api/player/audio/{trackId}[?format=mp3|opus|…]`. It authenticates **only the web session cookie** (`browser_session`), and is only mounted when the server sets `MINT_API_BROWSER_AUDIO=1`. It does support `Range` (206/416) and `HEAD`. The Mint server may not be modified by us, so this is an upstream request: *accept `Authorization: Bearer mnto_…` with `library.read` on `/api/player/audio/{id}` (or add `GET /api/v1/tracks/{id}/audio`), always enabled, and expose the URL/format in track info.* Until then Studio can only fetch audio by scraping a session cookie, which violates "credentials never touch plugin code". Mitigation for the spike phase: the host plays or fetches audio and attaches the header itself.
2. No device-code flow. A browserless machine can't sign in. Fall back to a personal `mnt_` token (`auth.kind: token`), read-only ones exist.
3. Dynamic registration is limited to 60 per hour for the whole server and creates "unchecked" apps. Studio should register once per server and store the `client_id` in the host. Alternatively ask admins for a pre-made app named "Mint Studio" with `http://127.0.0.1/callback`.
4. `localhost` and `127.0.0.1` are distinct hosts for matching. Use `127.0.0.1` and bind that interface only.
5. A server on plain `http://` (LAN) is allowed by discovery, but the issuer is `PUBLIC_URL`. Studio must use the discovery endpoints, not guess paths, and warn on non-https non-loopback servers.
6. `email_verified` is always false; match accounts on `sub`.
7. Track and playlist field names unverified; the Mint source plugin needs a live server (or recorded fictional fixtures) before the mapping is trusted.

## Suggested changes to `docs/plugin-api.md` → Auth (text only)

Replace the paragraph after the table with:

> Mint's server is an OAuth 2 / OIDC provider (`/.well-known/openid-configuration`, `/oauth/authorize`, `/oauth/token`, `/oauth/revoke`, `/oauth/register`). Studio signs in as a **public client** (`token_endpoint_auth_method: none`) with **PKCE S256** and a **loopback redirect**: the host listens on `127.0.0.1:<random port>`, registers `http://127.0.0.1/callback` (Mint ignores the port when matching loopback addresses), checks `state` and the `iss` parameter, and exchanges the code. The host registers the client once per server via `/oauth/register` (or the user pastes a client ID created in Settings → Apps & API → New app with "It runs on a server" off) and stores the `client_id` with the server URL. Scope: `openid profile library.read`. Access tokens last 1 hour; refresh tokens last 90 days, rotate on every use, and a reused one revokes the connection, so the host saves the new refresh token before using the new access token and serialises refreshes per server. Plugins only get short-lived access tokens through `auth.token`. Device-code is not offered by Mint; browserless machines use `auth.kind: token` with a read-only personal token.
>
> **Audio:** `/api/v1` has no audio endpoint. Until Mint accepts bearer tokens on `/api/player/audio/{id}`, `resolve` returns a host-attached stream (`{url, headers}` injected by the host, never given to the plugin), and the Mint source is marked blocked on that upstream change.

Also add `audio` row to the SourcePlugin `resolve` docs: Range support is required and was confirmed in Mint source (206/416).
