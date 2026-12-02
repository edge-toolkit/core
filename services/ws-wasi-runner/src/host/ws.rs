//! Implements `et:ws-wasi/ws` using `tokio-tungstenite`.
//!
//! On `connect`, we open a websocket, send `ClientMessage::Connect` requesting `WS_AGENT_ID` if set, and spawn a
//! task that pumps inbound text messages into a channel and rejoins the hub under the same id whenever it is lost.
//! The `connect_ack` messages capture our assigned `agent_id`. Messages cross the WIT boundary as [`crate::convert`]
//! converts them.

use std::sync::Arc;
use std::time::Duration;

use edge_toolkit::ws::{ConnectStatus, ServerMessage};
use et_ws_runner_common::ConnectError;
use et_ws_runner_common::config::WsConfig;
use futures_util::SinkExt as _;
use futures_util::stream::{SplitSink, SplitStream, StreamExt as _};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, Notify, mpsc};
use tokio::task::JoinHandle;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite};
use tracing::{info, warn};

use crate::HostState;
use crate::bindings::et::ws_messages::messages::{
    ClientMessage as WitClientMessage, ServerMessage as WitServerMessage,
};
use crate::bindings::et::ws_wasi::ws::{Host, State, WsError};
use crate::convert::{Frame, client_frame, server_message, server_message_to_wit};

/// Send `frame` on the websocket open in `ws`.
///
/// # Errors
///
/// When the websocket is not open, or the frame could not be sent.
pub async fn send_frame(ws: &Mutex<Option<WsBackend>>, frame: Frame) -> Result<(), WsError> {
    let outgoing = match frame {
        Frame::Text(text) => tungstenite::Message::text(text),
        Frame::Binary(bytes) => tungstenite::Message::binary(bytes),
    };
    // Clone the sink Arc and release the outer lock before awaiting the inner send -- keeping `ws` locked across the
    // await would block every other ws-method call.
    let sink = ws
        .lock()
        .await
        .as_ref()
        .map(|backend| Arc::clone(&backend.sink))
        .ok_or(WsError::NotConnected)?;
    Ok(sink.lock().await.send(outgoing).await?)
}

/// The next message the hub sent on the websocket open in `ws`, waiting up to `timeout_ms`.
///
/// `None` when none arrived in that time.
///
/// # Errors
///
/// When the websocket is not open.
pub async fn next_message(ws: &Mutex<Option<WsBackend>>, timeout_ms: u32) -> Result<Option<ServerMessage>, WsError> {
    // Same lock-handoff pattern as `send_frame`: grab the inbox Arc, drop the outer lock, then await.
    let inbox = ws
        .lock()
        .await
        .as_ref()
        .map(|backend| Arc::clone(&backend.inbox))
        .ok_or(WsError::NotConnected)?;
    let mut rx = inbox.lock().await;
    let timeout = Duration::from_millis(u64::from(timeout_ms));
    Ok(tokio::time::timeout(timeout, rx.recv()).await.ok().flatten())
}

// The `et:ws-messages/messages` interface only declares types -- no functions. wasmtime-bindgen still requires a `Host`
// impl so the linker has somewhere to anchor the interface. The trait body is empty.
impl crate::bindings::et::ws_messages::messages::Host for HostState {}

type WsSink = SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, tungstenite::Message>;
type WsStream = SplitStream<WebSocketStream<MaybeTlsStream<TcpStream>>>;
type Joined = (et_ws_runner_common::RegisteredSocket, String, ConnectStatus);

/// Live state for an open websocket connection.
///
/// Owned by `HostState` behind a `Mutex`; replaced on disconnect. A connection the hub drops is rejoined in place, so
/// the backend outlives the socket it was opened with.
pub struct WsBackend {
    sink: Arc<Mutex<WsSink>>,
    inbox: Arc<Mutex<mpsc::UnboundedReceiver<ServerMessage>>>,
    agent_id: Arc<Mutex<Option<String>>>,
    connection_state: Arc<Mutex<State>>,
    /// Tripped by `disconnect`, so a rejoin still waiting for a hub gives up rather than holding the guest's close.
    closing: Arc<Notify>,
    reader: JoinHandle<()>,
    pinger: JoinHandle<()>,
}

/// What the reader task owns: the read half of the live socket, and what it needs to replace that socket.
struct Pump {
    stream: WsStream,
    inbox: mpsc::UnboundedSender<ServerMessage>,
    sink: Arc<Mutex<WsSink>>,
    agent_id: Arc<Mutex<Option<String>>>,
    state: Arc<Mutex<State>>,
    closing: Arc<Notify>,
    hub: WsConfig,
}

