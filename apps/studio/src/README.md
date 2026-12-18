# Mint Studio UI source

React 19 + TypeScript in a Tauri 2 webview. The UI never owns time: the engine's events are the truth, and the UI interpolates between
them (DESIGN.md). In a plain browser (`npm run dev`) every bridge is a mock, so the whole app runs without Rust.

## Layout

| Folder | What lives there |
| --- | --- |
| `bridge/` | Typed edges to the outside: `engine.ts` (engine protocol 1.2), `host.ts` (plugins, sources, hardware, automix), `library.ts`, `analysis.ts`, `setup.ts`, `suggest.ts`, `control.ts`, `system.ts`. `tauri/` and `tauri*.ts` invoke the app shell (every name in `TAURI_COMMANDS.md`); `mock/` and `mock*.ts` serve the browser and tests. `index.ts` builds the set. |
| `state/` | Stores. `studio.ts` is the facade (`Studio`): engine state from events (`applyEngineEvent`), loading, cue and grid persistence, history. Its parts: `decks.ts`, `clock.ts`, `pads.ts`, `fx.ts`, `history.ts`; `view.ts` holds selection and focus. `store.ts` is the tiny observable store all of them use. |
| `commands/` | The control registry (`schemas/fixtures/control-registry/valid/registry.json`) as code: `registry.ts`, the typed executor (`executor.ts`, handlers per domain in `handlers/`) and the keyboard map (`keymap.ts`). |
| `frame/` | The one frame loop (`scheduler.ts`) and the waveform tile cache (`tileCache.ts`). |
| `panels/<name>/` | One folder per panel, discovered by convention. |
| `workspace/` | The dock, Studio and Booth, profiles and their layouts, the top bar and the help sheet. |
| `components/` | Shared pieces (meters, overview, icons, the frame hook). |

## Add a panel

1. Make `panels/<name>/` with the component, its CSS file and `index.ts(x)`:

   ```ts
   import type { PanelDescriptor } from "../types";
   import { NotesPanel } from "./NotesPanel";
   import "./notes.css";

   export const panel: PanelDescriptor = {
     id: "notes",
     title: "Notes",
     component: NotesPanel,
     workspaces: ["studio"],
     placement: { studio: { region: "side", order: 40 } },
   };
   ```

2. That's all: `panels/registry.ts` finds it with `import.meta.glob`, the dock registers it, the Panels menu lists it, `view.panel.open`
   opens it, and the default layout of each workspace in `placement` includes it. Leave `placement` out to open it only from the menu;
   `sheet: true` makes it a floating sheet; `decks: [4]` limits it to the four-deck layout. Export `panels` (an array) for several from one
   module, as `deck/` does for decks A to D.
3. Wrap the body in `components/PanelBody` so F6 reaches it, and give it the four states (pending, empty, unavailable, failed).

## Bridges and services

Components read everything from `useServices()` (`services.tsx`): the bridges, `studio`, `commands`, `view`, `profiles`, `theme`, and
`mock` (the mock bridges in the browser, `null` in Tauri). Tests build the same set with `testServices()`, which uses the mocks without
latency. A bridge method returns the contract's shape and rejects with the area's error class (`LibraryError`, `AnalysisError`, …).

## Stores

Subscribe with `useStore(store, select)` from `services.tsx`; the selector keeps renders to what changed. Run user actions as registry
commands (`commands.run(id, params)`) so keys, controllers, scripts and buttons share one path, one undo and
one refusal message. `studio.command(...)` is for engine plumbing that is not a user command.

## Frame loop

Anything that moves every frame (playheads, meters, clocks) uses `useFrame(draw, ref)`: one `requestAnimationFrame` for the whole app,
nothing drawn while the window is hidden, and with `ref` nothing drawn while that element is off screen. Draw from `studio.livePosition` and
`studio.liveClockBeat`, never from React state, and write to canvases or refs, never `setState`.

Waveforms draw into 512 px tiles through `frame/tileCache.ts`: each tile is painted once per track, zoom, colour mode, DPR and theme
revision, then blitted; at most four new tiles per lane per frame; the cache keeps 96 MB, least recently used out. `bridge/waveformV2.ts`
parses the v2 waveform files (three-band mix, per-stem lanes).

## CSS

`styles.css` holds only global rules: the `--deck-*` and `--studio-*` mappings, the app frame and shared primitives (`.panel-body`,
`.field`, `.deck-chip`). Each panel and component imports its own CSS file next to it; `workspace/workspace.css` covers the top bar,
sheets and the dock. Use `--studio-*` tokens only (and `color-mix` of them), no colour literals; honour `prefers-reduced-motion` and
`forced-colors`. `node scripts/contracts/check.mjs theme` checks the tokens.

## Check

From `apps/studio`: `npx vitest run` and `npx tsc --noEmit -p .`.
