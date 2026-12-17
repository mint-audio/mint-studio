import { PluginError, serve } from "../src/index.ts";

// A plugin run as a real child process by test/stdio.test.ts.
serve((host) => ({
  initialize: () => ({ capabilities: ["browse", "search"] }),
  "library.search": async ({ query }) => {
    if (query === "fetch") {
      const response = await host.fetch({ url: "https://example.com/x", auth: "host-bearer" });
      return { tracks: [{ id: "1", title: response.body, artist: String(response.status) }] };
    }
    if (query === "rate") throw new PluginError("rate_limited", "Slow down.", { retryAfterSec: 3 });
    throw new Error("boom");
  },
}));
