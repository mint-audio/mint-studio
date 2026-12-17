import { serve } from "@mint-studio/plugin-sdk";
import { LocalLibrary } from "./library.ts";

const library = new LocalLibrary();

serve((host) => {
  // Notifications are not awaited by the SDK, so requests wait for the latest grant to be applied.
  let applied: Promise<void> = Promise.resolve();
  const grant = (folders: string[]) => (applied = applied.then(() => apply(folders)));
  const apply = async (folders: string[]) => {
    await library.configure(folders);
    if (library.skipped.length > 0) host.status({ state: "degraded", message: `Cannot read: ${library.skipped.join(", ")}.` });
    else host.status({ state: "ready" });
  };
  return {
    initialize: async ({ folders }) => {
      await grant(folders);
      return { capabilities: ["browse", "search", "metadata", "resolve"] };
    },
    "folders.changed": ({ folders }) => grant(folders),
    "auth.state": async () => {
      await applied;
      return { state: library.signedIn ? "signed-in" : "signed-out" };
    },
    "library.list": async ({ node, cursor, limit }) => (await applied, library.list(node, cursor, limit)),
    "library.search": async ({ query, cursor, limit }) => (await applied, library.search(query, cursor, limit)),
    "track.get": async ({ id }) => (await applied, library.get(id)),
    "track.resolve": async ({ id }) => (await applied, library.resolve(id)),
  };
});
