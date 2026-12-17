# Release and CI (`release`)

> Packaging, signing, updates and CI for Windows, macOS and Linux.

## Boundaries

- Owns packaging (MSI/NSIS, DMG, AppImage/deb), code signing and notarization, the updater, and CI/release workflows.
- Learned from Mint's `apps/desktop` and `docs/ios-builds.md`; Electron is not inherited.

## Invariants

- Nothing is published, signed or released without the user's explicit authorization.
- Signing keys and tokens live in CI secrets, never in the repository.
- CI builds on Windows, macOS and Linux before any release.

## Entry points and gotchas

- `agents:check` and `test:agents` already run in `.github/workflows/agents.yml` (owned by `agent-tooling`).

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** Packaging, signing, updates and CI for Windows, macOS and Linux
- **Depends on (their contracts land first):** [`ui`](ui.md)
- **Depended on by:** none
- **Read before editing:** [docs/architecture.md](../../docs/architecture.md)

### Owned files (20)

- `.github/workflows/` `ci.yml`, `release.yml`
- `docs/` `release.md`
- `packaging/` `tauri.resources.json`, `tauri.updater.json`, `tauri.windows.json`
- `packaging/node/` `fetch-node.mjs`, `fetch-node.test.mjs`, `node-runtime.json`
- `packaging/plugins/` `stage-plugins.mjs`, `stage-plugins.test.mjs`
- `packaging/runtime-packs/` `build-pack.mjs`, `build-pack.test.mjs`, `packs.json`
- `packaging/stage/node/` `LICENSE`, `node`
- `packaging/stage/plugins/local-files/` `README.md`, `manifest.json`
- `packaging/stage/plugins/mint/` `README.md`, `manifest.json`

### Validate

```bash
npm run agents:check
```

<!-- agents:generated:end -->
