import { PluginError } from "@mint-studio/plugin-sdk";
import type { Host } from "@mint-studio/plugin-sdk";

export interface Response {
  status: number;
  headers: Record<string, string>;
  body: string;
}

/** Reads Mint's `/api/v1` through the host, which attaches the signed-in member's bearer token; the plugin never holds one. */
export class MintClient {
  #base: string | undefined;
  readonly #host: Pick<Host, "fetch">;

  constructor(host: Pick<Host, "fetch">) {
    this.#host = host;
  }

  /** The server URL as entered in settings, without a trailing slash. */
  get base(): string {
    if (!this.#base) throw new PluginError("unavailable", "Enter your Mint server URL in the plugin settings.");
    return this.#base;
  }

  configure(serverUrl: unknown) {
    this.#base = undefined;
    if (serverUrl === undefined || serverUrl === "") return;
    let url: URL;
    try {
      url = new URL(String(serverUrl));
    } catch {
      throw new PluginError("invalid_params", `"${String(serverUrl)}" is not a server URL.`);
    }
    if (url.protocol !== "https:" && url.protocol !== "http:") throw new PluginError("invalid_params", "The server URL must start with https:// (or http:// on a local network).");
    this.#base = `${url.origin}${url.pathname.replace(/\/+$/, "")}`;
  }

  /** The `/api/v1` URL of a track's audio, as the host streams it with the bearer token. */
  audioUrl(id: string): string {
    return `${this.base}/api/v1/tracks/${id}/audio`;
  }

  /** Asks for the first byte of a track's audio. Resolves with the status for any HTTP answer; only the host's own failures (unauthenticated, unreachable) throw. */
  async probeAudio(id: string): Promise<number> {
    const response = await this.#host.fetch({ url: this.audioUrl(id), httpMethod: "GET", headers: { range: "bytes=0-0" }, auth: "host-bearer", maxBytes: 4096 });
    return response.status;
  }

  /** GET `/api/v1{path}` and parse the JSON body. Failures keep their meaning: 404 is `not_found`, 429 `rate_limited`, the rest `unavailable`. */
  async get(path: string, query: Record<string, string | number> = {}): Promise<unknown> {
    const params = new URLSearchParams(Object.entries(query).map(([k, v]) => [k, String(v)]));
    const url = `${this.base}/api/v1${path}${params.size > 0 ? `?${params}` : ""}`;
    const response = await this.#host.fetch({ url, httpMethod: "GET", headers: { accept: "application/json" }, auth: "host-bearer" });
    if (response.status >= 200 && response.status < 300) {
      try {
        return JSON.parse(response.body);
      } catch {
        throw new PluginError("unavailable", "The Mint server sent a reply that is not JSON.");
      }
    }
    throw failure(response);
  }
}

/** The message in Mint's `{"error": {"status", "code", "message"}}` body, when there is one. */
function mintMessage(body: string): string | undefined {
  try {
    const message = (JSON.parse(body) as { error?: { message?: unknown } }).error?.message;
    return typeof message === "string" && message ? message : undefined;
  } catch {
    return undefined;
  }
}

function failure({ status, headers, body }: Response): PluginError {
  const detail = mintMessage(body);
  const say = (fallback: string) => detail ?? fallback;
  if (status === 401) return new PluginError("unauthenticated", say("Sign in to Mint again."));
  if (status === 403) return new PluginError("permission_denied", say("This Mint sign-in may not read the library."));
  if (status === 404) return new PluginError("not_found", say("Mint does not have that."));
  if (status === 429) {
    const wait = Number(Object.entries(headers).find(([name]) => name.toLowerCase() === "retry-after")?.[1]);
    return new PluginError("rate_limited", say("Mint is limiting requests."), Number.isFinite(wait) && wait > 0 ? { retryAfterSec: Math.ceil(wait) } : {});
  }
  return new PluginError("unavailable", say(`The Mint server answered ${status}.`));
}
