//! Integration tests: start an in-process et-ws-server and exercise each
//! bundled Python module through `et-ws-pyo3-runner`. Mirrors the single
//! `tests/modules.rs` the other runners use (`services/ws-wasi-runner`,
//! `services/ws-web-runner`), but the pyo3 modules are long-lived agents the
//! test drives over WebSocket rather than run-and-exit components, so each
//! case carries its own trigger + expectation via [`Exchange`].
//!
//! Every case shares one control client, one `list_agents` peer-wait, one
//! spawn path, and one module-directory helper. `no_hooks` is the exception --
//! it needs no server and asserts a non-zero exit -- so it is a separate test.

#![cfg(test)]
#![expect(
    clippy::arithmetic_side_effects,
    clippy::float_arithmetic,
    clippy::single_call_fn,
    reason = "integration test: poll math, float tolerance check, step helpers",
)]

use std::error::Error;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use backon::{ExponentialBuilder, RetryableWithContext as _};
use command_error::CommandExt as _;
use edge_toolkit::config::{Language, mise_env_includes, mise_python_site_packages, mise_where};
use edge_toolkit::ws::{ClientMessage, ServerMessage};
use et_rest_client::ClientInfo as _;
use et_test_helpers::ChildGuard;
use futures_util::{SinkExt as _, StreamExt as _};
use rstest::rstest;
use tokio_tungstenite::{connect_async, tungstenite};

/// `run_exchange` budget for the torch case, whose first inference after the cold `import torch` is slow.
const TORCH_EXCHANGE_BUDGET: Duration = Duration::from_mins(3);
/// `run_exchange` budget for the quick (non-torch) cases, counted from the runner's registration.
const EXCHANGE_BUDGET: Duration = Duration::from_secs(30);
/// How long a case waits for its runner to register, before its exchange budget starts.
///
/// A runner's cold start on a contended Windows coverage lane has run past a minute, all of it before `on_connect`
/// gives the module its bucket -- and the torch case's cold first `import torch` (a ~400 MB package) happens
/// before the runner connects at all. Counted apart, so the exchange that follows keeps its whole budget. With
/// registration inside the 30s exchange budget, the quick cases failed on the Windows coverage lane with
/// `Error: "runner never registered"`, the runner's first connect arriving ~48s after the hub started, after the
/// case had already stopped it: `https://github.com/edge-toolkit/core/actions/runs/46991588857/job/143859895495`.
const REGISTRATION_BUDGET: Duration = Duration::from_mins(3);
/// Wait for a single reply frame within an exchange step.
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
/// Exponential-backoff bounds for the peer-registration poll.
///
/// Tight at first, then cheap while we wait out a slow cold start. Driven by `backon`; the total wall-clock is
/// capped by the case's exchange budget.
const POLL_BACKOFF_MIN: Duration = Duration::from_millis(50);
const POLL_BACKOFF_MAX: Duration = Duration::from_millis(500);
/// How long each poll round drains inbound frames looking for the peer before backing off.
const POLL_DRAIN_WINDOW: Duration = Duration::from_millis(250);
/// How long a runner gets to exit by itself once its hub has stopped, which takes it well under a second.
const RUNNER_EXIT_TIMEOUT: Duration = Duration::from_secs(30);
const RUST_LOG: &str = "RUST_LOG";
/// How long a runner keeps trying to rejoin a hub it has lost.
const RECONNECT_TIMEOUT: &str = "WS_RECONNECT_TIMEOUT";
/// How long a runner whose hub restarts keeps trying to rejoin it, which has to outlast the replacement hub's start.
const REJOIN_BUDGET: &str = "3m";

type ControlSocket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// When a case may not be runnable, the condition under which it self-skips.
enum Gate {
    /// Always runs (needs only the embedded interpreter + bundled module).
    Always,
    /// Needs the `python` mise env loaded (interpreter + its site-packages).
    Python,
    /// Needs `python` loaded *and* `pipx:torch` reachable on a site-packages dir.
    Torch,
}

