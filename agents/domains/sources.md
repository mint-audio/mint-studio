# Source plugins (`sources`)

> The Mint and Local-files source plugins: sign-in, library browsing, search, metadata and audio resolution.

## Boundaries

- Owns the built-in source plugins: **Mint** (Sign in with Mint via OIDC with PKCE, user-entered server URL, `/api/v1` library reads with `library.read`) and **Local files** (folder picker, metadata and tag reading, resolve to file path).
- Built only on the public SourcePlugin API; no private host hooks.

## Invariants

- Credentials never touch plugin code or disk; the host holds them.
- Browsing a failed server is distinguishable from an empty library.
- No private library content in fixtures; tests use fictional accounts and generated audio.
- The Mint server is never modified.

## Entry points and gotchas

- Mint references: `docs/sign-in-with-mint.md`, `docs/developer-api.md`, `services/mcp-rs/src/v1.rs` (read-only).
- Needs the SourcePlugin contract finished and reviewed first.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** The Mint and Local-files source plugins: sign-in, library browsing, search, metadata and audio resolution
- **Depends on (their contracts land first):** [`plugin-host`](plugin-host.md)
- **Depended on by:** [`ui`](ui.md)
- **Read before editing:** [docs/plugin-api.md](../../docs/plugin-api.md)

### Owned files (51)

- `plugins/local-files/` `.gitignore`, `.npmrc`, `README.md`, `manifest.json`, `package-lock.json`, `package.json`, `tsconfig.json`
- `plugins/local-files/src/` `library.ts`, `paths.ts`, `server.ts`, `store.ts`, `tags.ts`, `watch.ts`
- `plugins/local-files/test/` `bench.ts`, `fixture.ts`, `index.test.ts`, `local-files.test.ts`
- `plugins/mint/` `.npmrc`, `README.md`, `manifest.json`, `package-lock.json`, `package.json`, `tsconfig.json`
- `plugins/mint/src/` `audio.ts`, `client.ts`, `library.ts`, `server.ts`, `wire.ts`
- `plugins/mint/test/` `host-sim.ts`, `mint.test.ts`, `mock-mint.ts`, `wire.test.ts`
- `plugins/mint/test/fixtures/` `items.json`, `likes-0.json`, `likes-1.json`, `me.json`, `playlist-bbbbbbbb-0000-4000-8000-000000000001-0.json`, `playlist-bbbbbbbb-0000-4000-8000-000000000001-1.json`, `playlist-bbbbbbbb-0000-4000-8000-000000000002-0.json`, `playlists.json`, `search-all-0.json`, `search-all-1.json`, `search-tone-0.json`
- `plugins/test-host/` `.npmrc`, `package-lock.json`, `package.json`, `tsconfig.json`
- `plugins/test-host/src/` `index.ts`
- `spikes/oidc/` `REPORT.md`, `client.mjs`, `mock-mint.mjs`

### Validate

```bash
npm --prefix plugins/mint test
npm --prefix plugins/local-files test
```

<!-- agents:generated:end -->
