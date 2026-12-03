//! Integration tests that run each browser-targeted module via `et-ws-web-runner`.
//!
//! Starts a ws-server in-process. Mirrors `services/ws-wasi-runner/tests/modules.rs`.
//!
//! ## Modules that cannot run under Deno (documented reasons)
//!
//! ### WASI modules (require wasmtime, not a JS runtime)
//!
//! - **et-ws-wasi-comm1, et-ws-wasi-data1, et-ws-wasi-graphics-info**
//!
//! ### Hardware / browser-only APIs
//!
//! - **et-ws-audio1** -- `navigator.mediaDevices.getUserMedia` (microphone)
//! - **et-ws-video1** -- `navigator.mediaDevices.getUserMedia` (camera)
//! - **et-ws-sensor1** -- `DeviceMotionEvent` / `DeviceOrientationEvent`
//! - **et-ws-speech-recognition** -- `webkitSpeechRecognition`
//! - **et-ws-bluetooth** -- `navigator.bluetooth` (Web Bluetooth API)
//! - **et-ws-nfc** -- `NDEFReader` (Web NFC API, Chrome-on-Android only)
//! - **et-ws-geolocation** -- `navigator.geolocation`
//! - **et-ws-face-detection** -- camera (`getUserMedia`) + ONNX model
//! - **et-ws-har1** -- accelerometer (`DeviceMotionEvent`) + ONNX model
//! - **et-ws-llm1** -- `navigator.gpu` (WebGPU) + the page's transformers.js loader and chat panel
//! - **et-ws-pyface1** -- Pyodide + camera + ONNX model
//! - **et-ws-pydemo1** -- Pyodide + camera + microphone combined demo
//! - **et-ws-pyeye1** -- Pyodide + camera + `MediaPipe` `FaceLandmarker` (tflite) -> eye boxes
//! - **et-ws-pyspeech1** -- Pyodide + microphone + ONNX model
//!
//! ### Non-JS module loaders / incompatible runtimes
//!
//! All currently-shipped data1-family modules run -- including `et-ws-zig-data1`, which spawns a module `Worker`
//! and proxies WebSocket + REST through a `SharedArrayBuffer` with the worker blocking on `Atomics.wait`.
//! That worked once the runner switched from raw `JsRuntime` to `deno_runtime::MainWorker`, which provides the
//! `CreateWebWorkerCb` callback this runner wires recursively so workers can spawn their own workers, sharing a
//! `CrossIsolateStore<SharedRef<BackingStore>>` across isolates for the `SharedArrayBuffer` transfer.
//!
//! ### R modules (webR spawns a *classic* Worker)
//!
//! - **et-ws-rdata1, et-ws-rcomm1** -- both run R via webR, whose
//!   `WebR.init()` spawns its interpreter on a **classic** Web Worker
//!   (`new Worker(url)`, no `{ type: "module" }`). Deno implements only
//!   module workers, so that call throws `NotSupportedError: Classic
//!   workers are not supported` -- the module aborts in its `init()`
//!   default export before any of its own logic (rdata1's httr2
//!   storage round-trip, rcomm1's WebSocket) runs. Unlike the
//!   zig-data1 case above (a *module* worker the runner's recursive
//!   `CreateWebWorkerCb` supports), there is no runner-side fix: the
//!   limitation is Deno's, and webR's classic worker is upstream. These
//!   modules work in a real browser (which supports classic workers +
//!   the `SharedArrayBuffer` channel the ws-server's COOP/COEP headers
//!   enable); `r_module_load_fails` pins the Deno failure so a future
//!   runner that gains classic-worker support is caught and the module
//!   is promoted to `module_runs_successfully`.

#![cfg(test)]

use edge_toolkit::config::{Language, mise_env_includes};
#[cfg(feature = "coverage")]
use fs_err as fs;
use pretty_assertions::assert_eq;
use rstest::rstest;

/// The file of an agent's storage `et-ws-graphics-info` writes every WebGPU probe set's answers to.
const PROBE_SETS_FILENAME: &str = "gpu-probe-sets.json";

/// The graphics backend Deno's WebGPU, which is wgpu, is made to put a device's work through, by the registry's name.
///
/// It is `DENO_WEBGPU_BACKEND` where that names one, and this operating system's own API otherwise. Every runner is
/// started with it as `DENO_WEBGPU_BACKEND`, which wgpu takes the registry's names in, because left to itself wgpu
/// picks Vulkan wherever a Vulkan driver is installed, Windows included, and nothing the page sees says which it chose.
fn deno_backend() -> String {
    let env: DenoEnv = serde_env::from_env().unwrap();
    if !env.deno.webgpu_backend.is_empty() {
        return env.deno.webgpu_backend;
    }
    if cfg!(target_os = "macos") {
        "metal"
    } else if cfg!(target_os = "windows") {
        "d3d12"
    } else {
        "vulkan"
    }
    .to_owned()
}

