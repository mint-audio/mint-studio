use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, LOCATION, SET_COOKIE};
use reqwest::StatusCode;
use url::Url;

use crate::permissions::{PermissionDenied, Permissions};
use crate::rpc::{ErrorCode, RpcError};

pub const DEFAULT_MAX_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
pub const MAX_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: usize = 5;

/// Headers a plugin may not set: credentials belong to the host, the rest to the HTTP stack.
const FORBIDDEN_HEADERS: [&str; 7] = ["authorization", "cookie", "proxy-authorization", "host", "content-length", "transfer-encoding", "connection"];

pub fn is_forbidden_header(name: &HeaderName) -> bool {
    FORBIDDEN_HEADERS.contains(&name.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
}

impl Method {
    fn to_reqwest(self) -> reqwest::Method {
        match self {
            Method::Get => reqwest::Method::GET,
            Method::Head => reqwest::Method::HEAD,
            Method::Post => reqwest::Method::POST,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FetchRequest {
    pub url: Url,
    pub method: Method,
    pub headers: HeaderMap,
    pub body: Option<Vec<u8>>,
    /// Access token to send to the original host only.
    pub bearer: Option<String>,
    pub max_bytes: u64,
    pub timeout: Duration,
}

impl FetchRequest {
    pub fn get(url: Url) -> FetchRequest {
        FetchRequest { url, method: Method::Get, headers: HeaderMap::new(), body: None, bearer: None, max_bytes: DEFAULT_MAX_BYTES, timeout: DEFAULT_TIMEOUT }
    }
}

#[derive(Debug, Clone)]
pub struct FetchResponse {
    pub status: u16,
    /// Lower-case names; `Set-Cookie` is dropped.
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error(transparent)]
    Denied(#[from] PermissionDenied),
    #[error("{0}")]
    Scheme(String),
    #[error("the response is larger than the {0} byte limit")]
    TooLarge(u64),
    #[error("the request took longer than the time limit")]
    Timeout,
    #[error("too many redirects")]
    TooManyRedirects,
    #[error("request failed: {0}")]
    Transport(String),
}

impl From<FetchError> for RpcError {
    fn from(error: FetchError) -> RpcError {
        let code = match error {
            FetchError::Denied(_) | FetchError::Scheme(_) => ErrorCode::PermissionDenied,
            _ => ErrorCode::Unavailable,
        };
        RpcError::new(code, error.to_string())
    }
}

/// Performs HTTP on behalf of one plugin: only declared hosts, https (or loopback http), no unchecked redirects.
pub struct Broker {
    client: reqwest::Client,
    permissions: Arc<Permissions>,
}

impl Broker {
    pub fn new(client: reqwest::Client, permissions: Arc<Permissions>) -> Broker {
        Broker { client, permissions }
    }

    fn check(&self, url: &Url) -> Result<(), FetchError> {
        let loopback = url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
        if url.scheme() != "https" && !loopback {
            return Err(FetchError::Scheme(format!("{url} must use https (plain http is only allowed for 127.0.0.1)")));
        }
        Ok(self.permissions.check_url(url)?)
    }

    pub async fn fetch(&self, request: FetchRequest) -> Result<FetchResponse, FetchError> {
        let (timeout, max_bytes) = (request.timeout, request.max_bytes);
        let collect = async {
            let mut response = self.send(request).await?;
            if response.content_length().is_some_and(|n| n > max_bytes) {
                return Err(FetchError::TooLarge(max_bytes));
            }
            let mut collected = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(transport)? {
                if (collected.len() + chunk.len()) as u64 > max_bytes {
                    return Err(FetchError::TooLarge(max_bytes));
                }
                collected.extend_from_slice(&chunk);
            }
            Ok(FetchResponse { status: response.status().as_u16(), headers: flatten(response.headers()), body: collected })
        };
        tokio::time::timeout(timeout, collect).await.map_err(|_| FetchError::Timeout)?
    }

    /// Sends the request and follows redirects, returning the final response with its body unread.
    /// Every hop is checked like the first; the bearer token never leaves the original origin.
    /// `timeout` and `max_bytes` are the caller's to apply.
    pub async fn send(&self, request: FetchRequest) -> Result<reqwest::Response, FetchError> {
        let origin = request.url.origin();
        let FetchRequest { mut url, mut method, headers, mut body, bearer, .. } = request;
        for _ in 0..=MAX_REDIRECTS {
            self.check(&url)?;
            let mut builder = self.client.request(method.to_reqwest(), url.clone()).headers(headers.clone());
            if let (Some(token), true) = (&bearer, url.origin() == origin) {
                builder = builder.bearer_auth(token);
            }
            if let Some(body) = &body {
                builder = builder.body(body.clone());
            }
            let response = builder.send().await.map_err(transport)?;
            let status = response.status();
            let location = status.is_redirection().then(|| response.headers().get(LOCATION)).flatten();
            let Some(location) = location else { return Ok(response) };
            let target = location.to_str().ok().and_then(|l| url.join(l).ok()).ok_or_else(|| FetchError::Transport("redirect to an invalid location".into()))?;
            let rewrites = matches!(status, StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER) && method == Method::Post;
            if rewrites {
                method = Method::Get;
                body = None;
            }
            url = target;
        }
        Err(FetchError::TooManyRedirects)
    }
}

pub(crate) fn transport(error: reqwest::Error) -> FetchError {
    FetchError::Transport(error.without_url().to_string())
}

fn flatten(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (name, value) in headers {
        let Ok(value) = value.to_str() else { continue };
        if name == SET_COOKIE {
            continue;
        }
        out.entry(name.as_str().to_owned()).and_modify(|v: &mut String| {
            v.push_str(", ");
            v.push_str(value);
        }).or_insert_with(|| value.to_owned());
    }
    out
}
