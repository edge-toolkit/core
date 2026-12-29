//! Helpers and constants shared by the native ws-server agent runners.
//!
//! Used by `et-ws-wasi-runner`, `et-ws-web-runner`, and `et-ws-pyo3-runner`. Bootstrap helpers talk to the ws-server
//! REST surface to set up a module: derive the HTTP base from the WebSocket URL, drain streamed responses, and read
//! the `main` entry from `package.json`. Connection helpers cover the shared agent-loop timing: the connect-ack timeout
//! and the keepalive heartbeat (the server times out idle connections and never pings clients). These were duplicated
//! across the runner crates; one implementation here keeps them in sync with the server.
#![cfg_attr(feature = "docs", doc = "## Feature flags")]
#![cfg_attr(feature = "docs", doc = document_features::document_features!())]

use std::time::{Duration, SystemTime};

use edge_toolkit::ws::{ClientMessage, ConnectStatus, ServerMessage};
use et_rest_client::ClientInfo as _;
use futures_util::{SinkExt as _, StreamExt as _};
use retry_policies::policies::ExponentialBackoff;
use retry_policies::{RetryDecision, RetryPolicy};
use thiserror::Error;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite};
use tracing::{debug, instrument, warn};

pub mod config;
pub mod pyo3_config;
pub mod wasi_config;
pub mod web_config;

/// Lower bound on the connect-ack retry interval.
///
/// Stops a small configured timeout from collapsing the backoff to near-zero (which would hammer the server); also the
/// interval used when the timeout is disabled (retry forever).
const MIN_RETRY_INTERVAL: Duration = Duration::from_millis(250);

/// Upper bound on the connect-ack retry interval.
///
/// Keeps a long or disabled timeout from letting the backoff crawl out to retry-policies' multi-minute default.
const MAX_RETRY_INTERVAL: Duration = Duration::from_secs(5);

/// How often a runner pings the ws-server to stay connected.
///
/// The server closes connections idle longer than its connection timeout (`WS_CONNECTION_TIMEOUT`, default 15s; see
/// `services/ws/src/lib.rs`) and never pings clients itself, so an agent that only waits for inbound frames must ping
/// well inside that window.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);

/// How long [`fetch_main_field`] keeps retrying a module that the hub is not serving yet.
///
/// A deployment starts the hub and its runners together, and the hub binds its port before it has finished scanning
/// the module paths -- so a runner can arrive to a connection refused, or to a 404 that becomes a 200 a moment later.
/// Retrying here fixes that race for every deployment shape at once, which a wait bolted onto one generator's tasks
/// cannot: a compose stack gates its runners on the hub's healthcheck, and `/health` answers before the module scan
/// finishes.
///
/// The cost is that a genuinely missing module now takes this long to report. That is the right trade for a runner
/// whose whole job is to wait for work, and the error names the module either way.
const MODULE_WAIT: Duration = Duration::from_secs(120);

/// Gap between attempts, short enough to add no noticeable delay once the module is being served.
const MODULE_RETRY_INTERVAL: Duration = Duration::from_millis(500);

/// A live websocket to the ws-server that has completed the et-connect handshake.
pub type RegisteredSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Build a heartbeat ticker firing every [`HEARTBEAT_INTERVAL`].
///
/// The immediate first tick is consumed so the first heartbeat fires one interval after connect (not instantly),
/// and missed ticks are delayed rather than bursting to catch up. Drive it with `interval.tick().await` and send a
/// WebSocket ping each tick.
pub async fn heartbeat_interval() -> tokio::time::Interval {
    let mut interval = tokio::time::interval(HEARTBEAT_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let _first: tokio::time::Instant = interval.tick().await;
    interval
}

/// Errors from [`connect_and_register`].
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ConnectError {
    /// Opening, sending on, or reading the websocket failed.
    ///
    /// Boxed: `tungstenite::Error` is ~136 bytes, enough on its own to trip `clippy::result_large_err` on every
    /// `Result<_, ConnectError>` here. The `From` impl below keeps `?` converting from the unboxed source.
    #[error("websocket error during connect/register: {0}")]
    WebSocket(Box<tungstenite::Error>),

    /// The `et-connect` frame could not be serialised.
    #[error("failed to serialize the et-connect frame: {0}")]
    Serialize(#[from] serde_json::Error),

    /// No `et-connect-ack` arrived within a single attempt's budget.
    #[error("no et-connect-ack within {0:?}")]
    AckTimeout(Duration),

    /// The connection closed before any `et-connect-ack` arrived.
    #[error("connection closed before et-connect-ack")]
    ConnectionClosed,

    /// The hub answered the upgrade `403 Forbidden`: it refuses this client's address, so retrying cannot help.
    #[error("the hub refused the connection (403 Forbidden)")]
    Refused,
}

/// Only the upgrade handshake can produce an HTTP error, so a `403` here is the hub refusing the client.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "tungstenite::Error is non_exhaustive; every error but a refused upgrade stays a WebSocket error",
)]
impl From<tungstenite::Error> for ConnectError {
    fn from(err: tungstenite::Error) -> Self {
        match err {
            tungstenite::Error::Http(response) if response.status() == StatusCode::FORBIDDEN => Self::Refused,
            other => Self::WebSocket(Box::new(other)),
        }
    }
}