/// The variables [`deno_backend`] reads, each empty where it is not set.
#[derive(Default, serde::Deserialize)]
struct DenoEnv {
    /// The `DENO_*` variables.
    #[serde(default)]
    deno: Deno,
}

/// The `DENO_*` variables [`deno_backend`] reads.
#[derive(Default, serde::Deserialize)]
struct Deno {
    /// `DENO_WEBGPU_BACKEND`: the graphics backend wgpu is made to use, by the registry's name.
    #[serde(default)]
    webgpu_backend: String,
}

/// The name the hub serves one of this project's modules under, which is the name it publishes under.
///
/// The cases below name modules the way the repository talks about them, and this puts the owner scope back on at the
/// one place it matters -- what `RUNNER_MODULE` is set to. The server reshapes no name, so a runner asking for the bare
/// one would be asking for a module nothing answers to.
fn served(module: &str) -> String {
    format!("{}{module}", et_org::NPM_SCOPE)
}

#[rstest]
#[case::rust_data1("et-ws-data1", Language::Rust)]
#[case::rust_except1("et-ws-except1", Language::Rust)]
#[case::python_data1("et-ws-pydata1", Language::Python)]
#[case::rust_graphics_info("et-ws-graphics-info", Language::Rust)]
#[case::dotnet_data1("et-ws-dotnet-data1", Language::Dotnet)]
#[case::java_data1("et-ws-java-data1", Language::Java)]
#[case::zig_data1("et-ws-zig-data1", Language::Zig)]
#[case::zig_except1("et-ws-zig-except1", Language::Zig)]
#[case::dart_data1("et-ws-dart-data1", Language::Dart)]
#[case::kotlin_data1("et-ws-kotlin-data1", Language::Kotlin)]
#[case::python_wasm1("et-ws-pywasm1", Language::Python)]
#[case::js_data1("et-ws-js-data1", Language::Js)]
fn module_runs_successfully(#[case] module: &str, #[case] language: Language) {
    // When CI narrows MISE_ENV (e.g. `dotnet,rust`) the env-gated guest configs don't load and the matching `pkg/`
    // never gets built. Skip cases whose language isn't loaded instead of 404'ing on the module fetch.
    if !mise_env_includes(language) {
        println!(
            "skipping {module}: requires the `{}` mise env, not loaded",
            language.as_str(),
        );
        return;
    }
    if module == "et-ws-dotnet-data1" && !dotnet_data1_pkg_built() {
        println!("skipping {module}: pkg/ not built (build-ws-dotnet-data1-module has not run on this host)");
        return;
    }
    if module == "et-ws-js-data1" && !js_data1_pkg_built() {
        println!("skipping {module}: pkg/ not built (build-ws-js-data1-module has not run on this host)");
        return;
    }
    if module == "et-ws-kotlin-data1" && !kotlin_data1_pkg_built() {
        println!("skipping {module}: pkg/ not built (build-ws-kotlin-data1-module has not run on this host)");
        return;
    }
    let server = et_ws_test_server::start();
    run_runner_with_timeout(module, &server.ws_url, 90);
    if module == "et-ws-graphics-info" {
        propose_probe_sets(server.storage_dir.path());
    }
    #[cfg(feature = "coverage")]
    collect_module_coverage(&server);
}

