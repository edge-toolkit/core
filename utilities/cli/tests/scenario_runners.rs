//! End-to-end check that each math1 scenario's generated runner tasks actually run their modules.
//!
//! This is deployment verification, not module verification. Each runner's own `tests/modules.rs` already
//! proves its math1 twin computes the right model when a test spawns it directly; what that leaves unproven is
//! whether the tasks `et-cli` *generates* spawn them correctly -- the task names, the `RUNNER_MODULE` values and
//! the readiness wait are all this generator's output, and running the modules directly exercises none of them.
//! So the runners are started with `mise run` against the committed `verification/local/output/<scenario>/
//! mise.toml` rather than by reimplementing what those tasks do. A generator change that renames a task, emits
//! the wrong module name, or drops the readiness wait fails here.
//!
//! One test per runner kind, because the kinds are what the generator varies: a wasm twin in the web runner, a
//! WASI component in the wasi runner, and native `CPython` in the pyo3 runner. All three compute the same model
//! from the same input -- the `FedAvg` kernel is float arithmetic only -- so one expectation covers them, and a
//! scenario whose twin never stores is a deployment fault rather than a disagreement about the answer. Three
//! separate tests rather than one parameterised over the kinds, because they no longer share a platform gate:
//! each is skipped, or not, on its own evidence.
//!
//! The trigger differs by scenario and that is the point of having two senders: `math1` is driven by the
//! browser-targeted `math1-sender`, while the other two use `wasi-math1-sender`, so a deployment whose twin
//! never touches a browser does not have to start a web runner merely to be triggered.
//!
//! The hub is the in-process `et-ws-test-server` rather than the generated `ws-server` task, and that is
//! deliberate. Going through `mise run` for the hub means `mise` spawns `cargo run` spawns the server, and
//! killing the top of that chain orphans the server, which then holds the port and makes the NEXT run of this
//! test find a stale listener, satisfy its readiness check against the wrong process and time out with nothing
//! stored -- observed exactly that way before this rewrite. An in-process hub has no tree to reap, brings its own
//! temporary storage root so no previous run's output can be mistaken for this one's, and is the same server the
//! sibling runner tests use.
#![cfg(test)]

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use command_error::CommandExt as _;
use edge_toolkit::ports::Services;
use et_test_helpers::{ChildGuard, drain_stderr, drain_stdout};
use fs_err as fs;

/// Wall-clock ceiling for the exchange itself, measured from the moment the trigger is a registered agent.
///
/// The sender broadcasts its pointer once a second across its manual-use window, and the twin stores its model on
/// the first one it sees, so this covers the twin's startup and one broadcast reaching it -- not the trigger's own
/// startup, which [`RUNNER_STARTUP_TIMEOUT`] absorbs before this clock starts.
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(180);

/// Ceiling for a runner to get from `mise run` to a registered agent on the hub.
///
/// Deliberately far larger than the exchange it precedes, because it measures something else entirely: `mise`
/// startup plus the generated task's `cargo run`, which on a cold CI container is minutes rather than seconds. On
/// the `build (windows-2025, servercore)` lane the trigger's first log line arrived 195s after it was spawned --
/// and 83s after the twin had already exited, which is the failure this whole sequencing exists to prevent.
/// Observed on commit
/// <https://github.com/edge-toolkit/core/commit/a9817a998e4cf773be23eb944d8358e9ae0d70e6> at
/// <https://github.com/edge-toolkit/core/actions/runs/35125253728/job/104892604466>.
///
/// Costs nothing when the runners are quick: the wait returns the moment the roster shows them.
const RUNNER_STARTUP_TIMEOUT: Duration = Duration::from_secs(300);

/// How much of [`RUNNER_STARTUP_TIMEOUT`] one roster wait consumes before the runner is checked for signs of life.
///
/// The wait has to be re-entered to look at the process at all, and each re-entry registers a fresh waiter agent,
/// so this trades a handful of spent registry entries against how long a runner that died on its first breath
/// keeps the test sitting there. A runner that comes up normally is seen inside the first slice and costs one.
const REGISTRATION_SLICE: Duration = Duration::from_secs(15);

