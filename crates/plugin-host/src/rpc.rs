use std::sync::OnceLock;

use jsonschema::{Draft, Validator};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = include_str!("../../../schemas/source-plugin-rpc.schema.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Unauthenticated,
    PermissionDenied,
    NotFound,
    Unavailable,
    RateLimited,
    Unsupported,
    InvalidParams,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorData {
    pub retry_after_sec: f64,
}

/// A JSON-RPC error object as defined by the SourcePlugin contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct RpcError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ErrorData>,
}

impl RpcError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> RpcError {
        RpcError { code, message: message.into(), data: None }
    }
}

/// Why a request to a plugin did not produce a result.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CallError {
    /// The plugin answered with an error; the plugin itself is fine.
    #[error("{0}")]
    Plugin(RpcError),
    /// The request does not match the contract; nothing was sent.
    #[error("invalid request: {0}")]
    InvalidParams(String),
    #[error("plugin is {0}, not running")]
    NotRunning(String),
    #[error("plugin did not answer in time")]
    Timeout,
    #[error("plugin broke the protocol: {0}")]
    Protocol(String),
    #[error("plugin connection closed")]
    Closed,
}

/// Checks whole exchanges `{method, params, result|error}` against the source plugin schema.
pub struct ExchangeValidator(Validator);

impl ExchangeValidator {
    pub fn shared() -> &'static ExchangeValidator {
        static SHARED: OnceLock<ExchangeValidator> = OnceLock::new();
        SHARED.get_or_init(|| {
            let schema: Value = serde_json::from_str(SCHEMA).expect("embedded rpc schema is JSON");
            let validator = jsonschema::options()
                .with_draft(Draft::Draft202012)
                .should_validate_formats(true)
                .build(&schema)
                .expect("embedded rpc schema compiles");
            ExchangeValidator(validator)
        })
    }

    pub fn check(&self, exchange: &Value) -> Result<(), String> {
        let errors: Vec<String> = self.0.iter_errors(exchange).map(|e| format!("{}: {e}", e.instance_path)).collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    /// Request params have no schema of their own; they are checked as the params of an error exchange.
    pub fn check_params(&self, method: &str, params: &Value) -> Result<(), String> {
        self.check(&json!({ "method": method, "params": params, "error": { "code": "internal", "message": "-" } }))
    }

    pub fn check_notification(&self, method: &str, params: &Value) -> Result<(), String> {
        self.check(&json!({ "method": method, "params": params }))
    }
}
