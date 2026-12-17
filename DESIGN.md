# Mint Studio design

Status: **Contract v1 (reviewed: no)**

Studio must feel like Mint: dark, calm, content-first, with one mint-green accent. This document is the contract between the `ui` domain and everything that draws pixels: built-in panels, plugin panels and themes. Reuse Mint's tokens (`~/mint/packages/client/src/theme.ts`, `docs/themes.md`); do not build a parallel design system. The machine-readable part is [schemas/theme-tokens.schema.json](schemas/theme-tokens.schema.json), with fixtures in `schemas/fixtures/theme-tokens/`. Check with `node scripts/contracts/check.mjs theme`.

## Principles

- Dark theme first. Large readable controls; a DJ glances at the screen, not reads it.
- Real buttons, keyboard access, visible focus. Every control is reachable by mouse, touch, keyboard and controller mapping.
- The UI never owns time or audio state: it renders engine events and sends commands.
- Pending, empty, unavailable and failed are four different states and look different (see [States](#states)). A failed plugin, device or model names itself and says what to do.
- Settings show what accelerates stems (CUDA, DirectML, CoreML, CPU) and the measured latency.
- Layout-matching skeletons while pending. Reduced motion respected. No private data in screenshots or fixtures.
- Color is never the only signal: pair it with a label, icon or shape.

## Tokens

All values below are the defaults (Mint's). A theme document overrides them.

### Colors (required in every theme)

| Token | CSS property | Mint default | Use |
| --- | --- | --- | --- |
| `bg` | `--studio-bg` | `#111314` | Window background, dock chrome |
| `surface` | `--studio-surface` | `#191d20` | Panels |
| `elevated` | `--studio-elevated` | `#252b2e` | Menus, popovers, cards, focused rows |
| `hover` | `--studio-hover` | `#343d40` | Hover and pressed state |
| `line` | `--studio-line` | `#424e50` | Borders and dividers |
| `text` | `--studio-text` | `#f4f6f1` | Primary text |
| `muted` | `--studio-muted` | `#b0bbb1` | Secondary text |
| `accent` | `--studio-accent` | `#3fe0a0` | Active state, playhead, primary action |
| `ink` | `--studio-ink` | `#04140d` | Text and icons on `accent` |
| `danger` | `--studio-danger` | `#ff7a6b` | Errors, destructive actions, clip |

Format: `#rrggbb`, six hex digits (upper or lower case; Studio lowercases). No alpha, no named colors, no `rgb()`; derive translucency in CSS with `color-mix(in srgb, var(--studio-accent) 40%, transparent)`.

Contrast (Mint's `hardToRead` rule, 4.5:1): `text` and `muted` against `surface`, `bg` and `elevated`, and `ink` against `accent`. The theme editor warns when a pair fails; Studio does not rewrite the colors.

Derived, not stored (exposed as properties so panels never compute them): `--studio-accent-soft` = `accent` 18% over `surface`; `--studio-accent-strong` = `accent` mixed 20% toward `text`; `--studio-scrim` = `bg` at 72% alpha.

### Stem colors

`--studio-stem-voice`, `--studio-stem-drums`, `--studio-stem-bass`, `--studio-stem-rest`. If a theme gives no `stems` object, derive from `accent` in HSL, keeping its saturation and lightness:

| Stem | Rule | With Mint's accent |
| --- | --- | --- |
| `voice` | `accent` | `#3fe0a0` |
| `drums` | hue −120° | orange |
| `bass` | hue +90° | blue-violet |
| `rest` | `muted` | `#b0bbb1` |

Then, for each derived color, adjust lightness (not hue) until it has at least 3:1 contrast with `surface`. A `stems` entry in the theme replaces the derived color for that stem only and is used as given. Waveforms, faders, kill buttons and lane headers use these and always carry the stem name as text or `aria-label`.

### Typography

Font ids are Mint's. Stacks use only fonts present on Windows, macOS and Linux unless the theme or app bundles the face; the last entry is always a generic family.

| `font` / `heading` id | Stack |
| --- | --- |
| `usual` (default) | `"Figtree", system-ui, "Segoe UI", -apple-system, "SF Pro Text", "Cantarell", "Noto Sans", sans-serif` (Figtree is bundled) |
| `mono` | `"JetBrains Mono", ui-monospace, "Cascadia Mono", Menlo, "DejaVu Sans Mono", monospace` |
| `serif` | `Lora, "Iowan Old Style", Georgia, "Noto Serif", serif` |
| `round` | `Nunito, system-ui, "Segoe UI", "SF Pro Rounded", sans-serif` |
| `wide` | `Orbitron, "Segoe UI", system-ui, sans-serif` |
| `terminal` | `VT323, ui-monospace, Consolas, Menlo, "DejaVu Sans Mono", monospace` (single weight) |
| `hand` | `"Patrick Hand", "Segoe Print", "Bradley Hand", cursive` (single weight) |
| `pixel` | `"Pixelify Sans", ui-monospace, monospace` |
| `block` | `Monocraft, ui-monospace, monospace` |

Non-system faces are bundled by the theme or app (open-licensed only) or fall back down the stack. `--studio-font` and `--studio-font-heading` hold the stacks. Numerals in time, BPM and key displays always use `font-variant-numeric: tabular-nums`.

Scale (rem, multiplied by `textSize`, 0.85–1.25, default 1; base 16px):

| Step | Property | Size / line height | Use |
| --- | --- | --- | --- |
| `xs` | `--studio-text-xs` | 0.75 / 1.0 | Badges, units |
| `sm` | `--studio-text-sm` | 0.875 / 1.25 | Secondary labels, table cells |
| `md` | `--studio-text-md` | 1 / 1.5 | Body, controls |
| `lg` | `--studio-text-lg` | 1.25 / 1.75 | Panel titles |
| `xl` | `--studio-text-xl` | 1.5 / 2 | Section titles |
| `deck` | `--studio-text-deck` | 2 / 2.25 | Deck time, BPM readout |

Weights: 400 body, 600 controls and titles. Text never goes below `xs`; interactive text never below `sm`.

### Spacing

4px grid multiplied by `spacing` (0.85–1.2, default 1). `--studio-space-1` 0.25rem, `-2` 0.5rem, `-3` 0.75rem, `-4` 1rem, `-6` 1.5rem, `-8` 2rem, `-12` 3rem. Semantic: `--studio-space-control-gap` = space-2, `--studio-space-panel` = space-4 (panel padding), `--studio-space-section` = space-8. Minimum hit target 32×32 CSS px on desktop, 44×44 on touch; spacing never shrinks a target below that.

### Radii

`roundness` (0–2, default 1) scales Mint's shapes: `--studio-radius-control` = 0.75rem × roundness, `--studio-radius-surface` = 1rem × roundness, `--studio-radius-pill` = 9999px if roundness > 0 else 0. At 0 everything is square.

### Elevation

Depth comes from color first, shadow second. `--studio-elevation-0` none (bg, panels with a `line` border); `-1` menus and popovers: `elevated` background, `0 4px 16px rgb(0 0 0 / 0.35)`; `-2` dialogs and drag previews: `0 12px 40px rgb(0 0 0 / 0.5)`. On light themes the alpha halves. Docked panels never cast shadows on each other.

### Motion

`--studio-motion-fast` 100ms (hover, press), `--studio-motion-base` 180ms (menus, panel focus), `--studio-motion-slow` 280ms (dock rearrange, dialogs); easing `--studio-ease` = `cubic-bezier(0.2, 0, 0, 1)`. Motion shows change, never decorates.

**Reduced motion.** Under `prefers-reduced-motion: reduce` (or Studio's own setting, which wins), all three durations become `0ms`, skeleton shimmer becomes a static tint, and no panel animates position. Meters, playheads, waveforms and beat grids are data, not decoration: they keep updating but never ease or smooth beyond the engine's own values, and flashing is limited to at most 3 flashes per second.

### Focus ring

`--studio-focus-ring`: 2px solid `accent`, offset 2px, on any focused control, using `:focus-visible`. It must have 3:1 contrast against its surroundings; if `accent` fails against `surface`, the ring is drawn as `text` inside plus `accent` outside. Never `outline: none` without a replacement. Focus is visible in every theme, including ones with `edge` styling.

### Other theme fields

`iconWeight` (1–3.5, default 2): stroke width of line icons, as `--studio-icon-weight`.

## Theme document

A theme is a JSON object validated by `schemas/theme-tokens.schema.json`:

```json
{ "name": "Mint", "colors": { "bg": "#111314", "...": "all ten colors" },
  "stems": { "drums": "#ff9f4a" }, "font": "usual", "heading": "usual",
  "roundness": 1, "spacing": 1, "textSize": 1, "iconWeight": 2, "css": "" }
```

| Field | Type / range | Default | Required |
| --- | --- | --- | --- |
| `name` | string, 1–40, not blank | none | yes |
| `colors` | the ten colors above | none | yes |
| `stems` | optional `voice`, `drums`, `bass`, `rest` hex | derived | no |
| `font`, `heading` | font id | `usual` | no |
| `roundness` | 0–2 | 1 | no |
| `spacing` | 0.85–1.2 | 1 | no |
| `textSize` | 0.85–1.25 | 1 | no |
| `iconWeight` | 1–3.5 | 2 | no |
| `css` | string ≤ 20000 | `""` | no |

Mint's other theme fields (edge, texture, look, layout, words, glow, backdrop) are not part of v1; Studio layout is the docking workspace. Add them by amending this contract, not by a plugin.

### Loading and fallback

Schema validation is for authors and CI; **Studio loads leniently, like Mint** (`themeSchema` with `.catch`):

1. Parse JSON. If it is not an object, or `name` is missing/blank, or `colors` is not an object, reject the document and keep the current theme.
2. Each color that is not a valid `#rrggbb` falls back to the Mint color of the same name. A theme missing a color token is still usable (the missing one is Mint's).
3. Each optional field that is the wrong type, out of range, or an unknown id (including a font id from a newer Studio) falls back to its default. Values are not clamped.
4. Unknown properties are ignored, so older Studio reads newer themes.
5. `css` is applied only for a theme the user installed locally. It is dropped when a theme is shared, or for a theme plugin without permission to run local CSS. CSS cannot make the app fetch remote URLs and may only target `--studio-*` properties and documented `.studio-*` classes.
6. A theme that makes a required contrast pair fail loads anyway, with a warning in settings.
7. If theme loading throws at any point, Studio uses the built-in Mint theme and says so.

Themes are plugins (extension point `theme`) holding a token document and optional CSS. Studio writes tokens as `--studio-*` custom properties on `:root`; panels use only those properties, never hard-coded colors, so a theme switch needs no reload.

## Workspace and panels

A docking workspace of panels: library browser, decks, mixer, arrangement, stem rack, effects, history and settings. Layouts are saved per profile and shared as plain files. Panels have a title, a focusable body and an accessible name; closing a panel never stops audio. The deck and rack UX follows Mint's studio (`deck`, `rack`, `stage`, `arrangement`): per-stem faders and kills, a beat grid on one shared clock, step pads on the beat.

### States

Every panel region that depends on something distinct implements these four, never merged:

| State | Meaning | Look |
| --- | --- | --- |
| pending | Work is under way | Layout-matching skeleton, or a determinate bar with a label (e.g. "Splitting stems 42%") |
| empty | Loaded fine, nothing there | Muted text, icon, and the next action ("Drop a song or press Load") |
| unavailable | Cannot be used now and not an error: missing permission, plugin disabled, device unplugged, feature unsupported | Muted panel, reason in words, and how to enable it |
| failed | Tried and broke | `danger` icon and text, the failing component by name, short cause, a Retry or Details action; never dismisses silently |

### Per-panel requirements

| Panel | Must show | States |
| --- | --- | --- |
| **Deck** | Title, artist, art, time elapsed/remaining, BPM, key, sync and master state, play/cue, loop, hotcues, tempo, deck letter, which stem set is loaded | pending: loading track / splitting stems with progress; empty: "Load a song"; unavailable: deck without an output device; failed: track could not load (reason) |
| **Mixer** | Per-deck channel strip: stem faders and kills, gain, EQ, cue, meters, crossfader, master and cue levels with clip indicator in `danger` | unavailable: no output device; failed: engine disconnected; empty: not applicable, strips for unloaded decks are disabled but visible |
| **Stem rack** | Each stem (voice, drums, bass, rest) as a labeled row in its stem color: level, mute/kill, solo, effect slots | pending: stems being split (per-stem skeleton); empty: no stems yet, offers Split; unavailable: no stem model/accelerator; failed: split error with accelerator and Retry |
| **Waveform** | Per-stem or combined waveform, playhead in `accent`, beat grid, cue and loop markers, zoom, on the one shared clock | pending: skeleton waveform; empty: no track; unavailable: analysis disabled; failed: analysis failed, grid editing still possible |
| **Browser** | Source selector, search, results with title/artist/BPM/key/duration, stem-ready badge, drag to deck | pending: result skeleton rows; empty: "No results" vs "This source has no songs" (distinct); unavailable: source plugin disabled or signed out, with sign-in action; failed: source error naming the plugin |
| **Arrangement** | Lanes, scenes, the ordered songs with transitions, playhead, beat grid, selected item details | pending: automix computing; empty: "Add songs to start"; unavailable: no tracks have analysis; failed: arrangement could not be built (which transition) |

Rules for all: show engine state as received, optimistic UI only for local selection; long lists virtualized; drag and drop always has a keyboard equivalent; text truncates with the full value in a tooltip and accessible name.

## Accessibility and keyboard

- Every action is a real `button`, `input` or ARIA widget with a name; sliders are `role="slider"` with value text ("Bass, −3 dB").
- Tab order follows visual order inside a panel; `F6` / `Shift+F6` cycles panels; `Esc` closes the topmost popover and returns focus to its trigger. Arrow keys move within lists, grids, faders (`Shift` = coarse, `Alt` = fine) and tabs.
- Every command is bindable in the keymap and in controller mappings; the default keymap never uses a single printable key while a text field has focus.
- Text contrast 4.5:1, UI components 3:1 (see Tokens). State is not conveyed by color alone.
- Live regions (`aria-live="polite"`) announce load, split and failure events; meters are not announced.
- Respects reduced motion, OS text scaling (`textSize` multiplies it), and high-contrast mode (`forced-colors: active` keeps borders and focus rings).
- Targets: 32px desktop, 44px touch.

## Plugin panels (token level)

Plugin panels run in sandboxed webviews. At this level the host:

- Injects every `--studio-*` property above (colors, derived colors, stems, fonts, scale, spacing, radii, elevation, motion, focus ring, `--studio-icon-weight`) into the panel's `:root` and updates them live on a theme change, with the current reduced-motion state as `--studio-motion-*` = 0ms.
- Offers a small stylesheet of `.studio-*` base classes (button, input, list, badge, state blocks for pending/empty/unavailable/failed) built on the tokens. Plugins use them or the properties; hard-coded colors will look wrong in other themes and fail store review.
- Never exposes the theme's `css` to a plugin panel, and never lets panel CSS affect the host. Panels cannot read other panels' DOM, load remote fonts or styles, or restyle the host chrome.
- Requires plugin panels to implement the four states and the focus ring, and to honor `prefers-reduced-motion`.

Panel capabilities beyond tokens (host API, permissions) live in [docs/plugin-api.md](docs/plugin-api.md).

## Implementation notes

- Property naming: `--studio-<token>` (kebab case): `--studio-bg`, `--studio-stem-drums`, `--studio-text-md`, `--studio-space-4`, `--studio-radius-control`, `--studio-motion-base`.
- Port Mint's `hardToRead`, `contrast` and `mixColor` logic for the editor warnings and stem derivation rather than reimplementing it.
- Fixtures: `schemas/fixtures/theme-tokens/valid/mint.json` is Mint's real default and the expected output of generating the default theme; every invalid fixture breaks exactly one rule.