/// Human label for a [`ConnectStatus`], for log lines.
#[must_use]
pub const fn connect_status_label(status: &ConnectStatus) -> &'static str {
    match *status {
        ConnectStatus::Assigned => "assigned",
        ConnectStatus::Reconnected => "reconnected",
    }
}

/// Connect to the ws-server and complete the `et-connect` handshake.
///
/// Opens the websocket, sends `et-connect` (requesting `requested_agent_id` if given), and waits for `et-connect-ack`,
/// returning the live socket plus the assigned id and status.
///
/// The wait is a retry loop: the whole attempt (connect + register) is retried with exponential backoff until it
/// succeeds or `ack_timeout` elapses, so a runner started before the ws-server simply waits for it to come up.
/// `ack_timeout = None` retries forever. The backoff interval is floored so a small timeout never degrades into a busy-
/// loop. A hub that refuses the client ends the wait at once with [`ConnectError::Refused`].
pub async fn connect_and_register(
    ws_url: &str,
    requested_agent_id: Option<String>,
    ack_timeout: Option<Duration>,
) -> Result<(RegisteredSocket, String, ConnectStatus), ConnectError> {
    let policy = backoff_for_timeout(ack_timeout);
    let started_at = SystemTime::now();
    let mut n_past_retries = 0_u32;
    loop {
        let budget = attempt_budget(ack_timeout, started_at);
        match register_once(ws_url, requested_agent_id.clone(), budget).await {
            Ok(registered) => return Ok(registered),
            Err(err @ ConnectError::Refused) => return Err(err),
            Err(err) => match policy.should_retry(started_at, n_past_retries) {
                RetryDecision::Retry { execute_after } => {
                    let wait = execute_after.duration_since(SystemTime::now()).unwrap_or_default();
                    warn!(attempt = n_past_retries.saturating_add(1), error = %err, retry_in = ?wait,
                        "connect/register attempt failed; retrying");
                    tokio::time::sleep(wait).await;
                    n_past_retries = n_past_retries.saturating_add(1);
                }
                RetryDecision::DoNotRetry => return Err(err),
            },
        }
    }
}

/// Join the hub `ws` names, as a first connect or as a rejoin.
///
/// `held` is the id a lost connection was registered under, and `None` means the runner has not joined yet.
/// A first join requests `WS_AGENT_ID` within `WS_CONNECT_ACK_TIMEOUT`; a rejoin requests the held id within
/// `WS_RECONNECT_TIMEOUT`, so the runner keeps its storage bucket and the direct messages queued for it.
pub async fn join(
    ws: &config::WsConfig,
    held: Option<&str>,
) -> Result<(RegisteredSocket, String, ConnectStatus), ConnectError> {
    let (requested_agent_id, budget) = held.map_or_else(
        || (ws.agent_id.clone(), ws.connect_ack_timeout),
        |agent_id| (Some(agent_id.to_owned()), ws.reconnect_timeout),
    );
    connect_and_register(&ws.server_url, requested_agent_id, budget).await
}

/// Map a timeout to a retry policy.
///
/// `Some(total)` bounds total retry time to `total`; `None` retries forever. The backoff floor is a fraction of the
/// total but never below [`MIN_RETRY_INTERVAL`] (so a small timeout doesn't collapse the interval to near-zero and
/// hammer the server) nor above the cap.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of connect_and_register; kept separate for readability and future reuse",
)]
fn backoff_for_timeout(timeout: Option<Duration>) -> Box<dyn RetryPolicy + Send + Sync> {
    let retry_min = timeout.map_or(MIN_RETRY_INTERVAL, |total| {
        total
            .checked_div(8)
            .unwrap_or(MIN_RETRY_INTERVAL)
            .clamp(MIN_RETRY_INTERVAL, MAX_RETRY_INTERVAL)
    });
    let builder = ExponentialBackoff::builder().retry_bounds(retry_min, MAX_RETRY_INTERVAL);
    match timeout {
        Some(total) => Box::new(builder.build_with_total_retry_duration(total)),
        None => Box::new(builder.build_with_max_retries(u32::MAX)),
    }
}