/// The graphics-info module fills the GPU's memory under Deno when its query asks, and logs how that ended.
///
/// It fills up to `GPU_PROBE_MEMORY_FILL` mebibytes, 256 where that is unset and with no bound where it is 0, and logs
/// the mebibytes and buffers it reached beside the WebGPU error that stopped it, word for word, or the problem that
/// left it no device. A small bound keeps a run on a shared runner short; 0 is for measuring a machine by hand. The
/// outcome is read from the log rather than storage: on a GB10 the hub had dropped the agent by the time an unbounded
/// fill ended, and refused its upload with a 403.
#[test]
fn rust_graphics_info_fills_gpu_memory() {
    if !mise_env_includes(Language::Rust) {
        println!("skipping et-ws-graphics-info: requires the `rust` mise env, not loaded");
        return;
    }
    let env: FillEnv = serde_env::from_env().unwrap();
    let search = format!("memory-fill={}", env.gpu.probe_memory_fill);
    let server = et_ws_test_server::start();
    // The module logs each buffer as it takes it, so its output is shown whatever the outcome: it is how far a fill the
    // system killed got.
    let output = run_runner_with_query("et-ws-graphics-info", &server.ws_url, 900, &search);
    let stdout = String::from_utf8_lossy(&output.stdout);
    println!("--- stdout ---\n{stdout}");
    println!("--- stderr ---\n{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success());
    let outcome = stdout
        .lines()
        .find_map(|line| line.split_once("[graphics-info] memory fill: {"))
        .map(|(_, rest)| format!("{{{rest}"))
        .unwrap();
    let fill: serde_json::Value = serde_json::from_str(&outcome).unwrap();
    println!("graphics-info memory fill: {fill}");
    assert!(fill["mib"].is_u64() || fill["problem"].is_string());
    #[cfg(feature = "coverage")]
    collect_module_coverage(&server);
}

/// The variables [`rust_graphics_info_fills_gpu_memory`] reads.
#[derive(Default, serde::Deserialize)]
struct FillEnv {
    /// The `GPU_*` variables.
    #[serde(default)]
    gpu: FillGpu,
}

/// The `GPU_*` variables [`rust_graphics_info_fills_gpu_memory`] reads.
#[derive(serde::Deserialize)]
struct FillGpu {
    /// `GPU_PROBE_MEMORY_FILL`: the most the fill holds, in mebibytes, or 0 for no bound.
    #[serde(default = "default_memory_fill")]
    probe_memory_fill: u32,
}

impl Default for FillGpu {
    fn default() -> Self {
        Self {
            probe_memory_fill: default_memory_fill(),
        }
    }
}

/// The mebibytes the graphics-info fill holds where `GPU_PROBE_MEMORY_FILL` is unset: one default-sized buffer.
const fn default_memory_fill() -> u32 {
    256
}

/// Propose what the graphics-info module stored of every WebGPU probe set, found under the hub's `storage` root.
///
/// Each set that answered becomes a submission seen at a row of this machine, running Deno through this runner, and is
/// written where `GPU_PROBE_INTO` names a directory, as every GPU probe measurement in CI is. The file must have been
/// stored, whether or not any set answered: a runtime with no WebGPU stores its problems instead.
#[expect(
    clippy::single_call_fn,
    reason = "a named step of the graphics-info case, kept apart from the run it records"
)]
fn propose_probe_sets(storage: &std::path::Path) {
    let stored: Vec<std::path::PathBuf> = fs_err::read_dir(storage)
        .unwrap()
        .map(|entry| entry.unwrap().path().join(PROBE_SETS_FILENAME))
        .filter(|path| path.exists())
        .collect();
    assert_eq!(stored.len(), 1);
    let sets: serde_json::Value = serde_json::from_slice(&fs_err::read(&stored[0]).unwrap()).unwrap();
    println!("graphics-info probe sets: {sets}");
    let submissions = probe_set_submissions(&sets);
    for path in et_gpu_probe_server::submitted::propose_where_asked(&submissions).unwrap() {
        println!("graphics-info probe sets proposed in {}", path.display());
    }
}

/// The Deno this runner embeds, as the registry names it: the `deno_runtime` and `deno_webgpu` crates it is built with.
///
/// The runner gives a module no `Deno.version`, so the versions are read from the workspace's `Cargo.lock`, which is
/// what the runner under test was built from.
#[expect(clippy::single_call_fn, reason = "a named source of one field of the row")]
fn deno_crates() -> String {
    let lock = fs_err::read_to_string(edge_toolkit::config::get_project_root().join("Cargo.lock")).unwrap();
    let version_of = |crate_name: &str| {
        let header = format!("name = \"{crate_name}\"\n");
        let after = lock.split_once(&header).map_or("", |(_, rest)| rest);
        after
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("version = \""))
            .and_then(|version| version.strip_suffix('"'))
            .unwrap_or_default()
            .to_owned()
    };
    format!(
        "deno_runtime {}, deno_webgpu {}",
        version_of("deno_runtime"),
        version_of("deno_webgpu"),
    )
}

/// The vendor of the WebGPU `adapter` named `name`: by the PCI id it gives, else by its name.
#[expect(
    clippy::single_call_fn,
    reason = "a named step of reading the adapter the graphics-info module stored"
)]
fn adapter_vendor(adapter: &serde_json::Value, name: &str) -> et_gpu_probe::GpuVendor {
    let vendor_id = adapter["vendor"]
        .as_u64()
        .and_then(|id| u32::try_from(id).ok())
        .unwrap_or_default();
    let by_id = et_gpu_probe::GpuVendor::from_id(vendor_id);
    if by_id == et_gpu_probe::GpuVendor::Unknown {
        et_gpu_probe::GpuVendor::from_device_name(name)
    } else {
        by_id
    }
}

/// Each probe set the graphics-info module stored in `sets`, on every GPU it reached, as a submission.
///
/// Each is seen at a row of this machine and that GPU. Every adapter the module measured gives its sets, so a machine
/// with a high-performance and a low-power GPU proposes both. One adapter at least must have been reached, unless the
/// runtime gave none at all.
#[expect(
    clippy::single_call_fn,
    reason = "a named step of the graphics-info case, kept apart from the run it records"
)]
fn probe_set_submissions(sets: &serde_json::Value) -> Vec<et_gpu_probe_server::registry::Submission> {
    let machine = et_gpu_probe_server::machine::Machine::here("").unwrap();
    let adapters = sets["adapters"].as_array().unwrap();
    println!("graphics-info measured {} GPU(s)", adapters.len());
    assert!(!adapters.is_empty() || !sets["problems"].as_array().unwrap().is_empty());
    adapters
        .iter()
        .flat_map(|adapter_sets| adapter_submissions(&machine, adapter_sets))
        .collect()
}

