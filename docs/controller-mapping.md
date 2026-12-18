# Controller mapping format

Contract owner: `hardware`. Status: **Contract v1.1 (reviewed: no)**; 1.1 is the [ADR 0007](adr/0007-studio-and-booth-hybrid.md) extension ([Format 1.1](#format-11)), additive over 1.0. Machine-readable form: [`schemas/mapping.schema.json`](../schemas/mapping.schema.json); fixtures in `schemas/fixtures/mapping/`. Validate with `node scripts/contracts/check.mjs mapping`.

A mapping is a plain, shareable JSON file that connects one controller's MIDI messages to the engine's **control paths**, and the engine's state back to the controller's lights, meters and displays. Declarative in the spirit of Mixxx's XML+JS mappings, with no code. A mapping never touches audio state directly: it writes control paths (`control.set`) and reads them for feedback (`state.subscribe`, one subscription `id` per mapping instance); see [addressable controls](engine-protocol.md#addressable-controls-mapping). The catalog (`schemas/fixtures/engine-control-paths/valid/catalog.json`) is the one list of names. The schema's path patterns are derived from it, and a loader test must expand the catalog and check the two agree. The test works out the expected entry and concrete path counts from the catalog file itself (each entry contributes the product of its placeholders' sizes), so it follows the engine catalog as controls are added; the count is not fixed here.

1.0 and 1.1 are **MIDI only**. HID, handshake scripts and NRPN are not in either; a mapping needing them waits for a later `schema` version. Unknown keys (including `hid`) are rejected. What 1.1 still leaves out is listed under [Not supported](#not-supported-in-11).

## File

```json
{
  "schema": 1,
  "id": "org.mint.mapping.generic-2ch",
  "name": "Generic 2-channel controller",
  "version": "1.0.0",
  "match": { "midi": { "in": "^Example DJ.*", "out": "^Example DJ.*", "usb": [{ "vendor": "0x1234", "product": "0x0001" }] } },
  "inputs": [
    { "on": "midi:note:ch1:0x0B", "control": "deck.1.play", "button": "toggle" },
    { "on": "midi:cc14:ch1:0x07", "control": "deck.1.fader", "scale": { "curve": "log" }, "takeover": "pickup" },
    { "on": "midi:cc:ch1:0x21", "control": "deck.1.jog", "mode": "relative-twos" }
  ],
  "layers": [{ "id": "shift", "on": "midi:note:ch1:0x3F", "inputs": [
    { "on": "midi:cc:ch1:0x21", "control": "deck.1.jog.search", "mode": "relative-twos" } ] }],
  "outputs": [
    { "state": "deck.1.play", "to": "midi:note-on:ch1:0x0B", "values": { "true": 127, "false": 0 } }
  ]
}
```

| Key | Required | Meaning |
| --- | --- | --- |
| `schema` | yes | `1` (format 1.0) or `1.1`. A file using any 1.1 key, path or binding form must say `1.1`. |
| `id` | yes | Reverse-domain id, same pattern as a plugin id, at most 40 characters (it forms part of the engine subscription id). |
| `name`, `version` | yes | Display name; semver. |
| `author`, `description` | no | Free text. |
| `match` | yes | Device matching. |
| `init`, `reset` | no | Messages sent on connect / on unload. |
| `inputs` | yes | Base binding set. |
| `layers` | no | Alternate binding sets while a modifier is active. |
| `outputs` | no | Feedback bindings. |
| `focus` | no | 1.1: decks the [focused deck](#focused-deck) may point at. |
| `padModes` | no | 1.1: [pad modes](#pad-modes) per deck. |
| `grid` | no | 1.1: size of the controller's [grid view](#grid-view). |
| `palettes` | no | 1.1: named [colour palettes](#colour-output). |
| `blinkMaxHz` | no | 1.1: cap on host-timed blink, 1-15 messages per second per output, default 8. |

Files are UTF-8 JSON, at most 1 MiB, with no duplicate object keys (a duplicate key is a load error, never "last wins").

## Device matching

- `match.midi.in` is a regular expression (Rust `regex` syntax, unanchored unless you anchor it) on the **input port name** as the OS reports it. `midi.out` does the same for the output port; omit it for input-only devices, which then get no feedback.
- **Matching is by port name, on every platform.** midir provides port names only, so the `in`/`out` name patterns decide and must match on their own. `usb` ids are **never applied in v1 on any platform**; the field is accepted as descriptive metadata (shown in the device picker) and has no effect on matching. WinMM names are truncated to 31 characters, may carry an index prefix or suffix for several identical devices (`2- Example DJ`, `MIDIIN2 (Example DJ)`), and class-compliant devices may show a generic name (`USB Audio Device`); ALSA names look like `Example DJ MIDI 1` (client, port) and CoreMIDI uses the device name. Anchor on the stable substring and avoid `$` after a long name.
- `portIndex` selects one port among those that match, by zero-based enumeration order. **When `portIndex` is absent the mapping makes one instance per matching port** (input and output paired by the same rule), numbered in enumeration order; that is how two identical controllers each get a mapping. Set `portIndex` for a device that exposes several ports of which only one is the controller (a second port for a display, say). Instances have independent state (layers, pickup, subscription).
- `priority` (-100..100, default 0): the highest wins when several mappings match one port; ties go to the user's folder over shipped ones, then to the later `version`. A per-device pin in settings overrides matching.

## Messages

`on` (inputs, layer modifiers) and `to` (outputs, `init`, `reset`) are `midi:<kind>:<channel>[:<number>]`.

| Kind | In | Out | Number | Delivers |
| --- | --- | --- | --- | --- |
| `note` | yes | no | 0-127 | Button: press (note-on, velocity > 0) and release (note-off **or** note-on velocity 0) normalised to one control. |
| `note-on`, `note-off` | yes | yes | 0-127 | The raw message only; velocity becomes position `v/127`. For velocity pads and for LEDs. |
| `cc` | yes | yes | 0-127 | 7-bit, position `v/127`. |
| `cc14` | yes | no | 0-31 | 14-bit pair: MSB on CC `n`, LSB on CC `n+32`; position `(msb<<7 \| lsb)/16383`. |
| `pitch-bend` | yes | yes | none | 14-bit, position `v/16383`. |
| `aftertouch` | yes | no | none | Channel pressure, `v/127`. |
| `program` | yes | no | 0-127 | Program change as a press of that number. |
| `sysex` | yes | yes | - | Below. |

- Channel is `ch1`-`ch16`; inputs may use `any`, outputs must name one. Numbers are decimal or `0x` hex. The schema rejects anything out of range.
- MIDI clock, start/stop and active sensing are not bindable; see [Sync](#sync-midi-clock-and-ableton-link).
- **cc14 reservation:** a `cc14` on `n` consumes CC `n` and CC `n+32` on that channel; a plain `cc` binding on either is a load error.
- **cc14 decoding:** the value updates when the LSB arrives after its MSB (either order is accepted within 5 ms). An MSB with no LSB within 5 ms is applied alone at 7-bit resolution.
- **sysex** is uppercase hex `F0 ... F7` with data bytes 00-7F. Inputs: `??` matches any data byte, `vv` captures the value byte (position `v/127`). Outputs: `vv` is the 7-bit value (or an `index` palette colour), `tt` the ASCII bytes of a `text` output, and (1.1) `rr gg bb` an `rgb` palette colour. At most one `vv`/`tt` per message, and `rr gg bb` only without them.

## Input bindings

```json
{ "on": "midi:cc14:ch1:0x07", "control": "deck.1.fader", "scale": { "curve": "log" }, "takeover": "pickup" }
```

`control` is a concrete **writable** (`wo` or `rw`) catalog path with placeholders expanded (`deck.2.stem.drums.gain`); a 4-deck controller lists its four decks. 1.1 also accepts `deck.focused.*`, grid view paths and writable `mapping.*` paths, and an input may name a control registry `command` instead of a `control` ([Commands](#commands)).

**Value pipeline.** A message becomes a position 0..1 (or a signed delta in relative modes), then `invert` -> `deadzone` -> `curve` -> `range`, and the target's catalog `type` decides the write:

| Target `type` | Written |
| --- | --- |
| `float`, `int` | `range[0] + curve(position) * (range[1] - range[0])`; `range` defaults to the catalog range; `int` rounds. |
| `bool` | per `button`. |
| `trigger` | `true` on press only. |
| `enum` | `value` (required), on press. |
| `relative` | a signed number in the control's unit. |

- **`button`** (default `momentary`): `momentary` writes `true` on press and `false` on release (a trigger fires on press only); `toggle` writes the inverse of the engine's last published value (target must be `rw`); `press` / `release` act on that edge only. `value` overrides what a press writes (`"value": "phase"` for `deck.1.sync`).
- **`scale`**: `range` `[min, max]`; `invert`; `deadzone`; `curve` `linear` (default), `log`, `exp` or `detent`. With `t` the position after `invert` (`t = 1 - t`) and `deadzone`, the curve gives `u` in 0..1 and the written value is `min + u * (max - min)`:
  - `linear`: `u = t`.
  - `log`: `u = log10(1 + 9t)`; rises fast, then flattens (audio taper for gains and levels).
  - `exp`: `u = (10^t - 1) / 9`; the exact inverse of `log`; starts slow (fine control near the bottom).
  - `deadzone` (0..0.5, default 0): positions within `deadzone` of 0 read as 0 and within `deadzone` of 1 as 1; positions between are rescaled to the full 0..1.
  - `detent` snaps the physical middle of the travel to a **centre value** and is linear on each side: the value is piecewise linear from `(t=0, min)` through `(t=0.5, center)` to `(t=1, max)`, and any `t` within `detent` (half-width in position, default 0.04) of 0.5 gives exactly `center`. `center` (a number inside `range`) defaults to the target's catalog `default` if it has one and it lies inside `range`, else the midpoint of `range`. An EQ band with `range` `[0, 1.5]` therefore centres on 1 (flat), not 0.75. `center` and `detent` are only valid with `curve: "detent"`.
  - Output `scale.curve` uses the same formulas on the normalised state `(state - in[0]) / (in[1] - in[0])`, then `out[0] + u * (out[1] - out[0])` (rounded, clamped).
- **`mode`** (default `absolute`) for 7-bit `cc` encoders:

| Mode | Raw -> delta |
| --- | --- |
| `relative-twos` | two's complement: 1..63 = +1..+63, 65..127 = -63..-1 (127 = -1) |
| `relative-signed` | sign-magnitude: 1..63 = +1..+63, 65..127 = -1..-63 (65 = -1) |
| `relative-offset` | `v - 64` (64 = no movement) |

  A relative mode needs a `relative` target and `absolute` a non-relative one. `sensitivity` (default 1) multiplies the delta. Which variant a controller uses comes from its manufacturer chart. Relative writes are not idempotent and are never retried.
- **Seek**: `deck.N.seek.beats` is a `relative` control; its deltas are signed beats (negative seeks backwards), so a browse or beat-jump encoder binds to it directly.
- **Jog** has no special syntax: the wheel is a `relative` encoder on `deck.N.jog`, which bends pitch while playing (nudge) and searches while paused; shifted jog is `deck.N.jog.search` in a layer. Tune feel with `sensitivity`. Scratching is not supported: `deck.N.jog.touch` stays valid in files but the runtime never sends it (the engine answers `unsupported_command`); the loader reports one notice per mapping that binds it. See [Jog and nudge](#jog-and-nudge).
- **`takeover`** (absolute controls, default `jump`): `jump` writes at once. `pickup` is soft takeover: the control is ignored until its position is within `pickupThreshold` (default 0.02) of the engine's published value or crosses it, then it follows. Pickup re-arms whenever the engine value changes from elsewhere (layer change, UI, another device, track load, reconnect).
- **`longPress`** `{ "ms": 600, "control": "deck.1.cue.set" }` (150-5000 ms, `button` default `press`): the short action is delivered on **release** if released before `ms`; the long action fires once when `ms` elapses while held and the release then does nothing. Without `longPress`, press acts immediately.

### Layers (shift)

A layer's `on` is a `note` modifier; `mode` `hold` (default) is active while held, `latch` toggles per press. While active, its `inputs` replace the base binding for the **same `on`**; unmentioned messages fall through. Several layers may be active; the most recently activated wins a conflict. A shift per deck is one layer per deck. The modifier must not also be bound in `inputs`. Changing layers cancels pending long presses and releases held controls (no stuck `true`), and re-arms pickup.

### Duplicate bindings

Two bindings with the same `on` in one binding set (base `inputs` or one layer's `inputs`), two layers with the same `id` or modifier are errors. The schema rejects exact duplicate entries (`uniqueItems`); the loader also rejects entries that differ only in their action, `note` vs `note-on`/`note-off` overlaps, and `any` vs a concrete channel on the same number, reporting both JSON pointers.

## Output feedback

Outputs bind a **readable** (`ro` or `rw`) path to a message sent to the device. Each mapping instance makes **one** `state.subscribe` with `id` `mapping.<mapping id>.<device index>` (engine ids are 1-64 characters of `[A-Za-z0-9._-]`, so the mapping `id` is limited to 40 characters and the index is at most three digits); merged subscriptions use `mapping-shared.<g>` with `g` a group number and the paths its `outputs` (and `toggle` inputs and `pickup` bindings) read, at the highest `maxRateHz` it uses (default 30). The `control.changed` snapshot (`subscription` set to that id) gives the initial state, so lights are right on connect and reconnect; on disconnect the mapping sends `state.unsubscribe` with the same id.

**The loader must multiplex per-mapping subscriptions.** The engine allows at most 16 subscriptions per client (`too_many_subscriptions`), and the hardware domain is one client, so it must not open more than one subscription per connected mapping instance and must keep the total within the limit (and below it, leaving room for other consumers of that client): when more devices are connected than fit, it merges instances into shared subscriptions (union of paths, highest rate) and routes each `control.changed` change to the instances that listed that path, applying each output's own `maxRateHz` locally.

```json
{ "state": "deck.1.sync", "to": "midi:note-on:ch1:0x41", "values": { "off": 0, "tempo": 64, "phase": 127 } }
{ "state": "deck.1.level", "to": "midi:cc:ch1:0x50", "scale": { "in": [0, 1], "out": [0, 127], "curve": "log" }, "maxRateHz": 30 }
{ "state": "deck.1.bpm", "to": "midi:sysex:F0 7D 03 tt F7", "text": { "format": "decimal1", "width": 5 }, "maxRateHz": 10 }
```

Exactly one encoding per output:

- `values`: lookup, value 0-127. `bool` states use keys `true`/`false`; `enum` states one key per catalog value (all required).
- `scale`: `float`/`int` state from `in` to the `out` byte range (`linear` default, `log`, `exp`), clamped. Meters (`*.level`) use this.
- `text`: displays. `format` `decimal0|decimal1|decimal2|integer|text` (`text` for enum states); `width` right-aligns, space-pads, truncates on the left. Needs `tt` in a `sysex` message.

`maxRateHz` (default 30, max 60) caps the send rate; intermediate values are dropped, never the latest. A message is sent only when its bytes changed. 1.0 has no blink or palette primitive (use several outputs over different states, for example `deck.N.beat.phase` with a `scale`); 1.1 adds `color` with palettes and blink ([Colour output](#colour-output)) and `otherwise` for `values` (the byte for enum values not listed; with it, `values` need not list every value). `init` (in order on connect, before feedback) and `reset` (on unload or quit) carry handshakes and all-lights-off: `{ "to": "...", "value": 0 }`; `value` is required unless the message is fully literal.

## Format 1.1

`schema: 1.1` adds controller state the mapping itself holds (focused deck, pad modes, grid offsets), conditional bindings, colours with blink, registry commands and the engine protocol 1.2 paths. Every 1.0 file is a valid 1.1 file with its meaning unchanged. The schema refuses the 1.1 top-level keys and the 1.1 keys inside `inputs`, `layers[].inputs` and `outputs` when `schema` is `1`; the loader refuses `deck.focused.*`, `*.view.*` and `mapping.*` paths in a 1.0 file. The engine 1.2 catalog paths (clock, pad grid, row, column, slip, beat jump, master fx) are catalog paths, not format features: a 1.0 file may use them, and an engine that does not advertise the feature answers `unsupported_command` per write (logged once per path, the binding stays loaded).

### Mapping state

Each mapping instance holds a little state of its own. It lives in the hardware runtime, is never sent to the engine, and is addressed by `mapping.*` paths in `control` (writes) and `state` (outputs) like catalog paths. It survives a reconnect of the same device (keyed by mapping `id` and device index) for the life of the app, and starts from the declared defaults on app start.

| Path | Type | Access | Meaning |
| --- | --- | --- | --- |
| `mapping.focus` | int 1-4 | rw | The focused deck. A write outside `focus.decks` is dropped. Needs `focus`. |
| `mapping.focus.cycle` | trigger | wo | Focus the next deck of `focus.decks`, wrapping. |
| `mapping.deck.{d}.focused` | bool | ro | Deck `d` is focused (deck-select lights). |
| `mapping.deck.{d\|focused}.pad_mode` | enum (`padModes.modes`) | rw | The deck's pad mode. A value not in `padModes.modes`, or a deck not in `padModes.decks`, is a load error. |
| `mapping.grid.row_offset`, `mapping.grid.column_offset` | int 0..(engine rows or columns − view size) | rw | Grid view offset. Writes clamp. Needs `grid`. |
| `mapping.grid.row_offset.move`, `mapping.grid.column_offset.move` | relative (rows, columns) | wo | Move the offset by the delta, clamped. A paging button writes `value: <view size>` or its negative. |
| `mapping.grid.page.{up\|down\|left\|right}` | bool | ro | The offset can still move that way (paging lights). Up and left lower the offset. |

Engine grid size is `hello.grid` (8 × 8 on a 1.2 engine with `pad_grid`); with no `pad_grid` feature both offsets are 0 and every `page.*` is false.

### Focused deck

`focus: { "decks": [1, 2], "default": 1 }` (2-4 distinct decks; `default` defaults to the first). Any deck path may use `deck.focused.` for `deck.N.`; so may `mapping.deck.focused.pad_mode` and `when.deck`. The runtime resolves the alias at dispatch: a press goes to the deck focused at press time, and its release, long press and momentary `false` go to the same deck even if focus moved meanwhile. Outputs on `deck.focused.*` read the focused deck: the runtime subscribes to that suffix for every deck in `focus.decks` and re-sends the outputs from cached state when focus changes. Pickup re-arms on a focus change. Using `focused` without `focus` is a load error.

### Pad modes

`padModes: { "decks": [1, 2], "modes": ["hotcue", "loop", "beatjump", "grid", "stems", "fx"], "default": "hotcue" }`. Each listed deck holds one mode (`default` defaults to the first of `modes`). The mode names are fixed:

| Mode | Pads usually bind |
| --- | --- |
| `hotcue` | `deck.N.hotcue.{index}.trigger`, lights from `.active` |
| `loop` | `deck.N.loop.beats` with a fixed `value` per pad; saved loops `deck.N.loop.saved.{saved}.recall`, lights from `.present` |
| `roll` | `command: "deck.loop.roll"` (momentary: press starts, release ends) with `params` `{deck: {"$from": "mapping.focus"}, beats}` per pad |
| `beatjump` | `deck.N.beatjump` with a signed `value` in beats per pad |
| `grid` | `clip.view.{r}.{c}.launch`, lights from `clip.view.{r}.{c}.state` (the sampler is the pad grid) |
| `stems` | `deck.N.stem.{stem}.kill` or `.solo` |
| `fx` | `deck.N.fx.{slot}.on`, `deck.N.fx.{slot}.release` |

Mode buttons write `mapping.deck.N.pad_mode` (or `.focused.`) with `value` and light from it with `values` + `otherwise` or `color`. **`when`** conditions a binding: `"when": { "deck": 1, "padMode": "hotcue" }` (`deck` 1-4 or `focused`, default `focused`; `padMode` one mode or a list). An input or output with `when` is live only while that deck's mode is in the set.

- Several bindings in one binding set may share an `on` (inputs) only if every one of them has `when` with the same `deck` selector and their `padMode` sets are disjoint. Outputs that share a `to` follow the same rule when any of them has `when`; outputs without `when` may share a `to` as in 1.0, each sent on its own. Mixing a binding with and without `when` on one `on` or `to` is a load error, as are a `when.deck` outside `padModes.decks` and a mode not in `padModes.modes`.
- A layer still replaces the base set for the same `on`, all its `when` variants together; resolution by mode then happens inside the layer.
- A mode change (or a focus change that changes the mode `when` reads) acts like a layer change for the bindings it switches: held momentary controls get their release, pending long presses cancel, pickup re-arms. Outputs that became live are sent from cached state; a `to` left with no live output gets its last encoding's off value once (palette `off`, the `false`/`otherwise` byte, or `scale.out[0]`).

### Grid view

`grid: { "rows": 8, "columns": 8 }` (1-8 each) declares the controller's window onto the pad grid. `clip.view.{r}.{c}.launch|state`, `row.view.{r}.{gain|mute|filter|cue|stop|level}` and `column.view.{c}.launch` address view cells; the runtime adds `mapping.grid.row_offset` to `r` and `mapping.grid.column_offset` to `c` at dispatch (press and release resolve to the same pad, as with focus). `r` above `grid.rows` or `c` above `grid.columns` is a load error. A view cell outside the engine grid is inert: presses are dropped, its outputs send their off value. Offsets change only by writes; outputs re-send on a change. An 8 × 8 controller on an 8 × 8 engine grid has both offsets fixed at 0; the same file pages unchanged if a later engine grid is larger. Absolute `clip.{row}.{column}.*` paths stay valid for fixed layouts.

### Pads and buttons on non-bool targets

- A button (`note`, `note-on`, `program`) on a `float`, `int` or `enum` target needs `value`, written on press. With `button: "momentary"`, `releaseValue` (1.1) is written on release; without it, a momentary binding on a non-bool target writes on press only.
- A button on a `relative` target needs a numeric `value`: the signed delta written on each press (`deck.1.beatjump` with `value: -4`). Not idempotent; never retried.
- **Velocity** (1.1, only on `note` and `note-on`): `"velocity": { "control": "row.view.1.gain", "range": [0.5, 1.2], "curve": "log" }` writes `range[0] + curve(v/127) * (range[1] − range[0])` (curves as for `scale`; `range` defaults to the target's catalog range) to a `float` target on press, immediately before the binding's own action, in the same dispatch. Release writes nothing. Typical use is pad gain on a velocity-sensitive grid; the row gain applies at once, also to a clip already playing in that row. A device without velocity sends a constant and should not use it.

### Commands

`command` replaces `control` with a command id from the [control registry](control.md#registry) (`docs/control.md`, `schemas/control-registry.schema.json`), sent with fixed `params`. Commands go to the control executor as client kind `hardware` (name: the mapping id), never straight to the engine; the executor validates, applies undo and answers as for any client.

| Key | Meaning |
| --- | --- |
| `command` | Registry id: a namespace of the registry other than `app`, or exactly `app.undo` / `app.redo` (schema). The loader refuses ids the running registry does not have, and commands whose registry entry is `effect: read`, `job`, `heavy` or declares `paths`. |
| `params` | Object of fixed params, default `{}`. The loader validates it against the command's registry `params` schema, with each `$from` value counted as present and valid; it must not set `action` on a `momentary` command or the `delta` param. A `momentary` command takes no `delta`: its action comes from press and release, which an encoder does not have. A value `{"$from": f}` is filled when the input fires: `mapping.focus` (this instance's [focused deck](#focused-deck); needs top-level `focus`), or the registry's `focus.deck`, `selection.tracks`, `selection.crate` (UI state; with no selection the input does nothing). |
| `delta` | `{param, step?}`, required with a relative `mode` and refused without one, and refused on a `momentary` command (loader): each message fires the command with `param` = ticks × `sensitivity` × `step` (default 1). An `integer` param gets the value rounded toward zero, the remainder carried to the next message; the value is clamped to the param's schema `minimum`/`maximum`; a zero result fires nothing. `view.browse.scroll` with `{param: "rows"}` is a browse encoder. |

- **Firing**: a `momentary` registry command sends `action: "press"` on press and `"release"` on release (`deck.loop.roll`, `deck.cue`, `deck.hotcue`); every other command fires once on press. Toggles are registry commands (`view.workspace.toggle`, `export.record.toggle`; light the latter from `record.active`).
- **Refused keys** with `command` (schema): `control`, `button`, `value`, `releaseValue`, `scale`, `takeover`, `pickupThreshold`, `longPress`, `velocity`. `params` and `delta` are refused with `control`. A `command` may carry `when` and appear in layers.
- **Outcome**: errors (`invalid_params`, `failed`, `refused_*`) go to the log once per binding and code, never to the device; the binding stays loaded. A command whose registry `workspaces` lacks `booth` does nothing while the workspace is Booth (as the keymap). Bound commands are not asked hold-to-confirm: a hardware press is deliberate, like a control write. Undoable commands go on the app's undo stack.
- **Rate**: commands are not coalesced; a `delta` encoder fires at most `maxRateHz` (30) times per second per input, sums between sends carried.

Examples: `{"command": "deck.load_selected", "params": {"deck": {"$from": "mapping.focus"}}}`, `{"command": "view.workspace.toggle"}`, `{"command": "deck.loop.roll", "params": {"deck": 1, "beats": 0.25}}`, `{"command": "mixer.crossfader.nudge", "mode": "relative-twos", "delta": {"param": "by", "step": 0.02}}`.

### Jog and nudge

- `deck.N.jog` (relative, ticks) is the nudge: pitch bend while playing (engine feature `jog_bend`: each tick moves 1 ms of track time as a temporary tempo change of at most 10 %), search while paused. `deck.focused.jog` follows focus.
- `clock.nudge` (relative, beats, −1…1, not 0) nudges the master clock when its source is `internal`. A jog bound to it uses `sensitivity` to turn ticks into beats (0.01 is a usable start); the runtime clamps each write to ±1 and drops zeros. With the clock following a deck the engine answers `invalid_value` (logged once); bend the master deck instead.
- `clock.tap` and `clock.bpm` bind like any trigger and float.

### Colour output

`palettes` names up to 8 palettes; each must define a colour named `off`:

```json
"palettes": {
  "lp":  { "type": "index", "colors": { "off": 0, "red": 5, "green": 21 }, "native": { "flash": { "channel": "ch2" }, "pulse": { "channel": "ch3" } } },
  "rgb": { "type": "rgb",   "colors": { "off": [0, 0, 0], "amber": [127, 64, 0] } }
}
```

- `index`: a colour is the device's palette entry (0-127), sent as the message's value byte: velocity of `note-on`, value of `cc`, or `vv` in a sysex.
- `rgb`: a colour is `[r, g, b]`, 0-127 each, sent as `rr gg bb` in a sysex `to` (each token at most once, all three required; no `vv` or `tt` with them).

An output encodes with `color` instead of `values`/`scale`/`text`: `{ "palette": "lp", "map": { "queued": { "color": "green", "blink": "flash" }, "playing": "green" }, "otherwise": "off" }`. Keys are `true`/`false` for bool states and catalog values for enum states (`float`/`int` states cannot use `color`); every state needs a key or `otherwise`. A colour is a name or `{color, blink}` with `blink` `flash` (alternate with `off`) or `pulse` (fade).

**Blink** is device-native when it can be, host-timed otherwise:

- **Native**: an `index` palette with `native.flash` or `native.pulse` and a `note-on` or `cc` `to`. Flash: the runtime sends `off` on the output's own channel, then the colour with the same kind and number on `native.flash.channel`; pulse: the colour on `native.pulse.channel`. A later steady colour is sent on the output's own channel and ends the blink. The device times it; Mint Studio sends no MIDI clock, so native blink is not phase-locked to the master clock.
- **Host-timed** (every other case): `flash` shows the colour for the first half of each master clock beat and `off` for the second; `pulse` scales an `rgb` colour by a triangle over two beats (an `index` palette has no brightness, so pulse falls back to flash). The runtime reads `clock.beat.phase` from the mapping's subscription, which then runs at least 30 Hz (over 4 samples per beat at 400 bpm) whatever the outputs' `maxRateHz`. Each output sends at most `blinkMaxHz` (default 8, max 15) messages per second: when the tempo would need more, the flash period doubles until it fits. Host-timed blink counts against `maxRateHz` like any other send.

### Not supported in 1.1

- **HID** devices, handshake scripts and NRPN (as 1.0).
- **Scratch**: `deck.N.jog.touch` is never sent; jog is bend and search only.
- **MIDI clock out** and **Ableton Link**: no clock leaves the app; clock in has no engine path ([Sync](#sync-midi-clock-and-ableton-link)).
- **Saved cue colours** from the library on pads: the catalog exposes `hotcue.{index}.active` only.
- **Displays beyond sysex text**, motorised faders, and controller-side shift that changes MIDI messages (bind both messages instead).
- **Registry commands** that are `read`, `job`, `heavy` or take `paths` (scans, analysis, splits, renders, clip import, output configuration), and the `app` namespace other than `app.undo` / `app.redo`.

## Learn mode

Learn writes the same plain files.

1. The UI opens learn for a **target control path** from the catalog browser (writable for an input, readable for an output) on a connected device.
   In 1.1 the target may also be a `mapping.*` path or a registry command, and the UI may pass a `when` (the deck's current pad mode); a learned entry that needs 1.1 sets the user copy's `schema` to `1.1`.
2. The hardware domain arms capture on that device only. Clock, active sensing and note-offs are ignored. A fader sends many messages: capture waits 150 ms after the first, then takes the control that moved most. A pair on CC `n` and `n+32` becomes `cc14`; a note becomes `note`; a stream wrapping at 0/127 or centred on 64 is a relative encoder, and the UI asks the user to turn it both ways to pick `relative-twos`, `relative-signed` or `relative-offset`.
3. The result is one `inputs` entry (`on`, `control`, inferred `mode`/`button`). If `on` is already bound in that set the UI asks to replace or cancel; learn never creates a duplicate.
4. For outputs the hardware domain sends candidate bytes (note numbers stepped one at a time) and the user confirms by seeing the light; the confirmed message becomes an `outputs` entry.
5. Edits go to a **user copy** at `<config>/mint-studio/mappings/<id>.json`. Shipped and plugin mappings are never modified in place: learning on one forks it (new `id`, `version` `1.0.0`). Every save is validated first and written atomically (temp file in the same folder, then rename).
6. The file is the whole result and can be shared as is, or shipped through a plugin manifest.

## Hot-plug

- midir has no port-change notification on any backend, so the hardware domain **polls** the port lists every 250 ms and diffs them; appearance and disappearance are debounced over two consecutive polls.
- **Appear:** match, load and validate the mapping, open input and output, send `init`, subscribe, send the snapshot to the lights. A notice names the device and mapping.
- **Disappear:** close the port handles first (WinMM otherwise holds a vanished device's handle), then release everything the device held: `momentary` controls get `false`, hold layers drop, pending long presses cancel, `jog.touch` releases. Engine state is left as is (decks keep playing, nothing jumps). A notice shows the disconnect.
- **Reappear:** as appear, with pickup re-armed.
- A mapping that fails validation is rejected whole with the failing pointer and never half-applied; other devices are unaffected. Editing a mapping file while its device is connected swaps it in only if the new file validates.
- Output errors drop the message and never block input. Input handling runs on its own thread, never the audio thread.

## Sync: MIDI clock and Ableton Link

Sync is **device settings, not mapping entries**; 1.0 and 1.1 mappings neither bind nor consume it.

- **MIDI clock in:** a device chosen as clock source in settings has its 0xF8 ticks (24 per quarter note) turned into a smoothed BPM, plus start/stop/continue.
- Engine protocol 1.2 has a master clock, but its `clock.source` is `deck` or `internal` only: there is no external source, so MIDI clock in cannot drive it, and writing the smoothed BPM to `clock.bpm` would drift in phase; the hardware domain does not do that. **MIDI clock out** and **Ableton Link** are not implemented ([ADR 0007](adr/0007-studio-and-booth-hybrid.md): Link is a later ADR, and the clock is designed so it can drive it). Mappings control the master clock through `clock.*` paths and each deck's `deck.N.sync` (`to: "master"` is a command field, not a control), and light from `deck.N.sync.locked`, `deck.N.master` and `clock.beat.phase`.

## Mapping as an extension point

A mapping ships as data in a plugin: manifest `extensionPoints` includes `mapping` and its `mapping` section lists `files: [{ "path": "mappings/controller.json", "device": "Example DJ-2" }]` ([plugin API](plugin-api.md)). `device` is a display label for the picker; matching always uses the file's own `match`. Mapping files need no permissions and no process. Shipped mappings are built-in plugins of the same kind under `mappings/`. The mapping `id` is independent of the plugin id; if two sources provide one `id`, the higher `version` wins and the other is shown as shadowed.

## Shipped mappings

- **Mint virtual controller** (`org.mint.mapping.virtual-controller`): a software two-deck controller (channel = deck, ch3 = a 4 × 4 pad section on the focused deck with hotcue, grid and roll modes, ch16 = mixer and commands), format 1.1, for CI trace replay and development without hardware. Fixture: `schemas/fixtures/mapping/valid/virtual-controller.json`.
- **Generic 2-channel example** (`org.mint.mapping.generic-2ch`): covers every binding feature; matches no real device. Fixture: `schemas/fixtures/mapping/valid/generic-2ch.json`.
- **Novation Launchpad Mini [MK3]** (`org.mint.mapping.launchpad-mini-mk3`, planned, version `0.1.0`): the pad grid on an 8 × 8 grid controller in programmer mode. Fixture: `schemas/fixtures/mapping/valid/launchpad-mini-mk3.json`; it moves to `mappings/` once the user has run it on a unit. See [Launchpad plan](#launchpad-plan).
- **Pioneer DDJ-400: not shipped.** It needs the manufacturer's MIDI message list verified against a real unit, which has not been done (no hardware, and message numbers are not guessed). It is the first real mapping to write once a unit is available, from Pioneer DJ's published chart, not from GPL Mixxx files.

### Launchpad plan

Source: Novation, *Launchpad Mini [MK3] Programmer's Reference Manual* and *Launchpad X Programmer's Reference Manual* (Focusrite downloads, `fael-downloads-prod.focusrite.com/customer/prod/s3fs-public/downloads/`, files `Launchpad Mini - Programmers Reference Manual.pdf` and `Launchpad X - Programmers Reference Manual.pdf`, read 2026-12-17). Both documents give the same programmer-mode layout and colour palette; they differ in the sysex device byte.

| Item | Mini [MK3] | X | Reference section |
| --- | --- | --- | --- |
| Port (both directions) | `LPMiniMK3 MIDI` | `LPX MIDI` | MIDI on Launchpad (the second, "MIDI" interface; the "DAW" interface is not used) |
| Sysex header | `F0 00 20 29 02 0D` | `F0 00 20 29 02 0C` | SysEx message format |
| Enter programmer mode (`init`) | `F0 00 20 29 02 0D 0E 01 F7` | `F0 00 20 29 02 0C 0E 01 F7` | Programmer / Live mode switch |
| Back to live mode (`reset`) | `F0 00 20 29 02 0D 0E 00 F7` | `F0 00 20 29 02 0C 0E 00 F7` | same |
| 8 × 8 pads | notes 11-88: `10 × (row from bottom) + column`; bottom left 11, top left 81, bottom right 18 | same | Programmer mode layout |
| Top row buttons | CC 91-98, left to right | same | same |
| Right column buttons | CC 89, 79, ... 19, top to bottom | same | same |
| Logo | CC 99 (light only) | same | same |
| Note off | sent as note-on velocity 0 (the `note` kind handles it) | same | MIDI on Launchpad |
| Colour | velocity / CC value = palette entry; ch1 static, ch2 flash (alternates with the static colour, one beat period), ch3 pulse (two beats) | same | Sending colours by MIDI events |
| Palette entries used | 0 off, 5 red, 13 yellow, 21 green, 23 dim green, 37 turquoise, 45 blue | same | Colour palette, Examples |
| RGB | sysex command 03, lighting type 3, `r g b` 0-127, LED index as in programmer mode | same | LED lighting SysEx message |

Mapping (format 1.1, `grid: {rows: 8, columns: 8}`): pad row `r` (1 = top) column `c` is note `10 × (9 − r) + c` → `clip.view.{r}.{c}.launch`; top row CC `90 + c` → `column.view.{c}.launch`; right column CC `10 × (9 − r) + 9` → `row.view.{r}.stop`. Pad lights: `clip.view.{r}.{c}.state` with the `index` palette and native blink on ch2/ch3: `empty` off, `loaded` yellow, `queued` green flash, `playing` green, `stopping` green pulse. Right column lights from `row.view.{r}.mute` (red muted, dim green otherwise). The Mini's reference documents no velocity settings and the mapping uses no velocity; the X variant (same layout, X header and port) may add `velocity` to `row.view.{r}.gain` (the X reference documents a velocity curve), off by default.

Unverified until run on a unit: the port names as Windows reports them (the reference names the interfaces "LPMiniMK3 MIDI" / "LPX MIDI" and says Windows lists them as the second interface; WinMM may prefix or truncate, see [Device matching](#device-matching)), and that a static colour on ch1 ends a flash as it ends a pulse. Native flash and pulse follow the device's own 120 bpm default, not the master clock, because no MIDI clock is sent.

## Validation

Every error is a JSON pointer plus a reason (`/inputs/3/on: midi number 0x80 out of range 0..127`); the file is rejected whole and nothing is applied.

| Rule | Where |
| --- | --- |
| Unknown keys, wrong types, `schema` other than 1 or 1.1; 1.1 top-level keys, or `command`/`params`/`delta`/`releaseValue`/`when`/`velocity` in inputs, or `color`/`otherwise`/`when` in outputs, in a `schema: 1` file | schema |
| Control path not in the catalog; input bound to a `ro` path; output from a `wo` path | schema (catalog patterns); loader re-checks against the running engine's catalog |
| Channel, note, CC, sysex data byte, output value out of range; cc14 number above 31 | schema |
| Exact duplicate entries (`inputs`, `layers`, `outputs`, `init`, `reset`) | schema |
| Unknown `mode`, `curve`, `button`, `takeover`, `format`; `detent` or `center` without `curve: "detent"`; `longPress.ms` outside 150-5000; `usb` entries not `0x` + 4 hex; `id` over 40 characters | schema |
| Output without exactly one of `values`/`scale`/`text` | schema |
| Duplicate `on` in a binding set (incl. `note`/`note-on` and `any` overlaps); duplicate layer id or modifier; modifier also bound in `inputs` | loader |
| cc14 LSB number colliding with a `cc` on the same channel | loader |
| `mode`/`button`/`takeover`/`scale` incompatible with the target's type or access (relative mode on a float, `toggle` on a `wo` control, `pickup` on a non-float, range outside the catalog range, missing or invalid `value` for an `enum` target) | loader |
| `values` keys not exactly the target's bool/enum states; `scale.in` outside the catalog range | loader |
| `scale.center` outside `range`; `range` with min >= max | loader |
| `sysex`: more than one `vv`/`tt`, `tt` without a `text` output | loader |
| Invalid `match.midi.in`/`out` regex | loader |
| `deck.focused.*`, `*.view.*` or `mapping.*` paths in a `schema: 1` file | loader |
| `command` not a registry id pattern, or in `app` other than `app.undo`/`app.redo`; `command` together with `control`, `button`, `value`, `releaseValue`, `scale`, `takeover`, `pickupThreshold`, `longPress` or `velocity`; `params`/`delta` without `command`; unknown `$from`; `delta` without a relative `mode`, or a command with a relative `mode` without `delta` | schema |
| `command` not in the running registry, or `read`/`job`/`heavy`/`paths`; `params` invalid against its registry schema, or setting `action` on a momentary command or the `delta` param; `delta` on a momentary command; `delta.param` not numeric; `mapping.focus` without top-level `focus` | loader |
| `focus.decks` fewer than 2; `grid` rows or columns outside 1-8; unknown pad mode; `when` without `padMode`; `blinkMaxHz` outside 1-15 | schema |
| `deck.focused` or `mapping.focus*` without `focus`; `focus.default` not in `focus.decks`; `pad_mode` or `when` without `padModes` or naming a deck outside `padModes.decks` or a mode outside `padModes.modes`; `padModes.default` not in `modes`; view paths without `grid` or beyond its size | loader |
| Shared `on` (inputs), or shared `to` (outputs) where any has `when`, whose bindings are not all `when` with one `deck` selector and disjoint `padMode` sets | loader |
| Button on a non-bool target without `value`; `releaseValue` without `value` (schema) or on a non-momentary binding; `velocity` on a message other than `note`/`note-on` (schema) or to a non-float target | schema / loader |
| Palette without `off`, `rgb` component above 127, `native` on an `rgb` palette, unknown blink | schema |
| `color` naming an unknown palette or colour; `color` on a float/int state; map keys not states of the target and no `otherwise`; `index` palette on a message without a value byte; `rgb` palette without exactly one each of `rr`, `gg`, `bb` in a sysex `to`, or with `vv`/`tt`; `native` blink on a `to` that is not `note-on`/`cc` | loader |
| `otherwise` without `values` | schema |
| Duplicate JSON object keys; file over 1 MiB | loader |

## Host integration

The app shell runs the `mint-studio-hardware` runtime and must wire these parts of its API (`runtime::Notice`, `runtime::Command`, `runtime::Settings`); without them a 1.1 mapping loads but its commands, grid view and Booth filtering do nothing.

| Item | Direction | Host duty |
| --- | --- | --- |
| `Settings.engine_grid` | host -> runtime, at start | Set from the engine's `hello.grid` (`GridSize {rows, columns}`) when `hello.features` lists `pad_grid`; `None` otherwise. Read when an instance connects; while it is `None` every grid view cell is inert. |
| `Command::Workspace { booth }` | host -> runtime | Send on start and on every workspace change. While `booth` is true, bound commands whose registry `workspaces` lacks `booth` do nothing. |
| `Notice::Command { device, fire }` | runtime -> host | Run `fire.command` with `fire.params` through the control executor as client kind `hardware` named `fire.mapping`. `mapping.focus` is already filled; fill `{"$from": "focus.deck" \| "selection.tracks" \| "selection.crate"}` from UI state, and with no selection do not run it. `fire.binding` is the binding's JSON pointer (`/inputs/12`). |
| `Command::CommandFailed { device, binding, command, code }` | host -> runtime | Send when the executor answers a `Notice::Command` with an error `code` (`invalid_params`, `failed`, `refused_*`), echoing `binding` and `command` from the fire. |
| `Notice::CommandFailed { device, mapping, binding, command, code }` | runtime -> host | Log it; the runtime sends it once per mapping, binding and code. Never shown on the device. |
| `Notice::InstanceState { device, focus, pad_modes, row_offset, column_offset }` | runtime -> host | The on-screen echo of a 1.1 instance: focused deck, `(deck, mode)` pairs, grid offsets. Sent when a 1.1 instance connects and whenever its mapping state changes; replace the previous state for `device`. |
| `Notice::MappingWarning { mapping, warning }` | runtime -> host | A binding that loaded but will not act (for example `deck.N.jog.touch`); `warning` is a pointer plus reason as for load errors. Show it with the mapping in the picker; sent once per mapping per run. |

## What consumers need

- **`hardware` loader:** the two path patterns from the schema plus a test expanding the catalog (counts derived from the catalog file); the loader-time rules above; replay of recorded byte traces against the `valid/` fixtures, including `example-pads-1-1.json` (every 1.1 feature) and `launchpad-mini-mk3.json`; mapping state, focus, pad modes, grid offsets and host-timed blink kept off the audio thread.
- **`ui`:** wires the runtime as in [Host integration](#host-integration); focus, pad mode and grid offset of each connected instance (read-only, for an on-screen echo), the registry's `$from` values `focus.deck`, `selection.tracks` and `selection.crate` when a bound command fires; a mapping picker (id, name, version, matched device, shadowed or failed state), a learn dialog (target path in, entry out), an editor over the plain file, appear/disappear notices, and the catalog browser for targets. Clock-source and per-device pin settings are UI state, not file contents.
- **`engine`:** MIDI clock in or Link needs an external clock source first.
- **`control`:** accepts requests from client kind `hardware` (named by mapping id) in-process; exposes the registry (ids, `params`, `momentary`, `effect`, `job`, `heavy`, `paths`, `workspaces`) to the loader; mapping 1.1 binds any registry id, so control's list of ids for mappings is not closed (`deck.load_selected` takes `params.deck`, a number or `{"$from": "mapping.focus"}` resolved by hardware before sending; `deck: focused` no longer exists).