/// `RUNNER_TIMEOUT` handed to the twin so it exits on its own rather than running until killed.
///
/// The generated tasks deliberately set no timeout -- a deployed cluster runs until it is stopped -- so this
/// bound belongs to the test. It matches the 110s that `services/ws-web-runner/tests/modules.rs` gives the same
/// pair, and that figure is not padding: a shorter bound was tried and killed the sender before the exchange
/// finished on CI, where module fetch and Deno startup are far slower than on a workstation. The test waits this
/// out, so it also sets how long the test takes.
const RUNNER_TIMEOUT: &str = "110s";

/// The same bound for the trigger, which has to outlive the twin's startup as well as the exchange.
///
/// A runner's timeout starts when that runner starts, and the trigger starts first -- the twin is spawned only
/// once the hub has seen the trigger register. So the twin's whole startup is spent out of the trigger's life,
/// and on a cold machine that startup is most of it: 102s of `mise` and `cargo run` before the twin's first log
/// line, against a trigger that under [`RUNNER_TIMEOUT`] would have 8s of life left to hold a conversation in.
/// The trigger still ends itself well before this, once its broadcast window closes; this is only the ceiling
/// that stops a trigger whose twin never arrives from running until killed.
const TRIGGER_TIMEOUT: &str = "400s";

/// Ceiling for waiting out a runner after the model has been stored.
///
/// Must stay comfortably longer than whatever actually ends each runner, because this only catches one that
/// ignores it. Set below that, the wait would kill a runner about to exit on its own and report it as a timeout.
/// For the twin that is [`RUNNER_TIMEOUT`]; for the trigger it is the close of its broadcast window, which is
/// well inside [`TRIGGER_TIMEOUT`] and is reached at about the moment the twin stores the model.
const RUNNER_EXIT_TIMEOUT: Duration = Duration::from_secs(150);

/// How long a failure message waits for a killed runner's drain threads to hand over what they read.
///
/// Only ever spent on a path that is already failing, and only when both buffers are still empty, so a runner
/// that logged anything at all is quoted as soon as the thread stores it. Short because it covers a handoff
/// between two threads on the same machine, not any work the runner does.
const DRAIN_SETTLE: Duration = Duration::from_secs(2);

/// A spawned runner task, with both its output streams captured for the failure message.
struct Runner {
    guard: ChildGuard,
    stdout: Arc<Mutex<String>>,
    stderr: Arc<Mutex<String>>,
}

/// Spawn one of the generated tasks, with only the runner bound layered on top.
///
/// Nothing the task declares is overridden: `RUNNER_MODULE` and `WS_SERVER_URL` have to keep coming from the
/// generated file, because those values are exactly what is under test. `mise` is spawned by name because the
/// README mandates it, so it is on `PATH` in every sanctioned environment.
///
/// BOTH streams are piped and drained rather than discarded, and that has already been got wrong twice.
/// First everything went to `Stdio::null()`, so a CI failure said only "no math1-output.json appeared" with no
/// hint why. Then stderr alone was captured -- which caught a runner's exit error, but the runner writes its
/// `tracing` output to stdout, so the next failure came back with an empty capture and nothing to go on. The
/// drained buffers fill once the child reaches EOF, which is after the wait below, so the failure can quote both.
fn spawn_runner(scenario: &str, task: &str, runner_timeout: &str) -> Runner {
    let scenario_dir = edge_toolkit::config::get_project_root().join(format!("verification/local/output/{scenario}"));
    let mut child = Command::new("mise")
        .arg("run")
        .arg(task)
        .current_dir(scenario_dir)
        .env("RUNNER_TIMEOUT", runner_timeout)
        // Make mise narrate its own startup, so a runner that never reaches its task can still be placed.
        // On `build (windows-2025, servercore)` a trigger stayed alive for the whole 300s startup budget and
        // wrote nothing at all -- not even the `$ cargo run ...` line mise echoes before it runs a task -- while
        // the same commit on `windows-2022` logged normally and registered. Zero bytes says only "stalled before
        // the task began", which covers tool resolution, the config load and the build lock alike; mise's own
        // output distinguishes them. It rides on stderr, which is captured either way.
        .env("MISE_VERBOSE", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn_checked()
        .unwrap()
        .into_child();
    let stdout = drain_stdout(&mut child);
    let stderr = drain_stderr(&mut child);
    Runner {
        guard: ChildGuard::new(child),
        stdout,
        stderr,
    }
}

/// Build the runner binaries before any of the timed work starts.
///
/// The generated tasks run `cargo run --quiet -p <crate>`, and that build is not free here: nextest compiles
/// the workspace under the `test` profile while `cargo run` uses `dev`, so the first task invocation links the
/// runner -- V8 and all, for the web one -- from scratch. Left inside the exchange window it consumed 117s of a
/// 180s budget on CI, and the model was stored just after the poll loop gave up. The failure then read as
/// "no math1-output.json appeared", which looks like a broken deployment rather than a test timing its own
/// compiler. Paying for the build up front keeps the deadline measuring the exchange and nothing else.
///
/// Both halves are named, because a scenario's trigger and twin can run on different runners.
#[expect(
    clippy::single_call_fn,
    reason = "distinct setup step; separate so the test body reads as hub, runners, exchange",
)]
fn prebuild_runners(trigger_crate: &str, twin_crate: &str) {
    for package in [trigger_crate, twin_crate] {
        // The runners are other workspace crates' binaries, which cargo builds for no test but their own.
        // ast-grep-ignore: no-spawn-cargo
        let _status = Command::new("cargo")
            .args(["build", "--quiet", "-p", package])
            .current_dir(edge_toolkit::config::get_project_root())
            .status_checked()
            .unwrap();
    }
}