/// Each probe set the graphics-info module measured on one GPU, `sets`, as a submission seen at `machine`'s row.
#[expect(
    clippy::single_call_fn,
    reason = "the submissions of one adapter, apart from the loop over every adapter"
)]
fn adapter_submissions(
    machine: &et_gpu_probe_server::machine::Machine,
    sets: &serde_json::Value,
) -> Vec<et_gpu_probe_server::registry::Submission> {
    let (system, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
    let adapter = &sets["adapter"];
    let name = text(&adapter["name"]);
    let vendor = adapter_vendor(adapter, &name);
    let deno = deno_crates();
    let runtime = format!("et-ws-web-runner {}", env!("CARGO_PKG_VERSION"));
    let backend = deno_backend();
    let mut row: std::collections::BTreeMap<String, String> = [
        ("browser", "deno"),
        ("browser_version", deno.as_str()),
        ("os", system),
        ("cpu_arch", arch),
        ("gpu", vendor.name()),
        ("gpu_version", name.as_str()),
        ("backend", backend.as_str()),
        ("runtime", runtime.as_str()),
        ("window", "none"),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(field, value)| (field.to_owned(), value.to_owned()))
    .collect();
    for pair in sets["versions"].as_array().into_iter().flatten() {
        let _previous: Option<String> = row.insert(text(&pair[0]), text(&pair[1]));
    }
    let row = machine.row(row);
    let label = format!(
        "{name} through {backend} on {} -- WebGPU on Deno, {deno}",
        machine.named(system, arch),
    );
    sets["signatures"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|set| {
            let results = set["results"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|pair| (text(&pair[0]), text(&pair[1])))
                .collect();
            et_gpu_probe_server::registry::Submission::signature(&text(&set["interface"]), &label, results, row.clone())
        })
        .collect()
}

/// Run each math1 module through the storage-driven exchange and verify its stored model.
///
/// The fake-agent side lives in `et_ws_test_server::math1`: it injects the canonical input JSON into storage,
/// broadcasts the `math1-input` pointer, and reads back the module's `math1-output.json`, which is verified against the
/// expected weights for that input. The runner's own exit status is asserted too, so a module that errors after storing
/// its output still fails the case.
#[rstest]
#[case::rust_math1("et-ws-math1", Language::Rust)]
#[case::dart_math1("et-ws-dart-math1", Language::Dart)]
#[case::dotnet_math1("et-ws-dotnet-math1", Language::Dotnet)]
#[case::java_math1("et-ws-java-math1", Language::Java)]
#[case::js_math1("et-ws-js-math1", Language::Js)]
#[case::kotlin_math1("et-ws-kotlin-math1", Language::Kotlin)]
#[case::python_math1("et-ws-pymath1", Language::Python)]
#[case::zig_math1("et-ws-zig-math1", Language::Zig)]
#[test_log::test(tokio::test(flavor = "current_thread"))]
async fn math1_module_stores_verified_model(#[case] module: &str, #[case] language: Language) {
    if !mise_env_includes(language) {
        println!(
            "skipping {module}: requires the `{}` mise env, not loaded",
            language.as_str(),
        );
        return;
    }
    if module == "et-ws-dotnet-math1" && !dotnet_math1_pkg_built() {
        println!("skipping {module}: pkg/ not built (build-ws-dotnet-math1-module has not run on this host)");
        return;
    }
    if module == "et-ws-kotlin-math1" && !kotlin_math1_pkg_built() {
        println!("skipping {module}: pkg/ not built (build-ws-kotlin-math1-module has not run on this host)");
        return;
    }
    let server = et_ws_test_server::start();
    let bin = env!("CARGO_BIN_EXE_et-ws-web-runner");
    let mut runner = std::process::Command::new(bin)
        .env("RUNNER_MODULE", served(module))
        .env("WS_SERVER_URL", &server.ws_url)
        .env("RUNNER_TIMEOUT", "90s")
        .spawn()
        .unwrap();
    let outcome = et_ws_test_server::math1::drive_math1_exchange(
        &server.ws_url,
        server.storage_dir.path(),
        std::time::Duration::from_secs(90),
    )
    .await;
    // Reap the runner regardless of the exchange outcome; it exits on its own once the module completes (RUNNER_TIMEOUT
    // bounds a hung module).
    let status = wait_for_runner_exit(&mut runner);
    let (weight, bias) = outcome.unwrap_or_else(|err| panic!("{module}: {err}"));
    et_ws_test_server::math1::verify_math1_model(weight, bias).unwrap_or_else(|err| panic!("{module}: {err}"));
    assert!(status.success(), "{module} runner exited {status:?}");
    #[cfg(feature = "coverage")]
    collect_module_coverage(&server);
}

/// The manual-trigger pair: math1-sender plays the fake agent while the Rust math1 twin computes.
///
/// Both modules spawn against one server. The sender uploads the embedded canonical input, broadcasts the pointer (for
/// a minute -- its manual-use window, which this test's wall clock includes), and math1 stores its model, which is
/// then verified against the expected weights. This is the end-to-end proof of the browser-only trigger path, with no
/// harness fake agent.
#[test]
fn rust_math1_sender_triggers_math1() {
    if !mise_env_includes(Language::Rust) {
        println!("skipping et-ws-math1-sender: requires the `rust` mise env, not loaded");
        return;
    }
    let server = et_ws_test_server::start();
    let bin = env!("CARGO_BIN_EXE_et-ws-web-runner");
    let spawn = |module: &str| {
        std::process::Command::new(bin)
            .env("RUNNER_MODULE", served(module))
            .env("WS_SERVER_URL", &server.ws_url)
            .env("RUNNER_TIMEOUT", "110s")
            .spawn()
            .unwrap()
    };
    let mut sender = spawn("et-ws-math1-sender");
    let mut math1 = spawn("et-ws-math1");
    let math1_status = wait_for_runner_exit(&mut math1);
    let sender_status = wait_for_runner_exit(&mut sender);
    assert!(math1_status.success(), "math1 runner exited {math1_status:?}");
    assert!(sender_status.success(), "math1-sender runner exited {sender_status:?}");

    // The twin stored its model in its own bucket; find it and verify the weights.
    let mut verified = false;
    for bucket in fs_err::read_dir(server.storage_dir.path()).unwrap().flatten() {
        let output_path = bucket.path().join("math1-output.json");
        if let Ok(bytes) = fs_err::read(&output_path) {
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let weight = value.get("weight").and_then(serde_json::Value::as_f64).unwrap();
            let bias = value.get("bias").and_then(serde_json::Value::as_f64).unwrap();
            et_ws_test_server::math1::verify_math1_model(weight, bias).unwrap();
            verified = true;
        }
    }
    assert!(verified, "no math1-output.json found in any storage bucket");
    #[cfg(feature = "coverage")]
    collect_module_coverage(&server);
}

/// Poll the spawned runner until it exits, killing it if it overstays the runner-timeout bound.
///
/// Blocking here is fine: this runs after the exchange future has already resolved, so nothing else is pending on the
/// current-thread runtime.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "the deadline addition cannot overflow within a test's lifetime"
)]
fn wait_for_runner_exit(runner: &mut std::process::Child) -> std::process::ExitStatus {
    let deadline = std::time::Instant::now() + std::time::Duration::from_mins(2);
    loop {
        if let Some(status) = runner.try_wait().unwrap() {
            return status;
        }
        if std::time::Instant::now() >= deadline {
            runner.kill().unwrap();
            return runner.wait().unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Probe for dotnet-data1's built `pkg/` wasm artifacts, logging a skip instead of failing when absent.
///
/// dotnet-data1's `pkg/` wasm artifacts only exist after `build-ws-dotnet-data1-module` has run on this host, so probe
/// one and log a skip instead of failing on a checkout where the module wasn't built. The probe file is `dotnet.js`
/// -- the one stably-named artifact `dotnet publish` emits (the rest carry content-hash fingerprints) -- and NOT
/// `package.json`, which is committed and therefore always present.
#[expect(
    clippy::single_call_fn,
    reason = "distinct probe step; kept named for the skip-trace log line"
)]
fn dotnet_data1_pkg_built() -> bool {
    edge_toolkit::config::get_project_root()
        .join("modules/web/dotnet-data1/pkg/dotnet.js")
        .exists()
}

/// Probe for dotnet-math1's built `pkg/` wasm artifacts, logging a skip instead of failing when absent.
///
/// Same shape as [`dotnet_data1_pkg_built`]: probe the stably-named `dotnet.js` that `build-ws-dotnet-math1-module`
/// copies into `pkg/`, and skip rather than 404 on the fetch.
#[expect(
    clippy::single_call_fn,
    reason = "distinct probe step; kept named for the skip-trace log line"
)]
fn dotnet_math1_pkg_built() -> bool {
    edge_toolkit::config::get_project_root()
        .join("modules/web/dotnet-math1/pkg/dotnet.js")
        .exists()
}

