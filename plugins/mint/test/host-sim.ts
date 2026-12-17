// A stand-in for the Studio host's side of Mint sign-in: OIDC with PKCE against the mock, token brokering, and `http.fetch` with
// `auth: "host-bearer"`. The real host is crates/plugin-host; this keeps the plugin tests honest about what the plugin never sees.
import { createHash, randomBytes } from "node:crypto";
import { PluginError } from "@mint-studio/plugin-sdk";
import type { HttpFetchParams, HttpFetchResult } from "@mint-studio/plugin-sdk";

interface Tokens {
  access: string;
  refresh: string;
}

export class SimulatedHost {
  readonly #server: string;
  #tokens: Tokens | undefined;
  #clientId = "";
  /** Every Authorization header value the host sent, so tests can prove the plugin never supplied one. */
  readonly sentAuthorization: (string | null)[] = [];

  constructor(serverUrl: string) {
    this.#server = serverUrl;
  }

  async #token(form: Record<string, string>): Promise<Tokens | undefined> {
    const response = await fetch(`${this.#server}/oauth/token`, { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" }, body: new URLSearchParams(form) });
    if (!response.ok) return undefined;
    const body = (await response.json()) as { access_token: string; refresh_token: string };
    return { access: body.access_token, refresh: body.refresh_token };
  }

  /** Registers a public client and signs the fictional member in with PKCE S256 and a loopback redirect. */
  async signIn() {
    const redirect = "http://127.0.0.1/callback";
    const registered = await fetch(`${this.#server}/oauth/register`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ redirect_uris: [redirect], token_endpoint_auth_method: "none", client_name: "Mint Studio test" }),
    });
    this.#clientId = ((await registered.json()) as { client_id: string }).client_id;
    const verifier = randomBytes(32).toString("base64url");
    const state = randomBytes(8).toString("hex");
    const authorize = new URL(`${this.#server}/oauth/authorize`);
    authorize.search = new URLSearchParams({
      response_type: "code",
      client_id: this.#clientId,
      redirect_uri: redirect,
      scope: "openid profile library.read",
      state,
      code_challenge: createHash("sha256").update(verifier).digest("base64url"),
      code_challenge_method: "S256",
    }).toString();
    const back = new URL((await fetch(authorize, { redirect: "manual" })).headers.get("location") ?? "");
    if (back.searchParams.get("state") !== state || back.searchParams.get("iss") !== this.#server) throw new Error("state or iss mismatch");
    this.#tokens = await this.#token({ grant_type: "authorization_code", client_id: this.#clientId, code: back.searchParams.get("code") ?? "", redirect_uri: redirect, code_verifier: verifier });
    if (!this.#tokens) throw new Error("sign-in failed");
  }

  signOut() {
    this.#tokens = undefined;
  }

  /** `http.fetch`: only the server the user configured; `host-bearer` adds the token, refreshing once on a 401. */
  fetch = async (params: HttpFetchParams): Promise<HttpFetchResult> => {
    if (!params.url.startsWith(`${this.#server}/`)) throw new PluginError("permission_denied", `${params.url} is not in permissions.network.`);
    for (const name of Object.keys(params.headers ?? {})) {
      if (/^(authorization|cookie|proxy-authorization)$/i.test(name)) throw new PluginError("invalid_params", `The plugin may not set ${name}.`);
    }
    const send = async () => {
      const headers = new Headers(params.headers);
      if (params.auth === "host-bearer") {
        if (!this.#tokens) throw new PluginError("unauthenticated", "Sign in to Mint.");
        headers.set("authorization", `Bearer ${this.#tokens.access}`);
      }
      this.sentAuthorization.push(headers.get("authorization"));
      const response = await fetch(params.url, { method: params.httpMethod ?? "GET", headers, body: params.body }).catch((error: unknown) => {
        throw new PluginError("unavailable", `Cannot reach the server: ${String(error)}`);
      });
      return { status: response.status, headers: Object.fromEntries(response.headers), body: await response.text() };
    };
    let result = await send();
    if (result.status === 401 && params.auth === "host-bearer" && this.#tokens) {
      const renewed = await this.#token({ grant_type: "refresh_token", client_id: this.#clientId, refresh_token: this.#tokens.refresh });
      if (!renewed) {
        this.#tokens = undefined;
        throw new PluginError("unauthenticated", "Your Mint session ended. Sign in again.");
      }
      this.#tokens = renewed;
      result = await send();
      if (result.status === 401) throw new PluginError("unauthenticated", "Your Mint session ended. Sign in again.");
    }
    return result;
  };
}
