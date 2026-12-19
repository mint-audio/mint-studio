# Commands, CLI and MCP (`control`)

> The command registry every action goes through, the mint command-line tool and the MCP server for scripting and AI assistants.

## Boundaries

- Owns the command registry (`registry.json`, embedded in `crates/control`), the `Executor` every action runs through (validation, permissions, Booth rules, undo, scripts, jobs), the control channel (127.0.0.1, token) the app shell starts, the `mint` CLI (`apps/cli`) and the MCP server (`mint mcp`).
- Commands are thin: each calls its owner's API (engine commands, library functions, analysis and stems queues, automix) and passes the owner's error through as `failed` with `domain` and `domain_code`. Behaviour belongs to the owner's contract.
- Does not own menus, palette, keymap UI or hold-to-confirm (`ui`), controller mappings (`hardware`, which binds registry ids) or scheduling of engine commands (`automix`).

## Invariants

- Every user-visible action has one stable command id; ids are never renamed, reused or given a new meaning. `revision` grows when commands or optional params are added; params never lose or tighten fields within schema version 1.
- Every request is validated against its entry's `params` before anything runs; `dry_run` runs checks only. A `read` is never undoable, heavy or music-stopping.
- `engine` scope never runs headless. When an app answers, every CLI command runs in the app (one owner of GPU, queues and undo).
- In Booth, remote clients are refused engine/app writes and heavy work unless `allow_live`; switching workspace never interrupts audio or cancels jobs.
- MCP is read-only without `--allow-write`; path params must lie inside the client's grants after resolving symlinks. The channel binds 127.0.0.1 only, its port file is user-readable only, and the audit log never records params.
- Scripts validate every line before running any and are atomic: a failing line reverts the whole script.

## Entry points and gotchas

- Start with `docs/control.md`; the shipped registry is the valid fixture `schemas/fixtures/control-registry/valid/registry.json`, and the document's table must equal it.
- A new action needs a registry entry first (contract), then the executor binding; `calls` names the owner's function (`library:<function>`, `engine:<cmd>`), so owner renames break it.
- `--json` output is exactly one `control-response` per line; stdout of `mint mcp` carries only protocol. Exit codes 0/1/2 are part of the contract.

<!-- agents:generated:start — do not edit below; run `npm run agents:sync` -->

## Generated map

- **Scope:** The command registry every action goes through, the mint command-line tool and the MCP server for scripting and AI assistants
- **Depends on (their contracts land first):** [`engine`](engine.md), [`library`](library.md), [`analysis`](analysis.md), [`stems`](stems.md), [`automix`](automix.md)
- **Depended on by:** [`ui`](ui.md)
- **Read before editing:** [docs/control.md](../../docs/control.md)
- **Contracts owned:** Command registry, CLI and MCP tools ([docs/control.md](../../docs/control.md))

### Owned files (115)

- `apps/cli/` `Cargo.toml`
- `apps/cli/src/` `cli.rs`, `human.rs`, `main.rs`, `resolve.rs`, `session.rs`, `subcommands.rs`
- `apps/cli/tests/cli/` `channel.rs`, `library.rs`, `main.rs`, `mcp.rs`, `render.rs`, `script.rs`, `support.rs`
- `crates/control/` `Cargo.toml`, `build.rs`
- `crates/control/src/` `backend.rs`, `client.rs`, `events.rs`, `executor.rs`, `jobs.rs`, `lib.rs`, `mcp.rs`, `protocol.rs`, `registry.rs`, `schemas.rs`
- `crates/control/src/channel/` `client.rs`, `framing.rs`, `mod.rs`, `port_file.rs`, `server.rs`
- `crates/control/src/headless/` `facts.rs`, `jobs.rs`, `library.rs`, `mod.rs`, `ops.rs`, `render.rs`, `stems.rs`
- `crates/control/tests/control/` `channel.rs`, `docs.rs`, `executor.rs`, `main.rs`, `mcp.rs`, `registry.rs`, `support.rs`
- `docs/` `control.md`
- `schemas/` `control-channel.schema.json`, `control-command.schema.json`, `control-error-code.schema.json`, `control-inspect.schema.json`, `control-port-file.schema.json`, `control-registry.schema.json`, `control-request.schema.json`, `control-response.schema.json`
- `schemas/fixtures/control-channel/invalid/` `hello-ui-client.json`, `hello-without-token.json`, `request-without-id.json`, `subscribe-unknown.json`, `unknown-type.json`
- `schemas/fixtures/control-channel/valid/` `closing.json`, `event.json`, `hello-mcp.json`, `request.json`, `response.json`, `subscribe.json`, `welcome.json`
- `schemas/fixtures/control-command/invalid/` `bad-calls.json`, `ctrl-mod.json`, `engine-headless.json`, `escape-shortcut.json`, `job-undoable.json`, `momentary-without-action.json`, `no-namespace-dot.json`, `params-open.json`, `read-undoable.json`, `unknown-namespace.json`
- `schemas/fixtures/control-command/valid/` `deck-cue-momentary.json`, `job-with-paths.json`, `library-read-no-params.json`, `rate-selection-key.json`
- `schemas/fixtures/control-error-code/invalid/` `engine-code.json`
- `schemas/fixtures/control-error-code/valid/` `failed.json`, `refused-live.json`
- `schemas/fixtures/control-inspect/invalid/` `deck-five.json`, `no-ran.json`, `output-no-rate.json`, `pad-empty-state.json`
- `schemas/fixtures/control-inspect/valid/` `attached.json`, `headless.json`
- `schemas/fixtures/control-port-file/invalid/` `host-field.json`, `privileged-port.json`, `short-token.json`
- `schemas/fixtures/control-port-file/valid/` `port.json`
- `schemas/fixtures/control-registry/invalid/` `empty.json`, `no-revision.json`, `pad-key-outside-block.json`
- `schemas/fixtures/control-registry/valid/` `minimal.json`, `registry.json`
- `schemas/fixtures/control-request/invalid/` `bad-id.json`, `extra-field.json`, `no-command.json`, `v2.json`
- `schemas/fixtures/control-request/valid/` `channel-dry-run.json`, `detached-job.json`, `no-params.json`, `run-c.json`
- `schemas/fixtures/control-response/invalid/` `domain-code-on-refusal.json`, `failed-without-domain.json`, `ok-without-result.json`, `unknown-code.json`
- `schemas/fixtures/control-response/valid/` `domain-error.json`, `job-detached.json`, `ok.json`, `refused-live.json`, `script-line.json`

### Validate

```bash
cargo test -p mint-studio-control -p mint-studio-cli
```

<!-- agents:generated:end -->