/// Probe for js-data1's esbuild bundle, logging a skip instead of failing when absent.
///
/// The AWS SDK v3 bundle `pkg/et_ws_js_data1.js` is generated by `build-ws-js-data1-module` and gitignored, so on a
/// checkout where that task has not run it is absent. Probe it and skip rather than 404 on the fetch. The committed
/// `pkg/package.json` is always present, so it is not a useful probe.
#[expect(
    clippy::single_call_fn,
    reason = "distinct probe step; kept named for the skip-trace log line"
)]
fn js_data1_pkg_built() -> bool {
    edge_toolkit::config::get_project_root()
        .join("modules/web/js-data1/pkg/et_ws_js_data1.js")
        .exists()
}

/// Probe for kotlin-data1's Kotlin/Wasm build output, logging a skip instead of failing when absent.
///
/// The `WasmGC` module and its loader glue (`pkg/et_ws_kotlin_data1_compiled.*`) are generated by `build-ws-kotlin-
/// data1-module` and gitignored, so on a checkout where that task has not run they are absent. Probe the loader and
/// skip rather than 404 on the fetch. The committed `pkg/package.json` is always present, so it is not a useful probe.
#[expect(
    clippy::single_call_fn,
    reason = "distinct probe step; kept named for the skip-trace log line"
)]
fn kotlin_data1_pkg_built() -> bool {
    edge_toolkit::config::get_project_root()
        .join("modules/web/kotlin-data1/pkg/et_ws_kotlin_data1_compiled.mjs")
        .exists()
}