/// Read a drained stderr buffer, tolerating a panic in the draining thread having poisoned it.
fn captured(buffer: &Arc<Mutex<String>>) -> String {
    buffer
        .lock()
        .map_or_else(|poisoned| poisoned.into_inner().clone(), |guard| guard.clone())
}

/// Both of one runner's captured streams, labelled, for a failure message, after ending it so they are filled.
///
/// A runner that writes nothing is the hard case to read: empty output alone cannot distinguish a process that died
/// before it could log from one that started and sat idle, so every failure path quotes both streams. That only
/// works on a runner that has finished. The drain threads hand their buffer over at EOF, so quoting one still
/// holding its pipes open reports two empty streams whatever it wrote -- which is how a hung trigger came to look
/// like a silent one across several CI rounds. Ending it first closes the pipes so there is something to read.
#[expect(
    clippy::single_call_fn,
    reason = "paired with quoted_now on purpose: inlining it invites a future path to quote a still-running runner",
)]
fn quoted(label: &str, runner: &mut Runner) -> String {
    runner.guard.shutdown();
    quoted_now(label, runner)
}

/// Quote a runner this path has already ended, waiting for its drain threads to hand over what they read.
///
/// Split from [`quoted`] for the paths that waited the runner out themselves, which must not end it a second
/// time -- but they need the same wait. A runner killed at the end of `wait_for_exit` has its pipes closed only
/// microseconds before this reads them, so quoting it immediately races the drain thread and prints the blanks
/// that ending the process was supposed to prevent. The poll gives up rather than hanging, since empty is a
/// legitimate answer for a process that really did write nothing, and costs nothing once either stream has
/// anything in it.
fn quoted_now(label: &str, runner: &Runner) -> String {
    let started = Instant::now();
    while started.elapsed() < DRAIN_SETTLE && captured(&runner.stdout).is_empty() && captured(&runner.stderr).is_empty()
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    format!(
        "--- {label} stdout ---\n{}\n--- {label} stderr ---\n{}",
        captured(&runner.stdout),
        captured(&runner.stderr),
    )
}

/// Wait for `runner` to appear on the hub's roster, returning the peers seen or an empty vec if it never does.
///
/// Gives up as soon as the runner's process has gone, rather than sitting out the whole startup budget waiting for
/// an agent that can no longer register -- a runner that fails during bootstrap (a module fetch 404, say) exits in
/// about a second, and the budget above is measured in minutes.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of the exchange; separate so the test body reads as hub, runners, exchange",
)]
fn wait_for_registration(ws_url: &str, runner: &mut Runner) -> Vec<String> {
    // Elapsed-versus-budget rather than a computed deadline: comparing two `Duration`s needs no arithmetic on an
    // `Instant`, which the workspace's restriction lints would otherwise object to.
    let started = Instant::now();
    while started.elapsed() < RUNNER_STARTUP_TIMEOUT {
        let peers = et_ws_test_server::wait_for_connected_agents(ws_url, 1, REGISTRATION_SLICE);
        if !peers.is_empty() {
            return peers;
        }
        if runner.guard.has_exited() {
            break;
        }
    }
    Vec::new()
}