/// Compute this attempt's connect budget.
///
/// The time left before the total deadline, clamped so one attempt can't overrun the cap and always gets a minimum
/// window to connect.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of connect_and_register; kept separate for readability and future reuse",
)]
fn attempt_budget(ack_timeout: Option<Duration>, started_at: SystemTime) -> Duration {
    ack_timeout.map_or(MAX_RETRY_INTERVAL, |total| {
        total
            .saturating_sub(started_at.elapsed().unwrap_or_default())
            .clamp(MIN_RETRY_INTERVAL, MAX_RETRY_INTERVAL)
    })
}

/// One connect + send-`et-connect` + await-`et-connect-ack`, bounded by `budget`.
#[expect(
    clippy::single_call_fn,
    reason = "one attempt of the connect_and_register retry loop; separated for readability",
)]
async fn register_once(
    ws_url: &str,
    requested_agent_id: Option<String>,
    budget: Duration,
) -> Result<(RegisteredSocket, String, ConnectStatus), ConnectError> {
    let attempt = async {
        let (mut socket, _response) = connect_async(ws_url).await?;
        let connect = serde_json::to_string(&ClientMessage::Connect {
            agent_id: requested_agent_id,
        })?;
        socket.send(tungstenite::Message::text(connect)).await?;
        while let Some(frame) = socket.next().await {
            let tungstenite::Message::Text(text) = frame? else {
                continue;
            };
            match ServerMessage::from_text_frame(&text) {
                Ok(ServerMessage::ConnectAck { agent_id, status }) => return Ok((socket, agent_id, status)),
                Ok(_) => {}
                Err(err) => warn!(error = %err, "ignoring undecodable et-* frame during handshake"),
            }
        }
        Err(ConnectError::ConnectionClosed)
    };
    tokio::time::timeout(budget, attempt)
        .await
        .unwrap_or_else(|_elapsed| Err(ConnectError::AckTimeout(budget)))
}

/// Errors produced while bootstrapping a module from the ws-server.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum BootstrapError {
    /// `ws_url` was not a `ws://` / `wss://` URL, so no HTTP base could be derived.
    #[error("could not derive HTTP base from WS_SERVER_URL={ws_url}")]
    InvalidWsUrl { ws_url: String },

    /// A REST request to the ws-server failed.
    ///
    /// Boxed: progenitor's `Error<()>` is ~136 bytes, which alone pushed this enum -- and every `Result<_,
    /// BootstrapError>` in both runners, which wrap it -- past `clippy::result_large_err`. The `From` impl below keeps
    /// `?` converting from the unboxed source.
    #[error(transparent)]
    Rest(Box<et_rest_client::Error<()>>),

    /// Streaming a response body chunk from the ws-server failed.
    ///
    /// `ByteStream` chunks surface as `reqwest::Error`, distinct from the typed `Rest` arm.
    #[error(transparent)]
    Stream(#[from] reqwest::Error),

    /// A module's `package.json` was not valid JSON.
    #[error(transparent)]
    PackageJsonInvalid(#[from] serde_path_to_error::Error<serde_json::Error>),

    /// A module's `package.json` parsed but had no `main` field.
    #[error("module {module} package.json missing `main` field")]
    PackageJsonMissingMain { module: String },
}

impl From<et_rest_client::Error<()>> for BootstrapError {
    fn from(err: et_rest_client::Error<()>) -> Self {
        Self::Rest(Box::new(err))
    }
}

/// Derive a module's HTTP base URL from the ws-server WebSocket URL.
///
/// Maps the scheme (`ws://` -> `http://`, `wss://` -> `https://`) and strips a trailing `/ws` path, e.g.
/// `ws://host:8080/ws` -> `http://host:8080`.
///
/// # Errors
/// Returns [`BootstrapError::InvalidWsUrl`] if `ws_url` is not a `ws://` /
/// `wss://` URL.
pub fn derive_http_base(ws_url: &str) -> Result<String, BootstrapError> {
    let (scheme, rest) = if let Some(suffix) = ws_url.strip_prefix("wss://") {
        ("https", suffix)
    } else if let Some(suffix) = ws_url.strip_prefix("ws://") {
        ("http", suffix)
    } else {
        return Err(BootstrapError::InvalidWsUrl {
            ws_url: ws_url.to_string(),
        });
    };
    let host_port = rest.strip_suffix("/ws").unwrap_or(rest);
    Ok(format!("{scheme}://{host_port}"))
}

/// Drain a progenitor `ByteStream` into a `Vec<u8>`.
///
/// # Errors
/// Returns [`BootstrapError::Stream`] if downloading a chunk fails.
pub async fn collect_byte_stream(mut stream: et_rest_client::ByteStream) -> Result<Vec<u8>, BootstrapError> {
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        buf.extend_from_slice(&chunk?);
    }
    Ok(buf)
}