/// Probe for kotlin-math1's Kotlin/Wasm build output, logging a skip instead of failing when absent.
///
/// Same shape as [`kotlin_data1_pkg_built`]: the `WasmGC` module and loader glue are generated by `build-ws-kotlin-
/// math1-module` and gitignored, so probe the loader and skip rather than 404 on the fetch.
#[expect(
    clippy::single_call_fn,
    reason = "distinct probe step; kept named for the skip-trace log line"
)]
fn kotlin_math1_pkg_built() -> bool {
    edge_toolkit::config::get_project_root()
        .join("modules/web/kotlin-math1/pkg/et_ws_kotlin_math1_compiled.mjs")
        .exists()
}

/// Spawn two runners against one ws-server and assert both finish ok.
///
/// Used by communication modules that need to discover at least one peer via `et-list-agents` before they can complete
/// (comm1, dart-comm1).
#[rstest]
#[case::rust_comm1("et-ws-comm1", Language::Rust)]
#[case::dart_comm1("et-ws-dart-comm1", Language::Dart)]
fn multi_agent_module(#[case] module: &str, #[case] language: Language) {
    if !mise_env_includes(language) {
        println!(
            "skipping {module}: requires the `{}` mise env, not loaded",
            language.as_str(),
        );
        return;
    }
    let server = et_ws_test_server::start();

    // Each runner needs its own thread because Command::output() blocks until the child closes its stdout pipe --
    // a sequential wait would let the second child's pipe fill and stall it before we ever read it. A failed runner
    // panics, surfacing through `thread::join().Err(_)`.
    let handles: Vec<_> = (0_u32..2)
        .map(|index| {
            let url = server.ws_url.clone();
            let module = module.to_owned();
            let label = format!("agent{index}");
            std::thread::spawn(move || {
                run_runner_with_timeout(&module, &url, 180);
                label
            })
        })
        .collect();

    let mut failed: Vec<String> = Vec::new();
    for (index, handle) in handles.into_iter().enumerate() {
        if handle.join().is_err() {
            failed.push(format!("agent{index}"));
        }
    }
    assert!(failed.is_empty(), "{module} failed in: {}", failed.join(", "));
}

/// Load + run each hardware/sensor module and assert it fails without the device API it needs.
///
/// The modules listed under "Hardware / browser-only APIs" above touch a browser sensor/media API the runner's shims
/// deliberately do NOT provide (only `navigator.userAgent` is stubbed) -- camera `getUserMedia`, `DeviceMotionEvent`,
/// geolocation, `navigator.bluetooth`, `NDEFReader`, `webkitSpeechRecognition`. So they cannot complete under Deno,
/// which is why they are excluded from `module_runs_successfully`. Running them anyway still exercises the fetch +
/// module-graph load + entry-evaluation paths -- in the runner AND in each module's wasm-bindgen glue up to the point
/// it reaches for the missing API -- which is otherwise uncovered (har1 and face-detection especially). We assert
/// a non-zero exit: the module either throws when the absent API is touched or is killed by `RUNNER_TIMEOUT` while
/// awaiting a device callback that never fires. A module that unexpectedly EXITS 0 here is a real finding -- the runner
/// can now run it, so move it to `module_runs_successfully`.
#[rstest]
#[case::rust_audio1("et-ws-audio1", Language::Rust)]
#[case::rust_bluetooth("et-ws-bluetooth", Language::Rust)]
#[case::rust_face_detection("et-ws-face-detection", Language::Rust)]
#[case::rust_geolocation("et-ws-geolocation", Language::Rust)]
#[case::rust_har1("et-ws-har1", Language::Rust)]
#[case::rust_llm1("et-ws-llm1", Language::Rust)]
#[case::rust_nfc("et-ws-nfc", Language::Rust)]
#[case::rust_sensor1("et-ws-sensor1", Language::Rust)]
#[case::rust_speech_recognition("et-ws-speech-recognition", Language::Rust)]
#[case::rust_video1("et-ws-video1", Language::Rust)]
#[case::python_face1("et-ws-pyface1", Language::Python)]
#[case::python_demo1("et-ws-pydemo1", Language::Python)]
#[case::python_eye1("et-ws-pyeye1", Language::Python)]
#[case::python_speech1("et-ws-pyspeech1", Language::Python)]
fn hardware_module_load_fails(#[case] module: &str, #[case] language: Language) {
    if !mise_env_includes(language) {
        println!(
            "skipping {module}: requires the `{}` mise env, not loaded",
            language.as_str(),
        );
        return;
    }
    let server = et_ws_test_server::start();
    // A missing sensor/media API throws promptly once the module runs, so the module usually exits well under this
    // bound; it only bites if a module instead awaits a device callback that never fires, in which case RUNNER_TIMEOUT
    // kills it -- still the non-zero exit we assert.
    let output = run_runner(module, &server.ws_url, 30);
    #[cfg(feature = "coverage")]
    collect_module_coverage(&server);
    assert!(
        !output.status.success(),
        concat!(
            "{} exited 0, but it was expected to fail without its browser sensor/media API. ",
            "If the runner can now run it, move it to `module_runs_successfully`.\n",
            "--- stdout ---\n{}\n--- stderr ---\n{}",
        ),
        module,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    // A Python module has to fail at the missing API, not before it: a wheel the shim never installed fails the import
    // instead, and that is a non-zero exit too.
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("ModuleNotFoundError"));
    }
}

