# Plugin host (`plugin-host`)

> Plugin runtime, manifests, permissions, lifecycle and the SourcePlugin contract.

## Boundaries

- Owns the plugin runtime, manifest and SourcePlugin schemas, permission enforcement, lifecycle supervision, host-brokered auth (OIDC with PKCE, token, folder), and the plugin SDK and test harness.
- Does not implement any particular source; that is `sources`.

## Invariants

- Plugins run out of process; a crash, hang or protocol error disables or restarts that plugin only.
- Plugins never see refresh tokens or passwords; secrets live in the OS keychain.
- Undeclared permissions fail. Every failure reaches the user with the plugin's name and a reason.
- `apiVersion` changes only on breaking changes.

## Entry points and gotchas

- Contract: `docs/plugin-api.md`, then `schemas/plugin-*.json`. Contract owner finishes and is reviewed before `sources` or `ui` depend on it.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** Plugin runtime, manifests, permissions, lifecycle and the SourcePlugin contract
- **Depends on (their contracts land first):** none
- **Depended on by:** [`sources`](sources.md), [`library`](library.md), [`ui`](ui.md)
- **Read before editing:** [docs/plugin-api.md](../../docs/plugin-api.md), [docs/architecture.md](../../docs/architecture.md)
- **Contracts owned:** Plugin manifest and SourcePlugin API ([docs/plugin-api.md](../../docs/plugin-api.md))

### Owned files (142)

- `crates/plugin-host/` `Cargo.toml`
- `crates/plugin-host/src/` `audio.rs`, `auth.rs`, `fetch.rs`, `host_api.rs`, `keychain.rs`, `lib.rs`, `manifest.rs`, `permissions.rs`, `registry.rs`, `rpc.rs`, `runtime.rs`, `settings.rs`, `source.rs`, `state.rs`, `supervisor.rs`, `transport.rs`
- `crates/plugin-host/tests/fixtures/` `mock-mint.mjs`
- `crates/plugin-host/tests/fixtures/test-plugin/` `plugin.mjs`
- `crates/plugin-host/tests/host/` `audio.rs`, `common.rs`, `fetching.rs`, `indexing.rs`, `main.rs`, `manifests.rs`, `oidc.rs`, `persistence.rs`, `revision.rs`, `runtime.rs`, `supervision.rs`
- `docs/` `plugin-api.md`
- `packages/plugin-sdk/` `.gitignore`, `README.md`, `package-lock.json`, `package.json`, `tsconfig.build.json`, `tsconfig.json`, `tsconfig.test.json`
- `packages/plugin-sdk/src/` `errors.ts`, `helpers.ts`, `index.ts`, `server.ts`, `testing.ts`, `types.ts`
- `packages/plugin-sdk/test/` `contract.test.ts`, `revision.test.ts`, `stdio-plugin.ts`, `stdio.test.ts`
- `schemas/` `plugin-manifest.schema.json`, `source-plugin-rpc.schema.json`
- `schemas/fixtures/plugin-manifest/invalid/` `bad-id.json`, `bad-version.json`, `http-entry-plain.json`, `locate-without-folder-auth.json`, `missing-api-version.json`, `network-wildcard.json`, `network-without-entry.json`, `panel-empty-workspaces.json`, `panel-unknown-workspace.json`, `path-traversal.json`, `section-not-listed.json`, `source-missing-entry.json`, `source-missing-section.json`, `unknown-auth-kind.json`, `unknown-capability.json`, `unknown-extension-point.json`, `unknown-permission.json`, `wrong-api-version.json`
- `schemas/fixtures/plugin-manifest/valid/` `analyzer-panel-export.json`, `http-entry-loopback.json`, `local-files-index.json`, `local-files-locate.json`, `local-files-source.json`, `mapping-theme.json`, `mint-source.json`, `panel-workspaces.json`
- `schemas/fixtures/source-plugin-rpc/invalid/` `artwork-plain-http.json`, `auth-token-removed.json`, `folders-changed-missing-list.json`, `http-fetch-authorization-header.json`, `http-fetch-plain-http.json`, `http-fetch-unbounded.json`, `initialize-missing-folders.json`, `initialize-negative-revision.json`, `initialize-relative-folder.json`, `library-changed-ids-not-unique.json`, `library-scan-missing-limit.json`, `library-scan-missing-token.json`, `library-scan-next-and-watermark.json`, `library-scan-no-next-or-watermark.json`, `list-missing-limit.json`, `no-result-or-error.json`, `resolve-authorization-header.json`, `resolve-expiry-wrong-type.json`, `resolve-unknown-kind.json`, `resolve-url-scheme.json`, `result-and-error.json`, `search-empty-query.json`, `status-failed-no-message.json`, `track-artwork-and-embedded.json`, `track-artwork-bad-mime.json`, `track-artwork-not-base64.json`, `track-bad-format.json`, `track-bad-year.json`, `track-locate-relative-path.json`, `track-locate-result-track.json`, `track-missing-artist.json`, `track-node-without-track.json`, `unknown-error-code.json`, `unknown-method.json`
- `schemas/fixtures/source-plugin-rpc/valid/` `auth-changed.json`, `auth-state.json`, `folders-changed.json`, `http-fetch-denied.json`, `http-fetch.json`, `initialize-no-folders.json`, `initialize-revision.json`, `initialize.json`, `library-changed-ids.json`, `library-list-empty.json`, `library-list-unavailable.json`, `library-list.json`, `library-scan-last-page.json`, `library-scan-page.json`, `library-scan-reset.json`, `library-scan-since.json`, `resolve-file.json`, `resolve-unsupported.json`, `resolve-url-host-bearer.json`, `search-rate-limited.json`, `status-failed.json`, `track-artwork-none.json`, `track-artwork.json`, `track-full-metadata.json`, `track-get.json`, `track-local-artwork.json`, `track-locate-not-found.json`, `track-locate-outside-roots.json`, `track-locate-windows.json`, `track-locate.json`, `track-minimal.json`, `track-unknown-artist.json`

### Validate

```bash
cargo test -p mint-studio-plugin-host
npm --prefix packages/plugin-sdk test
```

<!-- agents:generated:end -->
