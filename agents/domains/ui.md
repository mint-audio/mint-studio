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
- **Depends on (their contracts land first):** [`engine`](engine.md), [`plugin-host`](plugin-host.md), [`hardware`](hardware.md), [`stems`](stems.md), [`automix`](automix.md), [`sources`](sources.md), [`library`](library.md), [`analysis`](analysis.md), [`control`](control.md)
- **Depended on by:** [`release`](release.md)
- **Read before editing:** [DESIGN.md](../../DESIGN.md), [docs/architecture.md](../../docs/architecture.md)
- **Contracts owned:** Theme tokens and UI design contract ([DESIGN.md](../../DESIGN.md))

### Owned files (374)

- `./` `DESIGN.md`
- `apps/studio/` `.gitignore`, `.npmrc`, `index.html`, `package-lock.json`, `package.json`, `tsconfig.json`, `vite.config.ts`
- `apps/studio/src/` `App.tsx`, `README.md`, `main.tsx`, `services.factory.ts`, `services.tsx`, `styles.css`, `test-setup.ts`, `testServices.ts`
- `apps/studio/src-tauri/` `Cargo.lock`, `Cargo.toml`, `build.rs`, `icon.svg`, `tauri.conf.json`
- `apps/studio/src-tauri/capabilities/` `default.json`
- `apps/studio/src-tauri/icons/` `128x128.png`, `128x128@2x.png`, `32x32.png`, `64x64.png`, `Square107x107Logo.png`, `Square142x142Logo.png`, `Square150x150Logo.png`, `Square284x284Logo.png`, `Square30x30Logo.png`, `Square310x310Logo.png`, `Square44x44Logo.png`, `Square71x71Logo.png`, `Square89x89Logo.png`, `StoreLogo.png`, `icon.icns`, `icon.ico`, `icon.png`
- `apps/studio/src-tauri/src/` `analysis_service.rs`, `automix.rs`, `documents.rs`, `engine_host.rs`, `hardware.rs`, `lib.rs`, `library_commands.rs`, `library_service.rs`, `main.rs`, `picks.rs`, `plugins.rs`, `prep.rs`, `smoke.rs`, `tracks.rs`
- `apps/studio/src-tauri/src/library_service/` `tests.rs`
- `apps/studio/src-tauri/tests/` `documents.rs`, `engine_host.rs`
- `apps/studio/src-tauri/tests/fixtures/fake-source/` `manifest.json`, `plugin.mjs`
- `apps/studio/src/bridge/` `TAURI_COMMANDS.md`, `analysis.ts`, `contracts.test.ts`, `control.ts`, `engine.ts`, `host.ts`, `index.ts`, `library.ts`, `mockEngine.test.ts`, `mockEngine.ts`, `mockEngineClock.ts`, `mockEngineFx.ts`, `mockEngineGrid.ts`, `mockEnginePads.ts`, `mockHost.ts`, `mockWaveform.ts`, `setup.ts`, `suggest.ts`, `system.ts`, `tauriEngine.test.ts`, `tauriEngine.ts`, `tauriHost.ts`, `uid.ts`, `waveform.test.ts`, `waveform.ts`, `waveformV2.test.ts`, `waveformV2.ts`
- `apps/studio/src/bridge/mock/` `analysis.ts`, `automix.test.ts`, `automix.ts`, `catalog.ts`, `control.ts`, `demo.test.ts`, `demoLibrary.ts`, `ids.ts`, `library.ts`, `query.test.ts`, `query.ts`, `setup.ts`, `suggest.test.ts`, `suggest.ts`, `system.ts`
- `apps/studio/src/bridge/tauri/` `analysis.ts`, `control.ts`, `ipc.ts`, `library.ts`, `setup.ts`, `suggest.ts`, `system.ts`
- `apps/studio/src/commands/` `commands.test.ts`, `executor.ts`, `keymap.ts`, `registry.ts`, `types.ts`
- `apps/studio/src/commands/handlers/` `app.ts`, `engine.ts`, `library.ts`
- `apps/studio/src/components/` `EngineGate.tsx`, `Icon.tsx`, `LevelMeter.css`, `LevelMeter.tsx`, `Meter.css`, `Meter.tsx`, `Overview.css`, `Overview.tsx`, `PanelBody.tsx`, `StemControls.tsx`, `VirtualList.css`, `VirtualList.tsx`, `format.test.ts`, `format.ts`, `libraryDrag.ts`, `palette.ts`, `trackDrag.ts`, `useFrame.ts`, `usePlugins.ts`, `waveDraw.ts`, `waveOverlay.ts`, `waveTiles.test.ts`, `waveTiles.ts`
- `apps/studio/src/frame/` `scheduler.test.ts`, `scheduler.ts`, `tileCache.test.ts`, `tileCache.ts`
- `apps/studio/src/panels/` `panels.test.tsx`, `registry.test.ts`, `registry.ts`, `types.ts`
- `apps/studio/src/panels/deck/` `DeckButton.tsx`, `DeckHeader.tsx`, `DeckLoops.tsx`, `DeckOverview.tsx`, `DeckPads.tsx`, `DeckPanel.test.tsx`, `DeckPanel.tsx`, `DeckStudioTools.tsx`, `DeckTempo.tsx`, `DeckTransport.tsx`, `deck.css`, `deckModel.test.ts`, `deckModel.ts`, `deckView.ts`, `index.tsx`, `useDeckData.ts`
- `apps/studio/src/panels/editor/` `EditorPanel.test.tsx`, `EditorPanel.tsx`, `RegionStrip.tsx`, `SourceView.tsx`, `Versions.tsx`, `draw.ts`, `editor.css`, `index.ts`, `model.test.ts`, `model.ts`, `selection.ts`, `session.ts`, `useCanvas.ts`, `useEditorData.ts`
- `apps/studio/src/panels/effects/` `EffectsPanel.test.tsx`, `EffectsPanel.tsx`, `FxSlot.tsx`, `ParamControl.tsx`, `UnitPicker.tsx`, `boothFocus.ts`, `effects.css`, `fxFormat.test.ts`, `fxFormat.ts`, `index.ts`, `useFxSlot.ts`
- `apps/studio/src/panels/export/` `ClubExport.tsx`, `ExportPanel.test.tsx`, `ExportPanel.tsx`, `JobStatus.tsx`, `Recordings.tsx`, `RekordboxExchange.tsx`, `Reports.tsx`, `ScopePicker.tsx`, `export.css`, `exportForm.ts`, `index.ts`, `jobs.ts`, `labels.ts`, `recordings.ts`
- `apps/studio/src/panels/history/` `HistoryPanel.test.tsx`, `HistoryPanel.tsx`, `history.css`, `historyText.ts`, `index.ts`
- `apps/studio/src/panels/library/` `ClipList.tsx`, `ColumnChooser.tsx`, `LibraryPanel.test.tsx`, `LibraryPanel.tsx`, `Menu.tsx`, `Popover.tsx`, `RuleEditor.tsx`, `SourceTree.tsx`, `SuggestionsRail.tsx`, `TagBar.tsx`, `TagPicker.tsx`, `TrackTable.tsx`, `cells.tsx`, `columns.ts`, `icons.tsx`, `index.ts`, `jobs.ts`, `keys.ts`, `library.css`, `model.ts`, `query.test.ts`, `query.ts`, `search.test.ts`, `search.ts`, `useLibraryActions.ts`, `useLibraryData.ts`, `usePagedTracks.ts`
- `apps/studio/src/panels/mixer/` `DeskPages.tsx`, `MixerMeter.tsx`, `MixerPanel.test.tsx`, `MixerPanel.tsx`, `Strip.tsx`, `index.ts`, `mixer.css`, `mixerModel.ts`
- `apps/studio/src/panels/padgrid/` `CaptureStrip.tsx`, `ClipDrawer.tsx`, `Pad.tsx`, `PadGrid.tsx`, `PadGridPanel.test.tsx`, `PadGridPanel.tsx`, `PadIcon.tsx`, `PadSettings.tsx`, `Popover.tsx`, `PresetMenu.tsx`, `clipDrag.ts`, `index.ts`, `padActions.ts`, `padModel.test.ts`, `padModel.ts`, `padView.ts`, `padgrid.css`
- `apps/studio/src/panels/plugins/` `PluginsPanel.tsx`, `index.ts`, `plugins.css`
- `apps/studio/src/panels/set/` `Inspector.tsx`, `SetChip.tsx`, `SetPanel.test.tsx`, `SetPanel.tsx`, `Timeline.tsx`, `facts.ts`, `index.ts`, `live.ts`, `model.test.ts`, `model.ts`, `set.css`, `setStore.ts`
- `apps/studio/src/panels/settings/` `SettingsPanel.tsx`, `SettingsSections.tsx`, `controlCatalog.ts`, `index.ts`, `keys.ts`, `preferences.ts`, `settings.css`
- `apps/studio/src/panels/stems/` `StemRackPanel.tsx`, `index.ts`, `stems.css`
- `apps/studio/src/panels/theme/` `ThemePanel.tsx`, `index.ts`, `theme.css`
- `apps/studio/src/panels/waveforms/` `Lane.tsx`, `LaneMenu.tsx`, `WaveformsPanel.test.tsx`, `WaveformsPanel.tsx`, `index.ts`, `laneData.ts`, `laneModel.test.ts`, `laneModel.ts`, `waveforms.css`
- `apps/studio/src/shell/` `ClockDisplay.tsx`, `CommandPalette.test.tsx`, `CommandPalette.tsx`, `EngineHealth.tsx`, `HintBar.test.tsx`, `HintBar.tsx`, `HoldButton.test.tsx`, `appWindow.ts`, `audible.ts`, `clockText.ts`, `hints.tsx`, `palette.css`, `paletteModel.test.ts`, `paletteModel.ts`, `useJobs.ts`
- `apps/studio/src/state/` `clock.ts`, `decks.ts`, `fx.ts`, `history.ts`, `pads.ts`, `store.ts`, `studio.test.ts`, `studio.ts`, `studio12.test.ts`, `view.ts`
- `apps/studio/src/storage/` `documentStore.ts`
- `apps/studio/src/theme/` `themeController.test.ts`, `themeController.ts`
- `apps/studio/src/workspace/` `HelpSheet.tsx`, `TopBar.tsx`, `Workspace.test.tsx`, `Workspace.tsx`, `WorkspaceContext.tsx`, `layout.ts`, `profiles.test.ts`, `profiles.ts`, `useProfile.ts`, `workspace.css`
- `packages/theme/` `package.json`
- `packages/theme/src/` `builtin.ts`, `color.ts`, `contrast.ts`, `css.ts`, `index.ts`, `load.ts`, `resolve.ts`, `theme.test.ts`, `tokens.ts`
- `packages/ui/` `package.json`
- `packages/ui/src/` `HoldButton.tsx`, `Knob.tsx`, `Menu.tsx`, `Popover.tsx`, `Slider.tsx`, `StateBlock.tsx`, `hold.css`, `index.ts`, `layer.ts`, `popover.css`, `studio.css`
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