/// Load + run each R module and assert it fails under Deno's classic-worker limitation.
///
/// rdata1 and rcomm1 run R through webR, whose `WebR.init()` spawns the R interpreter on a *classic* Web Worker. Deno
/// implements only module workers, so the spawn throws `NotSupportedError: Classic workers are not supported` and the
/// module aborts in its `init()` default export -- before any WebSocket, peer-discovery, or storage logic runs (so one
/// runner suffices even for the comm-style rcomm1). Running them here still exercises the fetch + module-graph load +
/// entry-evaluation paths up to the failing `new Worker(...)`. We assert a non-zero exit; a module that unexpectedly
/// EXITS 0 is a real finding -- the runner gained classic-worker support, so move it to `module_runs_successfully`.
/// Both modules work in a real browser (classic workers + the `SharedArrayBuffer` channel the ws-server's COOP/COEP
/// headers enable).
#[rstest]
#[case::r_data1("et-ws-rdata1", Language::R)]
#[case::r_comm1("et-ws-rcomm1", Language::R)]
#[case::r_math1("et-ws-rmath1", Language::R)]
fn r_module_load_fails(#[case] module: &str, #[case] language: Language) {
    if !mise_env_includes(language) {
        println!(
            "skipping {module}: requires the `{}` mise env, not loaded",
            language.as_str(),
        );
        return;
    }
    let server = et_ws_test_server::start();
    // webR's classic-worker spawn throws promptly in init(), so the module exits well under this bound; the budget only
    // bites if webR instead hangs before that point, in which case RUNNER_TIMEOUT kills it -- still the non-zero exit
    // we assert.
    let output = run_runner(module, &server.ws_url, 30);
    #[cfg(feature = "coverage")]
    collect_module_coverage(&server);
    assert!(
        !output.status.success(),
        concat!(
            "{} exited 0, but it was expected to fail: webR spawns a classic Worker, which Deno does not ",
            "support. If the runner can now run it, move it to `module_runs_successfully`.\n",
            "--- stdout ---\n{}\n--- stderr ---\n{}",
        ),
        module,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

/// A module's own socket asks for `WS_AGENT_ID`, and rejoins a hub restarted on the same address under that id.
///
/// js-math1 connects and then sits waiting for a `math1-input` broadcast, so it holds its connection across the restart
/// without the test having to drive it. Any module that opens its hub socket would do: the rejoin lives in the runner's
/// `WebSocket` shim, not in the module. js-math1 is committed as built, so the test needs no guest-language env.
#[test_log::test]
fn module_rejoins_a_restarted_hub_under_the_requested_id() {
    let budget = std::time::Duration::from_secs(60);
    // The replacement hub has to come up on the address the runner rejoins, so the port is chosen up front.
    let port = et_test_helpers::reserve_port();
    let server = et_ws_test_server::start_on(port);
    let mut runner = std::process::Command::new(env!("CARGO_BIN_EXE_et-ws-web-runner"))
        .env("RUNNER_MODULE", served("et-ws-js-math1"))
        .env("WS_SERVER_URL", &server.ws_url)
        .env("WS_AGENT_ID", "web-rejoiner")
        // Outlasts the replacement hub's start, which `start_on` says can take most of a minute.
        .env("WS_RECONNECT_TIMEOUT", "3m")
        .env("RUNNER_TIMEOUT", "120s")
        .spawn()
        .unwrap();

    let before = et_ws_test_server::wait_for_connected_agents(&server.ws_url, 1, budget);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(server.stop());
    let replacement = et_ws_test_server::start_on(port);
    let after = et_ws_test_server::wait_for_connected_agents(&replacement.ws_url, 1, budget);
    runner.kill().unwrap();
    let _status = runner.wait().unwrap();

    assert_eq!(before, ["web-rejoiner"]);
    assert_eq!(after, ["web-rejoiner"]);
}

/// A rejoin gives up once `WS_RECONNECT_TIMEOUT` has passed, even when the hub's address accepts and never answers.
///
/// The listener left on the port takes the connection and sends nothing back, so no socket ever closes for the shim to
/// check its deadline on: only a timer of its own ends the wait.
#[test_log::test]
fn a_rejoin_to_a_silent_hub_ends_at_the_reconnect_timeout() {
    let port = et_test_helpers::reserve_port();
    let server = et_ws_test_server::start_on(port);
    let runner = std::process::Command::new(env!("CARGO_BIN_EXE_et-ws-web-runner"))
        .env("RUNNER_MODULE", served("et-ws-js-math1"))
        .env("WS_SERVER_URL", &server.ws_url)
        .env("WS_RECONNECT_TIMEOUT", "2s")
        .env("RUNNER_TIMEOUT", "60s")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let joined = et_ws_test_server::wait_for_connected_agents(&server.ws_url, 1, std::time::Duration::from_secs(60));
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(server.stop());
    let _silent = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let output = runner.wait_with_output().unwrap();

    assert_eq!(joined.len(), 1);
    assert!(String::from_utf8_lossy(&output.stderr).contains("could not rejoin the hub in time; closing"));
}

/// Spawn one `et-ws-web-runner` against `ws_url` and return its captured output.
///
/// `timeout_secs` is passed as `RUNNER_TIMEOUT` (a duration, e.g. `120s`); the multi-agent harness bumps it
/// because two cold V8 starts contending for the same box widen the discovery window past the single-agent budget.
fn run_runner(module: &str, ws_url: &str, timeout_secs: u32) -> std::process::Output {
    run_runner_with_query(module, ws_url, timeout_secs, "")
}

/// [`run_runner`], giving the module `location_search` as the query it sees as `location.search`.
fn run_runner_with_query(module: &str, ws_url: &str, timeout_secs: u32, location_search: &str) -> std::process::Output {
    let bin = env!("CARGO_BIN_EXE_et-ws-web-runner");
    // ET_TEST_COVERAGE, when set by the coverage workflow, is inherited by the child (Command keeps the parent env), so
    // the Pyodide shims collect coverage into ws-server storage -- no explicit forwarding needed.
    std::process::Command::new(bin)
        .env("RUNNER_MODULE", served(module))
        .env("WS_SERVER_URL", ws_url)
        .env("RUNNER_TIMEOUT", format!("{timeout_secs}s"))
        .env("DENO_WEBGPU_BACKEND", deno_backend())
        .env("LOCATION_SEARCH", location_search)
        .output()
        .unwrap()
}

/// Collect the coverage a module PUT into the test server's storage.
///
/// Each module writes its coverage to its own agent bucket (`<agent_id>/`), because the storage `put_file` only
/// accepts a registered agent as the bucket. So this scans every agent bucket under the storage dir and routes
/// files by extension into the two later coverage tasks:
/// - `.coverage` (Pyodide coverage.py data) -> `target/pycov/` renamed to coverage.py's parallel-data
///   convention (`.coverage.<pkg>`) for the `pytest-cov` combine.
/// - `.profraw` (Rust browser-wasm minicov) -> `target/wasi-cov/` (where the `wasm-cov` task turns each into
///   lcov via the same llc/llvm-cov pipeline).
///
/// Compiled in only under the `coverage` feature (like the runner's capture code); the call sites are gated to match.
/// Without a coverage build this whole helper is absent, and a plain test run never captures.
#[cfg(feature = "coverage")]
fn collect_module_coverage(server: &et_ws_test_server::TestServer) {
    let root = edge_toolkit::config::get_project_root();
    let Ok(buckets) = fs::read_dir(server.storage_dir.path()) else {
        return;
    };
    for bucket in buckets.flatten() {
        let Ok(entries) = fs::read_dir(bucket.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match path.extension().and_then(|ext| ext.to_str()) {
                Some("coverage") => {
                    let dest_dir = root.join("target/pycov");
                    fs::create_dir_all(&dest_dir).unwrap();
                    let stem = path.file_stem().unwrap().to_string_lossy();
                    let _copied = fs::copy(&path, dest_dir.join(format!(".coverage.{stem}"))).unwrap();
                }
                Some("profraw") => {
                    let dest_dir = root.join("target/wasi-cov");
                    fs::create_dir_all(&dest_dir).unwrap();
                    let name = path.file_name().unwrap();
                    let _copied = fs::copy(&path, dest_dir.join(name)).unwrap();
                }
                _ => {}
            }
        }
    }
}

/// Run `module` and panic with the captured stdout/stderr on non-zero exit.
fn run_runner_with_timeout(module: &str, ws_url: &str, timeout_secs: u32) {
    let output = run_runner(module, ws_url, timeout_secs);
    if output.status.success() {
        return;
    }
    let code = output
        .status
        .code()
        .map_or_else(|| "signal".to_string(), |code| code.to_string());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    panic!("{module} failed (code {code})\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}");
}