/// A module's trigger frame and the assertion made on the reply.
enum Exchange {
    /// Broadcast `send`; expect the reply to contain `send` plus every `extra` needle.
    /// `extra: &[]` is a plain round-trip (echo); extra needles prove a transform ran (cowsay).
    TextContains {
        send: &'static str,
        extra: &'static [&'static str],
    },
    /// Broadcast text; parse the reply as JSON and run the checker.
    TextJson(&'static str, fn(&serde_json::Value) -> Result<(), Box<dyn Error>>),
    /// Send `key` while nothing is stored, then `key\0value`, then `key`; expect an empty reply, then `value`.
    StoragePutGet {
        key: &'static str,
        value: &'static [u8],
    },
    /// Send `key`, which the hub's storage refuses; expect the reply to be the error the module was raised.
    StorageGetRefused(&'static str),
    /// Send `[count]`; expect exactly `count` one-byte frames `0..count`.
    Fanout(u8),
    /// Send the bytes as a binary frame; expect the same bytes back.
    BinaryEcho(&'static [u8]),
}

#[rstest]
#[case::echo(
    "echo",
    Gate::Always,
    Exchange::TextContains { send: r#"{"hello":"world","from":"control"}"#, extra: &[] },
)]
#[case::storage(
    "storage_pingpong",
    Gate::Always,
    Exchange::StoragePutGet { key: "hello.txt", value: b"a quick brown fox jumps over the lazy dog" },
)]
// `nul.txt` fits the client's `Filename` pattern, which cannot tell reserved names, so storage answers `400`.
#[case::storage_refused("storage_pingpong", Gate::Always, Exchange::StorageGetRefused("nul.txt"))]
// A URL drops a `..` segment, so a request for one would ask for another path and answer `404`, as for a missing key.
#[case::storage_parent_refused(
    "storage_pingpong",
    Gate::Always,
    Exchange::StorageGetRefused(Component::ParentDir.as_os_str().to_str().unwrap()),
)]
#[case::fanout("fanout", Gate::Always, Exchange::Fanout(5))]
// cowsay reuses echo's Exchange: the payload must round-trip *and* carry the cow's `^__^`,
// proving the module imported the mise-provided cowsay and rendered our input.
#[case::python_cowsay(
    "cowsay_probe",
    Gate::Python,
    Exchange::TextContains { send: "cowsay-round-trip", extra: &["^__^"] },
)]
#[case::python_torch("torch_inference", Gate::Torch, Exchange::TextJson("run-torch", check_torch))]
#[case::echo_binary("echo", Gate::Always, Exchange::BinaryEcho(b"\x00binary\xffframe"))]
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn module_behaves(
    #[case] module: &str,
    #[case] gate: Gate,
    #[case] exchange: Exchange,
) -> Result<(), Box<dyn Error>> {
    if skipped(module, &gate) {
        return Ok(());
    }

    if matches!(gate, Gate::Torch) {
        warm_torch_import();
    }

    let server = et_ws_test_server::start();
    // Control client registers first so the runner has a peer to broadcast to.
    let (mut control, control_id) = control_client(&server.ws_url).await?;
    let mut runner = spawn_runner(module, &[module_dir(module)], &server.ws_url, &[]);

    // torch's first op is slow; the rest are quick.
    let budget = if matches!(gate, Gate::Torch) {
        TORCH_EXCHANGE_BUDGET
    } else {
        EXCHANGE_BUDGET
    };
    // Registration and exchange each get a deadline of their own, one after the other rather than one inside the
    // other, so neither can spend the other's time. The per-step `REPLY_TIMEOUT` inside the exchange helpers
    // cannot push a case past `budget` -- whatever the steps do, this `timeout` cuts them off at it.
    // Each error is reduced to its message in the expression that produces it: the boxed error is not `Send`, so a
    // binding holding it across a later await would make this test's future not `Send` either.
    let registered = match wait_for_peer(&mut control, &control_id, REGISTRATION_BUDGET).await {
        Ok(()) => Ok(()),
        Err(err) => Err(err.to_string()),
    };
    let verdict = match registered {
        Ok(()) => match tokio::time::timeout(budget, run_exchange(&mut control, &exchange)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => Err(err.to_string()),
            Err(_elapsed) => Err(format!("`{module}` exchange timed out")),
        },
        Err(message) => Err(message),
    };

    let stopped = stop_hub(&server, &mut runner).await;
    verdict?;
    stopped
}

