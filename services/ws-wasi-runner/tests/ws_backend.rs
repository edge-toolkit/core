//! Host websocket backend: the binary relay in both directions, the heartbeat, and joining and rejoining the hub.
//!
//! `modules.rs` drives whole guests end to end, but no bundled guest sends or receives a binary relay frame, none sits
//! still long enough for the 5s heartbeat to tick, and none outlives its hub -- so those paths were uncovered. The
//! inbound, heartbeat and rejoin ones live in tasks `WsBackend::connect` spawns and are unreachable through the guest
//! API, hence driving the backend directly here against an in-process ws-server.
#![cfg(test)]
#![expect(
    clippy::arithmetic_side_effects,
    reason = "integration test: the deadline arithmetic cannot overflow within a test's lifetime",
)]

use std::time::Duration;

use edge_toolkit::ws::{ClientMessage, ServerMessage};
use et_ws_runner_common::config::WsConfig;
use et_ws_wasi_runner::HostState;
use et_ws_wasi_runner::bindings::et::ws_messages::messages::{
    ClientEventPayload, ClientMessage as WitClientMessage, CloudEvent as WitCloudEvent, RelayBinaryPayload,
};
use et_ws_wasi_runner::bindings::et::ws_wasi::ws::{Host as _, State, WsError};
use et_ws_wasi_runner::host::ws::WsBackend;
use futures_util::{SinkExt as _, StreamExt as _};
use pretty_assertions::assert_eq;
use tokio_tungstenite::{connect_async, tungstenite};

/// Handshake budget for the raw peer.
const ACK_TIMEOUT: Duration = Duration::from_secs(10);
/// Handshake budget for the backend under test, the minute `start_on` says a hub's start can take.
///
/// A hub on a contended Windows lane answered nothing for the whole of `ACK_TIMEOUT` after it was started, failing
/// with `WsError::Transport("no et-connect-ack within 4.4959645s")` on the last attempt, at
/// `https://github.com/edge-toolkit/core/actions/runs/47307080136/job/144952730586` (coverage) and
/// `https://github.com/edge-toolkit/core/actions/runs/47338473178/job/145059831770` (servercore).
const BACKEND_ACK_TIMEOUT: Duration = Duration::from_mins(1);
/// How long to wait for a relayed frame to come back round through the hub.
const RELAY_TIMEOUT: Duration = Duration::from_secs(10);

/// The hub settings a backend under test joins `ws_url` with: the handshake budget, and no rejoining.
fn hub(ws_url: &str) -> WsConfig {
    let mut hub = WsConfig::for_server(ws_url);
    hub.connect_ack_timeout = Some(BACKEND_ACK_TIMEOUT);
    hub.reconnect_timeout = Some(Duration::ZERO);
    hub
}

/// The id in the next `et-connect-ack` in the backend's inbox, skipping anything else, within `within`.
async fn next_ack(backend: &WsBackend, within: Duration) -> String {
    let deadline = tokio::time::Instant::now() + within;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline - tokio::time::Instant::now();
        let Some(message) = backend.next_message(remaining).await else {
            break;
        };
        if let ServerMessage::ConnectAck { agent_id, .. } = message {
            return agent_id;
        }
    }
    panic!("no et-connect-ack reached the guest inbox");
}

