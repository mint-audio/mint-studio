// MOCK of a Mint server, following ~/mint/docs/sign-in-with-mint.md and services/mcp-rs/src/oauth.rs.
// Fictional account only. Not the real server.
import http from 'node:http';
import crypto from 'node:crypto';

const ACCESS_SECONDS = Number(process.env.MOCK_ACCESS_SECONDS ?? 3600);
const sha = (s) => crypto.createHash('sha256').update(s).digest('base64url');
const rnd = (p) => p + crypto.randomBytes(24).toString('base64url');

// Same rule as oauth.rs: https, loopback http (any port), or reverse-domain scheme.
const loopback = (u) => ['127.0.0.1', '[::1]', 'localhost'].includes(u.hostname);
function redirectAllowed(a) {
  try {
    const u = new URL(a);
    if (u.hash || u.username || u.password) return false;
    if (u.protocol === 'https:') return true;
    if (u.protocol === 'http:') return loopback(u);
    return u.protocol.slice(0, -1).includes('.');
  } catch { return false; }
}
function redirectKnown(registered, given) {
  const strip = (a) => { try { const u = new URL(a); if (u.protocol !== 'http:' || !loopback(u)) return null; u.port = ''; return u.href; } catch { return null; } };
  const l = strip(given);
  return registered.some((k) => k === given || (l && strip(k) === l));
}

// 1x1-second silent WAV, 8kHz mono 8-bit (fictional generated audio).
function wav() {
  const n = 8000, h = Buffer.alloc(44);
  h.write('RIFF', 0); h.writeUInt32LE(36 + n, 4); h.write('WAVEfmt ', 8); h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20); h.writeUInt16LE(1, 22); h.writeUInt32LE(8000, 24); h.writeUInt32LE(8000, 28);
  h.writeUInt16LE(1, 32); h.writeUInt16LE(8, 34); h.write('data', 36); h.writeUInt32LE(n, 40);
  return Buffer.concat([h, Buffer.alloc(n, 128)]);
}
const AUDIO = wav();