/// Load-time sanity check: a module defining none of the runner hooks must fail to load.
///
/// The import happens in `initialize`, before any connection, so no server is needed and the runner exits
/// non-zero.
#[test]
fn no_hooks_fails_to_load() -> Result<(), Box<dyn Error>> {
    // Raw `.output()` (not `output_checked`) on purpose: a non-zero exit is the asserted-for outcome here, so
    // we must inspect `output.status`/`output.stderr` rather than have a checked call turn it into an error.
    let output = Command::new(env!("CARGO_BIN_EXE_et-ws-pyo3-runner"))
        .env("RUNNER_MODULE", "no_hooks")
        .env("PYO3_PYTHONPATH", module_dir("no_hooks"))
        // Safety net: if the check regressed and import succeeded, bound the
        // otherwise-forever connect retry so the assertion below fires instead.
        .env("RUNNER_TIMEOUT", "10s")
        .env("RUST_LOG", "error")
        .output()?;

    if output.status.success() {
        return Err(format!("a hookless module must fail to load; got {:?}", output.status).into());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.contains("none of the runner hooks") {
        return Err(format!("stderr should explain the missing hooks; got: {stderr}").into());
    }
    Ok(())
}

/// `RUNNER_TIMEOUT` must trigger a graceful shutdown, not an abrupt drop.
///
/// `drive`'s shutdown arm returns so `run` still executes its teardown (queue `on_shutdown`, join the Python
/// worker, close the socket). `echo` loads without any gated toolchain, so the runner reaches its connected run
/// loop before the short timeout trips; a clean (zero) exit code then confirms the teardown path ran to
/// completion.
///
/// It runs with `ET_TEST_COVERAGE=false`, the one case here that does, so that a coverage build also runs its
/// hooks with measurement compiled in but never started, as it is whenever that variable is not `true`.
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn shuts_down_gracefully_on_timeout() -> Result<(), Box<dyn Error>> {
    let server = et_ws_test_server::start();
    let rust_log = std::env::var(RUST_LOG).unwrap_or_else(|_| "warn".to_string());
    let mut runner = Command::new(env!("CARGO_BIN_EXE_et-ws-pyo3-runner"))
        .env("RUNNER_MODULE", "echo")
        .env("PYO3_PYTHONPATH", module_dir("echo"))
        .env("WS_SERVER_URL", &server.ws_url)
        .env("RUNNER_TIMEOUT", "3s")
        .env("ET_TEST_COVERAGE", "false")
        .env("RUST_LOG", rust_log)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn_checked()?
        .into_child();

    // The runner self-exits shortly after the 3s timeout; the outer bound only stops a regression from hanging
    // the suite. It covers the cold start too, which alone took ~29s on the Windows coverage lane, where a 30s
    // bound failed with `Error: "runner did not shut down gracefully within 30s"` a second after the runner's
    // first connect: `https://github.com/edge-toolkit/core/actions/runs/47242294572/job/144735909211`.
    // `try_wait` polls without blocking the current-thread runtime.
    let bound = REGISTRATION_BUDGET + RUNNER_EXIT_TIMEOUT;
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = runner.try_wait()? {
            break status;
        }
        if start.elapsed() >= bound {
            runner.kill()?;
            let _reaped = runner.wait()?;
            return Err(format!("runner did not shut down gracefully within {bound:?}").into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    if !status.success() {
        return Err(format!("runner should exit cleanly after graceful timeout shutdown, got {status:?}").into());
    }
    Ok(())
}

/// A runner whose hub restarts on the same address rejoins it under the id it held, and serves it again.
#[test_log::test]
fn rejoins_a_restarted_hub_under_its_id() -> Result<(), Box<dyn Error>> {
    let port = et_test_helpers::reserve_port();
    let server = et_ws_test_server::start_on(port);
    let mut runner = spawn_runner(
        "echo",
        &[module_dir("echo")],
        &server.ws_url,
        &[(RECONNECT_TIMEOUT, REJOIN_BUDGET)],
    );
    let before = et_ws_test_server::wait_for_connected_agents(&server.ws_url, 1, REGISTRATION_BUDGET);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(server.stop());

    let replacement = et_ws_test_server::start_on(port);
    let after = et_ws_test_server::wait_for_connected_agents(&replacement.ws_url, 1, REGISTRATION_BUDGET);
    let echoed = runtime.block_on(async {
        let (mut control, control_id) = control_client(&replacement.ws_url).await?;
        wait_for_peer(&mut control, &control_id, EXCHANGE_BUDGET).await?;
        exchange_text_contains(&mut control, r#"{"after":"restart"}"#, &[]).await
    });

    let Some([agent_id]) = (after == before).then_some(after.as_slice()) else {
        return Err(format!("registered as {before:?} before the hub restarted and as {after:?} after").into());
    };
    echoed?;
    runtime.block_on(evict(&replacement, agent_id))?;
    stops_cleanly(&mut runner)
}

/// An evicted runner stops cleanly rather than trying to rejoin a hub that now refuses its address.
#[test_log::test]
fn stops_once_evicted() -> Result<(), Box<dyn Error>> {
    let server = et_ws_test_server::start();
    let mut runner = spawn_runner(
        "echo",
        &[module_dir("echo")],
        &server.ws_url,
        &[(RECONNECT_TIMEOUT, "10m")],
    );
    let agents = et_ws_test_server::wait_for_connected_agents(&server.ws_url, 1, REGISTRATION_BUDGET);
    let [agent_id] = agents.as_slice() else {
        return Err(format!("expected the runner alone to register, got {agents:?}").into());
    };

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(evict(&server, agent_id))?;
    stops_cleanly(&mut runner)
}

/// A hub refusing the runner's address at its first connect is a failure to start, not a clean stop.
#[test]
fn fails_to_start_when_refused() -> Result<(), Box<dyn Error>> {
    let (port, _requests) = et_test_helpers::http_answering("403 Forbidden");
    let output = Command::new(env!("CARGO_BIN_EXE_et-ws-pyo3-runner"))
        .current_dir(edge_toolkit::config::get_project_root())
        .env("RUNNER_MODULE", "echo")
        .env("PYO3_PYTHONPATH", colon_free(&module_dir("echo")))
        .env("WS_SERVER_URL", format!("ws://127.0.0.1:{port}/ws"))
        .env("RUNNER_TIMEOUT", "30s")
        .env("RUST_LOG", "error")
        .output()?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() || !stderr.contains("Refused") {
        return Err(format!(
            "a refused first connect should fail; got {:?} and stderr: {stderr}",
            output.status,
        ).into());
    }
    Ok(())
}

/// Evict `agent_id` from `server` through its admin API.
async fn evict(server: &et_ws_test_server::TestServer, agent_id: &str) -> Result<(), Box<dyn Error>> {
    let _evicted = et_rest_client::Client::new(&server.base_url)
        .client()
        .delete(format!("{}/agents/{agent_id}", server.base_url))
        .bearer_auth(et_ws_test_server::ADMIN_TOKEN)
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

/// Give `runner` [`RUNNER_EXIT_TIMEOUT`] to stop by itself, failing unless it exits successfully.
fn stops_cleanly(runner: &mut ChildGuard) -> Result<(), Box<dyn Error>> {
    if !runner.wait_for_exit(RUNNER_EXIT_TIMEOUT) {
        return Err("the runner did not stop by itself".into());
    }
    let status = runner.exit_status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the runner stopped with {status}").into())
    }
}

/// True if `gate` isn't satisfied on this host (emitting a skip note for torch).
fn skipped(module: &str, gate: &Gate) -> bool {
    match gate {
        Gate::Always => false,
        Gate::Python => !mise_env_includes(Language::Python),
        Gate::Torch => {
            if !mise_env_includes(Language::Python) {
                return true;
            }
            if !torch_reachable() {
                eprintln!("skipping {module}: pipx:torch not on any mise site-packages");
                eprintln!("  install with `MISE_ENV=python mise install pipx:torch` and re-run under MISE_ENV=python");
                return true;
            }
            false
        }
    }
}

/// Broadcast `send` and require the reply to carry it back plus every `extra` needle.
async fn exchange_text_contains(control: &mut ControlSocket, send: &str, extra: &[&str]) -> Result<(), Box<dyn Error>> {
    control.send(tungstenite::Message::text(send)).await?;
    let reply = drain_text(control).await?;
    if !reply.contains(send) {
        return Err(format!("reply {reply:?} did not contain the sent {send:?}").into());
    }
    for needle in extra {
        if !reply.contains(needle) {
            return Err(format!("reply {reply:?} is missing {needle:?}").into());
        }
    }
    Ok(())
}

/// Broadcast `payload`, parse the reply as JSON, and hand it to `check`.
#[expect(
    clippy::single_call_fn,
    reason = "one Exchange variant's protocol; kept separate so run_exchange stays a dispatcher",
)]
async fn exchange_text_json(
    control: &mut ControlSocket,
    payload: &str,
    check: fn(&serde_json::Value) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    control.send(tungstenite::Message::text(payload)).await?;
    let reply = drain_text(control).await?;
    let value: serde_json::Value = match serde_json::from_str(&reply) {
        Ok(value) => value,
        Err(err) => return Err(format!("reply not JSON: {err}: {reply}").into()),
    };
    check(&value)
}

/// Read `key` before it is stored, then send `key\0value` and `key`, and require the reply to be `value` again.
///
/// The first read must come back empty: a key nothing has stored is an empty frame, not a missing reply.
#[expect(
    clippy::single_call_fn,
    reason = "one Exchange variant's protocol; kept separate so run_exchange stays a dispatcher",
)]
async fn exchange_storage_put_get(control: &mut ControlSocket, key: &str, value: &[u8]) -> Result<(), Box<dyn Error>> {
    control
        .send(tungstenite::Message::binary(key.as_bytes().to_vec()))
        .await?;
    let unstored = drain_binary(control).await?;
    if !unstored.is_empty() {
        return Err(format!("key {key:?} read back {unstored:?} before anything stored it").into());
    }
    let mut put_frame = Vec::with_capacity(key.len() + 1 + value.len());
    put_frame.extend_from_slice(key.as_bytes());
    put_frame.push(0);
    put_frame.extend_from_slice(value);
    control.send(tungstenite::Message::binary(put_frame)).await?;
    // Let the storage worker PUT to disk before we GET.
    tokio::time::sleep(Duration::from_millis(200)).await;
    control
        .send(tungstenite::Message::binary(key.as_bytes().to_vec()))
        .await?;
    let reply = drain_binary(control).await?;
    if reply.as_slice() != value {
        return Err(format!("stored bytes {reply:?} did not round-trip").into());
    }
    Ok(())
}