/// Wait up to [`RELAY_TIMEOUT`] for the backend to reach `state`, returning the state it was last in.
async fn settles_in(backend: &WsBackend, state: State) -> State {
    let deadline = tokio::time::Instant::now() + RELAY_TIMEOUT;
    loop {
        let current = backend.current_state().await;
        if current == state || tokio::time::Instant::now() >= deadline {
            return current;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A backend asks the hub for the id `WS_AGENT_ID` names, and the guest sees it acked.
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn the_first_join_requests_the_configured_agent_id() {
    let server = et_ws_test_server::start();
    let mut config = hub(&server.ws_url);
    config.agent_id = Some("wasi-worker".to_owned());

    let backend = WsBackend::connect(&config).await.unwrap();

    assert_eq!(next_ack(&backend, RELAY_TIMEOUT).await, "wasi-worker");
}

/// A backend whose hub restarts on the same address rejoins it under the id it held, and the guest sees the new ack.
#[test_log::test(tokio::test(flavor = "multi_thread"))]
async fn a_lost_hub_is_rejoined_under_the_same_id() {
    let port = et_test_helpers::reserve_port();
    let server = et_ws_test_server::start_on(port);
    let mut config = hub(&server.ws_url);
    // Outlasts the replacement hub's start, which `start_on` says can take most of a minute, and the rejoin's ack is
    // waited for as long, since that start can run on after `start_on` returns.
    let rejoin_budget = Duration::from_mins(3);
    config.reconnect_timeout = Some(rejoin_budget);
    let backend = WsBackend::connect(&config).await.unwrap();
    let held = next_ack(&backend, RELAY_TIMEOUT).await;

    server.stop().await;
    let replacement = et_ws_test_server::start_on(port);

    assert_eq!(next_ack(&backend, rejoin_budget).await, held);
    assert_eq!(settles_in(&backend, State::Connected).await, State::Connected);
    drop(replacement);
}

/// With `WS_RECONNECT_TIMEOUT=0s` a backend closes with its hub rather than rejoining.
#[test_log::test(tokio::test(flavor = "multi_thread"))]
async fn a_zero_reconnect_timeout_closes_with_the_hub() {
    let server = et_ws_test_server::start();
    let backend = WsBackend::connect(&hub(&server.ws_url)).await.unwrap();

    server.stop().await;

    assert_eq!(settles_in(&backend, State::Closed).await, State::Closed);
}

/// A rejoin that finds no hub within `WS_RECONNECT_TIMEOUT` gives up and closes.
#[test_log::test(tokio::test(flavor = "multi_thread"))]
async fn a_rejoin_that_finds_no_hub_in_time_closes() {
    let server = et_ws_test_server::start();
    let mut config = hub(&server.ws_url);
    config.reconnect_timeout = Some(Duration::from_secs(1));
    let backend = WsBackend::connect(&config).await.unwrap();

    server.stop().await;

    assert_eq!(settles_in(&backend, State::Closed).await, State::Closed);
}

/// A backend dropped while it waits for a lost hub stops waiting, so it never registers with a hub that comes back.
#[test_log::test(tokio::test(flavor = "multi_thread"))]
async fn a_dropped_backend_does_not_rejoin() {
    let port = et_test_helpers::reserve_port();
    let server = et_ws_test_server::start_on(port);
    let mut config = hub(&server.ws_url);
    config.reconnect_timeout = None;
    let backend = WsBackend::connect(&config).await.unwrap();
    server.stop().await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    drop(backend);
    let replacement = et_ws_test_server::start_on(port);
    let ws_url = replacement.ws_url.clone();
    let agents = tokio::task::spawn_blocking(move || {
        et_ws_test_server::wait_for_connected_agents(&ws_url, 1, Duration::from_secs(10))
    })
    .await
    .unwrap();

    assert_eq!(agents, Vec::<String>::new());
}

/// A guest disconnecting while its backend waits for a lost hub ends the wait rather than hanging on it.
#[test_log::test(tokio::test(flavor = "multi_thread"))]
async fn disconnecting_during_a_rejoin_does_not_wait_for_the_hub() {
    let server = et_ws_test_server::start();
    let mut config = hub(&server.ws_url);
    config.reconnect_timeout = None;
    let mut state = HostState::new(&server.base_url, config, false);
    state.connect().await.unwrap();
    server.stop().await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    tokio::time::timeout(RELAY_TIMEOUT, state.disconnect()).await.unwrap();

    assert_eq!(state.get_state().await, State::Closed);
}

/// Connect a plain websocket client and complete et-connect, returning the registered socket.
///
/// Deliberately not `WsBackend`: the point is to have a second agent the hub will relay *to*, driven with raw frames,
/// so the backend under test is the only thing being measured.
async fn connect_peer(
    ws_url: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let (mut socket, _response) = connect_async(ws_url).await.unwrap();
    let connect = serde_json::to_string(&ClientMessage::Connect { agent_id: None }).unwrap();
    socket.send(tungstenite::Message::text(connect)).await.unwrap();

    let deadline = tokio::time::Instant::now() + ACK_TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline - tokio::time::Instant::now();
        let Ok(Some(Ok(frame))) = tokio::time::timeout(remaining, socket.next()).await else {
            break;
        };
        let tungstenite::Message::Text(text) = frame else {
            continue;
        };
        if matches!(
            serde_json::from_str::<ServerMessage>(&text),
            Ok(ServerMessage::ConnectAck { .. }),
        ) {
            return socket;
        }
    }
    panic!("peer never received its et-connect-ack");
}

/// A binary frame from another agent reaches the guest inbox as `RelayBinary`.
///
/// The hub forwards any frame it cannot parse as a known `ClientMessage` verbatim, so a raw binary payload lands on the
/// reader pump's `Message::Binary` arm -- the one that calls `from_binary_frame`.
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn binary_frame_arrives_as_relay_binary() {
    let server = et_ws_test_server::start();
    let backend = WsBackend::connect(&hub(&server.ws_url)).await.unwrap();
    let mut peer = connect_peer(&server.ws_url).await;

    let payload = b"\x00\x01\x02 binary relay \xff".to_vec();
    peer.send(tungstenite::Message::binary(payload.clone())).await.unwrap();

    // The ack the handshake already consumed is re-surfaced as the first inbox message, so skip past it.
    let deadline = tokio::time::Instant::now() + RELAY_TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline - tokio::time::Instant::now();
        let Some(message) = backend.next_message(remaining).await else {
            break;
        };
        if let ServerMessage::RelayBinary { content } = message {
            assert_eq!(
                content, payload,
                "the relayed bytes must survive the round trip unchanged",
            );
            return;
        }
    }
    panic!("no RelayBinary reached the guest inbox");
}

/// The heartbeat keeps the connection open past the server's idle-close window.
///
/// The server only bumps `last_activity` on inbound frames and closes an idle connection at 15s, so a backend whose
/// pinger never ticked is shut by the time this assertion runs. Staying `Connected` is therefore direct evidence the
/// pinger loop ran and its `Ping` was accepted as activity.
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn heartbeat_keeps_the_connection_past_the_idle_close() {
    let server = et_ws_test_server::start();
    let backend = WsBackend::connect(&hub(&server.ws_url)).await.unwrap();

    // Comfortably past the 15s idle close, with nothing else sent on the socket in the meantime.
    tokio::time::sleep(Duration::from_secs(18)).await;

    assert_eq!(
        backend.current_state().await,
        State::Connected,
        "an idle backend must be held open by its own heartbeat",
    );
}

/// A guest-sent `relay-binary` leaves as a raw binary frame another agent receives verbatim.
///
/// The outbound counterpart to the test above, and it goes through `HostState` rather than `WsBackend` because the WIT-
/// to-Rust conversion and the relay-vs-typed-JSON choice both live in `<HostState as Host>::send`. Constructing the
/// state needs no wasmtime store -- it is a plain struct of the URLs and the REST client.
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn relay_binary_leaves_as_a_raw_binary_frame() {
    let server = et_ws_test_server::start();
    let mut peer = connect_peer(&server.ws_url).await;
    let mut state = HostState::new(&server.base_url, hub(&server.ws_url), false);
    state.connect().await.unwrap();

    let payload = b"\x10\x20 outbound relay \xfe".to_vec();
    state
        .send(WitClientMessage::RelayBinary(RelayBinaryPayload {
            content: payload.clone(),
        }))
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + RELAY_TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline - tokio::time::Instant::now();
        let Ok(Some(Ok(frame))) = tokio::time::timeout(remaining, peer.next()).await else {
            break;
        };
        if let tungstenite::Message::Binary(bytes) = frame {
            assert_eq!(
                bytes.to_vec(),
                payload,
                "the relay must not wrap or re-encode the bytes",
            );
            return;
        }
    }
    panic!("the peer never received the relayed binary frame");
}

