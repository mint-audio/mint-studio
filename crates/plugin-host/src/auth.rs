use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::Rng;
use reqwest::header::{HeaderValue, CONTENT_TYPE};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use url::Url;

use crate::fetch::{Broker, FetchError, FetchRequest, Method};
use crate::keychain::{KeychainError, PluginKeychain};
use crate::rpc::{ErrorCode, RpcError};

/// The keychain slot a plugin must declare to use host-run sign-in.
pub const TOKEN_SLOT: &str = "token";
const CLIENT_NAME: &str = "Mint Studio";
const REGISTERED_REDIRECT: &str = "http://127.0.0.1/callback";
const CALLBACK_PATH: &str = "/callback";
const EXPIRY_MARGIN: Duration = Duration::from_secs(30);
const DEFAULT_ACCESS_SECONDS: u64 = 3600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignIn {
    SignedOut,
    SignedIn,
    Expired,
}

/// The payload of `auth.state` and `auth.changed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountState {
    pub state: SignIn,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("not signed in")]
    NotSignedIn,
    #[error("the sign-in expired; sign in again")]
    Expired,
    #[error("sign-in was refused: {0}")]
    Refused(String),
    #[error("no answer from the browser within the time limit")]
    LoginTimeout,
    #[error("the server answered unexpectedly: {0}")]
    Server(String),
    #[error("cannot reach the server: {0}")]
    Fetch(#[from] FetchError),
    #[error(transparent)]
    Keychain(#[from] KeychainError),
    #[error("the stored sign-in record is unreadable")]
    CorruptRecord,
    #[error("could not listen for the browser redirect: {0}")]
    Listener(std::io::Error),
}

impl From<AuthError> for RpcError {
    fn from(error: AuthError) -> RpcError {
        let code = match &error {
            AuthError::NotSignedIn | AuthError::Expired => ErrorCode::Unauthenticated,
            AuthError::Keychain(KeychainError::Denied(_)) => ErrorCode::PermissionDenied,
            AuthError::Fetch(FetchError::Denied(_) | FetchError::Scheme(_)) => ErrorCode::PermissionDenied,
            _ => ErrorCode::Unavailable,
        };
        RpcError::new(code, error.to_string())
    }
}

#[derive(Debug, Clone)]
pub struct OidcConfig {
    pub server_url: Url,
    pub scopes: Vec<String>,
}

pub struct LoginOptions {
    /// A client ID the user created by hand; otherwise the host registers one.
    pub client_id: Option<String>,
    pub timeout: Duration,
}

impl Default for LoginOptions {
    fn default() -> Self {
        LoginOptions { client_id: None, timeout: Duration::from_secs(300) }
    }
}

/// What lives in the keychain slot. The refresh token never leaves the host.
#[derive(Serialize, Deserialize)]
struct Record {
    issuer: String,
    client_id: String,
    refresh_token: Option<String>,
    account: Option<Account>,
}

#[derive(Clone, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    registration_endpoint: Option<Url>,
    revocation_endpoint: Option<Url>,
    #[serde(default)]
    authorization_response_iss_parameter_supported: bool,
    code_challenge_methods_supported: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    id_token: Option<String>,
}

#[derive(Deserialize)]
struct OAuthError {
    error: String,
    error_description: Option<String>,
}

#[derive(Default)]
struct Memory {
    discovery: Option<Discovery>,
    access: Option<(String, Instant)>,
    expired: bool,
}

/// Host-run OIDC with PKCE for one plugin. `changing` serialises everything that rotates or
/// replaces tokens, so a rotating refresh token is never used twice.
pub struct OidcSession {
    config: OidcConfig,
    http: Arc<Broker>,
    keychain: PluginKeychain,
    memory: Mutex<Memory>,
    changing: Mutex<()>,
}

fn random_b64(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rng().fill(buf.as_mut_slice());
    URL_SAFE_NO_PAD.encode(buf)
}

fn form(pairs: &[(&str, &str)]) -> FetchRequestBody {
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
    FetchRequestBody { body: body.into_bytes(), content_type: "application/x-www-form-urlencoded" }
}

struct FetchRequestBody {
    body: Vec<u8>,
    content_type: &'static str,
}