/// Read `key`, which storage refuses, and require the module's reply to be the error its `get` raised.
///
/// An empty reply would be a refused name read back as a missing one, which hides why a later write of it fails.
#[expect(
    clippy::single_call_fn,
    reason = "one Exchange variant's protocol; kept separate so run_exchange stays a dispatcher",
)]
async fn exchange_storage_get_refused(control: &mut ControlSocket, key: &str) -> Result<(), Box<dyn Error>> {
    control
        .send(tungstenite::Message::binary(key.as_bytes().to_vec()))
        .await?;
    let reply = drain_binary(control).await?;
    if !reply.starts_with(b"error: ") {
        return Err(format!("key {key:?} read back {reply:?} rather than the error storage refused it with").into());
    }
    Ok(())
}

/// Send `[count]` and require exactly `count` one-byte frames numbered `0..count`.
#[expect(
    clippy::single_call_fn,
    reason = "one Exchange variant's protocol; kept separate so run_exchange stays a dispatcher",
)]
async fn exchange_fanout(control: &mut ControlSocket, count: u8) -> Result<(), Box<dyn Error>> {
    control.send(tungstenite::Message::binary(vec![count])).await?;
    let frames = collect_binary(control, usize::from(count)).await?;
    let expected: Vec<u8> = (0..count).collect();
    if frames != expected {
        return Err(format!("fan-out frames {frames:?} did not match {expected:?}").into());
    }
    Ok(())
}

