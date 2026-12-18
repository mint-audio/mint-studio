import { serve } from "@mint-studio/plugin-sdk";
import { LocalLibrary } from "./library.ts";

// The host gives a plugin with the `plugin-data` permission its private folder in this variable; the index lives there.
const library = await LocalLibrary.open(process.env.MINT_STUDIO_PLUGIN_DATA || undefined, {
  changed: (change) => server.host.libraryChanged(change),
  unreadable: (folders) => {
    if (folders.length > 0) server.host.status({ state: "degraded", message: `Cannot read: ${folders.join(", ")}.` });
    else server.host.status({ state: "ready" });
  },
  log: (level, message) => server.host.log({ level, message }),
});

const server = serve(() => {
  // Notifications are not awaited by the SDK, so requests wait for the latest grant to be applied.
  let applied: Promise<void> = Promise.resolve();
  const grant = (folders: string[]) => (applied = applied.then(() => library.configure(folders)));
  return {
    initialize: async ({ folders }) => {
      await grant(folders);
      return { capabilities: ["browse", "search", "metadata", "resolve", "index", "locate"] };
    },
    "folders.changed": ({ folders }) => grant(folders),
    "auth.state": async () => {
      await applied;
      return { state: library.signedIn ? "signed-in" : "signed-out" };
    },
    "library.list": async ({ node, cursor, limit }) => (await applied, library.list(node, cursor, limit)),
    "library.search": async ({ query, cursor, limit }) => (await applied, library.search(query, cursor, limit)),
    "library.scan": async ({ cursor, since, limit }) => (await applied, library.scan(cursor, since, limit)),
    "track.get": async ({ id }) => (await applied, library.get(id)),
    "track.resolve": async ({ id }) => (await applied, library.resolve(id)),
    "track.artwork": async ({ id }) => (await applied, library.artwork(id)),
    "track.locate": async ({ path }) => (await applied, library.locate(path)),
    shutdown: async () => {
      await library.close();
      return {};
    },
  };
});
void server.closed.then(() => library.close());