/// Return the first stored `math1-output.json` as `(weight, bias)`, or `None` until the twin has written one.
#[expect(
    clippy::single_call_fn,
    reason = "distinct step of the exchange, kept out of the poll loop for readability",
)]
fn stored_model(storage_dir: &std::path::Path) -> Option<(f64, f64)> {
    for bucket in fs::read_dir(storage_dir).ok()?.flatten() {
        let Ok(bytes) = fs::read(bucket.path().join("math1-output.json")) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let weight = value.get("weight").and_then(serde_json::Value::as_f64);
        let bias = value.get("bias").and_then(serde_json::Value::as_f64);
        if let (Some(weight), Some(bias)) = (weight, bias) {
            return Some((weight, bias));
        }
    }
    None
}

// Not run on Windows, with the operator's sign-off, because that lane does not build the crate this exercises.
// `config/config.windows.toml` sets `cargo_ws_excludes = "--exclude et-ws-web-runner"`, so the Windows test run
// is literally `cargo nextest run --workspace --exclude et-ws-web-runner ...` -- while the generated task this
// test drives runs `cargo run --quiet -p et-ws-web-runner`. Asking Windows to build the one crate CI has decided
// to skip there is not a gap this test can close; that is the gnullvm rusty_v8 work, tracked separately.
//
// Observed on commit https://github.com/edge-toolkit/core/commit/809600492822c600f14c19a35b1ff50bef687c23 at
// https://github.com/edge-toolkit/core/actions/runs/34108671291/job/101699520407 as
//   FAIL + LEAK [ 363.640s] (177/177) et-cli::scenario_runners math1_scenario_generated_runner_tasks_compute_the_model
//   no math1-output.json appeared in any storage bucket under C:\Users\RUNNER~1\AppData\Local\Temp\.tmpKcKuqX
// where every other test in that run passed (176 passed, 1 failed, 6 skipped).
//
// `ignore` rather than `cfg`, so the test stays listed and compiled on Windows: the body is platform-agnostic,
// and a silently absent test is what this comment exists to avoid. Drop the attribute once the Windows lane
// stops excluding et-ws-web-runner.
#[test]
#[cfg_attr(
    windows,
    ignore = "Windows CI excludes et-ws-web-runner, the crate the generated runner task builds",
)]
fn math1_scenario_generated_runner_tasks_compute_the_model() {
    run_scenario("math1", "math1-twin", "et-ws-web-runner", "et-ws-web-runner");
}

/// The math1 pair split across two machines, both at loopback so one host can play both.
///
/// The twin is started through its machine's `machine-edge` task, so what is checked is that a machine's share starts
/// its runners and that the twin reaches the hub at the server's address rather than its own `localhost`. A test of
/// its own rather than a second scenario in the one above, because the in-process hub keeps its port for the life of
/// the process: a second `start_on` in the same test fails to bind, and its readiness check then answers from the
/// first hub, whose storage the poll is not reading.
///
/// Not run on Windows for the reason the math1 test above gives: it drives the same `et-ws-web-runner` crate.
#[test]
#[cfg_attr(
    windows,
    ignore = "Windows CI excludes et-ws-web-runner, the crate the generated runner task builds",
)]
fn math1_multi_scenario_machine_tasks_compute_the_model() {
    run_scenario("math1-multi", "machine-edge", "et-ws-web-runner", "et-ws-web-runner");
}

