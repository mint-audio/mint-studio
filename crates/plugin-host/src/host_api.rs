use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::{json, Value};
use url::Url;

use crate::fetch::{is_forbidden_header, FetchError, FetchRequest, FetchResponse, Method, DEFAULT_MAX_BYTES, DEFAULT_TIMEOUT, MAX_BYTES, MAX_TIMEOUT};
use crate::rpc::{ErrorCode, RpcError};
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
