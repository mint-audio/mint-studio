# App shell and UI (`ui`)

> Tauri shell, React UI, docking workspace, settings and themes (Mint's look).

## Boundaries

- Owns the Tauri app (`apps/studio`: Rust shell wiring the crates, React/TypeScript webview), docking workspace, panels, settings, profiles, layouts, keymaps, theme tokens (`DESIGN.md`) and the plugin UI surfaces.
- Reuses Mint's tokens, dark theme, spacing and type; follows Mint's studio UX (`deck`, `rack`, `stage`, `arrangement`, one-clock model).

## Invariants

- The UI never owns time or audio state; it renders engine events and sends commands.
- Every control is reachable by mouse, keyboard and controller mapping; focus is visible.
- Plugin panels are sandboxed and use only the documented host API.
- Pending, empty, unavailable and failed states are distinct.

## Entry points and gotchas

- Theme tokens and design: `DESIGN.md`, then `schemas/theme-tokens.schema.json`.
- The user tests builds on Windows and WSL; hand over a build for UI checks.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** Tauri shell, React UI, docking workspace, settings and themes (Mint's look)
- **Depends on (their contracts land first):** [`engine`](engine.md), [`plugin-host`](plugin-host.md), [`hardware`](hardware.md), [`stems`](stems.md), [`automix`](automix.md), [`sources`](sources.md)
- **Depended on by:** [`release`](release.md)
- **Read before editing:** [DESIGN.md](../../DESIGN.md), [docs/architecture.md](../../docs/architecture.md)
- **Contracts owned:** Theme tokens and UI design contract ([DESIGN.md](../../DESIGN.md))

### Owned files (137)

- `./` `DESIGN.md`
- `apps/studio/` `.gitignore`, `.npmrc`, `index.html`, `package-lock.json`, `package.json`, `tsconfig.json`, `vite.config.ts`
- `apps/studio/src/` `App.tsx`, `main.tsx`, `services.tsx`, `styles.css`, `test-setup.ts`
- `apps/studio/src-tauri/` `Cargo.lock`, `Cargo.toml`, `build.rs`, `icon.svg`, `tauri.conf.json`
- `apps/studio/src-tauri/capabilities/` `default.json`
- `apps/studio/src-tauri/icons/` `128x128.png`, `128x128@2x.png`, `32x32.png`, `64x64.png`, `Square107x107Logo.png`, `Square142x142Logo.png`, `Square150x150Logo.png`, `Square284x284Logo.png`, `Square30x30Logo.png`, `Square310x310Logo.png`, `Square44x44Logo.png`, `Square71x71Logo.png`, `Square89x89Logo.png`, `StoreLogo.png`, `icon.icns`, `icon.ico`, `icon.png`
- `apps/studio/src-tauri/src/` `analysis.rs`, `automix.rs`, `documents.rs`, `engine_host.rs`, `hardware.rs`, `lib.rs`, `main.rs`, `plugins.rs`, `prep.rs`, `smoke.rs`, `waveform.rs`
- `apps/studio/src-tauri/tests/` `documents.rs`, `engine_host.rs`
- `apps/studio/src/bridge/` `contracts.test.ts`, `engine.ts`, `host.ts`, `index.ts`, `mockEngine.ts`, `mockHost.ts`, `mockWaveform.ts`, `tauriEngine.test.ts`, `tauriEngine.ts`, `tauriHost.ts`, `waveform.test.ts`, `waveform.ts`
- `apps/studio/src/components/` `Icon.tsx`, `LevelMeter.tsx`, `Meter.tsx`, `Overview.tsx`, `PanelBody.tsx`, `StemControls.tsx`, `VirtualList.tsx`, `format.test.ts`, `format.ts`, `palette.ts`, `useFrame.ts`, `waveDraw.ts`
- `apps/studio/src/panels/` `ArrangementPanel.tsx`, `BrowserPanel.tsx`, `DeckPanel.tsx`, `EngineGate.tsx`, `MixerPanel.tsx`, `PluginsPanel.tsx`, `SettingsPanel.tsx`, `SettingsSections.tsx`, `StemRackPanel.tsx`, `ThemePanel.tsx`, `WaveformsPanel.tsx`, `panels.test.tsx`, `usePlugins.ts`
- `apps/studio/src/state/` `store.ts`, `studio.test.ts`, `studio.ts`
- `apps/studio/src/storage/` `documentStore.ts`
- `apps/studio/src/theme/` `themeController.test.ts`, `themeController.ts`
- `apps/studio/src/workspace/` `HelpSheet.tsx`, `TopBar.tsx`, `Workspace.test.tsx`, `Workspace.tsx`, `WorkspaceContext.tsx`, `layout.ts`, `profiles.test.ts`, `profiles.ts`, `shortcuts.test.ts`, `shortcuts.ts`
- `packages/theme/` `package.json`
- `packages/theme/src/` `builtin.ts`, `color.ts`, `contrast.ts`, `css.ts`, `index.ts`, `load.ts`, `resolve.ts`, `theme.test.ts`, `tokens.ts`
- `packages/ui/` `package.json`
- `packages/ui/src/` `Knob.tsx`, `Slider.tsx`, `StateBlock.tsx`, `index.ts`, `studio.css`
- `schemas/` `theme-tokens.schema.json`
- `schemas/fixtures/theme-tokens/invalid/` `bad-stem-color.json`, `blank-name.json`, `color-name-not-hex.json`, `icon-weight-string.json`, `missing-color-token.json`, `missing-colors.json`, `missing-name.json`, `roundness-negative.json`, `short-hex.json`, `spacing-out-of-range.json`, `text-size-out-of-range.json`, `unknown-color-token.json`, `unknown-font.json`, `unknown-property.json`
- `schemas/fixtures/theme-tokens/valid/` `hifi-light.json`, `minimal.json`, `mint.json`, `terminal.json`

### Validate

```bash
npm --prefix apps/studio run typecheck
npm --prefix apps/studio test
cargo test --manifest-path apps/studio/src-tauri/Cargo.toml
```

<!-- agents:generated:end -->
