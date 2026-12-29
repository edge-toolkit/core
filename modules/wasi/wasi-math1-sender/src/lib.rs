//! WASI Preview 2 trigger for the math1 family: the native counterpart of the browser `math1-sender`.
//!
//! Plays the fake-agent side of the math1 storage exchange under wasmtime: uploads the canonical input JSON
//! (embedded at build time from ws-test-server's `data/math1-input.json`, the same bytes every harness
//! injects) into this agent's own storage bucket, then broadcasts the `math1-input` pointer once a second so
//! math1 twins pick it up, compute, and store their models. This module only sends; each twin's stored
//! `math1-output.json` is the harness's (or the operator's) to inspect.
//!
//! It exists because the browser sender cannot leave the web runner, and every math1 scenario needs a trigger.
//! With only that one, a scenario pairing a WASI or pyo3 twin still had to start a web runner alongside it just
//! to be triggered -- which drags in `et-ws-web-runner`, the one crate the Windows lane excludes, and made
//! deployments that are otherwise Windows-clean untestable there.
//!
//! The pointer goes out as `client-message.relay-text`, not `broadcast-message`. The twins match a raw
//! unrecognised text frame relayed verbatim, and `broadcast-message` would wrap it in an `et-agent-message`
//! envelope that no twin looks inside -- so the wrong one is silently ignored rather than rejected.
//!
//! Crate-level cfg gate: the bindings this uses reference WASI imports that only resolve on `wasm32-wasip2`.
//! Gating the whole module on `target_os = "wasi"` lets the crate sit in the parent workspace -- `cargo check
//! --workspace` from the repo root produces an empty cdylib for the host target without linker errors.

#![cfg(target_os = "wasi")]
#![cfg_attr(feature = "docs", doc = "## Feature flags")]
#![cfg_attr(feature = "docs", doc = document_features::document_features!())]

use et_math1::{BROADCASTS, INPUT_FILENAME, pointer_frame};
use et_wasi_guest::et::ws_messages::messages::{AgentConnectionState, ClientMessage, RelayTextPayload, ServerMessage};
use et_wasi_guest::et::ws_wasi::ws;
use et_wasi_guest::exports::et::ws_wasi::entry::{EntryError, Guest};
use et_wasi_guest::wasi::keyvalue::store;
use et_wasi_guest::{info, sleep_ms, start};

const LOG_CONTEXT: &str = env!("CARGO_PKG_NAME");

/// The canonical input bytes, embedded from the committed file so there is one source of truth.
const MATH1_INPUT_JSON: &str = include_str!(env!("ET_MATH1_INPUT_PATH"));

/// Gap between broadcasts.
const BROADCAST_INTERVAL_MS: u64 = 1_000;

/// How long one roster poll takes while waiting for a twin to appear.
const PEER_POLL_INTERVAL_MS: u32 = 1_000;

/// How many roster polls to make before broadcasting regardless.
///
/// Covers the slowest twin startup seen -- 102s on a workstation whose `mise` and `cargo` caches were cold --
/// with room to spare, since the cost of waiting too long is nothing (the poll returns as soon as a twin is
/// there) while the cost of waiting too little is the window opening on an empty hub again. The ceiling it
/// implies, this many seconds plus the broadcast window, stays inside the run timeout a caller gives the
/// trigger, so the wait never runs so long that the broadcasts it was protecting get cut off instead.
const PEER_POLLS: u32 = 240;

struct Component;

impl Guest for Component {
    /// Store the canonical input in this agent's bucket, then broadcast the pointer naming it once a second.
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "entry.run is an async export of the WIT world, so the generated trait fixes the signature",
    )]
    async fn run() -> Result<(), EntryError> {
        let agent_id = start(LOG_CONTEXT)?;
        let own_bucket = store::open(&agent_id)?;
        own_bucket.set(INPUT_FILENAME, MATH1_INPUT_JSON.as_bytes())?;
        info(&format!("uploaded {INPUT_FILENAME} to bucket={agent_id}"));

        let pointer = pointer_frame(&agent_id);

        info("waiting for a twin to join the hub before broadcasting");
        if wait_for_peer(&agent_id) {
            info("a twin is on the hub; starting the broadcast window");
        } else {
            info("no twin joined within the wait; broadcasting anyway so a late one can still catch a pointer");
        }

        info(&format!(
            "broadcasting the math1-input pointer every {BROADCAST_INTERVAL_MS}ms, {BROADCASTS} times"
        ));
        for round in 1_u32..=BROADCASTS {
            ws::send(&ClientMessage::RelayText(RelayTextPayload {
                content: pointer.clone(),
            }))?;
            info(&format!("broadcast {round}/{BROADCASTS}"));
            sleep_ms(BROADCAST_INTERVAL_MS);
        }

        ws::disconnect();
        info("workflow complete");
        #[cfg(feature = "coverage")]
        et_wasi_guest::dump_coverage("et_ws_wasi_math1_sender.profraw");
        Ok(())
    }
}

/// Poll the hub's roster until an agent other than this one is connected, reporting whether one arrived.
///
/// This is what keeps the broadcast window a window on the exchange rather than on the twin's startup. A twin is
/// brought up only once this trigger has registered, and its startup -- `mise` resolving its config, `cargo run`'s
/// freshness check, the runner fetching its module and embedding an interpreter -- is minutes on a cold machine
/// and seconds on a warm one. Broadcasting from the moment this agent is ready spends that whole span talking to
/// an empty hub, so the count had to cover the slowest startup anyone might have, which no fixed count can: it
/// was 48s on `coverage (windows-latest)` and 102s on a workstation, against a trigger that only lives 110s.
/// Waiting here instead starts the window when there is something to hear it, and costs nothing when the twin is
/// already up, since the first poll sees it.
///
/// Not finding a peer is not an error. The roster can lag a twin that is connected, and a twin that joins late
/// still catches a pointer, so the window runs either way -- the wait is an optimisation of when it starts, and
/// treating its expiry as a failure would turn a slow hub into a failed deployment.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of run, named for what it waits on, as wait_for_pointer is in the twin",
)]
fn wait_for_peer(own_agent_id: &str) -> bool {
    for _ in 0_u32..PEER_POLLS {
        if ws::send(&ClientMessage::ListAgents).is_err() {
            return false;
        }
        // `recv` returns the moment the hub answers, so a reply that lists no peer is followed by a sleep that
        // makes each poll take the interval; only a `recv` that timed out has already spent it.
        match ws::recv(PEER_POLL_INTERVAL_MS) {
            Ok(Some(ServerMessage::ListAgentsResponse(payload)))
                if payload.agents.iter().any(|agent| {
                    agent.agent_id != own_agent_id && matches!(agent.state, AgentConnectionState::Connected)
                }) =>
            {
                return true;
            }
            Ok(None) => {}
            Ok(Some(_)) | Err(_) => sleep_ms(PEER_POLL_INTERVAL_MS.into()),
        }
    }
    false
}

et_wasi_guest::export!(Component);