/// Send `frame` as a binary frame and require the same bytes back.
#[expect(
    clippy::single_call_fn,
    reason = "one Exchange variant's protocol; kept separate so run_exchange stays a dispatcher",
)]
async fn exchange_binary_echo(control: &mut ControlSocket, frame: &[u8]) -> Result<(), Box<dyn Error>> {
    control.send(tungstenite::Message::binary(frame.to_vec())).await?;
    let reply = drain_binary(control).await?;
    if reply.as_slice() != frame {
        return Err(format!("binary reply {reply:?} did not echo {frame:?}").into());
    }
    Ok(())
}

/// Send the module's trigger and assert on its reply.
///
/// Each variant's send-and-check sequence lives in its own function above rather than in an arm here. Inline,
/// the first four of them made one 55-line body whose cyclomatic complexity was 19 against a ceiling of 10, and
/// they share nothing but the socket -- the reply is text, JSON, one binary frame or many, per variant.
async fn run_exchange(control: &mut ControlSocket, exchange: &Exchange) -> Result<(), Box<dyn Error>> {
    match exchange {
        Exchange::TextContains { send, extra } => exchange_text_contains(control, send, extra).await,
        Exchange::TextJson(payload, check) => exchange_text_json(control, payload, *check).await,
        Exchange::StoragePutGet { key, value } => exchange_storage_put_get(control, key, value).await,
        Exchange::StorageGetRefused(key) => exchange_storage_get_refused(control, key).await,
        Exchange::Fanout(count) => exchange_fanout(control, *count).await,
        Exchange::BinaryEcho(frame) => exchange_binary_echo(control, frame).await,
    }
}

/// math1's storage-driven exchange: inject the canonical input, then verify the stored model.
///
/// The fake-agent side lives in `et_ws_test_server::math1`; the module reads the input through the
/// runner's storage handle, computes, and stores its global model, which is verified against the
/// expected weights for the canonical input. The runner is long-lived, so its hub is stopped once the
/// exchange resolves (mirroring `module_behaves`).
///
/// This case fetches its module from the hub: the module is a published ws-module rather than a test module in a
/// directory of its own, so it is asked for by the scoped name its `package.json` declares -- which the hub serves
/// it under, and which is not a legal Python identifier, so it cannot resolve on `sys.path` at all.
/// `PYO3_PYTHONPATH` still names the module's own directory, which is the point -- a configured python path that
/// does not resolve the requested name must fall through to the hub rather than fail. Each `module_behaves` case
/// names a test module by the name its file defines, and so takes the local import.
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn math1_stores_verified_model() -> Result<(), Box<dyn Error>> {
    let server = et_ws_test_server::start();
    let name = "et-ws-pyo3-math1";
    let module = format!("{}{name}", et_org::NPM_SCOPE);
    let mut runner = spawn_runner(&module, &[published_module_dir(name)], &server.ws_url, &[]);
    let outcome =
        et_ws_test_server::math1::drive_math1_exchange(&server.ws_url, server.storage_dir.path(), EXCHANGE_BUDGET)
            .await;
    let stopped = stop_hub(&server, &mut runner).await;
    let (weight, bias) = outcome?;
    et_ws_test_server::math1::verify_math1_model(weight, bias)?;
    stopped
}

/// Run the published device module `module` with `envs` naming its devices, until `verify` judges what it stored.
///
/// Like math1, each is fetched from the hub. Its persistent worker, which `init` starts, waits for `on_connect` to
/// give the agent a bucket and then stores what it reads; the runner is long-lived, so its hub is stopped once
/// `verify` has decided, whichever way.
fn stores_from_devices<F>(module: &str, envs: &[(&str, &str)], verify: F) -> Result<(), Box<dyn Error>>
where
    F: FnOnce(&Path) -> Result<(), et_ws_test_server::device::DeviceError>,
{
    let server = et_ws_test_server::start();
    let scoped = format!("{}{module}", et_org::NPM_SCOPE);
    let mut runner = spawn_runner(&scoped, &[published_module_dir(module)], &server.ws_url, envs);
    let registered = et_ws_test_server::wait_for_connected_agents(&server.ws_url, 1, REGISTRATION_BUDGET);
    let outcome: Result<(), Box<dyn Error>> = if registered.is_empty() {
        Err(format!("{module}'s runner never registered").into())
    } else {
        match verify(server.storage_dir.path()) {
            Ok(()) => Ok(()),
            Err(err) => Err(err.into()),
        }
    };
    let stopped = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(stop_hub(&server, &mut runner));
    outcome?;
    stopped
}

