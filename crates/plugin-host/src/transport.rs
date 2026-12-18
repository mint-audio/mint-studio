use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use crate::rpc::{CallError, ExchangeValidator, RpcError};

/// Longest accepted line; a longer one is a protocol violation.
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// A message the plugin initiated.
#[derive(Debug)]
pub enum Incoming {
    Request { id: Value, method: String, params: Value },
    Notification { method: String, params: Value },
}

/// Something that makes the connection unusable; the supervisor treats each as a plugin failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    Closed,
    Protocol(String),
    Timeout(String),
}

type Reply = Result<Value, Value>;

struct Shared {
    out: mpsc::Sender<String>,
    pending: Mutex<Option<HashMap<u64, oneshot::Sender<Reply>>>>,
    next_id: AtomicU64,
    faults: mpsc::UnboundedSender<Fault>,
    request_timeout: Duration,
}

impl Shared {
    fn fault(&self, fault: Fault) {
        let _ = self.faults.send(fault);
    }

    /// Wakes every waiting request with `Closed` and refuses new ones.
    fn close(&self) {
        self.pending.lock().expect("pending lock").take();
    }
}

#[derive(Clone)]
pub struct RpcClient(Arc<Shared>);

pub struct Connection {
    pub client: RpcClient,
    pub incoming: mpsc::UnboundedReceiver<Incoming>,
    pub faults: mpsc::UnboundedReceiver<Fault>,
}

/// Starts the reader and writer tasks for newline-delimited JSON-RPC 2.0 over a byte stream pair.
pub fn connect<R, W>(reader: R, writer: W, request_timeout: Duration) -> Connection
where
    R: AsyncRead + Send + Unpin + 'static,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let (out, out_rx) = mpsc::channel(256);
    let (faults_tx, faults) = mpsc::unbounded_channel();
    let (incoming_tx, incoming) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared {
        out,
        pending: Mutex::new(Some(HashMap::new())),
        next_id: AtomicU64::new(1),
        faults: faults_tx,
        request_timeout,
    });
    tokio::spawn(write_loop(writer, out_rx, shared.clone()));
    tokio::spawn(read_loop(reader, shared.clone(), incoming_tx));
    Connection { client: RpcClient(shared), incoming, faults }
}

async fn write_loop<W: AsyncWrite + Unpin>(mut writer: W, mut lines: mpsc::Receiver<String>, shared: Arc<Shared>) {
    while let Some(line) = lines.recv().await {
        if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
            shared.fault(Fault::Closed);
            return;
        }
    }
}

async fn read_loop<R: AsyncRead + Unpin>(reader: R, shared: Arc<Shared>, incoming: mpsc::UnboundedSender<Incoming>) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let fault = loop {
        line.clear();
        match (&mut reader).take(MAX_LINE_BYTES as u64 + 1).read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break Fault::Closed,
            Ok(_) if line.last() != Some(&b'\n') => {
                break if line.len() > MAX_LINE_BYTES { Fault::Protocol("message line exceeds the size limit".into()) } else { Fault::Closed };
            }
            Ok(_) => {}
        }
        let text = match std::str::from_utf8(&line) {
            Ok(text) => text.trim_end_matches(['\r', '\n']),
            Err(_) => break Fault::Protocol("message is not UTF-8".into()),
        };
        if text.is_empty() {
            continue;
        }
        if let Err(reason) = route(text, &shared, &incoming) {
            break Fault::Protocol(reason);
        }
    };
    shared.close();
    shared.fault(fault);
}

fn route(text: &str, shared: &Shared, incoming: &mpsc::UnboundedSender<Incoming>) -> Result<(), String> {
    let message: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    let Value::Object(mut object) = message else {
        return Err("message is not a JSON object".into());
    };
    if object.get("jsonrpc") != Some(&json!("2.0")) {
        return Err("message lacks jsonrpc \"2.0\"".into());
    }
    let id = object.remove("id");
    match (object.remove("method"), id) {
        (Some(Value::String(method)), Some(id)) => {
            if !(id.is_u64() || id.is_string()) {
                return Err("request id must be a string or integer".into());
            }
            let params = object.remove("params").unwrap_or_else(|| json!({}));
            let _ = incoming.send(Incoming::Request { id, method, params });
            Ok(())
        }
        (Some(Value::String(method)), None) => {
            let params = object.remove("params").unwrap_or_else(|| json!({}));
            let _ = incoming.send(Incoming::Notification { method, params });
            Ok(())
        }
        (Some(_), _) => Err("method must be a string".into()),
        (None, Some(id)) => {
            let reply = match (object.remove("result"), object.remove("error")) {
                (Some(result), None) => Ok(result),
                (None, Some(error)) => Err(error),
                _ => return Err("response needs exactly one of result and error".into()),
            };
            let waiting = id.as_u64().and_then(|id| shared.pending.lock().expect("pending lock").as_mut()?.remove(&id));
            waiting.ok_or_else(|| "response to a request that is not pending".to_string())?.send(reply).ok();
            Ok(())
        }
        (None, None) => Err("message is neither a request, a notification nor a response".into()),
    }
}

impl RpcClient {
    async fn send(&self, message: Value) -> Result<(), CallError> {
        let mut line = message.to_string();
        line.push('\n');
        self.0.out.send(line).await.map_err(|_| CallError::Closed)
    }

    /// Sends a request and waits for the checked result using the connection's request timeout.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, CallError> {
        self.request_within(method, params, self.0.request_timeout).await
    }

    pub async fn request_within(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, CallError> {
        let validator = ExchangeValidator::shared();
        validator.check_params(method, &params).map_err(CallError::InvalidParams)?;
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        match self.0.pending.lock().expect("pending lock").as_mut() {
            Some(pending) => pending.insert(id, tx),
            None => return Err(CallError::Closed),
        };
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let sent = tokio::time::timeout(timeout, async {
            self.send(request).await?;
            rx.await.map_err(|_| CallError::Closed)
        })
        .await;
        let reply = match sent {
            Ok(reply) => reply,
            Err(_) => {
                self.forget(id);
                self.0.fault(Fault::Timeout(method.to_owned()));
                return Err(CallError::Timeout);
            }
        };
        let reply = reply?;
        let exchange = match &reply {
            Ok(result) => json!({ "method": method, "params": params, "result": result }),
            Err(error) => json!({ "method": method, "params": params, "error": error }),
        };
        if let Err(reason) = validator.check(&exchange) {
            let reason = format!("{method} answered outside the contract: {reason}");
            self.0.fault(Fault::Protocol(reason.clone()));
            return Err(CallError::Protocol(reason));
        }
        match reply {
            Ok(result) => Ok(result),
            Err(error) => Err(CallError::Plugin(serde_json::from_value(error).map_err(|e| CallError::Protocol(e.to_string()))?)),
        }
    }

    /// Reports a contract breach the host found in an otherwise well-formed answer; the plugin is treated as failed.
    pub(crate) fn violation(&self, reason: String) -> CallError {
        self.0.fault(Fault::Protocol(reason.clone()));
        CallError::Protocol(reason)
    }

    fn forget(&self, id: u64) {
        if let Some(pending) = self.0.pending.lock().expect("pending lock").as_mut() {
            pending.remove(&id);
        }
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), CallError> {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params })).await
    }

    pub async fn respond(&self, id: Value, outcome: Result<Value, RpcError>) -> Result<(), CallError> {
        let message = match outcome {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
        };
        self.send(message).await
    }
}