/// Send a guest client event written with `time` and `specversion` through a host that has no connection.
///
/// The WIT-to-wire conversion runs ahead of the connection check, so no server is needed to reach it.
async fn send_guest_event(time: &str, specversion: &str) -> Result<(), WsError> {
    let mut state = HostState::new("http://127.0.0.1:9", WsConfig::for_server("ws://127.0.0.1:9/ws"), false);
    let event = WitCloudEvent {
        data: "{}".to_owned(),
        id: "event-1".to_owned(),
        source: "/modules/test".to_owned(),
        specversion: specversion.to_owned(),
        time: time.to_owned(),
        type_: "et.app.loaded".to_owned(),
    };
    state
        .send(WitClientMessage::ClientEvent(ClientEventPayload { event }))
        .await
}

/// A guest event whose `time` is not an RFC 3339 timestamp is refused as undecodable before anything is sent.
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn a_client_event_with_an_unparsable_time_is_refused() {
    let sent = send_guest_event("yesterday", "1.0").await;
    assert!(matches!(sent, Err(WsError::Decode(_))));
}

/// A guest event declaring a `specversion` the protocol does not support is refused the same way.
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn a_client_event_at_an_unsupported_specversion_is_refused() {
    let sent = send_guest_event("2026-10-06T00:00:00Z", "0.3").await;
    assert!(matches!(sent, Err(WsError::Decode(_))));
}
