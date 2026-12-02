//! Covers which id and which budget `join` registers with, for a first connect and for a rejoin.
#![cfg(test)]

use std::time::Duration;

use edge_toolkit::ws::{ClientMessage, ConnectStatus, ServerMessage};
use et_ws_runner_common::config::WsConfig;
use et_ws_runner_common::{ConnectError, join};
use futures_util::{SinkExt as _, StreamExt as _};
use pretty_assertions::assert_eq;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;

/// A stub hub that takes one registration, reports the id it asked for, and acks it under that id.
async fn hub_echoing_the_requested_id() -> (String, oneshot::Receiver<Option<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (requested_tx, requested_rx) = oneshot::channel();
    let _hub = tokio::spawn(async move {
        let (stream, _addr) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        let Message::Text(text) = socket.next().await.unwrap().unwrap() else {
            panic!("the registration was not a text frame");
        };
        let ClientMessage::Connect { agent_id } = serde_json::from_str(&text).unwrap() else {
            panic!("the first frame was not et-connect");
        };
        let ack = ServerMessage::ConnectAck {
            agent_id: agent_id.clone().unwrap_or_else(|| "fresh".to_owned()),
            status: ConnectStatus::Assigned,
        };
        socket
            .send(Message::text(serde_json::to_string(&ack).unwrap()))
            .await
            .unwrap();
        requested_tx.send(agent_id).unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
    });
    (format!("ws://127.0.0.1:{port}/ws"), requested_rx)
}

/// The hub settings a runner would read, pointed at `server_url`.
fn ws_config(server_url: &str, agent_id: Option<&str>) -> WsConfig {
    let mut ws = WsConfig::for_server(server_url);
    ws.agent_id = agent_id.map(str::to_owned);
    ws.connect_ack_timeout = Some(Duration::from_secs(5));
    ws
}

#[tokio::test]
async fn a_first_join_requests_the_configured_id() {
    let (url, requested) = hub_echoing_the_requested_id().await;

    let (_socket, agent_id, _status) = join(&ws_config(&url, Some("agent-7")), None).await.unwrap();

    assert_eq!(requested.await.unwrap().as_deref(), Some("agent-7"));
    assert_eq!(agent_id, "agent-7");
}

#[tokio::test]
async fn a_first_join_with_no_configured_id_takes_the_one_assigned() {
    let (url, requested) = hub_echoing_the_requested_id().await;

    let (_socket, agent_id, _status) = join(&ws_config(&url, None), None).await.unwrap();

    assert_eq!(requested.await.unwrap(), None);
    assert_eq!(agent_id, "fresh");
}

#[tokio::test]
async fn a_rejoin_requests_the_id_it_held_rather_than_the_configured_one() {
    let (url, requested) = hub_echoing_the_requested_id().await;

    let (_socket, agent_id, _status) = join(&ws_config(&url, Some("agent-7")), Some("held")).await.unwrap();

    assert_eq!(requested.await.unwrap().as_deref(), Some("held"));
    assert_eq!(agent_id, "held");
}

#[tokio::test]
async fn a_rejoin_is_bounded_by_the_reconnect_timeout() {
    // Nothing listens here, so every attempt fails; only the reconnect timeout can end the wait.
    let mut ws = ws_config("ws://127.0.0.1:9/ws", None);
    ws.connect_ack_timeout = None;
    ws.reconnect_timeout = Some(Duration::from_millis(500));

    let joined = tokio::time::timeout(Duration::from_secs(10), join(&ws, Some("held")))
        .await
        .unwrap();

    // Windows answers a closed port only after retrying the SYN for about two seconds, so there the timeout cuts the
    // attempt short and the error is the attempt's own budget running out rather than the refusal.
    assert!(
        matches!(joined, Err(ConnectError::WebSocket(_) | ConnectError::AckTimeout(_))),
        "got {joined:?}",
    );
}