/// The pyo3 twin of wasi-lidar1 stores the last whole revolution a simulated COIN-D6 sends.
#[test]
fn python_lidar1_stores_the_latest_revolution() -> Result<(), Box<dyn Error>> {
    if !mise_env_includes(Language::Python) {
        return Ok(());
    }
    let lidar = et_ws_test_server::lidar::SimulatedLidar::start();
    let device = lidar.device().to_owned();
    stores_from_devices("et-ws-pyo3-lidar1", &[("SERIAL_PORTS_LIDAR", &device)], |storage| {
        lidar.verify(storage, EXCHANGE_BUDGET)
    })
}

/// The IMU module stores the last reading a simulated controller board reports, past a corrupt one and a button press.
#[test]
fn python_imu1_stores_the_latest_reading() -> Result<(), Box<dyn Error>> {
    if !mise_env_includes(Language::Python) {
        return Ok(());
    }
    let controller = et_ws_test_server::imu::SimulatedController::start();
    let device = controller.device().to_owned();
    stores_from_devices("et-ws-pyo3-imu1", &[("SERIAL_PORTS_CONTROLLER", &device)], |storage| {
        controller.verify(storage, EXCHANGE_BUDGET)
    })
}

/// The media module stores a frame from a camera and the last clip from a microphone, both simulated by files.
#[test]
fn python_media1_stores_a_frame_and_the_latest_clip() -> Result<(), Box<dyn Error>> {
    if !mise_env_includes(Language::Python) {
        return Ok(());
    }
    let media = et_ws_test_server::media::SimulatedMedia::write();
    let camera = media.camera().display().to_string();
    let microphone = media.microphone().display().to_string();
    let envs = [
        ("MEDIA_CAMERA", camera.as_str()),
        ("MEDIA_MICROPHONE", microphone.as_str()),
    ];
    stores_from_devices("et-ws-pyo3-media1", &envs, |storage| {
        media.verify(storage, EXCHANGE_BUDGET)
    })
}

/// Torch case checker: matmul + tiny-classifier summary from `torch_inference.py`.
fn check_torch(value: &serde_json::Value) -> Result<(), Box<dyn Error>> {
    if value.get("framework").and_then(serde_json::Value::as_str) != Some("torch") {
        return Err(format!("unexpected framework in {value}").into());
    }
    let c00 = value
        .get("matmul_c00")
        .and_then(serde_json::Value::as_f64)
        .ok_or("matmul_c00 missing")?;
    if (c00 - 2.0_f64).abs() > 1e-4_f64 {
        return Err(format!("matmul_c00 {c00} != 2.0").into());
    }
    if value.get("predicted_class").and_then(serde_json::Value::as_i64) != Some(3_i64) {
        return Err(format!("predicted_class != 3 in {value}").into());
    }
    Ok(())
}

/// Directory of the test module `module` under `modules/pyo3/` -- the single source of truth for its `PYO3_PYTHONPATH`.
fn module_dir(module: &str) -> PathBuf {
    let dir = format!("modules/pyo3/{}", module.replace('_', "-"));
    edge_toolkit::config::get_project_root().join(dir)
}

/// Directory holding the file of the published module `module` (`et-ws-pyo3-math1`, say) under `modules/pyo3/`.
///
/// On `PYO3_PYTHONPATH` it changes nothing about how the module loads, since the runner asks for the scoped package
/// name, which no file provides. It is where coverage.py finds the file the fetched source was compiled from.
fn published_module_dir(module: &str) -> PathBuf {
    let dir = module.strip_prefix("et-ws-pyo3-").unwrap_or(module);
    edge_toolkit::config::get_project_root()
        .join("modules/pyo3")
        .join(dir)
        .join("pkg")
}

/// `path` in the form a colon-separated `PYO3_PYTHONPATH` holds whole.
///
/// On Windows that is `path` relative to the project root, which drops the drive letter, so a runner reading it has to
/// be started there; elsewhere the path is unchanged. A drive's administrative share, `\\localhost\C$\...`, would also
/// drop it, but a Windows container has no such share, so neither `echo` nor `edge_toolkit` resolved there and the
/// runner failed with `ModuleNotFoundError: No module named 'edge_toolkit'` or fell back to fetching
/// `/modules/echo/package.json` from the hub, at
/// `https://github.com/edge-toolkit/core/actions/runs/46765689196/job/143066740213` (servercore).
fn colon_free(path: &Path) -> PathBuf {
    if !matches!(path.components().next(), Some(Component::Prefix(_))) {
        return path.to_path_buf();
    }
    path.strip_prefix(edge_toolkit::config::get_project_root())
        .unwrap()
        .to_path_buf()
}