impl OidcSession {
    pub fn new(config: OidcConfig, http: Arc<Broker>, keychain: PluginKeychain) -> OidcSession {
        OidcSession { config, http, keychain, memory: Mutex::new(Memory::default()), changing: Mutex::new(()) }
    }

    /// The server this session signs in to.
    pub fn server_url(&self) -> &Url {
        &self.config.server_url
    }

    async fn call(&self, url: Url, payload: Option<FetchRequestBody>) -> Result<(u16, Vec<u8>), AuthError> {
        let mut request = FetchRequest::get(url);
        if let Some(payload) = payload {
            request.method = Method::Post;
            request.headers.insert(CONTENT_TYPE, HeaderValue::from_static(payload.content_type));
            request.body = Some(payload.body);
        }
        let response = self.http.fetch(request).await?;
        Ok((response.status, response.body))
    }

    async fn call_json<T: DeserializeOwned>(&self, url: Url, payload: Option<FetchRequestBody>) -> Result<T, AuthError> {
        let (status, body) = self.call(url, payload).await?;
        if !(200..300).contains(&status) {
            return Err(AuthError::Server(format!("HTTP {status}")));
        }
        serde_json::from_slice(&body).map_err(|e| AuthError::Server(e.to_string()))
    }

    async fn discovery(&self) -> Result<Discovery, AuthError> {
        if let Some(found) = &self.memory.lock().await.discovery {
            return Ok(found.clone());
        }
        let base = self.config.server_url.as_str().trim_end_matches('/');
        let url = Url::parse(&format!("{base}/.well-known/openid-configuration")).map_err(|e| AuthError::Server(e.to_string()))?;
        let found: Discovery = self.call_json(url, None).await?;
        if found.code_challenge_methods_supported.as_ref().is_some_and(|m| !m.iter().any(|m| m == "S256")) {
            return Err(AuthError::Server("the server does not support PKCE S256".into()));
        }
        self.memory.lock().await.discovery = Some(found.clone());
        Ok(found)
    }

    async fn load(&self) -> Result<Option<Record>, AuthError> {
        match self.keychain.get(TOKEN_SLOT).await? {
            Some(text) => serde_json::from_str(&text).map(Some).map_err(|_| AuthError::CorruptRecord),
            None => Ok(None),
        }
    }

    async fn save(&self, record: &Record) -> Result<(), AuthError> {
        let text = serde_json::to_string(record).expect("record serialises");
        Ok(self.keychain.set(TOKEN_SLOT, text).await?)
    }

    pub async fn state(&self) -> Result<AccountState, AuthError> {
        let expired = self.memory.lock().await.expired;
        let record = self.load().await?;
        Ok(match record {
            Some(Record { refresh_token: Some(_), account, .. }) => AccountState { state: SignIn::SignedIn, account },
            _ if expired => AccountState { state: SignIn::Expired, account: None },
            _ => AccountState { state: SignIn::SignedOut, account: None },
        })
    }

    /// Runs the browser sign-in. `open_browser` receives the authorization URL to show the user.
    pub async fn login(&self, options: LoginOptions, open_browser: impl FnOnce(Url)) -> Result<AccountState, AuthError> {
        let discovery = self.discovery().await?;
        let stored = self.load().await?;
        let client_id = match (options.client_id, stored) {
            (Some(manual), _) => manual,
            (None, Some(record)) if record.issuer == discovery.issuer => record.client_id,
            _ => self.register(&discovery).await?,
        };

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(AuthError::Listener)?;
        let redirect_uri = format!("http://127.0.0.1:{}{CALLBACK_PATH}", listener.local_addr().map_err(AuthError::Listener)?.port());
        let (state, nonce, verifier) = (random_b64(16), random_b64(16), random_b64(48));
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let scope = self.config.scopes.join(" ");
        let mut authorize = discovery.authorization_endpoint.clone();
        authorize.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("scope", scope.as_str()),
            ("state", state.as_str()),
            ("nonce", nonce.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ]);
        open_browser(authorize);

