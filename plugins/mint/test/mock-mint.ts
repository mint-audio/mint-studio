// MOCK of a Mint server for tests, adapted from spikes/oidc/mock-mint.mjs. Fictional account and fixtures only.
// OAuth follows docs/sign-in-with-mint.md; /api/v1 serves the recorded fictional documents in fixtures/, shaped like the
// documents Mint's api-rs returns (see README.md "Fields used"). `audio` turns on the endpoint Mint Studio asks of Mint
// (docs/mint-core-requirements.md): `GET /api/v1/tracks/{id}/audio`, bearer, Range. Off, the route does not exist, as on Mint today.
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";

const fixtures = new URL("fixtures/", import.meta.url);
const sha = (s: string) => createHash("sha256").update(s).digest("base64url");
const rnd = (prefix: string) => prefix + randomBytes(24).toString("base64url");

export interface Failure {
  status: number;
  headers?: Record<string, string>;
  body?: string;
}

export interface MockMint {
  url: string;
  /** Paths (with query) of every /api/v1 request, in order. */
  requests: string[];
  /** Answers the next /api/v1 request with this failure instead of the fixture. */
  failNext(failure: Failure): void;
  /** Ends every access token now; refresh tokens keep working. */
  expireAccessTokens(): void;
  close(): Promise<void>;
}

/** Stand-in bytes for a track's file; not audio. */
export const AUDIO = Buffer.from(Array.from({ length: 3000 }, (_, i) => i % 251));
export const AUDIO_TYPE = "audio/flac";