impl WsBackend {
    /// Open the socket and complete the et-connect handshake.
    ///
    /// Public so `tests/ws_backend.rs` can drive the reader pump, the rejoin and the heartbeat without standing up a
    /// wasmtime store: all three live in tasks this constructor spawns, and nothing else reaches them.
    pub async fn connect(hub: &WsConfig) -> Result<Self, WsError> {
        // The shared helper opens the socket and completes the et-connect handshake (with bounded retries), so the
        // agent_id is known the moment it returns -- no polling for ConnectAck afterwards. `ConnectError` cascades to
        // `WsError` via `From` (see host/error.rs).
        let (socket, assigned_id, status) = et_ws_runner_common::join(hub, None).await?;
        let (sink, stream) = socket.split();

        let (tx, rx) = mpsc::unbounded_channel::<ServerMessage>();
        // The handshake consumed the et-connect-ack frame; re-surface it to the guest's `recv()` so guests that read
        // it still see it as the first message. Cannot fail: `rx` (created just above) is still alive, so the channel
        // is open.
        let _seeded = tx.send(ServerMessage::ConnectAck {
            agent_id: assigned_id.clone(),
            status,
        });

        let agent_id = Arc::new(Mutex::new(Some(assigned_id)));
        let connection_state = Arc::new(Mutex::new(State::Connected));
        let sink_arc = Arc::new(Mutex::new(sink));
        let closing = Arc::new(Notify::new());

        let reader = tokio::spawn(read_and_rejoin(Pump {
            stream,
            inbox: tx,
            sink: Arc::clone(&sink_arc),
            agent_id: Arc::clone(&agent_id),
            state: Arc::clone(&connection_state),
            closing: Arc::clone(&closing),
            hub: hub.clone(),
        }));
        let pinger = tokio::spawn(ping(Arc::clone(&sink_arc), Arc::clone(&connection_state)));

        Ok(Self {
            sink: sink_arc,
            inbox: Arc::new(Mutex::new(rx)),
            agent_id,
            connection_state,
            closing,
            reader,
            pinger,
        })
    }

    /// The connection's state as the reader pump last left it.
    pub async fn current_state(&self) -> State {
        *self.connection_state.lock().await
    }

    /// Take the next inbound message, or `None` if none arrives within `timeout`.
    ///
    /// The guest-facing `recv` converts to WIT types on the way out; this is the same drain without that step, so a
    /// caller sees the `ServerMessage` the reader pump actually produced.
    pub async fn next_message(&self, timeout: Duration) -> Option<ServerMessage> {
        let mut rx = self.inbox.lock().await;
        tokio::time::timeout(timeout, rx.recv()).await.ok().flatten()
    }

    async fn current_agent_id(&self) -> String {
        self.agent_id.lock().await.clone().unwrap_or_default()
    }
}

/// Ends the reader and the heartbeat with the backend.
///
/// A guest that exits without `disconnect` then leaves no rejoin behind to register its id with a hub that comes back.
impl Drop for WsBackend {
    fn drop(&mut self) {
        self.reader.abort();
        self.pinger.abort();
    }
}

/// Forward the hub's frames to the guest inbox, rejoining under the same id each time the hub is lost.
///
/// The connection ends for good when the guest disconnects or drops its inbox, when `WS_RECONNECT_TIMEOUT` is `0s`, or
/// when a rejoin fails: no hub within the timeout, or one refusing the runner's address, as it does once eviction has
/// blocked it.
#[expect(clippy::single_call_fn, reason = "the reader task WsBackend::connect spawns")]
async fn read_and_rejoin(mut pump: Pump) {
    loop {
        forward_frames(&mut pump.stream, &pump.inbox).await;
        let closing = *pump.state.lock().await == State::Closing;
        if closing || pump.inbox.is_closed() || !pump.hub.rejoins() || !rejoin(&mut pump).await {
            break;
        }
    }
    *pump.state.lock().await = State::Closed;
}

/// Forward every Text/Binary data frame to the guest inbox until the socket ends or the inbox is dropped.
///
/// Each frame becomes a `ServerMessage` (foreign frames land in `RelayText`/`RelayBinary`); control frames are dropped,
/// and so is et-prefixed-but-malformed text, with a warn.
#[expect(
    clippy::single_call_fn,
    reason = "the reading half of read_and_rejoin, kept apart from its rejoin loop"
)]
async fn forward_frames(stream: &mut WsStream, inbox: &mpsc::UnboundedSender<ServerMessage>) {
    while let Some(Ok(msg)) = stream.next().await {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "control frames (Ping/Pong/Close/Frame) and any future variants are dropped"
        )]
        let frame = match msg {
            tungstenite::Message::Text(text) => Frame::Text(text.as_str().to_owned()),
            tungstenite::Message::Binary(bytes) => Frame::Binary(bytes.to_vec()),
            _ => continue,
        };
        match server_message(frame) {
            Ok(parsed) => {
                if inbox.send(parsed).is_err() {
                    return;
                }
            }
            Err(err) => warn!(error = %err, "dropping et-* frame with decode error"),
        }
    }
}