// Neither of the two tests below runs on the mingw lane, with the operator's sign-off, because
// `et-ws-wasi-runner` does not work on `x86_64-pc-windows-gnu`, and it is the trigger for both of them. The
// evidence is shared rather than repeated per test: the signature is the same one, and writing it out twice
// would duplicate ~25 lines inside a single file. A runner process gets as far as instantiating the component
// and logging `entered run()`, then aborts while connecting:
//
//   thread 'main' panicked at libs\ws-runner-common\src\lib.rs:206:5:
//   there is no reactor running, must be called from the context of a Tokio 1.x runtime
//   thread 'main' panicked at tokio-1.53.1\src\runtime\context\runtime.rs:85:13:
//   assertion failed: c.runtime.get().is_entered()
//   panic in a destructor during cleanup / thread caused non-unwinding panic. aborting.
//   cargo.exe: The system detected an overrun of a stack-based buffer in this application. Error 0xc0000409
//
// That line is `tokio::time::timeout` inside `connect_and_register`, reached from the `ws::connect` host
// import -- an async host call awaited on a wasmtime fiber. The reading that fits is tokio's thread-local
// runtime context not surviving the fiber stack switch under that target's TLS model.
//
// It is the target env, not Windows. On commit
// https://github.com/edge-toolkit/core/commit/5998313315c491a6abffb7c1507e4adc4a4f3559 `wasi-math1` passed on
// `gnullvm` (which `config.windows.toml` actually builds) in 426s and on `msvc` in 443s, while `gnu` failed
// twice with the identical signature -- 644s at
// https://github.com/edge-toolkit/core/actions/runs/34187567425/job/101938939834 and 591s on the re-run at
// https://github.com/edge-toolkit/core/actions/runs/34187567425/job/101958844541 -- so it is reproducible
// rather than a flake. `pyo3-math1` was left ungated at that point because fail-fast had cancelled it before
// it ran on `gnu`; it then reproduced the same abort there at 579s on commit
// https://github.com/edge-toolkit/core/commit/29dfe80a62ba7a27d8119c5b6332c3dbe2df815e,
// https://github.com/edge-toolkit/core/actions/runs/34211905976/job/102014621776, having passed on `gnullvm` in
// 472s and `msvc` in 458s. Its captured output puts the fault squarely on the trigger: the pyo3 twin registers
// as an agent and idles to its own timeout, while the wasi trigger aborts as above.
//
// The defect predates these tests. Only `services/ws-wasi-runner/tests/modules.rs` and `otel_propagation.rs`
// instantiate the runner at all -- the other two files in that directory drive `openobserve` and `vector` --
// and both are `#[cfg_attr(windows, ignore)]` for an unrelated `pkg/package.json` 404, so the runner had never
// run on any Windows lane and nothing had ever exercised this path there.
//
// Gated on the target rather than on `windows`, so the two targets that work keep running it -- and `gnu` alone
// is not that gate. `x86_64-pc-windows-gnullvm`, the default this repo builds, reports `target_env = "gnu"` too
// and is separated from mingw only by its ABI:
//
//   x86_64-pc-windows-gnullvm    target_abi="llvm" target_env="gnu"
//   x86_64-pc-windows-gnu        target_abi=""     target_env="gnu"
//
// so `not(target_abi = "llvm")` is what narrows it to mingw. Without that clause the default Windows lane
// skipped these too, silently: run 34265416244 ran 190 tests in 46.9s with no `scenario_runners` at all, where
// the run before it had passed `pyo3_math1_scenario` there in 472.5s.
//
// `ignore` rather than `cfg` keeps the test listed and compiled everywhere. Drop the attribute once the runner
// works on that target -- the test body has no platform dependence of its own.
#[test]
#[cfg_attr(
    all(windows, target_env = "gnu", not(target_abi = "llvm")),
    ignore = "et-ws-wasi-runner aborts on x86_64-pc-windows-gnu; gnullvm and msvc pass",
)]
fn wasi_math1_scenario_generated_runner_tasks_compute_the_model() {
    run_scenario(
        "wasi-math1",
        "wasi-math1-twin",
        "et-ws-wasi-runner",
        "et-ws-wasi-runner",
    );
}

/// The cross-runtime scenario: a WASI trigger driving a native-`CPython` twin.
///
/// Gated for the trigger's sake only -- the pyo3 runner itself is fine on that target, and is left doing
/// nothing once the sender that would have broadcast to it has gone.
#[test]
#[cfg_attr(
    all(windows, target_env = "gnu", not(target_abi = "llvm")),
    ignore = "trigger et-ws-wasi-runner aborts on x86_64-pc-windows-gnu; gnullvm and msvc pass",
)]
fn pyo3_math1_scenario_generated_runner_tasks_compute_the_model() {
    run_scenario(
        "pyo3-math1",
        "pyo3-math1-twin",
        "et-ws-pyo3-runner",
        "et-ws-wasi-runner",
    );
}

