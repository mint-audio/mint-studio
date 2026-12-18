# @mint-studio/plugin-sdk

Write a Mint Studio source plugin for plugin API v1, revision 1 (`docs/plugin-api.md`). The SDK has TypeScript types for every method, a stdio JSON-RPC server (`serve`) and an in-process test harness (`@mint-studio/plugin-sdk/testing`).

## Build

The package is consumed as built JavaScript with type declarations (`dist/`), not as TypeScript source.

```sh
npm --prefix packages/plugin-sdk install   # also builds, through the `prepare` script
npm --prefix packages/plugin-sdk run build # rebuild after changing src/
```

A plugin that depends on it with `"@mint-studio/plugin-sdk": "file:../../packages/plugin-sdk"` needs `dist/` to exist first; run the build above before building or testing the plugin. Bundle the SDK into the plugin's entry file (for example with esbuild) so the plugin directory is self-contained.

## Use

```ts
import { serve, PluginError } from "@mint-studio/plugin-sdk";

serve((host) => ({
  initialize: ({ settings, folders }) => ({ capabilities: ["browse", "search"] }),
  "folders.changed": ({ folders }) => { /* the full new list of granted roots */ },
  "library.search": async ({ query, limit }) => {
    const reply = await host.fetch({ url: "https://example.com/search?q=" + encodeURIComponent(query) });
    if (reply.status !== 200) throw new PluginError("unavailable", "The server did not answer.");
    return { tracks: [] };
  },
}));
```

- Never write to stdout yourself. It carries the protocol; the host treats anything else as a protocol violation. Log with `host.log`.
- Network access goes through `host.fetch` (`http.fetch`): the host checks `permissions.network`, attaches credentials for `auth: "host-bearer"` and applies size and time limits.
- `initialize` receives the granted folder roots in `folders`; `folders.changed` sends the full new list.

## Revisions

`serve` negotiates `apiRevision` for you: it answers the lower of `API_REVISION` (or the `apiRevision` your `initialize` handler returns, if lower) and the host's, and only when the host sent one; `host.apiRevision` holds the result. With a host at revision 0 it withholds the `index` and `locate` capabilities, removes the revision 1 Track fields (`genre`, `year`, …, `artworkEmbedded`, `contentChangeToken`) from `track.get`, `library.search` and `library.list` answers, drops the id lists from `host.libraryChanged({ added, changed, removed })`, and answers `unsupported` to `track.artwork`, `track.locate` and `library.scan`. Write handlers for revision 1; they keep working with an older host.

Helpers for the revision 1 methods:

- `artworkResult(bytes)` builds the `track.artwork` answer from the cover bytes in the tags, and throws `not_found` for a cover that is not JPEG, PNG or WebP or is over 4 MiB.
- `resolveInRoots(folders, path)` checks a `track.locate` path (or your own `Resolved.file.path`) against the granted roots without following links out of them: `permission_denied` outside every root, `not_found` for a missing file inside one, otherwise `{ root, relative, real }`.

## Test

```sh
npm --prefix packages/plugin-sdk test
```

This builds, then runs the contract tests (every valid exchange fixture in `schemas/fixtures/source-plugin-rpc` through the harness and validated against the schema) and a real stdio child-process test. In a plugin's own tests, `harness` from `@mint-studio/plugin-sdk/testing` runs handlers in-process with a stubbed `fetch`. `h.initialize()` sends `initialize` as the current host does; `h.initialize({ apiRevision: null })` acts as a revision 0 host, to test your plugin against an older Studio. `test/revision.test.ts` covers the negotiation.
