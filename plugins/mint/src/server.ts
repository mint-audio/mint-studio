import { serve } from "@mint-studio/plugin-sdk";
import type { AccountState } from "@mint-studio/plugin-sdk";
import { PluginError } from "@mint-studio/plugin-sdk";
import { MintAudio, NO_AUDIO } from "./audio.ts";
import { MintClient } from "./client.ts";
import { MintLibrary } from "./library.ts";
import { record, text } from "./wire.ts";

serve((host) => {
  const client = new MintClient(host);
  const library = new MintLibrary(client);
  const audio = new MintAudio(client, library);
  let announced: AccountState["state"] | undefined;

  const configure = (settings: Record<string, string | number | boolean>) => {
    client.configure(settings.serverUrl);
    library.forget();
    audio.forget();
  };

  return {
    initialize: async ({ settings }) => {
      configure(settings);
      // The capability list can only shrink after initialize. When signed in and the server lacks the audio endpoint, drop `resolve`;
      // when that cannot be told yet (signed out, empty library, server unreachable) keep it and answer `unsupported` later.
      const audioKnown = await audio.supported().catch(() => undefined);
      if (audioKnown === false) host.status({ state: "degraded", message: NO_AUDIO });
      return { capabilities: audioKnown === false ? ["browse", "search", "metadata", "likes.read"] : ["browse", "search", "metadata", "resolve", "likes.read"] };
    },
    "auth.configure": ({ settings }) => {
      configure(settings);
      return {};
    },
    "auth.changed": ({ state }) => {
      announced = state;
      audio.forget();
      if (state !== "signed-in") library.forget();
    },
    "auth.state": async (): Promise<AccountState> => {
      try {
        const me = record(await client.get("/me"), "account");
        return { state: "signed-in", account: { id: text(me.id, "account id"), name: text(me.name, "account name") } };
      } catch (error) {
        if (error instanceof PluginError && error.code === "unauthenticated") return { state: announced === "expired" ? "expired" : "signed-out" };
        throw error;
      }
    },
    "library.list": ({ node, cursor, limit }) => library.list(node, cursor, limit),
    "library.search": ({ query, cursor, limit }) => library.search(query, cursor, limit),
    "track.get": ({ id }) => library.get(id),
    "track.resolve": async ({ id }) => {
      try {
        return await audio.resolve(id);
      } catch (error) {
        if (error instanceof PluginError && error.code === "unsupported") host.status({ state: "degraded", message: NO_AUDIO });
        throw error;
      }
    },
  };
});