export async function startMock({ port = 0 } = {}) {
  const clients = new Map(); // id -> {redirect_uris}
  const codes = new Map(); // hash -> {client, redirect, scope, challenge, exp}
  const tokens = new Map(); // hash -> {refresh, scope, grant, exp, used}
  const grants = new Map(); // grant -> {revoked}
  const tracks = [
    { id: '00000000-0000-4000-8000-000000000001', title: 'Test Tone A', artist: 'Fictional Artist', album: 'Spike', duration: 1, bpm: 120 },
    { id: '00000000-0000-4000-8000-000000000002', title: 'Test Tone B', artist: 'Fictional Artist', album: 'Spike', duration: 1, bpm: 124 },
  ];
  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, `http://${req.headers.host}`);
    const origin = `http://${req.headers.host}`;
    const json = (status, body, extra = {}) => { res.writeHead(status, { 'content-type': 'application/json', 'access-control-allow-origin': '*', ...extra }); res.end(JSON.stringify(body)); };
    const oerr = (status, error) => json(status, { error });
    const body = async () => { const c = []; for await (const x of req) c.push(x); return Buffer.concat(c).toString(); };

    if (url.pathname === '/.well-known/openid-configuration') {
      return json(200, {
        issuer: origin, authorization_endpoint: `${origin}/oauth/authorize`, token_endpoint: `${origin}/oauth/token`,
        userinfo_endpoint: `${origin}/oauth/userinfo`, revocation_endpoint: `${origin}/oauth/revoke`,
        registration_endpoint: `${origin}/oauth/register`, jwks_uri: `${origin}/oauth/jwks`,
        response_types_supported: ['code'], grant_types_supported: ['authorization_code', 'refresh_token'],
        code_challenge_methods_supported: ['S256'],
        token_endpoint_auth_methods_supported: ['client_secret_basic', 'client_secret_post', 'none'],
        authorization_response_iss_parameter_supported: true,
        scopes_supported: ['openid', 'profile', 'email', 'groups', 'library.read', 'library.write', 'offline_access'],
      });
    }
    if (url.pathname === '/oauth/register' && req.method === 'POST') {
      const b = JSON.parse(await body() || '{}');
      if (!b.redirect_uris?.length || !b.redirect_uris.every(redirectAllowed)) return oerr(400, 'invalid_redirect_uri');
      const id = rnd('mint-app-');
      clients.set(id, { redirect_uris: b.redirect_uris, secret: b.token_endpoint_auth_method === 'none' ? null : 'x' });
      return json(201, { client_id: id, redirect_uris: b.redirect_uris, token_endpoint_auth_method: b.token_endpoint_auth_method ?? 'client_secret_basic', grant_types: ['authorization_code', 'refresh_token'] });
    }
    if (url.pathname === '/oauth/authorize') {
      // Real Mint serves an SPA consent page; the mock approves immediately for the fictional member.
      const q = url.searchParams, c = clients.get(q.get('client_id'));
      if (!c || !redirectKnown(c.redirect_uris, q.get('redirect_uri') ?? '')) return oerr(400, 'invalid_request');
      if (q.get('code_challenge_method') !== 'S256' || !q.get('code_challenge')) return oerr(400, 'invalid_request');
      if (q.get('prompt') === 'none') return oerr(400, 'login_required');
      const code = rnd('c_');
      codes.set(sha(code), { client: q.get('client_id'), redirect: q.get('redirect_uri'), scope: q.get('scope') ?? 'library.read library.write', challenge: q.get('code_challenge'), exp: Date.now() + 300000 });
      const back = new URL(q.get('redirect_uri'));
      back.searchParams.set('code', code); back.searchParams.set('state', q.get('state') ?? ''); back.searchParams.set('iss', origin);
      res.writeHead(302, { location: back.href }); return res.end();
    }
    if (url.pathname === '/oauth/token' && req.method === 'POST') {
      const f = new URLSearchParams(await body());
      const issue = (grant, scope) => {
        const access = rnd('mnto_'), refresh = rnd('mntr_');
        tokens.set(sha(access), { refresh: false, scope, grant, exp: Date.now() + ACCESS_SECONDS * 1000 });
        tokens.set(sha(refresh), { refresh: true, scope, grant, exp: Date.now() + 90 * 864e5, used: false });
        return { access_token: access, token_type: 'Bearer', expires_in: ACCESS_SECONDS, refresh_token: refresh, scope };
      };
      const c = clients.get(f.get('client_id'));
      if (!c) return oerr(401, 'invalid_client');
      if (f.get('grant_type') === 'authorization_code') {
        const k = sha(f.get('code') ?? ''), rec = codes.get(k);
        codes.delete(k); // one use
        if (!rec || rec.exp < Date.now() || rec.client !== f.get('client_id') || rec.redirect !== f.get('redirect_uri')) return oerr(400, 'invalid_grant');
        if (sha(f.get('code_verifier') ?? '') !== rec.challenge) return oerr(400, 'invalid_grant');
        const grant = crypto.randomUUID(); grants.set(grant, {});
        return json(200, issue(grant, rec.scope));
      }
      if (f.get('grant_type') === 'refresh_token') {
        const k = sha(f.get('refresh_token') ?? ''), rec = tokens.get(k);
        if (!rec || !rec.refresh || rec.exp < Date.now() || grants.get(rec.grant)?.revoked) return oerr(400, 'invalid_grant');
        if (rec.used) { grants.get(rec.grant).revoked = true; return oerr(400, 'invalid_grant'); } // reuse => cut off grant
        rec.used = true; // rotating, single use
        return json(200, issue(rec.grant, rec.scope));
      }
      return oerr(400, 'unsupported_grant_type');
    }
    if (url.pathname === '/oauth/revoke' && req.method === 'POST') {
      const f = new URLSearchParams(await body()); const rec = tokens.get(sha(f.get('token') ?? ''));
      if (rec) grants.get(rec.grant).revoked = true;
      res.writeHead(200); return res.end();
    }

    // Everything below needs a bearer access token.
    const m = /^Bearer (.+)$/.exec(req.headers.authorization ?? '');
    const rec = m && tokens.get(sha(m[1]));
    const authed = rec && !rec.refresh && rec.exp > Date.now() && !grants.get(rec.grant)?.revoked;
    if (url.pathname.startsWith('/api/')) {
      if (!authed) return json(401, { error: { status: 401, code: 'unauthorized', message: 'Sign in again.' } });
      if (!rec.scope.split(' ').includes('library.read')) return json(403, { error: { status: 403, code: 'forbidden', message: 'scope' } });
    }
    if (url.pathname === '/api/v1/me') return json(200, { id: 'u-fictional', name: 'Fictional Member' });
    // Response shapes below are ASSUMED (documents "returned unchanged" from /api/music/*); only paths are from v1.rs.
    if (url.pathname === '/api/v1/search') return json(200, { songs: tracks });
    if (url.pathname === '/api/v1/me/playlists') return json(200, { playlists: [{ id: '00000000-0000-4000-8000-0000000000aa', title: 'Spike set', trackCount: tracks.length }] });
    if (url.pathname === '/api/v1/playlists/00000000-0000-4000-8000-0000000000aa') return json(200, { id: '00000000-0000-4000-8000-0000000000aa', title: 'Spike set', tracks: tracks.map((t, i) => ({ entryId: `e${i}`, track: t })) });
    if (url.pathname === '/api/v1/tracks') { const ids = (url.searchParams.get('ids') ?? '').split(','); return json(200, { tracks: tracks.filter((t) => ids.includes(t.id)) }); }
    // PROPOSED, NOT IN REAL MINT: real /api/player/audio/{id} only accepts the web session cookie and needs MINT_API_BROWSER_AUDIO=1.
    if (url.pathname.startsWith('/api/player/audio/')) {
      const range = /^bytes=(\d*)-(\d*)$/.exec(req.headers.range ?? '');
      const base = { 'content-type': 'audio/wav', 'accept-ranges': 'bytes', 'cache-control': 'private, no-store' };
      if (!range) { res.writeHead(200, { ...base, 'content-length': AUDIO.length }); return res.end(req.method === 'HEAD' ? undefined : AUDIO); }
      const s = range[1] === '' ? AUDIO.length - Number(range[2]) : Number(range[1]);
      const e = range[1] !== '' && range[2] !== '' ? Number(range[2]) : AUDIO.length - 1;
      if (s > e || s >= AUDIO.length) { res.writeHead(416, { 'content-range': `bytes */${AUDIO.length}` }); return res.end(); }
      res.writeHead(206, { ...base, 'content-range': `bytes ${s}-${e}/${AUDIO.length}`, 'content-length': e - s + 1 });
      return res.end(AUDIO.subarray(s, e + 1));
    }
    json(404, { error: { status: 404, code: 'not_found', message: 'nope' } });
  });
  await new Promise((r) => server.listen(port, '127.0.0.1', r));
  return { url: `http://127.0.0.1:${server.address().port}`, close: () => server.close(), expireAll: () => { for (const t of tokens.values()) if (!t.refresh) t.exp = 0; } };
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const m = await startMock({ port: Number(process.env.PORT ?? 0) });
  console.log(`MOCK Mint on ${m.url}`);
}
