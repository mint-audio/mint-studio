use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::{json, Value};
use url::Url;

use crate::fetch::{is_forbidden_header, FetchError, FetchRequest, FetchResponse, Method, DEFAULT_MAX_BYTES, DEFAULT_TIMEOUT, MAX_BYTES, MAX_TIMEOUT};
use crate::rpc::{ErrorCode, ErrorData, RpcError};
use crate::source::{self, Artwork, MAX_ARTWORK_BYTES};
use crate::supervisor::Runtime;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct FetchParams {
    url: String,
    http_method: Option<HttpMethod>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    body: Option<String>,
    auth: Option<Auth>,
    max_bytes: Option<u64>,
    timeout_ms: Option<u64>,
}

#[derive(Deserialize, Clone, Copy)]
enum HttpMethod {
    #[serde(rename = "GET")]
    Get,
    #[serde(rename = "HEAD")]
    Head,
    #[serde(rename = "POST")]
    Post,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Auth {
    None,
    HostBearer,
}

fn invalid(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::InvalidParams, message)
}

fn build(params: Value) -> Result<(FetchRequest, bool), RpcError> {
    let params: FetchParams = serde_json::from_value(params).map_err(|e| invalid(e.to_string()))?;
    let max_bytes = params.max_bytes.unwrap_or(DEFAULT_MAX_BYTES);
    let timeout = params.timeout_ms.map_or(DEFAULT_TIMEOUT, Duration::from_millis);
    if !(1..=MAX_BYTES).contains(&max_bytes) || timeout.is_zero() || timeout > MAX_TIMEOUT {
        return Err(invalid("maxBytes must be 1 to 32 MiB and timeoutMs 1 to 60000"));
    }
    let mut headers = HeaderMap::new();
    for (name, value) in &params.headers {
        let name = HeaderName::try_from(name.as_str()).map_err(|_| invalid(format!("`{name}` is not a header name")))?;
        if is_forbidden_header(&name) {
            return Err(invalid(format!("the host sets the {name} header; plugins may not")));
        }
        headers.insert(name, HeaderValue::try_from(value.as_str()).map_err(|_| invalid("a header value is not valid"))?);
    }
    let method = match params.http_method.unwrap_or(HttpMethod::Get) {
        HttpMethod::Get => Method::Get,
        HttpMethod::Head => Method::Head,
        HttpMethod::Post => Method::Post,
    };
    let request = FetchRequest {
        url: Url::parse(&params.url).map_err(|e| invalid(format!("url: {e}")))?,
        method,
        headers,
        body: params.body.map(String::into_bytes),
        bearer: None,
        max_bytes,
        timeout,
    };
    Ok((request, params.auth == Some(Auth::HostBearer)))
}

/// `http.fetch`: the host makes the request; a plugin never holds the credentials it asks to be sent.
pub(crate) async fn http_fetch(runtime: &Runtime, params: Value) -> Result<Value, RpcError> {
    let (mut request, wants_bearer) = build(params)?;
    let response = if wants_bearer {
        let auth = runtime.auth.as_ref().ok_or_else(|| RpcError::new(ErrorCode::Unauthenticated, "this plugin has no host sign-in"))?;
        request.bearer = Some(auth.access_token(false).await?);
        let first = runtime.broker.fetch(request.clone()).await?;
        if first.status == 401 {
            request.bearer = Some(auth.access_token(true).await?);
            let retried = runtime.broker.fetch(request).await?;
            if retried.status == 401 {
                return Err(RpcError::new(ErrorCode::Unauthenticated, "the server rejected the sign-in; sign in again"));
            }
            retried
        } else {
            first
        }
    } else {
        runtime.broker.fetch(request).await?
    };
    to_result(response)
}

fn to_result(response: FetchResponse) -> Result<Value, RpcError> {
    let body = String::from_utf8(response.body).map_err(|_| RpcError::from(FetchError::Transport("the response body is not UTF-8 text".into())))?;
    Ok(json!({ "status": response.status, "headers": response.headers, "body": body }))
}

/// Fetches the cover a Track's `artwork` names. A `file:` URI must be a file inside a folder granted to the plugin. An
/// `https` (or loopback `http`) URL is fetched like `http.fetch`: only from the plugin's network hosts, with the
/// signed-in account's access token when the URL is on the plugin's sign-in server (refreshed once on a `401`), and
/// anonymously otherwise. The image must be JPEG, PNG or WebP of at most 4 MiB; anything else is `unavailable`.
pub(crate) async fn fetch_artwork(runtime: &Runtime, uri: &str) -> Result<Artwork, RpcError> {
    let url = Url::parse(uri).map_err(|e| RpcError::new(ErrorCode::Unavailable, format!("the artwork URI is not valid: {e}")))?;
    let bytes = if url.scheme() == "file" {
        let path = url.to_file_path().map_err(|()| RpcError::new(ErrorCode::PermissionDenied, format!("{uri} is not a local file path")))?;
        if !path.is_file() {
            return Err(RpcError::new(ErrorCode::NotFound, format!("the artwork file {} does not exist", path.display())));
        }
        let path = runtime.permissions.check_path(&path).map_err(|e| RpcError::new(ErrorCode::PermissionDenied, e.to_string()))?;
        let size = std::fs::metadata(&path).map_err(|e| RpcError::new(ErrorCode::Unavailable, format!("cannot read {}: {e}", path.display())))?.len();
        if size > MAX_ARTWORK_BYTES as u64 {
            return Err(FetchError::TooLarge(MAX_ARTWORK_BYTES as u64).into());
        }
        std::fs::read(&path).map_err(|e| RpcError::new(ErrorCode::Unavailable, format!("cannot read {}: {e}", path.display())))?
    } else {
        download_artwork(runtime, url).await?
    };
    source::fetched_artwork(bytes).map_err(|reason| RpcError::new(ErrorCode::Unavailable, reason))
}

async fn download_artwork(runtime: &Runtime, url: Url) -> Result<Vec<u8>, RpcError> {
    let mut request = FetchRequest::get(url);
    request.max_bytes = MAX_ARTWORK_BYTES as u64;
    let auth = runtime.auth.as_ref().filter(|auth| auth.server_url().origin() == request.url.origin());
    // Signed out (or the token cannot be had) means an anonymous fetch; the server's `401` then says so.
    request.bearer = match auth {
        Some(auth) => auth.access_token(false).await.ok(),
        None => None,
    };
    let mut response = runtime.broker.fetch(request.clone()).await?;
    if let (401, Some(auth), Some(_)) = (response.status, auth, &request.bearer) {
        request.bearer = Some(auth.access_token(true).await?);
        response = runtime.broker.fetch(request).await?;
    }
    match response.status {
        200..=299 => Ok(response.body),
        401 => Err(RpcError::new(ErrorCode::Unauthenticated, "the artwork server asks for a sign-in")),
        403 | 410 => Err(RpcError::new(ErrorCode::PermissionDenied, format!("the artwork server refused the request (HTTP {})", response.status))),
        404 => Err(RpcError::new(ErrorCode::NotFound, "the artwork server does not have this image (HTTP 404)")),
        429 => {
            let mut error = RpcError::new(ErrorCode::RateLimited, "the artwork server asks to slow down (HTTP 429)");
            error.data = response.headers.get("retry-after").and_then(|v| v.trim().parse().ok()).map(|retry_after_sec| ErrorData { retry_after_sec });
            Err(error)
        }
        status => Err(RpcError::new(ErrorCode::Unavailable, format!("the artwork server answered HTTP {status}"))),
    }
}