/// Rejoin the hub under the id this connection held, swapping the new socket in for the lost one.
///
/// The sink stays locked throughout, so a guest's `send` waits for the new connection instead of failing on the dead
/// one, and goes out in order once it is there. The new `et-connect-ack` reaches the guest's inbox as the first did.
/// Returns whether the runner is connected again.
#[expect(
    clippy::cognitive_complexity,
    clippy::single_call_fn,
    reason = "the rejoin step of read_and_rejoin, kept apart from its loop; the score is the log and select! macros"
)]
async fn rejoin(pump: &mut Pump) -> bool {
    let sink = Arc::clone(&pump.sink);
    let mut sink = sink.lock().await;
    *pump.state.lock().await = State::Connecting;
    let held = pump.agent_id.lock().await.clone();
    warn!(agent_id = ?held, "lost the hub; rejoining");
    let joined = tokio::select! {
        biased;
        () = pump.closing.notified() => return false,
        joined = et_ws_runner_common::join(&pump.hub, held.as_deref()) => joined,
    };
    adopt(pump, &mut sink, joined).await
}

/// Take the socket a rejoin produced in place of the lost one, or report why there is none.
#[expect(
    clippy::cognitive_complexity,
    clippy::single_call_fn,
    reason = "the outcome half of rejoin, kept apart from the wait; the score is its two log macros"
)]
async fn adopt(pump: &mut Pump, sink: &mut WsSink, joined: Result<Joined, ConnectError>) -> bool {
    let (socket, agent_id, status) = match joined {
        Ok(joined) => joined,
        Err(err) => {
            warn!(error = %err, "could not rejoin the hub; closing");
            return false;
        }
    };
    info!(%agent_id, status = et_ws_runner_common::connect_status_label(&status), "rejoined the hub");
    let (new_sink, new_stream) = socket.split();
    *sink = new_sink;
    pump.stream = new_stream;
    *pump.agent_id.lock().await = Some(agent_id.clone());
    *pump.state.lock().await = State::Connected;
    let _announced = pump.inbox.send(ServerMessage::ConnectAck { agent_id, status });
    true
}

/// Ping the hub every heartbeat until the connection closes for good.
///
/// The server's `last_activity` only bumps on inbound frames, so a guest that does multi-second compute between
/// `connect()` and its first send would otherwise trip the 15s idle close; its `handle_inbound` counts a Ping as
/// activity.
#[expect(clippy::single_call_fn, reason = "the heartbeat task WsBackend::connect spawns")]
async fn ping(sink: Arc<Mutex<WsSink>>, state: Arc<Mutex<State>>) {
    // The first immediate tick is already consumed, so no ping goes out before the handshake.
    let mut interval = et_ws_runner_common::heartbeat_interval().await;
    loop {
        let _: tokio::time::Instant = interval.tick().await;
        if !matches!(*state.lock().await, State::Connecting | State::Connected) {
            break;
        }
        // A failed ping is the reader task's to act on: it sees the same loss and rejoins, and the heartbeat carries on
        // over the new socket.
        let _pinged = sink
            .lock()
            .await
            .send(tungstenite::Message::Ping(tungstenite::Bytes::new()))
            .await;
    }
}

impl Host for HostState {
    async fn connect(&mut self) -> Result<(), WsError> {
        {
            let slot = self.ws.lock().await;
            if slot.is_some() {
                return Err(WsError::AlreadyConnected);
            }
        }
        // `connect_and_register` already completed the handshake, so the backend comes back `Connected` with its
        // agent_id set -- guests can call `agent_id()` immediately, no poll-wait needed.
        let backend = WsBackend::connect(&self.hub).await?;
        {
            let mut slot = self.ws.lock().await;
            *slot = Some(backend);
        }
        Ok(())
    }

    async fn get_state(&mut self) -> State {
        let slot = self.ws.lock().await;
        match slot.as_ref() {
            Some(bridge) => bridge.current_state().await,
            None => State::Closed,
        }
    }

    async fn agent_id(&mut self) -> String {
        let slot = self.ws.lock().await;
        match slot.as_ref() {
            Some(bridge) => bridge.current_agent_id().await,
            None => String::default(),
        }
    }

    /// Send the guest's `message` as the frame it goes out as.
    async fn send(&mut self, message: WitClientMessage) -> Result<(), WsError> {
        send_frame(&self.ws, client_frame(message)?).await
    }

    /// The next message, waiting up to `timeout_ms`, in the world's types.
    async fn recv(&mut self, timeout_ms: u32) -> Result<Option<WitServerMessage>, WsError> {
        match next_message(&self.ws, timeout_ms).await? {
            Some(message) => Ok(Some(server_message_to_wit(message)?)),
            None => Ok(None),
        }
    }

    async fn disconnect(&mut self) {
        let mut slot = self.ws.lock().await;
        if let Some(backend) = slot.as_ref() {
            *backend.connection_state.lock().await = State::Closing;
            backend.closing.notify_one();
            let _closed: Result<(), _> = backend.sink.lock().await.close().await;
        }
        *slot = None;
    }
}
