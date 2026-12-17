# Controller mapping format

Contract owner: `hardware`. Status: **Contract v1 (reviewed: no)**. Machine-readable form: [`schemas/mapping.schema.json`](../schemas/mapping.schema.json); fixtures in `schemas/fixtures/mapping/`. Validate with `node scripts/contracts/check.mjs mapping`.

A mapping is a plain, shareable JSON file that connects one controller's MIDI messages to the engine's **control paths**, and the engine's state back to the controller's lights, meters and displays. Declarative in the spirit of Mixxx's XML+JS mappings, with no code. A mapping never touches audio state directly: it writes control paths (`control.set`) and reads them for feedback (`state.subscribe`, one subscription `id` per mapping instance); see [addressable controls](engine-protocol.md#addressable-controls-mapping). The catalog (`schemas/fixtures/engine-control-paths/valid/catalog.json`) is the one list of names. The schema's path patterns are derived from it, and a loader test must expand the catalog (52 catalog entries, 636 concrete paths today) and check the two agree.

v1 is **MIDI only**. HID, handshake scripts and NRPN are not in v1; a mapping needing them waits for a later `schema` version. Unknown keys (including `hid`) are rejected.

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
| `schema` | yes | `1`. |
| `id` | yes | Reverse-domain id, same pattern as a plugin id, at most 40 characters (it forms part of the engine subscription id). |
| `name`, `version` | yes | Display name; semver. |
| `author`, `description` | no | Free text. |
| `match` | yes | Device matching. |
| `init`, `reset` | no | Messages sent on connect / on unload. |
| `inputs` | yes | Base binding set. |
| `layers` | no | Alternate binding sets while a modifier is active. |
| `outputs` | no | Feedback bindings. |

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
- **sysex** is uppercase hex `F0 ... F7` with data bytes 00-7F. Inputs: `??` matches any data byte, `vv` captures the value byte (position `v/127`). Outputs: `vv` is the 7-bit value, `tt` the ASCII bytes of a `text` output. At most one `vv`/`tt` per message.

## Input bindings

```json
{ "on": "midi:cc14:ch1:0x07", "control": "deck.1.fader", "scale": { "curve": "log" }, "takeover": "pickup" }
```

`control` is a concrete **writable** (`wo` or `rw`) catalog path with placeholders expanded (`deck.2.stem.drums.gain`); a 4-deck controller lists its four decks. Commands that are not controls (loading, browsing, recording setup) are not reachable from mappings in v1.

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
- **Jog** has no special syntax: the wheel is a `relative` encoder on `deck.N.jog` (the engine scratches while `deck.N.jog.touch` is true, bends pitch otherwise); the touch sensor is a `note` on `deck.N.jog.touch`; shifted jog is `deck.N.jog.search` in a layer. Tune feel with `sensitivity`.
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

`maxRateHz` (default 30, max 60) caps the send rate; intermediate values are dropped, never the latest. A message is sent only when its bytes changed. There is no blink or palette primitive: use several outputs over different states (for example `deck.N.beat.phase` with a `scale`). `init` (in order on connect, before feedback) and `reset` (on unload or quit) carry handshakes and all-lights-off: `{ "to": "...", "value": 0 }`; `value` is required unless the message is fully literal.

## Learn mode

Learn writes the same plain files.

1. The UI opens learn for a **target control path** from the catalog browser (writable for an input, readable for an output) on a connected device.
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

Sync is **device settings, not mapping entries**; v1 mappings neither bind nor consume it.

- **MIDI clock in:** a device chosen as clock source in settings has its 0xF8 ticks (24 per quarter note) turned into a smoothed BPM, plus start/stop/continue. **MIDI clock out** and **Ableton Link** are likewise per-session settings.
- The engine's control catalog has no external-tempo or transport-sync path, so clock and Link cannot drive the engine until the engine owner adds one; this contract does not invent it. Mappings still control each deck's own `deck.N.sync` and light from `deck.N.sync.locked`.

## Mapping as an extension point

A mapping ships as data in a plugin: manifest `extensionPoints` includes `mapping` and its `mapping` section lists `files: [{ "path": "mappings/controller.json", "device": "Example DJ-2" }]` ([plugin API](plugin-api.md)). `device` is a display label for the picker; matching always uses the file's own `match`. Mapping files need no permissions and no process. Shipped mappings are built-in plugins of the same kind under `mappings/`. The mapping `id` is independent of the plugin id; if two sources provide one `id`, the higher `version` wins and the other is shown as shadowed.

## Shipped mappings

- **Mint virtual controller** (`org.mint.mapping.virtual-controller`): a software two-deck controller (channel = deck, ch16 = mixer) for CI trace replay and development without hardware. Fixture: `schemas/fixtures/mapping/valid/virtual-controller.json`.
- **Generic 2-channel example** (`org.mint.mapping.generic-2ch`): covers every binding feature; matches no real device. Fixture: `schemas/fixtures/mapping/valid/generic-2ch.json`.
- **Pioneer DDJ-400: not shipped.** It needs the manufacturer's MIDI message list verified against a real unit, which has not been done (no hardware, and message numbers are not guessed). It is the first real mapping to write once a unit is available, from Pioneer DJ's published chart, not from GPL Mixxx files.

## Validation

Every error is a JSON pointer plus a reason (`/inputs/3/on: midi number 0x80 out of range 0..127`); the file is rejected whole and nothing is applied.

| Rule | Where |
| --- | --- |
| Unknown keys, wrong types, `schema` other than 1 | schema |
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
| Duplicate JSON object keys; file over 1 MiB | loader |

## What consumers need

- **`hardware` loader:** the two path patterns from the schema plus a test expanding the catalog; the loader-time rules above; replay of recorded byte traces against the `valid/` fixtures.
- **`ui`:** a mapping picker (id, name, version, matched device, shadowed or failed state), a learn dialog (target path in, entry out), an editor over the plain file, appear/disappear notices, and the catalog browser for targets. Clock-source and per-device pin settings are UI state, not file contents.
- **`engine`:** nothing new for mappings; MIDI clock or Link sync needs an external tempo/transport path first.
