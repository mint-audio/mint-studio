# Mint Studio design

Status: **Contract v2 (reviewed: no)**; v2 adds the Studio and Booth workspaces, Booth rules and the panels of [ADR 0007](docs/adr/0007-studio-and-booth-hybrid.md). Tokens and the theme document are unchanged from v1.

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

Derived, not stored (exposed as properties so panels never compute them): `--studio-accent-soft` = `accent` 18% over `surface`; `--studio-accent-strong` = `accent` mixed 20% toward `text`; `--studio-scrim` = `bg` at 72% alpha. Booth sizes (constants, not theme fields; `BOOTH_SIZES` in `packages/theme`, written with every theme's properties): `--studio-target-booth` 44px, `--studio-target-transport` 64px, `--studio-target-pad` 56px, `--studio-text-readout` `max(28px, 2rem × textSize)`; and `--studio-dim` (1, 0.7 or 0.45, the [dimmer](#booth-rules)). Pad, queued, warning and section fills are `color-mix` of the colors above; v2 adds no color token.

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

## Workspaces: Studio and Booth

One engine, one clock, two workspaces over the same state ([ADR 0007](docs/adr/0007-studio-and-booth-hybrid.md)). **Studio** prepares: library management, analysis, grid and cue editing, the track editor, clip preparation, the set timeline, export. **Booth** performs: large fixed-position decks and waveforms, mixer, effects, the pad grid and a slim library. Both are docking layouts of the same panels; a panel renders its `studio` or `booth` variant by the workspace it is in.

### Switching

- **One gesture**: the segmented control `Studio | Booth` at the left of the top bar, or its registry command's default keys (the workspace command of the [control registry](docs/control.md#registry-control-command-control-registry), also bindable in controller mappings; the registry's id and keys win over any name used here). Nothing else switches: no automatic switch on play, load or controller connect.
- **Audio never stops.** A switch changes only which layout is shown. No command is sent to the engine, nothing is ejected, paused, re-synced or re-subscribed in a way that changes engine state; scheduled commands, captures, exports, analysis and library jobs continue. Local UI state (selection, scroll, search text, staged editor changes, the open crate) lives in the store, not in panels, and survives the switch.
- The switch is immediate (no transition beyond `--studio-motion-fast`). Sheets open in Studio (Setup, Export, Settings, Plugins, Theme) close on the switch; their jobs keep running and report in the hint bar. Focus goes to the first deck's play button in Booth and to the library search in Studio.
- Panels of the hidden workspace are unmounted or paused (see [Canvas performance](#canvas-performance)); their engine subscriptions are released.

### What each shows

| Panel (`id`) | Studio | Booth |
| --- | --- | --- |
| Library (`library`) | Full: source tree, crates, smart crate editor, tag filters, all columns, inline edits, suggestions rail | Slim: source tree and crates (no editing of the tree), search, "Key fits" and "BPM near" toggles with the facet and tag chips behind one Filters popover, fixed columns (art, title, artist, BPM, key, time, rating, stems badge; a narrow panel drops time, then rating, never BPM or key), suggestions rail; inline rating and colour only |
| Deck (`deck-1`…`deck-4`) | Compact: transport, readouts, hot cues, grid edit, cue naming, edit-list indicator | Performance: large transport and readouts, pad modes, beat jump, loops, key match; no grid edit, no cue naming |
| Waveforms (`waveforms`) | One lane per visible deck, zoomable, grid and cue editing handles | One lane per visible deck, fixed zoom steps, no editing handles |
| Mixer (`mixer`) | Yes | Yes |
| Effects (`effects`) | All deck slots and both master slots | Focused deck's four slots and both master slots |
| Pad grid (`pads`) | Prepare: assign, rename, colour, presets, capture | Perform: launch, stop, capture; no rename or preset editing |
| Stem rack (`stems`) | Yes | Hidden (stem gain and kills are on the deck and mixer) |
| Track editor (`editor`) | Yes | Hidden |
| Set timeline (`timeline`) | Yes | Hidden; a playing set shows as a top bar chip "Set: name · next change in N bars" |
| History (`history`) | Yes | Hidden |
| Setup, Export, Settings, Plugins, Theme (sheets) | Yes | Not openable (no dialogs); their commands are absent from Booth's palette |
| Command palette, hint bar | Yes | Yes (palette limited, see [Command palette](#command-palette)) |

Plugin panels open in Studio. A plugin panel may be placed in Booth only if its manifest marks it Booth-capable (plugin-host need); it then follows the Booth rules.

The top bar's clock shows the master tempo, bar and beat and what it follows. The bar and beat are the master deck's, the same numbers its own readouts show; the engine clock's bar counts from engine start, which no DJ can use, so with no deck leading (free running or its own tempo) the counter shows no bar number and the beat lights alone keep the beat. The hint bar's idle clock reads the same. In Studio a clock that runs free (no master deck) while no deck and no pad plays is shown parked: "Stopped" and no bar count, since nothing is heard against it; the first deck or pad that plays shows it counting again. Booth always counts, as pads launch on it.

### Decks

A profile has a deck count, **2 or 4** (top bar control `Decks 2 | 4`, the registry's deck layout command). The engine always has four decks; the count only decides which deck panels, mixer strips and waveform lanes are shown, and whether the keys for decks C and D act (they are idle while two are shown, so a hidden deck never starts from the keyboard). Going from 4 to 2 is refused with a hint while deck C or D is playing, and needs hold-to-confirm while one is loaded; a loaded deck C or D stays loaded and shows as a top bar chip ("C: title") that switches back to 4 on click. Left-to-right order everywhere (deck panels, mixer strips, waveform lanes top to bottom): 2 decks `A B`; 4 decks `C A B D` (waveform lanes `A B C D` top to bottom). Deck letters A–D are decks 1–4.

### Layouts

- Each workspace has its own saved layout per deck count, per profile. A profile document is `{ "v": 2, "name", "decks": 2 | 4, "workspace": "studio" | "booth", "layouts": { "studio-2", "studio-4", "booth-2", "booth-4" } }`; a missing or unreadable layout falls back to that default, says so in the hint bar, and never blocks the switch.
- Profile v1 (`{v: 1, name, layout}`) is read once: its layout becomes `studio-2` with panel ids `browser` → `library` and `arrangement` → `timeline`; the others start from the defaults; it is written back as v2.
- **Booth layout lock**: Booth is locked by default (top bar padlock, the registry's Booth lock command). Locked: panels cannot be moved, resized, closed, floated or re-tabbed, and dock chrome (sash handles, close buttons, and the tab bar of a group with one panel) is hidden; a group with more than one panel keeps its tab bar, with 44 px tabs, to switch between them. Unlocking is an explicit toggle and changes no audio. Studio is never locked.
- **Reset layout** (palette and Settings) restores the current workspace's default for the current deck count.
- **Reopening a panel** (Panels menu, the registry's panel open command) puts it back in its slot of the default for the window's present size, against what is open now: a tab of its default group when one of that group's panels is open, else beside its open neighbours (the waveforms over the decks row, a Booth bottom group beside the others, a column group over or under the other) at the default's sizes, with the decks row at its layout's height. A panel the default leaves out at this size (Booth's pad grid below 1920×1080), or one whose slot the dock cannot reach, opens as a tab beside the effects (else the library): never as a new full-height column that squeezes lanes or library under their minimums; where its tab needs more height, the dock scrolls.

Default layouts are built for the window's size when a layout is first shown or reset (sizes in CSS px of a dock group; "rest" takes what is left; minimums are enforced by the dock). **Decks and mixer come first**: the decks row gets the height its deck layout needs, and a panel that cannot get its own minimum is left out of the default (it opens from the Panels menu) rather than squeezed. Measured at 1440×900, 1680×1050, 1920×1080 and 2560×1440:

| Layout | Regions, top to bottom |
| --- | --- |
| `studio-2` | Waveforms (2 lanes, 72–104 each) · decks row: deck A, mixer (296–360), deck B; decks share the rest (wide deck layout from 630) · rest: one tab group across the full width: library (in front), track editor, set timeline, pad grid, effects, stem rack, history. The library keeps 360 before the waveforms grow past their least |
| `studio-4` | Waveforms (4 lanes, 64–80: a 22 px overview and at least 40 px of scrolling detail each) · decks row: C, A, mixer (304–440), B, D; decks at least 280; a window too narrow for four decks side by side (under about 1440) puts C as a tab behind A and D behind B · rest as `studio-2`. In either Studio layout, a window too short for the waveforms over three library rows under the decks (the 1280×720 minimum window; four decks at 1440×900) puts the library's tab group beside the waveforms over the decks, half the width each, so every lane stays on screen; only a dock too small for even that (under the minimum window) makes the library (in front) and its tab group tabs of the waveforms group |
| `booth-2` | With room for a right column beside decks that keep their `l` or `m` layout (1920×1080 and up): left column of waveforms (2 lanes, 52–160, taking the spare height first), decks row (A, mixer 392–440, B), slim library (at least 240: search and three 48 px rows) · right column 640 wide, full height: pad grid 586, effects (rest). Otherwise (1440×900, 1680×1050): waveforms, the decks row across the full width (decks `l`), then the slim library, beside effects (640) where they get 344 high; the lanes get about 100 px each before the library, effects or pad grid get more than their least, and the pad grid opens from the Panels menu rather than squeeze the decks to `s` and the lanes under 100 px. At 1440×900 that is lanes of 102 px over the library alone (effects from the Panels menu); at 1680×1050 lanes of about 128 px each beside effects. Below 100 px lanes over the library's least, the library is a tab beside the waveforms, waveforms in front |
| `booth-4` | Waveforms (4 lanes, 52–120) · decks row across the full width: C, A, mixer (424–560), B, D · below: slim library (at least 240: search and three 48 px rows); the lanes get about 80 px each before the library or effects get more than their least, so at 1920×1080 the library is alone below (lanes of about 83 px; effects from the Panels menu) · at 2560×1440 the pad grid and effects take a right column as in `booth-2` · at 1440×900 and 1680×1050 the library is a tab beside the waveforms, waveforms in front (Booth shows a tab bar on a group with more than one panel, even locked): with `s` decks 510 high there is no room below them for the library's least and four 80 px lanes together |

Deck panels pick their arrangement from their width (Booth `l` from 486, `m` from 350, `s` at the 252 minimum; Studio wide from 630, narrow at 280) and tell the dock the height it needs, so the decks row is never shorter than its decks. A top bar (48 px) and the hint bar (28 px) frame every layout. Booth deck panels are at least 252 wide (four 56 px pads in a row, `BOOTH_SIZES.deck` in `packages/theme`) and the Booth mixer gives every strip its three EQ bands; so the Booth minimum window is 1440×810 for 2 decks (fits a 1920×1080 screen at 125 % scaling) and 1440×870 for 4. Below that Booth never shrinks targets under the [Booth rules](#booth-rules): the dock scrolls and the hint bar says "Window too small for Booth: 1440×810 needed".

**Minimum window: 1280×720** CSS px (the app window's inner size; the Tauri window config's `minWidth` and `minHeight` enforce it, and the browser preview assumes it). Every Studio default fits it without scrolling: the decks row at the narrow deck layout (346 high with its tab bar) and above it the waveforms beside the library (three rows). Booth needs its own larger minimum above; between the two the Booth dock scrolls as described.

**Maximise** (Studio): a double-click on a panel's tab fills the dock with that panel's group (the set timeline or the track editor at full size); a double-click on a tab again, or Reset layout, puts the layout back. The profile keeps the layout as shown, maximised or not. Booth never maximises. A saved layout (the DJ's own) keeps its proportions when the window changes; below its panels' minimums the dock scrolls instead of squeezing them. Reset layout rebuilds the default for the window's present size.

## Booth rules

Every Booth variant and every Booth-capable plugin panel obeys these. Studio uses the desktop rules in [Accessibility and keyboard](#accessibility-and-keyboard).

| Rule | Requirement |
| --- | --- |
| Targets | Every interactive target ≥ 44×44 CSS px (`--studio-target-booth`); play and cue ≥ 64×64 (`--studio-target-transport`); pad grid pads and deck performance pads ≥ 56×56 (`--studio-target-pad`). Gaps between adjacent targets ≥ 4 px. These are absolute: `spacing`, `textSize` and window size never shrink them. |
| Readouts | Deck time (remaining and elapsed) and BPM use `--studio-text-readout` = `max(28px, 2rem × textSize)`, weight 600, tabular numerals. Key and tempo percent ≥ `lg`. Clock BPM and bar counter in the top bar ≥ `lg`. |
| Contrast | Critical state ≥ **7:1**: play/pause, cue, sync and master state, remaining time, BPM, the playhead, pad states, the record indicator, clip (overload) and every warning. Allowed pairs: `text` on `bg`/`surface`, `accent` on `bg`/`surface`, `ink` on `accent`, `ink` on `danger`, `danger` on `bg` only (Mint: 17.1, 15.6, 11.0, 10.0, 11.1, 7.4, 7.3). `danger` text on `surface` (6.7) is not allowed in Booth: use a filled `danger` pill with `ink` text. The theme editor warns when a theme fails a Booth pair. |
| Fixed positions | Nothing moves because state changed. Every element has reserved space whether or not it has content (loop indicator, sync badge, key, warning box, error line, edit-list badge); text truncates, never wraps; lists update in place. A status or error never pushes content; it appears in its reserved line or the hint bar. No auto-scrolling except the library's keyboard-driven selection. |
| No modal dialogs | No `dialog`, no focus trap, no confirmation popup. Popovers (unit picker, palette, menus) close on outside click and never block other panels. Questions become hold-to-confirm or a hint. |
| Hold to confirm | Required for: eject or load onto an **audible** deck, unload or replace a loaded pad (capture or drop a clip onto it; a playing pad is refused by the engine with `pad_busy`), the palette's destructive commands, quitting or closing the window while anything is audible, and switching 4 → 2 decks with a loaded deck. Hold 800 ms (pointer, touch, or `Space`/`Enter` held on the focused control); a ring fills around the control; release or leaving it cancels and says "Hold to eject deck A" in the hint bar. Reduced motion: the ring fills in 4 steps. A deck is **audible** when it plays, its channel fader is above 0 and the crossfader does not cut its side. Not audible: the action is immediate. |
| Quit | Window close or `Ctrl+Q` while audible shows, in place of the top bar's right side for 5 s, "Music is playing · Hold to quit" (a hold-to-confirm button); nothing else blocks. |
| End warning | A playing deck whose remaining time (on its edit-list timeline, divided by the tempo ratio) drops to **30 s** shows an outlined box around the remaining time and the label `END 30` beside it; at **15 s** the box fills `danger` with `ink` text, the label reads `END 15`, and the box blinks at 1 Hz; the overview's last 30 s is hatched. Reduced motion: no blink, a static fill and a warning icon. Not shown while a loop holding the playhead is active. Screen readers hear "Deck A, 30 seconds left" once per threshold (`aria-live="assertive"`). |
| Dimmer | Top bar control `Dim 100 | 70 | 45 %` (the registry's dimmer command). It lowers the opacity of the non-critical layer (chrome, labels, library rows, inactive controls, waveform bodies, unlit meter segments and idle empty pads) to that value; the critical layer above (and focus rings, the playhead, lit meter segments and pads holding clips) stays at full opacity and contrast. Applies in Booth only; remembered per profile. |
| Motion | No layout animation; blinking ≤ 2 Hz; meters and playheads per the reduced-motion rule. |

## Panels

### States

Every panel region that depends on something distinct implements these four, never merged:

| State | Meaning | Look |
| --- | --- | --- |
| pending | Work is under way | Layout-matching skeleton, or a determinate bar with a label (e.g. "Splitting stems 42%") |
| empty | Loaded fine, nothing there | Muted text, icon, and the next action ("Drop a song or press Load") |
| unavailable | Cannot be used now and not an error: missing permission, plugin disabled, device unplugged, feature unsupported | Muted panel, reason in words, and how to enable it |
| failed | Tried and broke | `danger` icon and text, the failing component by name, short cause, a Retry or Details action; never dismisses silently |

A feature the engine does not list in `hello.features` (for example `pad_grid`, `edit_list`, `fx_catalog`) makes the panel or control that needs it **unavailable** ("This engine does not support the pad grid"), never failed. An `error` event answering a UI command shows its `code` and message in the hint bar and, when it names a deck, row or pad, on that control's reserved line.

### Per-panel requirements

Data sources: engine events and commands ([engine protocol](docs/engine-protocol.md)), library functions ([library](docs/library.md)), analysis results and events ([analysis](docs/analysis.md)), automix ([automix](docs/automix.md)), stems provisioning ([stems](docs/stems.md#app-setup)), all reached through the command registry ([control](docs/control.md)).

| Panel | Must show | States |
| --- | --- | --- |
| **Library** | See [Library](#library) | pending: skeleton rows; empty: "No results" vs "This crate is empty" vs "This source has no songs" (distinct); unavailable: source disabled or signed out (sign-in action), library read-only (another instance); failed: library error code by name, `library.recovered` shown once as a banner with the corrupt copy's path |
| **Deck** | See [Deck](#deck) | pending: loading track / splitting stems / analysing with progress; empty: "Load a song"; unavailable: deck hidden by the deck count is never shown, `stems_not_ready` shows "Split stems first" with Split; failed: track could not load (reason) |
| **Waveforms** | See [Waveforms](#waveforms) | pending: skeleton until `analysis.waveform`; empty: no track on the lane's deck; unavailable: analysis disabled; failed: analysis failed (code), grid editing still possible |
| **Mixer** | One strip per visible deck (2 or 4, deck order) with stem faders and kills, trim, gain, EQ with kills (each knob named with its value beside it, the kill a small toggle), filter, cue, channel fader (deck-coloured cap, dB marks), crossfader assign (`A`, `Thru`, `B` under the fader), meters; crossfader with curve; master and cue levels with clip indicator; pad grid rows sum shown as a "Pads" meter (bus meters named horizontally beside the crossfader) | unavailable: no output device (engine started with `mode: "none"`): a notice above the strips, which stay usable, with "Open audio settings" (`view.settings`); failed: engine disconnected; empty: not applicable, strips of empty decks are disabled but visible |
| **Effects** | See [Effects](#effects) | pending: until `fx.catalog`; empty: a slot with no unit shows "Choose an effect"; unavailable: feature `fx_catalog` missing; failed: unit refused (`invalid_value`) on the slot's line |
| **Pad grid** | See [Pad grid](#pad-grid) | pending: a pad loading or capturing; empty: all 64 pads empty ("Drop a clip or capture from a deck"); unavailable: feature `pad_grid` missing; failed: per pad (`io_error`, `format_unsupported`, `pad_busy`) on the pad and in the hint bar |
| **Stem rack** | Each stem (voice, drums, bass, rest) as a labeled row in its stem color: level, mute/kill, solo, effect slot routing | pending: stems being split (per-stem skeleton); empty: no stems yet, offers Split; unavailable: no stem model or accelerator (opens Setup); failed: split error with accelerator and Retry |
| **Track editor** | See [Track editor](#track-editor) | pending: grid or waveform loading; empty: "Load a track on a deck to edit it"; unavailable: track has no beat grid ("Set a grid first") or feature `edit_list` missing; failed: `edits_put` or `deck.edit.set` refused (code) |
| **Set timeline** | See [Set timeline](#set-timeline) | pending: automix computing; empty: "Add songs to start"; unavailable: no track has analysis; failed: arrangement refused (the `error` diagnostic or `Error` kind) |
| **History** | Sessions (name, date, plays), then a session's plays with time, deck, track, played time; uncounted plays hidden behind a toggle; rename, delete, "Make crate from session" (`crates_create` + `crates_add`) | pending: skeleton; empty: "No plays yet"; unavailable: library read-only (rename/delete disabled); failed: library error |
| **Setup** | See [Setup](#setup) | each step has its own four states |
| **Export** | See [Export](#export) | pending: job progress; empty: nothing selected; unavailable: no target; failed: job `failed` with code |

Rules for all: show engine and library state as received, optimistic UI only for local selection; long lists virtualized; drag and drop always has a keyboard equivalent (the "Send to…" menu, `Ctrl+Enter`, on the focused item); text truncates with the full value in a tooltip and accessible name.

### Library

- **Left: source tree.** Sources (plugin name, status), then the library tree from `crates_tree`: folders, crates, smart crates (distinct icons: folder, crate, crate with a rule mark), then "Clips" (the clip store) and "History". A folder shows how many crates it holds, not the sum of their tracks. Studio edits the tree in place: new folder, crate or smart crate, rename (`F2`), move by drag or `Alt+↑/↓`, delete (crates holding tracks ask with hold-to-confirm). A smart crate opens a rule editor in the panel (not a dialog) built from `library-rule`: field, operator and value rows, AND/OR groups up to the contract's depth, live count of matches; its bar (count, limit, Save) stays put while the rules scroll in their own region above at least five result rows.
- **Top: search and filters.** Search box (`Ctrl+F`), tag filter chips grouped by category (any/all/none per click cycle), and facet chips for BPM, key (with "compatible with deck X") and colour from the first page's facets.
- **Rows.** Columns from `library-track`: art, title, artist, album, genre, label, year, BPM, key, time, energy, LUFS, rating, colour, tags, comment, date added, plays, last played, source, stems badge, analysis badge ("no grid", "unsure grid" below trust 0.55, "DSP key"). Studio: choose, order and size columns; the set is saved in the layout. Key notation (Camelot or musical) is a setting. Sorting by any column (header click, `Enter` on a focused header). Rows are virtualized and paged by keyset.
- **Inline edits** (Studio all, Booth rating and colour): rating 0–5 (click a star; `Ctrl+0`…`Ctrl+5` on a focused row), colour (the 8 track colours from `library-track`, shown with their name), tags (Studio: a tag cell opens a checklist popover), comment (Studio: `Enter` edits the cell). Each sends `tracks_update` or `tracks_tag`; the cell shows the library's answer, not the input, and an error reverts it with the code in the hint bar.
- **Drag** a track row to a crate (`crates_add`; folders and smart crates refuse with a hint), to a deck panel or waveform lane (load; hold-to-confirm if that deck is audible), or to the timeline (adds a song). Drag a clip row (Clips node) to a pad (`clip.load`). A track dropped on a pad is refused with the hint "Load it on a deck and capture, or drop a clip". Keyboard: `Enter` loads to the first free deck, `Shift+←/→` to the left/right deck of the visible pair, "Send to…" (`Ctrl+Enter`) lists crates, decks and pads.
- **Suggestions rail** ("Plays well next"): a column on the library's right (Studio 300 px, collapsible; Booth 260 px, always shown). Outgoing track: the master deck's track (Studio: the focused deck's if it is loaded). Candidates: a scope switch "This view | Whole library" (default this view, at most 20 000). Calls automix `suggest` with `limit` 10 and the rail's `direction` (any, keep, up, down) and `bold` controls; `master_bpm` from `clock.state`. Each row: title, artist, score as a bar with the number, the Camelot move, tempo change %, energy arrow, the transition kind, and automix's `reason` line verbatim. Actions: load to a free deck, else to the deck of the shown pair that is not the outgoing one (hold-to-confirm while it is audible; never disabled for "every deck is playing"), "Preview" (Studio: plays the transition preview on the cue output). Recomputed when the outgoing track, its pitch, the master deck, the scope or the options change, and at most once per 8 bars while it plays. While the pointer or focus is inside the rail, new results wait behind a "New suggestions" pill instead of replacing rows. Booth's rail keeps at least three suggestions in view: the outgoing track and an Options button (scope, direction, bold in a popover) share one line, and each row is two lines (title over the key move, tempo and energy) beside a 44 px Load, with artist, transition kind, score and reason in the names and tooltip. States: pending skeleton; empty "Nothing in this view fits" vs "Load a track to get suggestions"; unavailable "Outgoing track has no analysis"; failed automix `Error`.

### Deck

Both variants: deck letter, title, artist, art, elapsed and remaining time (remaining on the edit-list timeline when one is set, with an "Edit: name" badge), BPM, tempo % and range, key (after pitch), play/pause, cue, sync (`off | tempo | phase` and its target, "Master" or a deck letter), master state (`deck.state.master`, set by a pin button: `clock.source {source: deck, deck}`), keylock, quantize, slip (with the shadow position drawn on the waveform), loop (size, on, halve, double), beat jump with a size selector (1/8, 1/4, 1/2, 1, 2, 4, 8, 16, 32 beats; jumps with `quantize: true`), reverse and censor (hold), trim (dB, auto-gain value shown), and the stem set loaded.

- **Key match**: sets `deck.keylock` on and `deck.pitch` to the `s` in −6…6 that puts the deck's key on the master deck's key or its relative (Camelot same number), smallest `abs(s)`, ties to the negative. Unavailable when either key is unknown.
- **Pad modes** (eight pads per deck, a mode switch above them): Hot cue (1–8; Studio adds 9–16 on a second page), Saved loop (1–8), Beat jump (±1, 2, 4, 8), Loop roll (1/16 … 2 beats, held), Stems (kill per stem, solo per stem). A pad shows its cue colour and name; empty hot cue pads set on press.
- **Studio only**: grid edit strip (shift −10/−1/+1/+10 ms, set downbeat, tap, ×2, ÷2, reset, lock; with an edit list only shift is enabled and the rest say why); each change is `deck.beatgrid.*` then, on `deck.beatgrid.changed`, saved with `grid_put` (refused while locked: `grid_locked` says "Grid is locked"). Cue naming and colouring (persisted from `deck.cues.changed` with `cues_put`).
- **Booth only**: the large readouts and targets of the Booth rules, the end warning, and nothing that edits stored data.
- **Key confidence**: an analysed key below confidence 0.1 (`KEY_UNSURE`) reads as unsure: the key box says "unsure" under the key (where "match", "clash" or "from …" go otherwise); a key the user set is never unsure.
- **No stem model**: a deck whose load failed for want of a stem model says "No stem model installed" once, with "Open stem setup" (Setup on its Stems step), not a Retry that would fail again.
- **Empty deck**: one action, "Find a song" (it focuses the library's search), and no other controls compete for it.
- **Stem pads** state their reason on their second line when they cannot act (mix only, splitting N %, the switch to stems refused), rather than only greying out.
- **Width**: the deck's content is capped at 60rem and centred, so a wide dock group (616 px in Booth at 1680×1050, say) does not stretch its controls apart.

### Waveforms

- One lane per visible deck; each lane has a detail view and an overview strip (whole track, playhead, played part dimmed, end-warning hatch, loop spans, cue marks). Lanes share one time scale so beats line up across decks; the playhead sits at a fixed x (40 % from the left).
- **Colour modes** (lane menu, saved per layout): `three-band` from the mix waveform (`low_peak` in `--studio-stem-bass`, `mid_peak` in `--studio-stem-drums`, `high_peak` in `--studio-text`, drawn back to front low, mid, high), available as soon as `analysis.waveform` arrives; `stems` from the stems waveform (four layers in stem colors, stacked); `mono` (`peak` in `accent`, `rms` darker). Default `three-band` until stems exist, then `stems`. The legend always names the mode.
- **Sections strip**: 14 px above the overview, one block per section with its kind as text (`Intro`, `Build`, `Drop`, …, abbreviated to the first letter when narrower than its label) and a fill of `accent` mixed by section energy (`color-mix` 15–60 %). Hidden without a grid.
- **Grid and cues**: beat lines, bar lines stronger, downbeat numbers every 4 bars at zoom; hot cues as labelled flags (index and name, name truncated to 12 characters, the cue colour or `accent`), memory cues as triangles, saved loops as shaded spans with their index, the active loop brighter. Without a grid: no beat lines and a "No grid" badge.
- **Zoom**: Studio continuous (`Ctrl+wheel`, `+`/`-` on a focused lane); Booth fixed steps of 4, 8, 16, 32 and 64 bars visible.
- **Phase meter**: each lane of a deck that is not the master shows how far its beat sits from the master deck's, −½ to +½ beat, as a mark on a short bar at the top centre of the detail view (its centre tick the master's beat; the mark turns `accent` when in phase), with a signed figure beside the bar ("+12 %", the share of a beat ahead of the master's, negative when behind) and "In phase with the master" or "12 % of a beat ahead of the master" as its tooltip and accessible text. It is hidden on the master deck, while either deck has no grid, and while neither plays.
- Studio: drag a hot cue flag to move it (snaps with quantize), drag the grid with the shift tool, click the overview to seek (paused decks only; playing decks need the deck's seek controls, so a stray click never jumps audible music). Booth: no editing handles; overview clicks never seek; they say in the hint bar how to move the deck.

### Effects

- Units come only from `fx.catalog` (no unit is hard-coded). A slot shows: unit picker (popover list of catalog units by name), on, mix, and every parameter from the catalog: `linear`/`log` as a knob with value text in the unit's `unit`; `steps` as a segmented control whose labels are the step values ("1/8", "1/4", "1/2", "3/4", "1", "2" for beats); `beat_synced` params also show the resulting milliseconds at the current deck or clock tempo as secondary text.
- **Per-stem routing** on deck slots: four chips (voice, drums, bass, rest) in stem colors with their names; all on means the whole deck; at least one stays on.
- **Release** (echo-out) button on deck slots that are empty or whose unit has `release: true`, enabled while the deck has a song. One press does it all: an empty slot gets the catalog's first unit with `release: true`, a dry slot goes to 50 % mix, an off slot goes on, then `deck.fx.release` pauses the deck at its next beat (shown as the deck's normal pause). What the press changed to make the slot ring (unit, mix, on) goes back as it was when the deck plays again or another song loads; a slot the DJ changes in between stays as set. It is labelled "Echo out" in both workspaces. Booth also shows it, disabled, on other units. Every disabled slot control names its reason in the hint bar.
- One slot component in both workspaces (tag, picker, echo-out, on, mix knob, parameters, routing, refusal line); Booth makes it larger. Studio shows all visible decks' four slots and the two master slots; Booth shows the focused deck's slots and the master slots as choosers (tag, effect name, on light, mix bar) beside the chosen slot's card. Deck chips A–D choose the deck; until one is chosen it follows the master deck, but a press in the strip, or a slot on (an echo tail ringing) when the master moves, keeps the strip on its deck as if its chip were chosen.

### Pad grid

- 8 rows × 8 columns, row 1 at the top, column 1 at the left. Above the grid: quantize selector (`off | beat | bar | 2 bars | 4 bars`, `grid.quantize`), Stop all (`clip.stop {all}`), Capture, preset menu (Studio: load, save, delete via `pads_*`). Above each column: a column launch button (`column.launch`). Left of each row: a stop button (`clip.stop {row}`) carrying the row number and the row's meter (`meter.rows`) as a bar along its edge, mute and cue; Studio adds a gain knob.
- **Pad states** (from `clip.state`), each with text or an icon besides colour:

| State | Look |
| --- | --- |
| empty | `line` dashed border, muted "+"; in Booth, and while all 64 are empty, a quiet outline with no glyph (the grid's one empty state, "Capture or drop a clip", sits in its middle) |
| loaded | clip colour (or `elevated`) mixed 35 % over `surface`, clip name, launch-mode icon (loop, retrigger, one-shot, gate) |
| queued | loaded look plus an `accent` outline blinking at 2 Hz and a "queued" arrow icon; reduced motion: steady outline |
| playing | `accent` fill, `ink` text, a 3 px progress ring around the pad's edge showing `position_beats / beats` of the pass, extrapolated from `clock.state` |
| stopping | playing look with a stop icon and the outline blinking at 2 Hz until the boundary |
| pending (loading or capturing) | skeleton with "Loading" / "Capturing" |
| failed | `danger` outline, error icon; the cause in the hint bar; cleared on the next state change |

- Launch: click or press a pad (`clip.launch press`, `release` on pointer up for gate pads). A launch of a pad in a row that is playing another pad shows both: the playing pad keeps playing, the new one is queued.
- **Capture from a deck** (inline, never a dialog): Capture replaces the header row (its reserved space, so nothing moves) with a strip: deck chips (default the master deck), stem chips (default all four), bars (`1 | 2 | 4 | 8 | 16`; replaced by "Loop pass (N beats)" while the deck's loop holds the playhead), "Launch after capture". Then empty pads glow and the next pad pressed is the target (`Esc` cancels). A press on a deck that has not yet played the bars asked for is never refused or asked about: the pad takes the next bars, showing "Capturing 2/4" with a filling ring, and captures when the deck's position reaches them; pressing it again or `Esc` goes back to the armed strip. The app shell sends `clip.capture` with the library's `.incoming` path and passes `clip.captured` to `clips_add_captured`; the pad is pending until `clip.state` `loaded`. Capturing into a loaded pad that is not playing replaces it after a hold-to-confirm; a playing pad is refused (`pad_busy`) with the hint "Stop the pad first".
- Studio adds: rename, colour, launch mode, follow tempo, per-pad quantize and gain in a pad inspector beside the grid; drag pads to move or swap (two `clip.load`/`clip.unload` pairs, refused for playing pads).

### Track editor

Edit-on-deck: the editor works on the track loaded on the focused deck (Studio).

- **Layout**: a beat ruler in bars (bar numbers, downbeats from the grid) over the source waveform (three-band or stems), and under it the **edit list** as a strip of region blocks in timeline order, each labelled with its source bars ("bars 17–24") and length, with the source's sections (Intro, Break, …) drawn where the edit plays them. The timeline playhead runs on the strip, the source playhead on the waveform.
- **Operations**, all in whole bars of the effective grid: select bars on the ruler or the edit strip (drag, `Shift+←/→` by a bar, or double-click a section in either lane); **cut** (`Ctrl+X`, remove the selected bars from the timeline; with nothing selected it is refused and says how to select), **split** (`Ctrl+K`, split a region at the cursor bar), **duplicate** (`Ctrl+D`, insert a copy after the selection), **move** (drag a region block by its label row, or `Alt+←/→` by one region), **delete** (`Delete`), extend (`Ctrl+E`: repeat the selection N times, N chosen inline). Undo/redo (`Ctrl+Z`/`Ctrl+Shift+Z`) within the session. The region list obeys the engine's limits (1–512 regions, downbeat starts, whole bars); an operation that would break them is refused with the reason.
- **Audition**: `Space` plays the timeline from the selection on the editor's deck. Edits apply to the deck with `deck.edit.set` (debounced 150 ms) while the deck is not audible. While it is audible, edits are staged (badge "Staged, not playing") and applied by "Apply to deck" with hold-to-confirm.
- **Save as version**: `edits_put` with a name (new uid; "Save" overwrites the open version). Save and Save as are off while the regions play the whole track once, start to end ("Same as the original"). Versions list per track (`edits_list`), load, rename, delete. A version whose `beats_per_bar` differs from the current grid is flagged "Grid changed since this edit".
- **Render**: renders the open version to a WAV file through the registry's render command (control need); progress and result path in the hint bar.

### Set timeline

- An automix arrangement as lanes (one per song and stem lane, grouped by song) on a mix-beat ruler in bars, with parts as blocks (gain shape from `rise`/`fall`), transitions as labelled blocks between songs (kind and bars), the tempo map as a line along the top, and the playhead when the set plays.
- Editing marks items `origin: "user"` and `locked: true` (automix rules); every item has a padlock toggle. "Another take" re-plans with a new `seed`, keeping locked items. Diagnostics list below the lanes, each selecting its `ref`; an `error` diagnostic disables Play and says why.
- Transition preview: select a transition, "Preview" plays the preview arrangement on the cue output.
- Save as set (`sets_put`), open (`sets_get`), list and delete. Play sends the compiled commands; Export renders it through `export.start`.
- The set being worked on, saved or not (lineup, options, name and the arrangement shown), is kept in `settings/set-draft.json` on every change and comes back on the next launch as "Kept from last time", unless a lineup was already started. Revision history is not kept.

### Setup

First run opens Setup as a Studio sheet when the engine has no output configured or `stem-provision-status` has no installed stem model; it can be reopened from Settings. Steps, each skippable and each with its four states:

1. **Output device**: the `capabilities` devices, master and cue choice, a test click; "Skip" keeps the engine running with `mode: "none"` (decks unavailable for output, everything else works).
2. **Music folder**: choose a folder for the Local files source; the scan's `library.job` progress shows.
3. **Stem model**: follows the stems flow (`status` → `plan` → steps): download size, each step's state; a `needs_consent` step shows the licence (`spdx`, link, "not verified by Mint Studio") with Accept and Decline (Decline skips the model; stems stay unavailable); progress per asset from `provision.progress` (bytes and fraction), Cancel, Retry resuming the download; `blocked` offers "Choose a sources file" or "Choose the file".
4. **Benchmark**: runs `first_run`; shows the selected provider, device, projected real-time factor in words ("about 12× faster than real time") and any `fallback_from` with its reason.

### Export

A Studio sheet with two tabs. **Prepare for rekordbox** (the library's club export, named for what it does: the DJ still finishes the stick in rekordbox, ADR 0007): target folder or drive, scope (all, selected crates/folders, selected tracks) with a line counting its distinct tracks, the crate entries that repeat one and the tracks with saved edits, profile (`cdj-safe` default, `any`), render edits (on when the scope has saved edits, until the DJ chooses), skip unsupported (on by default under `cdj-safe`); free space and filesystem checks come back as the library's errors (`target_invalid`, `no_space`). Progress from `library.job` with Cancel. When done, the report (`library-export-report`) says what is left to do in rekordbox, accounts for repeated crate entries beside the totals, groups items by code with counts, warnings first then skips, each expandable to its tracks, and "Open folder". **rekordbox XML**: import (file picker, then the `rekordbox-report`; its Files missing tile opens Relink missing files: the old folder, guessed from the missing paths, swapped for a folder chosen with the picker, then `track.relocate` for each, with Find… per track) and export (scope, path).

### Command palette

`Ctrl+K` opens a popover at the top centre listing every command of the registry (control contract) by title, with its group, keyboard shortcut and controller binding if any. Fuzzy search on title and id; `Enter` runs; a command with arguments asks for them inline in the palette (one field per argument, from the registry's argument schema). Recently used first. In Booth the palette lists only commands the registry marks safe to run live, and destructive ones run through hold-to-confirm on the palette row. It is not modal: outside clicks close it and decks stay operable.

### Hint bar

A 28 px strip at the bottom of every workspace, `sm` text. Left: the hint for the hovered or focused control (its action, keyboard shortcut, controller binding, and why it is disabled when it is). Centre: the latest notification or error (component, code, message, Details), kept until the next one or 10 s (a refusal that named a deck also leaves when that deck's reserved error line clears), and also announced politely. Right: output device and latency (`output.state`; with no device, Studio shows "No output device · choose one in Settings" as a link that opens Settings), xrun count when it rises, stems accelerator, the master clock BPM and bar when no deck panel shows them, and running jobs (analysis, scan, export, render) with progress: the job that moved last, "+N" others, and for analysis the songs done in the batch ("· 12 done"), then "Analysed 12 songs" for 4 s.

**Engine reconnect**: while the engine is away the centre says which decks will come back ("Engine away · deck A, B come back paused when it returns", with a × to decline). When it returns, the decks are loaded again by themselves, paused where they were with tempo, key, sync and loop, and the mixer's absolute settings (faders, EQ, filter, gain, trim, crossfader and its curve and assign, cue, stem gain, kill and solo, master and cue levels, pad rows, grid quantize) are sent again. Effect units go back in their slots with their mix and parameters, switched off, so no effect turns wet by itself. Playback never resumes by itself: the time since the drop makes the old position stale, so the DJ presses play.

## Canvas performance

- **One frame loop** (`requestAnimationFrame`, `useFrame`) for every canvas and meter in the window. Panels register a draw callback; the loop calls only registered, visible ones, at most once per display frame, and skips a callback whose inputs (engine time, data revision, size, theme) did not change. The loop itself stops when nothing moves: it runs while a deck or pad plays, a recording runs or the clock counts (Studio parks a free clock), and for 1.5 s after any state change or input; an idle window requests no frames.
- **Pause hidden panels**: a panel in an inactive tab, in the hidden workspace, scrolled out, or with the window hidden or minimised unregisters its draw callback and its high-rate engine subscriptions (meters, `clip.*.*.state` above 1 Hz); it re-subscribes with a snapshot when shown.
- **Waveform tiles**: waveform bins are drawn into tiles 512 CSS px wide (`OffscreenCanvas`/`ImageBitmap`), keyed by track hash, waveform kind and model id, colour mode, zoom level (powers of two of bins per pixel), tile index, device pixel ratio and theme revision. Per frame a lane only blits tiles and draws the overlay (playhead, grid lines, cues, loop spans). An LRU cache holds at most 96 MB of tiles per window. Changing theme, colour mode or DPR invalidates by key, never redraws everything in one frame (at most 4 new tiles per lane per frame; missing tiles show the overview stretched).
- Positions are extrapolated from the latest `deck.state` and `clock.state` by `frame`; meters subscribe at 30 Hz, other controls at the rate their panel needs (≤ 30 Hz).
- **Budget**: Booth with 4 decks, the pad grid playing and the library scrolling at 1920×1080: the frame loop's work ≤ 4 ms per frame on the user's machine, measured with the dev performance overlay and reported as measured numbers.


## Accessibility and keyboard

- Every action is a real `button`, `input` or ARIA widget with a name; sliders are `role="slider"` with value text ("Bass, −3 dB").
- One landmark per panel: in the dock, each group is the region named by its panel and the body a named group inside its tab panel; a panel shown on its own (a test, a gallery) is its own region. The Panels menu is a menu of check items (checked when open), sheets under a "Sheets" heading.
- Tab order follows visual order inside a panel; `F6` / `Shift+F6` cycles panels; `Esc` closes the topmost popover and returns focus to its trigger. Arrow keys move within lists, grids, faders (`Shift` = coarse, `Alt` = fine) and tabs.
- Every command is bindable in the keymap and in controller mappings; the default keymap never uses a single printable key while a text field has focus.
- Text contrast 4.5:1, UI components 3:1 (see Tokens). State is not conveyed by color alone.
- Live regions (`aria-live="polite"`) announce load, split and failure events; meters are not announced.
- Respects reduced motion, OS text scaling (`textSize` multiplies it), and high-contrast mode (`forced-colors: active` keeps borders and focus rings).
- **Interface size** (Settings, Appearance; per profile `ui_scale`): `Auto`, 100, 125 or 150 % zooms the whole window as browser zoom does (CSS px, Booth sizes and layouts all scale; the window's CSS size shrinks with it). Auto is 125 % on a window at least 2400×1300 CSS px at 100 % (a 2560×1440 screen) and 150 % from 3200×1800, else 100 %, so a scaled window keeps at least 1920×1040 CSS px. The browser preview has the browser's own zoom instead.
- Spoken hints (refusals, hold prompts, workspace rules said in the hint bar's left slot) are announced politely; hover and focus hints are not.
- Targets: 32px desktop, 44px touch; Booth per [Booth rules](#booth-rules).
- Workspace keys: the default keys of the switch-workspace, command palette, library search and quit commands are the [control registry](docs/control.md#registry-control-command-control-registry)'s `shortcuts`; the registry wins over any key named in this document. Quit is hold-to-confirm in Booth while audible. Deck keys (letters and digits of the v1 keymap) work in both workspaces.

### Pad grid keyboard and screen reader

- `role="grid"` with `aria-rowcount=8`, `aria-colcount=8`; row headers are `rowheader` cells, column launch buttons a header row. One tab stop (roving `tabindex`); arrow keys move by pad, `Home`/`End` to the row's ends, `Ctrl+Home`/`Ctrl+End` to the corners.
- `Space`/`Enter` launches the focused pad (key down = press, key up = release, so gate works); `Shift+Enter` stops its row; `Ctrl+Enter` launches its column; `Ctrl+.` stops all; `Alt+C` starts capture into the focused pad (with the capture strip's choices); Studio: `F2` renames, `Delete` unloads (hold in Booth).
- Each pad's accessible name: "Row 2, column 5, Vocal chop, loop, playing, beat 3 of 8" (empty: "Row 2, column 5, empty"). State changes of the focused pad and its row are announced politely; pass starts and progress are not.
- The grid is usable without a pointer and without colour: every state has its icon and text.

### Track editor keyboard and screen reader

- The ruler is a `slider` over bars ("Bar 17 of 96"); the region strip is a horizontal `listbox` of regions in timeline order, each option named "Region 3 of 7, bars 17 to 24, 8 bars". `←/→` moves the cursor by a bar (`Ctrl` by 4 bars), `Shift` extends the selection, `Alt+←/→` moves the selected region, plus the operation keys in [Track editor](#track-editor).
- Each operation announces its result ("Duplicated bars 17 to 24; 8 regions, 104 bars") and refusals say why. Cursor and selection changes on the strip, and a selection made by pointer on either lane, are announced on the editor's status line ("Timeline bars 3 to 5 selected, 3 bars"); an extension (+ Intro, + Outro) clears the selection.

## Plugin panels (token level)

Plugin panels run in sandboxed webviews. At this level the host:

- Injects every `--studio-*` property above (colors, derived colors, stems, fonts, scale, spacing, radii, elevation, motion, focus ring, `--studio-icon-weight`) into the panel's `:root` and updates them live on a theme change, with the current reduced-motion state as `--studio-motion-*` = 0ms.
- Offers a small stylesheet of `.studio-*` base classes (button, input, list, badge, state blocks for pending/empty/unavailable/failed) built on the tokens. Plugins use them or the properties; hard-coded colors will look wrong in other themes and fail store review.
- Never exposes the theme's `css` to a plugin panel, and never lets panel CSS affect the host. Panels cannot read other panels' DOM, load remote fonts or styles, or restyle the host chrome.
- Requires plugin panels to implement the four states and the focus ring, and to honor `prefers-reduced-motion`.
- Tells the panel which workspace it is in (`studio` or `booth`) and the dimmer level; a Booth-capable panel must meet the [Booth rules](#booth-rules).

Panel capabilities beyond tokens (host API, permissions) live in [docs/plugin-api.md](docs/plugin-api.md).

## Implementation notes

- Panel ids (`apps/studio/src/workspace/layout.ts`): `library`, `deck-1`…`deck-4`, `waveforms`, `mixer`, `effects`, `pads`, `stems`, `editor`, `timeline`, `history`; sheets `setup`, `export`, `settings`, `plugins`, `theme`. The palette and hint bar are workspace chrome, not panels.
- Property naming: `--studio-<token>` (kebab case): `--studio-bg`, `--studio-stem-drums`, `--studio-text-md`, `--studio-space-4`, `--studio-radius-control`, `--studio-motion-base`.
- Port Mint's `hardToRead`, `contrast` and `mixColor` logic for the editor warnings and stem derivation rather than reimplementing it.
- Fixtures: `schemas/fixtures/theme-tokens/valid/mint.json` is Mint's real default and the expected output of generating the default theme; every invalid fixture breaks exactly one rule.