        let params = tokio::time::timeout(options.timeout, wait_for_callback(&listener)).await.map_err(|_| AuthError::LoginTimeout)??;
        let param = |name: &str| params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        if let Some(error) = param("error") {
            return Err(AuthError::Refused(param("error_description").unwrap_or(error).to_owned()));
        }
        if param("state") != Some(state.as_str()) {
            return Err(AuthError::Server("the redirect carried the wrong state".into()));
        }
        match param("iss") {
            Some(iss) if iss != discovery.issuer => return Err(AuthError::Server("the redirect came from a different issuer".into())),
            None if discovery.authorization_response_iss_parameter_supported => return Err(AuthError::Server("the redirect lacks the issuer parameter".into())),
            _ => {}
        }
        let code = param("code").ok_or_else(|| AuthError::Server("the redirect carried no code".into()))?;

        let tokens = self
            .token_call(&discovery, &[("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &redirect_uri), ("client_id", &client_id), ("code_verifier", &verifier)])
            .await?;
        let account = tokens.id_token.as_deref().map(|t| account_from_id_token(t, &discovery.issuer, &client_id, &nonce)).transpose()?;
        let refresh_token = tokens.refresh_token.clone().ok_or_else(|| AuthError::Server("the server issued no refresh token".into()))?;
        let _changing = self.changing.lock().await;
        self.save(&Record { issuer: discovery.issuer.clone(), client_id, refresh_token: Some(refresh_token), account: account.clone() }).await?;
        let mut memory = self.memory.lock().await;
        memory.access = Some(access_entry(&tokens));
        memory.expired = false;
        Ok(AccountState { state: SignIn::SignedIn, account })
    }

    async fn register(&self, discovery: &Discovery) -> Result<String, AuthError> {
        #[derive(Deserialize)]
        struct Registered {
            client_id: String,
        }
        let endpoint = discovery.registration_endpoint.clone().ok_or_else(|| AuthError::Server("the server offers no client registration; create a client ID by hand".into()))?;
        let body = serde_json::json!({
            "client_name": CLIENT_NAME,
            "redirect_uris": [REGISTERED_REDIRECT],
            "token_endpoint_auth_method": "none",
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
        });
        let payload = FetchRequestBody { body: body.to_string().into_bytes(), content_type: "application/json" };
        Ok(self.call_json::<Registered>(endpoint, Some(payload)).await?.client_id)
    }

    async fn token_call(&self, discovery: &Discovery, pairs: &[(&str, &str)]) -> Result<TokenResponse, AuthError> {
        let (status, body) = self.call(discovery.token_endpoint.clone(), Some(form(pairs))).await?;
        if status == 200 {
            return serde_json::from_slice(&body).map_err(|e| AuthError::Server(e.to_string()));
        }
        match serde_json::from_slice::<OAuthError>(&body) {
            Ok(OAuthError { error, .. }) if error == "invalid_grant" => Err(AuthError::Expired),
            Ok(OAuthError { error, error_description }) => Err(AuthError::Server(error_description.unwrap_or(error))),
            Err(_) => Err(AuthError::Server(format!("HTTP {status}"))),
        }
    }

    /// A valid access token, refreshing first when it is missing, near expiry or `force` is set.
    /// The rotated refresh token is saved before the new access token is handed out.
    pub async fn access_token(&self, force: bool) -> Result<String, AuthError> {
        let _changing = self.changing.lock().await;
        let expired = {
            let memory = self.memory.lock().await;
            if let (false, Some((token, valid_until))) = (force, &memory.access) {
                if Instant::now() < *valid_until {
                    return Ok(token.clone());
                }
            }
            memory.expired
        };
        let mut record = self.load().await?.ok_or(AuthError::NotSignedIn)?;
        let refresh_token = record.refresh_token.clone().ok_or(if expired { AuthError::Expired } else { AuthError::NotSignedIn })?;
        let discovery = self.discovery().await?;
        match self.token_call(&discovery, &[("grant_type", "refresh_token"), ("refresh_token", &refresh_token), ("client_id", &record.client_id)]).await {
            Ok(tokens) => {
                record.refresh_token = Some(tokens.refresh_token.clone().unwrap_or(refresh_token));
                self.save(&record).await?;
                let (token, valid_until) = access_entry(&tokens);
                self.memory.lock().await.access = Some((token.clone(), valid_until));
                Ok(token)
            }
            Err(AuthError::Expired) => {
                record.refresh_token = None;
                record.account = None;
                self.save(&record).await?;
                let mut memory = self.memory.lock().await;
                memory.access = None;
                memory.expired = true;
                Err(AuthError::Expired)
            }
            Err(other) => Err(other),
        }
    }

    /// Forgets the tokens locally, then revokes the refresh token at the server.
    /// A revocation failure is returned after the local sign-out has already happened.
    pub async fn sign_out(&self) -> Result<(), AuthError> {
        let _changing = self.changing.lock().await;
        {
            let mut memory = self.memory.lock().await;
            memory.access = None;
            memory.expired = false;
        }
        let Some(mut record) = self.load().await? else { return Ok(()) };
        let Some(refresh_token) = record.refresh_token.take() else { return Ok(()) };
        record.account = None;
        self.save(&record).await?;
        let discovery = self.discovery().await?;
        let Some(endpoint) = discovery.revocation_endpoint else { return Ok(()) };
        let payload = form(&[("token", &refresh_token), ("token_type_hint", "refresh_token"), ("client_id", &record.client_id)]);
        let (status, _) = self.call(endpoint, Some(payload)).await?;
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(AuthError::Server(format!("revocation answered HTTP {status}")))
        }
    }

    /// Removes the whole record, including the registered client.
    pub async fn forget(&self) -> Result<(), AuthError> {
        let _changing = self.changing.lock().await;
        *self.memory.lock().await = Memory::default();
        Ok(self.keychain.delete(TOKEN_SLOT).await?)
    }
}

fn access_entry(tokens: &TokenResponse) -> (String, Instant) {
    let lifetime = Duration::from_secs(tokens.expires_in.unwrap_or(DEFAULT_ACCESS_SECONDS));
    (tokens.access_token.clone(), Instant::now() + lifetime.saturating_sub(EXPIRY_MARGIN))
}

/// The ID token arrives straight from the token endpoint over TLS, so claims are checked but the signature is not.
fn account_from_id_token(token: &str, issuer: &str, client_id: &str, nonce: &str) -> Result<Account, AuthError> {
    #[derive(Deserialize)]
    struct Claims {
        iss: String,
        sub: String,
        aud: serde_json::Value,
        nonce: Option<String>,
        name: Option<String>,
        preferred_username: Option<String>,
    }
    let bad = |what: &str| AuthError::Server(format!("the ID token {what}"));
    let payload = token.split('.').nth(1).ok_or_else(|| bad("is malformed"))?;
    let claims: Claims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).map_err(|_| bad("is malformed"))?).map_err(|_| bad("is malformed"))?;
    let audience_ok = match &claims.aud {
        serde_json::Value::String(a) => a == client_id,
        serde_json::Value::Array(all) => all.iter().any(|a| a == client_id),
        _ => false,
    };
    if claims.iss != issuer || !audience_ok {
        return Err(bad("is for a different issuer or client"));
    }
    if claims.nonce.as_deref().is_some_and(|n| n != nonce) {
        return Err(bad("has the wrong nonce"));
    }
    let name = claims.name.or(claims.preferred_username).unwrap_or_else(|| claims.sub.clone());
    Ok(Account { id: claims.sub, name })
}

/// Accepts connections until one requests the callback path, and returns its query parameters.
async fn wait_for_callback(listener: &TcpListener) -> Result<Vec<(String, String)>, AuthError> {
    loop {
        let (stream, _) = listener.accept().await.map_err(AuthError::Listener)?;
        if let Ok(Some(params)) = tokio::time::timeout(Duration::from_secs(5), answer(stream)).await {
            return Ok(params);
        }
    }
}

/// Replies to one browser request; returns the query when it was the callback.
async fn answer(mut stream: TcpStream) -> Option<Vec<(String, String)>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf);
    let target = head.lines().next()?.strip_prefix("GET ")?.split(' ').next()?.to_owned();
    let url = Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    let callback = url.path() == CALLBACK_PATH;
    let (status, text) = if callback { ("200 OK", "Signed in. You can close this tab and return to Mint Studio.") } else { ("404 Not Found", "Not found.") };
    let response = format!("HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
    callback.then(|| url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect())
}