/// Spawn the runner subprocess for `module`, pointed at `ws_url`, with `envs` set beside what every case sets.
///
/// `module_dirs` go on `PYO3_PYTHONPATH` ahead of edge-toolkit's source. The runner does not rejoin a lost hub unless
/// `envs` sets [`RECONNECT_TIMEOUT`], so it stops with its hub as [`stop_hub`] expects.
fn spawn_runner(module: &str, module_dirs: &[PathBuf], ws_url: &str, envs: &[(&str, &str)]) -> ChildGuard {
    // Silence the runner unless invoked with --nocapture and RUST_LOG opted in.
    let rust_log = std::env::var(RUST_LOG).unwrap_or_else(|_| "warn".to_string());
    // edge-toolkit from this repository's source, which the lidar, IMU and media modules import.
    let edge_toolkit = edge_toolkit::config::get_project_root().join("libs/python-edge-toolkit");
    let python_path = module_dirs
        .iter()
        .chain(std::iter::once(&edge_toolkit))
        .map(|dir| colon_free(dir).display().to_string())
        .collect::<Vec<_>>()
        .join(":");
    Command::new(env!("CARGO_BIN_EXE_et-ws-pyo3-runner"))
        .current_dir(edge_toolkit::config::get_project_root())
        .env("RUNNER_MODULE", module)
        .env("PYO3_PYTHONPATH", python_path)
        .env("WS_SERVER_URL", ws_url)
        .env("RUST_LOG", rust_log)
        .env(RECONNECT_TIMEOUT, "0s")
        .envs(envs.iter().copied())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn_checked()
        .map(|spawned| ChildGuard::new(spawned.into_child()))
        .unwrap()
}

/// Stop `server` and give `runner` [`RUNNER_EXIT_TIMEOUT`] to exit by itself, failing if it has to be killed.
///
/// Stopping the hub closes the runner's socket, so the runner leaves its run loop, runs `on_shutdown` and exits.
/// Killing it instead skips that teardown, and in a coverage build loses whatever it ran since its last save.
async fn stop_hub(server: &et_ws_test_server::TestServer, runner: &mut ChildGuard) -> Result<(), Box<dyn Error>> {
    server.stop().await;
    if runner.wait_for_exit(RUNNER_EXIT_TIMEOUT) {
        Ok(())
    } else {
        Err("runner did not exit after its hub stopped".into())
    }
}

/// Open a control client and drive et-connect until we have an `agent_id`.
async fn control_client(ws_url: &str) -> Result<(ControlSocket, String), Box<dyn Error>> {
    let (mut socket, _) = connect_async(ws_url).await?;
    let connect = serde_json::to_string(&ClientMessage::Connect { agent_id: None })?;
    socket.send(tungstenite::Message::text(connect)).await?;
    loop {
        let Some(frame) = socket.next().await else {
            return Err("control socket closed before connect-ack".into());
        };
        if let tungstenite::Message::Text(text) = frame?
            && let Ok(ServerMessage::ConnectAck { agent_id, .. }) = serde_json::from_str::<ServerMessage>(&text)
        {
            return Ok((socket, agent_id));
        }
    }
}

/// Poll `list_agents` until a peer other than us (the runner) registers, backing off between rounds.
///
/// `backon` drives the exponential backoff (each miss returns `Err(())`, which its default predicate retries);
/// `&mut control` is threaded through as the retry context because a borrowed socket can't escape a plain
/// `FnMut` retry closure. The whole retry is wrapped in `budget`, so a runner that never registers (e.g. a cold
/// torch import that overran even the generous budget) fails here with a message naming registration.
async fn wait_for_peer(control: &mut ControlSocket, self_id: &str, budget: Duration) -> Result<(), Box<dyn Error>> {
    let backoff = ExponentialBuilder::default()
        .with_min_delay(POLL_BACKOFF_MIN)
        .with_max_delay(POLL_BACKOFF_MAX)
        .without_max_times();
    // Pass `peer_poll_step` as a bare `async fn` item, not a closure: only a function item can be
    // higher-ranked over the socket's borrow (`for<'a> FnMut((&'a mut _, &'a str)) -> Fut<'a>`), which
    // `backon`'s context-threading retry requires. `self_id` rides in the context tuple alongside the socket.
    let poll = peer_poll_step.retry(backoff).context((control, self_id));
    match tokio::time::timeout(budget, poll).await {
        Ok((_ctx, Ok(()))) => Ok(()),
        _ => Err("runner never registered".into()),
    }
}

/// One `backon` retry step: run a poll round, then hand the context back so the next attempt reuses it.
async fn peer_poll_step<'sock>(
    (control, self_id): (&'sock mut ControlSocket, &'sock str),
) -> ((&'sock mut ControlSocket, &'sock str), Result<(), ()>) {
    let outcome = poll_for_peer_once(control, self_id).await;
    ((control, self_id), outcome)
}

/// One registration poll round: request the roster and drain replies for `POLL_DRAIN_WINDOW`.
///
/// Returns `Ok(())` once a peer that isn't us appears. `Err(())` is the "not yet" sentinel `backon` retries on.
async fn poll_for_peer_once(control: &mut ControlSocket, self_id: &str) -> Result<(), ()> {
    let Ok(req) = serde_json::to_string(&ClientMessage::ListAgents) else {
        return Err(());
    };
    if control.send(tungstenite::Message::text(req)).await.is_err() {
        return Err(());
    }
    let poll_until = Instant::now() + POLL_DRAIN_WINDOW;
    while Instant::now() < poll_until {
        let remaining = poll_until - Instant::now();
        match tokio::time::timeout(remaining, control.next()).await {
            Ok(Some(Ok(tungstenite::Message::Text(text)))) => {
                if let Ok(ServerMessage::ListAgentsResponse { agents }) = serde_json::from_str::<ServerMessage>(&text)
                    && agents.iter().any(|summary| summary.agent_id != self_id)
                {
                    return Ok(());
                }
            }
            Ok(Some(Ok(_))) => {}
            _ => break,
        }
    }
    Err(())
}