/// Start one scenario's generated trigger and twin tasks against an in-process hub, and verify the model.
fn run_scenario(scenario: &str, twin_task: &str, twin_crate: &str, trigger_crate: &str) {
    // Build the runners before anything is timed.
    prebuild_runners(trigger_crate, twin_crate);

    // The generated tasks name the hub's standard port, so the hub has to be on that port rather than a
    // reserved one. `start_on` fails loudly if it is already taken, which is the right outcome: a leftover
    // server would otherwise answer the runners' readiness check and quietly serve a different storage root.
    //
    // Every test in this file therefore wants that one port, and none of them may overlap. That is enforced by
    // `config/nextest.toml`, which puts this binary in a `max-threads = 1` test group -- not by anything here.
    // An in-process lock would be the wrong instrument and would not work: nextest runs each test in its own
    // process, so a `Mutex` or `OnceLock` in this file guards nothing across the tests it appears to guard. The
    // repo runs tests only through nextest with that config (`mise run cargo-test`); a bare `cargo nextest run`
    // that omits `--config-file config/nextest.toml` silently drops the group and the tests then race for the
    // port, which looks like a deployment bug and is not one.
    let server = et_ws_test_server::start_on(Services::InsecureWebSocketServer.port());
    let storage_dir = server.storage_dir.path();

    // The trigger comes up first, and the twin only once the hub has actually seen it register.
    //
    // `generated-scenario` starts both at once and this test used to as well, which is what made it fail on the
    // servercore lane: each runner's `RUNNER_TIMEOUT` starts when that runner starts, so two staggered startups
    // give two disjoint lifetimes. The twin registered, idled out its 110s and exited, and the trigger's first log
    // line arrived 83s after that -- it then broadcast its whole window to an empty hub, and the test read the
    // result as a deployment that never stored anything. Waiting here ties the two lifetimes together at the point
    // that matters: the sender re-broadcasts its pointer once a second across its manual-use window, so a twin
    // spawned the moment the sender is live has that whole window to register and catch one.
    //
    // Starting the twin second also means its `cargo run` no longer races the trigger's for cargo's build lock,
    // which is startup cost neither of them pays on a workstation and both were paying on CI.
    let mut trigger = spawn_runner(scenario, "math1-trigger", TRIGGER_TIMEOUT);
    let registered = wait_for_registration(&server.ws_url, &mut trigger);
    assert!(
        !registered.is_empty(),
        "math1-trigger never registered with the hub within {:?}\n{}",
        RUNNER_STARTUP_TIMEOUT,
        quoted("math1-trigger", &mut trigger),
    );
    let mut twin = spawn_runner(scenario, twin_task, RUNNER_TIMEOUT);

    // Elapsed-versus-budget rather than a computed deadline: comparing two `Duration`s needs no arithmetic on
    // an `Instant`, which the workspace's restriction lints would otherwise object to.
    let started = Instant::now();
    let mut model = None;
    while started.elapsed() < EXCHANGE_TIMEOUT {
        if let Some(found) = stored_model(storage_dir) {
            model = Some(found);
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }

    // Wait the runners out before asserting, so the next run of this test starts from a clean slate.
    // Killing them instead would leave the real runner processes behind -- see `ChildGuard::wait_for_exit`.
    let twin_exited = twin.guard.wait_for_exit(RUNNER_EXIT_TIMEOUT);
    let trigger_exited = trigger.guard.wait_for_exit(RUNNER_EXIT_TIMEOUT);

    let Some((weight, bias)) = model else {
        // The two exit flags are reported here, not just asserted on the happy path below, because the assertions
        // that would have said which runner misbehaved are never reached once this branch panics.
        panic!(
            concat!(
                "{}: no math1-output.json appeared in any storage bucket under {}\n",
                "exited within RUNNER_EXIT_TIMEOUT: {}={}, math1-trigger={}\n",
                "{}\n{}",
            ),
            scenario,
            storage_dir.display(),
            twin_task,
            twin_exited,
            trigger_exited,
            quoted_now(twin_task, &twin),
            quoted_now("math1-trigger", &trigger),
        );
    };
    et_ws_test_server::math1::verify_math1_model(weight, bias).unwrap();
    assert!(twin_exited, "{twin_task} did not exit within its RUNNER_TIMEOUT");
    assert!(trigger_exited, "math1-trigger did not exit within its RUNNER_TIMEOUT");
}
