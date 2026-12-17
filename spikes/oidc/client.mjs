// OIDC + PKCE (loopback) desktop client spike. Tokens are kept in memory only and never printed.
// Usage: node client.mjs                      -> starts MOCK Mint, runs end to end
//        MINT_URL=https://mint.example node client.mjs   -> real server (opens system browser, prints the URL)
import http from 'node:http';
import crypto from 'node:crypto';
import { startMock } from './mock-mint.mjs';

const b64 = (b) => Buffer.from(b).toString('base64url');
const log = (ok, msg) => console.log(`${ok ? 'PASS' : 'FAIL'}  ${msg}`);
let failed = false;
const check = (ok, msg) => { log(ok, msg); if (!ok) failed = true; };

let mock = null, base = process.env.MINT_URL;
if (!base) { mock = await startMock(); base = mock.url; console.log(`(MOCK server at ${base})`); }
base = base.replace(/\/$/, '');
const getJson = async (path, token) => {
  const r = await fetch(base + path, { headers: token ? { authorization: `Bearer ${token}` } : {} });
  return { status: r.status, body: await r.json().catch(() => null) };
};

// 1. Discovery
const disc = (await getJson('/.well-known/openid-configuration')).body;
check(disc?.code_challenge_methods_supported?.includes('S256') && disc.token_endpoint_auth_methods_supported.includes('none'), 'discovery advertises S256 and public clients (none)');
check(!disc.device_authorization_endpoint, 'no device_authorization_endpoint (device code unsupported)');

// 2. Loopback listener on an ephemeral port
const state = b64(crypto.randomBytes(16));
const verifier = b64(crypto.randomBytes(48));
const challenge = b64(crypto.createHash('sha256').update(verifier).digest());
let resolveCb;
const cb = new Promise((r) => { resolveCb = r; });
const listener = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://127.0.0.1');
  if (u.pathname !== '/callback') { res.writeHead(404); return res.end(); }
  res.writeHead(200, { 'content-type': 'text/plain' }); res.end('Signed in. You can close this tab.');
  resolveCb(u.searchParams);
});
await new Promise((r) => listener.listen(0, '127.0.0.1', r));
const redirect = `http://127.0.0.1:${listener.address().port}/callback`;

// 3. Register a public client. Real Mint: /oauth/register (RFC 7591) or Settings > Apps & API > New app with "It runs on a server" off.
// The registered address has no port; Mint ignores the port of loopback http addresses when matching.
const reg = await fetch(`${disc.registration_endpoint}`, {
  method: 'POST', headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ client_name: 'Mint Studio (spike)', redirect_uris: ['http://127.0.0.1/callback'], token_endpoint_auth_method: 'none' }),
});
const client = await reg.json();
check(reg.ok && client.client_id && !client.client_secret, 'public client registered (no secret issued)');

// 4. Authorization request
const auth = new URL(disc.authorization_endpoint);
Object.entries({ response_type: 'code', client_id: client.client_id, redirect_uri: redirect, scope: 'openid profile library.read', state, code_challenge: challenge, code_challenge_method: 'S256' })
  .forEach(([k, v]) => auth.searchParams.set(k, v));
if (mock) {
  // Stand-in for the browser: follow the redirect with plain HTTP.
  const r = await fetch(auth, { redirect: 'manual' });
  await fetch(r.headers.get('location'));
} else {
  console.log(`Open in a browser:\n${auth}`);
}
const params = await Promise.race([cb, new Promise((_, j) => setTimeout(() => j(new Error('timeout waiting for callback')), 300000))]);
check(params.get('state') === state, 'state matches');
check(params.get('iss') === disc.issuer, 'iss matches issuer');
listener.close();

// 5. Code exchange
const form = (o) => new URLSearchParams(o);
const tokenCall = async (o) => {
  const r = await fetch(disc.token_endpoint, { method: 'POST', body: form({ client_id: client.client_id, ...o }) });
  return { status: r.status, body: await r.json() };
};
let t = await tokenCall({ grant_type: 'authorization_code', code: params.get('code'), code_verifier: verifier, redirect_uri: redirect });
check(t.status === 200 && t.body.access_token && t.body.refresh_token, `code exchange (expires_in=${t.body.expires_in}s, scope="${t.body.scope}")`);
const replay = await tokenCall({ grant_type: 'authorization_code', code: params.get('code'), code_verifier: verifier, redirect_uri: redirect });
check(replay.status === 400, 'code replay rejected');

// 6. Refresh (rotating)
const oldRefresh = t.body.refresh_token;
if (mock) mock.expireAll();
check((await getJson('/api/v1/me', t.body.access_token)).status === (mock ? 401 : 200), mock ? 'expired access token -> 401' : 'access token works');
const r2 = await tokenCall({ grant_type: 'refresh_token', refresh_token: oldRefresh });
check(r2.status === 200 && r2.body.refresh_token !== oldRefresh, 'refresh works and rotates the refresh token');
const access = r2.body.access_token;

// 7. Library reads
const me = await getJson('/api/v1/me', access);
check(me.status === 200, '/api/v1/me');
const pls = await getJson('/api/v1/me/playlists', access);
check(pls.status === 200 && pls.body.playlists?.length > 0, `/api/v1/me/playlists (${pls.body?.playlists?.length} playlists)`);
const pl = await getJson(`/api/v1/playlists/${pls.body.playlists[0].id}`, access);
const trackId = pl.body.tracks[0].track.id;
check(pl.status === 200 && trackId, `/api/v1/playlists/{id} (${pl.body.tracks.length} tracks)`);
const tr = await getJson(`/api/v1/tracks?ids=${trackId}`, access);
check(tr.status === 200 && tr.body.tracks?.length === 1, '/api/v1/tracks?ids=');
check((await getJson('/api/v1/me/playlists')).status === 401, 'no token -> 401');

// 8. Audio with Range
const audioUrl = `${base}/api/player/audio/${trackId}`;
const full = await fetch(audioUrl, { headers: { authorization: `Bearer ${access}` } });
if (full.status !== 200) {
  check(false, `audio with bearer: HTTP ${full.status} (real Mint accepts only the web session cookie)`);
} else {
  const len = (await full.arrayBuffer()).byteLength;
  const part = await fetch(audioUrl, { headers: { authorization: `Bearer ${access}`, range: 'bytes=0-99' } });
  check(part.status === 206 && (await part.arrayBuffer()).byteLength === 100 && part.headers.get('content-range') === `bytes 0-99/${len}`, `audio Range request -> 206 (${len} bytes total)`);
}

// 9. Revoke
await fetch(disc.revocation_endpoint, { method: 'POST', body: form({ client_id: client.client_id, token: r2.body.refresh_token }) });
check((await getJson('/api/v1/me', access)).status === 401, 'access token dead after revoke');

mock?.close();
console.log(failed ? '\nFAILED' : `\nOK (${mock ? 'MOCK' : 'REAL'} server)`);
process.exit(failed ? 1 : 0);