/// Read a module's `main` entry-point filename from its `package.json`.
///
/// Fetches `package.json` from the ws-server and returns its `main` field, which names the file the runner downloads
/// next (a WASI component for the wasi runner, a JS entry for the web runner).
///
/// # Errors
/// Returns [`BootstrapError::Rest`] / [`BootstrapError::Stream`] if the fetch
/// fails, [`BootstrapError::PackageJsonInvalid`] if the body is not valid JSON,
/// or [`BootstrapError::PackageJsonMissingMain`] if it has no `main` field.
#[instrument(name = "fetch_package_json", skip(client), err)]
pub async fn fetch_main_field(client: &et_rest_client::Client, module_name: &str) -> Result<String, BootstrapError> {
    let bytes = fetch_package_json_bytes(client, module_name).await?;
    let mut deserializer = serde_json::Deserializer::from_slice(&bytes);
    let pkg: serde_json::Value = serde_path_to_error::deserialize(&mut deserializer)?;
    pkg.get("main")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| BootstrapError::PackageJsonMissingMain {
            module: module_name.to_string(),
        })
}

/// Fetch a module's raw `package.json`, retrying while the hub is not serving it yet.
///
/// Only the fetch is retried. A body that parses but has no `main` is a property of the module rather than of timing,
/// so it is left to fail on the first attempt instead of being deferred for the whole window.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of fetch_main_field; kept separate so the retry reads apart from the parsing",
)]
async fn fetch_package_json_bytes(
    client: &et_rest_client::Client,
    module_name: &str,
) -> Result<Vec<u8>, BootstrapError> {
    // Tokio's clock rather than the standard one, so the window is the same two minutes in production and something a
    // paused-time test can step through. The two are identical when time is running: this type reads the same monotonic
    // source, and only a runtime that has explicitly paused it behaves differently. Without it the only way to reach
    // the give-up arm below is to wait out the full `MODULE_WAIT`.
    let start = tokio::time::Instant::now();
    loop {
        match try_fetch_package_json(client, module_name).await {
            Ok(bytes) => return Ok(bytes),
            Err(err) => {
                if start.elapsed() >= MODULE_WAIT {
                    return Err(err);
                }
                debug!(module = module_name, %err, "module not served yet; retrying");
                tokio::time::sleep(MODULE_RETRY_INTERVAL).await;
            }
        }
    }
}

/// One attempt at a module's `package.json`, with no retry of its own.
#[expect(
    clippy::single_call_fn,
    reason = "the single attempt fetch_package_json_bytes retries; separate so the retry loop stays readable",
)]
async fn try_fetch_package_json(client: &et_rest_client::Client, module_name: &str) -> Result<Vec<u8>, BootstrapError> {
    fetch_module_file(client, module_name, "package.json").await
}

/// Fetch one file from the directory a module is served out of.
///
/// Built on the raw client rather than the typed `get_module_file`, which percent-encodes each argument as a single
/// path segment. A module is served under the name it publishes under, so the name carries the owner scope and holds a
/// `/` and an `@`; encoded they become `%2F` and `%40`, and the request then asks for a module no hub serves -- which
/// the hub answers with a 400 rather than the file. The same reason keeps the web runner's own module loader off the
/// typed call.
pub async fn fetch_module_file(
    client: &et_rest_client::Client,
    module_name: &str,
    path: &str,
) -> Result<Vec<u8>, BootstrapError> {
    let url = format!("{}/modules/{module_name}/{path}", client.baseurl());
    let response = client.client().get(url).send().await?.error_for_status()?;
    Ok(response.bytes().await?.to_vec())
}

/// Whether a [`fetch_module_file`] failure was the hub saying it serves no such file.
///
/// A caller for whom absence is an answer rather than a fault needs to tell the two apart, and going off the typed
/// client means there is no generated `ErrorResponse` variant to match on -- the status is what is left. Anything else,
/// including a hub that could not be reached at all, stays an error.
#[must_use]
pub fn is_module_file_missing(err: &BootstrapError) -> bool {
    let BootstrapError::Stream(err) = err else {
        return false;
    };
    err.status().is_some_and(|status| status.as_u16() == 404)
}