/// Await one frame from `control`, failing if `deadline` passes first.
///
/// Every drain below wants the same four outcomes off the socket -- a frame, a recv error, a closed
/// socket, or the deadline -- and differs only in which frames it keeps. `what` names the wait in the
/// two error strings, so each caller still reports what it was waiting for.
async fn next_frame(
    control: &mut ControlSocket,
    deadline: Instant,
    what: &str,
) -> Result<tungstenite::Message, Box<dyn Error>> {
    match tokio::time::timeout(deadline - Instant::now(), control.next()).await {
        Ok(Some(Ok(frame))) => Ok(frame),
        Ok(Some(Err(err))) => Err(format!("recv error: {err}").into()),
        Ok(None) => Err("control socket closed".into()),
        Err(_) => Err(format!("timed out waiting for {what}").into()),
    }
}

/// Drain frames until the first non-protocol text frame (skipping typed et-* envelopes).
async fn drain_text(control: &mut ControlSocket) -> Result<String, Box<dyn Error>> {
    let deadline = Instant::now() + REPLY_TIMEOUT;
    while Instant::now() < deadline {
        let tungstenite::Message::Text(text) = next_frame(control, deadline, "text reply").await? else {
            continue;
        };
        if serde_json::from_str::<ServerMessage>(&text).is_ok() {
            continue; // typed et-* envelope (status / list / ack), keep draining
        }
        return Ok(text.to_string());
    }
    Err("deadline exceeded waiting for text reply".into())
}

/// Drain frames until the first binary frame.
async fn drain_binary(control: &mut ControlSocket) -> Result<Vec<u8>, Box<dyn Error>> {
    let deadline = Instant::now() + REPLY_TIMEOUT;
    while Instant::now() < deadline {
        let tungstenite::Message::Binary(bytes) = next_frame(control, deadline, "binary reply").await? else {
            continue;
        };
        return Ok(bytes.to_vec());
    }
    Err("deadline exceeded waiting for binary reply".into())
}

/// Collect exactly `count` one-byte binary frames (ignoring typed et-* envelopes).
async fn collect_binary(control: &mut ControlSocket, count: usize) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut received = Vec::with_capacity(count);
    let deadline = Instant::now() + REPLY_TIMEOUT;
    while received.len() < count && Instant::now() < deadline {
        let tungstenite::Message::Binary(bytes) = next_frame(control, deadline, "fan-out frames").await? else {
            continue;
        };
        let [byte] = &*bytes else {
            return Err(format!("fan-out produced a {}-byte frame, expected 1", bytes.len()).into());
        };
        received.push(*byte);
    }
    if received.len() != count {
        return Err(format!("got {} frames, expected {count}", received.len()).into());
    }
    Ok(received)
}

/// Pay torch's cold first import in a throwaway process, before the timed exchange starts.
///
/// The runner imports torch before it connects, so that import is charged against the registration
/// deadline -- and on a cold runner the ~400 MB package's first import has overrun every budget it has been
/// given, most recently the full three minutes at 181.8s on `default (windows-latest)`, reported as
///
///     Error: "runner never registered"
///
/// The cost is cold page cache and disk, not bytecode compilation: deleting every `__pycache__` under the
/// install and re-running made the case *faster* locally. So doing one import up here, outside the budget,
/// leaves the runner's own import reading warm pages. `sys.path` is built from the same
/// `mise_python_site_packages` the runner uses, so this imports exactly what the runner will.
///
/// Best-effort throughout: every failure path returns quietly, because this only ever makes the real import
/// faster. If torch genuinely cannot be imported, the runner says so with its own error.
#[expect(
    clippy::single_call_fn,
    reason = "distinct pre-step of the torch case; kept separate so module_behaves stays readable",
)]
fn warm_torch_import() {
    let Some(install) = mise_where("python") else {
        return;
    };
    // config.windows.toml's py3_win puts the interpreter at the install root; py3_unix puts it under bin/.
    let python = if cfg!(windows) {
        install.join("python.exe")
    } else {
        install.join("bin").join("python3")
    };
    let Ok(python_path) = std::env::join_paths(mise_python_site_packages()) else {
        return;
    };
    let _warmed = Command::new(python)
        .args(["-c", "import torch"])
        .env("PYTHONPATH", python_path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// True when `pipx:torch` is importable from a mise package `site-packages`.
///
/// The exact condition under which the runner can `import torch`.
fn torch_reachable() -> bool {
    mise_python_site_packages()
        .iter()
        .any(|site_packages| site_packages.join("torch").is_dir())
}
