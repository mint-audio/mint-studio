import { PluginError } from "@mint-studio/plugin-sdk";
import type { Resolved } from "@mint-studio/plugin-sdk";
import { MintClient } from "./client.ts";
import { MintLibrary } from "./library.ts";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export const NO_AUDIO = "This Mint server cannot send audio to Mint Studio yet, so you can browse your library but not load songs. Update Mint to a version with GET /api/v1/tracks/{id}/audio.";

/** Mint's bearer-token audio endpoint `GET /api/v1/tracks/{id}/audio`, which older Mint servers do not have. */
export class MintAudio {
  readonly #client: MintClient;
  readonly #library: MintLibrary;
  #supported: boolean | undefined;

  constructor(client: MintClient, library: MintLibrary) {
    this.#client = client;
    this.#library = library;
  }

  /** Forget what the server was found to support, after a sign-in change or new settings. */
  forget() {
    this.#supported = undefined;
  }

  /**
   * Whether the server serves audio, found by asking for one byte of a song from the library: 200/206 means yes, and 404, 401 or 403 mean the endpoint is missing
   * (the library itself just answered, so the session and the song are fine). Undefined when the library is empty; any other answer is an error, not a "no".
   */
  async supported(): Promise<boolean | undefined> {
    if (this.#supported !== undefined) return this.#supported;
    const sample = await this.#library.sampleTrackId();
    if (sample === undefined) return undefined;
    let status: number;
    try {
      status = await this.#client.probeAudio(sample);
    } catch (error) {
      if (!(error instanceof PluginError) || error.code !== "unauthenticated") throw error;
      status = 401;
    }
    if (status >= 200 && status < 300) return (this.#supported = true);
    if (status === 401 || status === 403 || status === 404) return (this.#supported = false);
    throw new PluginError("unavailable", `The Mint server answered ${status} when asked for audio.`);
  }

  async resolve(id: string): Promise<Resolved> {
    if (!UUID.test(id)) throw new PluginError("not_found", "Mint has no song with that id.");
    if ((await this.supported()) === false) throw new PluginError("unsupported", NO_AUDIO);
    return { kind: "url", url: this.#client.audioUrl(id), auth: "host-bearer" };
  }
}
