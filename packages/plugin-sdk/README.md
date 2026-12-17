# @mint-studio/plugin-sdk

Write a Mint Studio source plugin for plugin API v1 (`docs/plugin-api.md`). The SDK has TypeScript types for every method, a stdio JSON-RPC server (`serve`) and an in-process test harness (`@mint-studio/plugin-sdk/testing`).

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

## Test

```sh
npm --prefix packages/plugin-sdk test
```

This builds, then runs the contract tests (every valid exchange fixture in `schemas/fixtures/source-plugin-rpc` through the harness and validated against the schema) and a real stdio child-process test. In a plugin's own tests, `harness` from `@mint-studio/plugin-sdk/testing` runs handlers in-process with a stubbed `fetch`.