export async function startMockMint({ audio = false }: { audio?: boolean } = {}): Promise<MockMint> {
  const clients = new Map<string, { redirect: string }>();
  const codes = new Map<string, { client: string; challenge: string }>();
  const tokens = new Map<string, { refresh: boolean; scope: string; expires: number; used: boolean }>();
  const requests: string[] = [];
  const failures: Failure[] = [];

  const server = http.createServer(async (req, res) => {
    const origin = `http://${req.headers.host}`;
    const url = new URL(req.url ?? "/", origin);
    const json = (status: number, body: unknown, headers: Record<string, string> = {}) => {
      res.writeHead(status, { "content-type": "application/json", ...headers });
      res.end(JSON.stringify(body));
    };
    const mintError = (status: number, code: string, message: string) => json(status, { error: { status, code, message } });
    const form = async () => {
      const chunks: Buffer[] = [];
      for await (const chunk of req) chunks.push(chunk as Buffer);
      return new URLSearchParams(Buffer.concat(chunks).toString());
    };

    if (url.pathname === "/.well-known/openid-configuration") {
      return json(200, {
        issuer: origin,
        authorization_endpoint: `${origin}/oauth/authorize`,
        token_endpoint: `${origin}/oauth/token`,
        registration_endpoint: `${origin}/oauth/register`,
        code_challenge_methods_supported: ["S256"],
        token_endpoint_auth_methods_supported: ["none"],
        authorization_response_iss_parameter_supported: true,
      });
    }
    if (url.pathname === "/oauth/register" && req.method === "POST") {
      const body = JSON.parse(Buffer.concat(await collect(req)).toString()) as { redirect_uris: string[] };
      const id = rnd("mint-app-");
      clients.set(id, { redirect: body.redirect_uris[0] ?? "" });
      return json(201, { client_id: id, redirect_uris: body.redirect_uris, token_endpoint_auth_method: "none" });
    }
    if (url.pathname === "/oauth/authorize") {
      const q = url.searchParams;
      const client = clients.get(q.get("client_id") ?? "");
      if (!client || q.get("code_challenge_method") !== "S256") return json(400, { error: "invalid_request" });
      const code = rnd("c_");
      codes.set(sha(code), { client: q.get("client_id") ?? "", challenge: q.get("code_challenge") ?? "" });
      const back = new URL(q.get("redirect_uri") ?? "");
      back.searchParams.set("code", code);
      back.searchParams.set("state", q.get("state") ?? "");
      back.searchParams.set("iss", origin);
      res.writeHead(302, { location: back.href });
      return res.end();
    }
    if (url.pathname === "/oauth/token" && req.method === "POST") {
      const f = await form();
      const issue = (scope: string) => {
        const access = rnd("mnto_");
        const refresh = rnd("mntr_");
        tokens.set(sha(access), { refresh: false, scope, expires: Date.now() + 3600_000, used: false });
        tokens.set(sha(refresh), { refresh: true, scope, expires: Date.now() + 90 * 86_400_000, used: false });
        return { access_token: access, token_type: "Bearer", expires_in: 3600, refresh_token: refresh, scope };
      };
      if (f.get("grant_type") === "authorization_code") {
        const key = sha(f.get("code") ?? "");
        const record = codes.get(key);
        codes.delete(key);
        if (!record || record.client !== f.get("client_id") || sha(f.get("code_verifier") ?? "") !== record.challenge) return json(400, { error: "invalid_grant" });
        return json(200, issue("openid profile library.read"));
      }
      const refresh = tokens.get(sha(f.get("refresh_token") ?? ""));
      if (f.get("grant_type") !== "refresh_token" || !refresh?.refresh || refresh.used) return json(400, { error: "invalid_grant" });
      refresh.used = true; // rotating, single use
      return json(200, issue(refresh.scope));
    }

    if (!url.pathname.startsWith("/api/v1/")) return mintError(404, "not_found", "No such route.");
    const bearer = /^Bearer (.+)$/.exec(req.headers.authorization ?? "")?.[1];
    const token = bearer ? tokens.get(sha(bearer)) : undefined;
    if (!token || token.refresh || token.expires < Date.now()) return mintError(401, "unauthorized", "Sign in again.");
    requests.push(`${url.pathname}${url.search}`);
    const failure = failures.shift();
    if (failure) {
      res.writeHead(failure.status, { "content-type": "application/json", ...failure.headers });
      return res.end(failure.body ?? JSON.stringify({ error: { status: failure.status, code: "error", message: `Mint says ${failure.status}.` } }));
    }

    const route = url.pathname.slice("/api/v1".length);
    const page = url.searchParams.get("page") ?? "0";
    const send = (name: string, fallback?: unknown) => {
      try {
        return json(200, JSON.parse(readFileSync(new URL(name, fixtures), "utf8")));
      } catch {
        return fallback === undefined ? mintError(404, "not_found", "Nothing there.") : json(200, fallback);
      }
    };
    if (route === "/me") return send("me.json");
    if (route === "/me/playlists") return send("playlists.json");
    if (route === "/me/likes") return send(`likes-${page}.json`);
    const playlist = /^\/playlists\/([0-9a-f-]+)$/.exec(route);
    if (playlist) return send(`playlist-${playlist[1]}-${page}.json`);
    if (route === "/search") {
      const query = (url.searchParams.get("query") ?? "").trim().toLowerCase();
      return send(query === "" ? `search-all-${page}.json` : `search-${query.split(/\s+/)[0]}-${page}.json`, { tracks: [], nextPage: null });
    }
    if (route === "/tracks") {
      const ids = (url.searchParams.get("ids") ?? "").split(",");
      const { items } = JSON.parse(readFileSync(new URL("items.json", fixtures), "utf8")) as { items: { id: string }[] };
      return json(200, { items: items.filter((i) => ids.includes(i.id)) });
    }
    const track = audio ? /^\/tracks\/(aaaaaaaa-0000-4000-8000-00000000000[1-5])\/audio$/.exec(route) : null;
    if (track) {
      const range = req.headers.range;
      const headers = { "content-type": AUDIO_TYPE, "accept-ranges": "bytes" };
      if (range === undefined) {
        res.writeHead(200, { ...headers, "content-length": AUDIO.length });
        return res.end(AUDIO);
      }
      const bytes = /^bytes=(\d+)-(\d*)$/.exec(range);
      const first = Number(bytes?.[1]);
      const last = Math.min(bytes?.[2] ? Number(bytes[2]) : AUDIO.length - 1, AUDIO.length - 1);
      if (!bytes || first > last) {
        res.writeHead(416, { ...headers, "content-range": `bytes */${AUDIO.length}` });
        return res.end();
      }
      const part = AUDIO.subarray(first, last + 1);
      res.writeHead(206, { ...headers, "content-length": part.length, "content-range": `bytes ${first}-${last}/${AUDIO.length}` });
      return res.end(part);
    }
    return mintError(404, "not_found", "No such route.");
  });

  const collect = async (req: http.IncomingMessage) => {
    const chunks: Buffer[] = [];
    for await (const chunk of req) chunks.push(chunk as Buffer);
    return chunks;
  };

  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  return {
    url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`,
    requests,
    failNext: (failure) => void failures.push(failure),
    expireAccessTokens() {
      for (const token of tokens.values()) if (!token.refresh) token.expires = 0;
    },
    close: () =>
      new Promise((done) => {
        server.close(() => done());
        server.closeAllConnections();
      }),
  };
}
