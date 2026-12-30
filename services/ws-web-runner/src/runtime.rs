//! Deno `MainWorker` setup and module evaluation.
//!
//! `MainWorker` (from `deno_runtime`) wires the standard web platform onto `globalThis` via its bootstrap: timers,
//! `fetch`, `WebSocket`, `Headers`/`Request`/`Response`, crypto, `localStorage`, `Event`/`EventTarget`, `URL`, `Blob`,
//! `File`, base64, performance, and console. On top of that we add a custom module loader that fetches from the ws-
//! server, plus the browser-environment shims that wasm-bindgen, dart2js, and Pyodide modules expect -- one concern per
//! `shims/*.js` fragment, concatenated by `shim_js()`.

use std::rc::Rc;
use std::sync::Arc;

use deno_core::error::CoreError;
use deno_core::futures::FutureExt as _;
use deno_core::v8::{BackingStore, SharedRef};
use deno_core::{CrossIsolateStore, ModuleLoadResponse, ModuleSpecifier};
use deno_resolver::npm::{DenoInNpmPackageChecker, NpmResolver};
use deno_runtime::deno_fetch::dns::Resolver;
use deno_runtime::deno_fs::{FileSystemRc, RealFs};
use deno_runtime::deno_inspector_server::MainInspectorSessionChannel;
use deno_runtime::deno_io::Stdio;
use deno_runtime::deno_permissions::PermissionsContainer;
use deno_runtime::deno_web::{BlobStore, InMemoryBroadcastChannel};
use deno_runtime::ops::worker_host::CreateWebWorkerCb;
use deno_runtime::permissions::RuntimePermissionDescriptorParser;
use deno_runtime::web_worker::{WebWorker, WebWorkerOptions, WebWorkerServiceOptions};
use deno_runtime::worker::{MainWorker, WorkerOptions, WorkerServiceOptions};
use deno_runtime::{BootstrapOptions, WorkerExecutionMode};
use et_rest_client::ClientInfo as _;
use et_ws_runner_common::config::WsConfig;
use sys_traits::impls::RealSys;
use tracing::error;

use crate::error::JsErrExt as _;

/// Browser-environment shim fragments, concatenated in order ahead of the module.
///
/// Split by concern under `shims/`; each fragment documents itself.
const SHIMS: &[&str] = &[
    include_str!("shims/main.js"),
    include_str!("shims/hub_socket.js"),
    include_str!("shims/document.js"),
    include_str!("shims/events.js"),
    include_str!("shims/wasm_streaming.js"),
    include_str!("shims/xhr.js"),
];

/// Coverage-capture shim fragments, compiled in only under the `coverage` feature.
///
/// `ws_agent_id` sniffs the module's server-assigned `agent_id` (its storage bucket); `pycov` defines the Pyodide
/// coverage.py helper. Both are inert until `globalThis.__ET_TEST_COVERAGE` is set (see `shim_js`).
#[cfg(feature = "coverage")]
const COVERAGE_SHIMS: &[&str] = &[include_str!("shims/ws_agent_id.js"), include_str!("shims/pycov.js")];

/// Module loader that fetches JavaScript from the ws-server over HTTP.
///
/// Uses the typed REST client's inner `reqwest::Client` so the loader can fetch arbitrary module sub-paths (ES
/// `import("/modules/x/sub/dir/y.js")`) that the typed `get_module_file` would percent-encode incorrectly via
/// `encode_path` (slashes inside the path segment get turned into `%2F`).
struct ServerModuleLoader {
    rest: et_rest_client::Client,
}

impl deno_core::ModuleLoader for ServerModuleLoader {
    fn resolve(
        &self,
        specifier: &str,
        referrer: &str,
        _kind: deno_core::ResolutionKind,
    ) -> deno_core::ModuleResolveResponse {
        // Absolute URLs pass through directly.
        if let Ok(url) = ModuleSpecifier::parse(specifier) {
            return Ok(url);
        }

        // Server-root-relative paths like "/modules/et-ws-wasm-agent/..."
        if specifier.starts_with('/') {
            let url = format!("{}{specifier}", self.rest.baseurl());
            return ModuleSpecifier::parse(&url).map_js_err();
        }

        // Relative paths resolved against the referrer.
        let base = ModuleSpecifier::parse(referrer)
            .map_js_err_with_context(|| format!("bad referrer (referrer={referrer:?}, specifier={specifier:?})"))?;
        base.join(specifier).map_js_err()
    }

    fn load(
        &self,
        module_specifier: &ModuleSpecifier,
        _maybe_referrer: Option<&deno_core::ModuleLoadReferrer>,
        _options: deno_core::ModuleLoadOptions,
    ) -> ModuleLoadResponse {
        let url = module_specifier.clone();
        let client = self.rest.client().clone();
        ModuleLoadResponse::Async(
            async move {
                // The keep-alive race (server closes a pooled idle connection while the slow MainWorker bootstrap runs,
                // so `send()` fails with "error sending request") is handled by the reqwest retry policy configured on
                // this client in `lib.rs::build_rest_client` -- a transport-error classifier, since reqwest's default
                // `ProtocolNacks` policy doesn't cover the HTTP/1 case.
                let response = client.get(url.as_str()).send().await.map_js_err()?;

                let body = response.error_for_status().map_js_err()?.text().await.map_js_err()?;
                let specifier = ModuleSpecifier::parse(url.as_str()).map_js_err()?;

                Ok(deno_core::ModuleSource::new(
                    deno_core::ModuleType::JavaScript,
                    deno_core::ModuleSourceCode::String(body.into()),
                    &specifier,
                    None,
                ))
            }
            .boxed_local(),
        )
    }
}

/// Render the full shim for a run.
///
/// Emits the per-run globals -- the ws-server's HTTP base (used for `location` and module URL resolution), the
/// WebSocket URL (`globalThis.__ET_WS_URL`), and the `WS_AGENT_ID` and `WS_RECONNECT_TIMEOUT` the hub socket shim joins
/// with -- then concatenates every `shims/*.js` fragment.
#[cfg_attr(
    not(feature = "coverage"),
    expect(
        unused_variables,
        reason = "coverage is only read into the shim under the `coverage` feature",
    )
)]
fn shim_js(http_base: &str, hub: &WsConfig, coverage: bool) -> String {
    // Under the `coverage` feature, ET_TEST_COVERAGE (threaded in as `coverage`) surfaces as the
    // globalThis.__ET_TEST_COVERAGE the coverage shims key off. Without the feature the flag has no effect.
    #[cfg(feature = "coverage")]
    let coverage_line = if coverage {
        "\nglobalThis.__ET_TEST_COVERAGE = true;"
    } else {
        ""
    };
    #[cfg(not(feature = "coverage"))]
    let coverage_line = "";
    let ws_url = &hub.server_url;
    let agent_id = hub
        .agent_id
        .as_ref()
        .map_or_else(|| "null".to_owned(), |agent_id| format!("{agent_id:?}"));
    let reconnect_ms = hub
        .reconnect_timeout
        .map_or_else(|| "null".to_owned(), |timeout| timeout.as_millis().to_string());
    let prelude = [
        format!("globalThis.__ET_HTTP_BASE = {http_base:?};"),
        format!("globalThis.__ET_WS_URL = {ws_url:?};"),
        format!("globalThis.__ET_WS_AGENT_ID = {agent_id};"),
        format!("globalThis.__ET_WS_RECONNECT_TIMEOUT_MS = {reconnect_ms};{coverage_line}"),
    ]
    .join("\n");
    let shims = SHIMS.iter().copied();
    #[cfg(feature = "coverage")]
    let shims = shims.chain(COVERAGE_SHIMS.iter().copied());
    std::iter::once(prelude.as_str())
        .chain(shims)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Build the inline ES-module wrapper that imports and runs the fetched module.
///
/// Dynamic `import()` works from ES-module context but not from `execute_script`, so we synthesise a side ES module
/// that awaits the module's `default`/`run` export. Under the `coverage` feature the `finally` also captures the
/// module's minicov `.profraw` via et-web's `__et_capture_coverage` export (browser wasm has no filesystem) and PUTs it
/// to the module's own agent bucket -- a registered agent (its id sniffed from et-connect-ack by the ws-agent-id shim),
/// so `put_file`'s agent check passes; coverage collection then scans every bucket for the .profraw. The `finally`
/// means fail-fast modules still dump what they exercised. Without the feature the capture is empty, leaving a bare
/// `finally {}`.
#[expect(
    clippy::single_call_fn,
    reason = "distinct wrapper-synthesis step; extracted to keep run_js_module small"
)]
fn build_wrapper_code(entry_url: &str) -> String {
    #[cfg(feature = "coverage")]
    let capture_block = {
        let cov_name = entry_url
            .rsplit('/')
            .next()
            .and_then(|file| file.strip_suffix(".js"))
            .unwrap_or("module");
        format!(
            r#"
    if (globalThis.__ET_TEST_COVERAGE && globalThis.__ET_AGENT_ID
        && typeof mod.__et_capture_coverage === "function") {{
        const covData = mod.__et_capture_coverage();
        if (covData && covData.length) {{
            const covBase = typeof globalThis.__ET_HTTP_BASE === "string" ? globalThis.__ET_HTTP_BASE : "";
            const covUrl = covBase + "/storage/" + globalThis.__ET_AGENT_ID + "/{cov_name}.profraw";
            await fetch(covUrl, {{ method: "PUT", body: covData }});
        }}
    }}"#
        )
    };
    #[cfg(not(feature = "coverage"))]
    let capture_block = "";
    format!(
        r#"
const mod = await import("{entry_url}");
let invoked = false;
try {{
    if (typeof mod.default === "function") {{
        await mod.default();
        invoked = true;
    }}
    if (typeof mod.run === "function") {{
        await mod.run();
        invoked = true;
    }}
    if (!invoked) {{
        throw new Error("module {entry_url} exports neither a `default` nor a `run` function");
    }}
}} finally {{{capture_block}
}}
"#
    )
}

/// Build the `CreateWebWorkerCb` that spawns child `WebWorker`s on fresh OS threads.
///
/// The closure captures the bits a worker needs (REST client to build its own module loader, the `fs`, the cross-
/// isolate `SharedArrayBuffer` store) and recurses by handing itself (cloned `Arc`) to each child so workers can spawn
/// grand-children.
#[expect(
    clippy::too_many_lines,
    reason = "one closure assembling every option a Deno WebWorker is created with"
)]
fn create_web_worker_cb(
    rest: et_rest_client::Client,
    fs: FileSystemRc,
    sab_store: CrossIsolateStore<SharedRef<BackingStore>>,
    http_base: String,
    hub: WsConfig,
    coverage: bool,
) -> Arc<CreateWebWorkerCb> {
    Arc::new(move |args| {
        let rest = rest.clone();
        let fs = Arc::clone(&fs);
        let sab_store = sab_store.clone();
        let http_base = http_base.clone();
        let hub = hub.clone();

        let module_loader: Rc<dyn deno_core::ModuleLoader> = Rc::new(ServerModuleLoader { rest: rest.clone() });

        // Recurse so this worker can spawn its own children.
        let create_web_worker_cb = create_web_worker_cb(
            rest,
            Arc::clone(&fs),
            sab_store.clone(),
            http_base.clone(),
            hub.clone(),
            coverage,
        );

        let services = WebWorkerServiceOptions::<DenoInNpmPackageChecker, NpmResolver<RealSys>, RealSys> {
            fs,
            module_loader,
            permissions: args.permissions,
            shared_array_buffer_store: Some(sab_store),
            blob_store: Arc::new(BlobStore::default()),
            broadcast_channel: InMemoryBroadcastChannel::default(),
            bundle_provider: None,
            compiled_wasm_module_store: None,
            deno_rt_native_addon_loader: None,
            feature_checker: Arc::default(),
            main_inspector_session_tx: MainInspectorSessionChannel::default(),
            node_services: None,
            npm_process_state_provider: None,
            root_cert_store_provider: None,
        };

        let options = WebWorkerOptions {
            bootstrap: BootstrapOptions {
                location: Some(args.main_module.clone()),
                mode: WorkerExecutionMode::Worker,
                user_agent: concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")).to_string(),
                close_on_idle: false,
                ..Default::default()
            },
            create_web_worker_cb,
            main_module: args.main_module.clone(),
            name: args.name,
            worker_id: args.worker_id,
            worker_type: args.worker_type,
            cache_storage_dir: None,
            close_on_idle: false,
            create_params: None,
            enable_raw_imports: false,
            enable_stack_trace_arg_in_ops: false,
            extensions: vec![],
            format_js_error_fn: None,
            maybe_coverage_dir: None,
            maybe_cpu_prof_config: None,
            maybe_main_module_blob: None,
            maybe_worker_metadata: None,
            residual_lazy_esm_sources: &[],
            residual_lazy_js_sources: &[],
            seed: None,
            startup_snapshot: None,
            stdio: Stdio::default(),
            trace_ops: None,
            unsafely_ignore_certificate_errors: None,
            wait_for_debugger_on_start: false,
            wait_for_page_wait_for_debugger: false,
        };

        // Pre-shim the worker so browser-environment fakes are in place before any module code runs.
        // `bootstrap_from_options` returns a `(WebWorker, SendableWebWorkerHandle)` tuple.
        let (mut worker, handle) = WebWorker::bootstrap_from_options(services, options);
        let shim = shim_js(&http_base, &hub, coverage);
        // No `Result` channel in this callback, so log and continue.
        if let Err(e) = worker.js_runtime.execute_script("<web-runner-worker-shim>", shim) {
            error!(
                error = ?e,
                "worker environment shim failed unexpectedly (it already succeeded on the main thread)",
            );
        }
        (worker, handle)
    })
}

/// Construct a `MainWorker` and run the entry-point module.
///
/// `MainWorker` brings the standard web-platform globals (fetch, WebSocket, timers, etc.); `shim_js` layers the
/// browser-environment fakes browser-targeted WASM expects on top. `create_web_worker_cb` hooks `new Worker(...)` to
/// spawn fresh `WebWorker`s on their own threads sharing a `BackingStore` store for `SharedArrayBuffer` cross-isolate
/// transfer. The module's `location` is the ws-server's HTTP base, carrying `location_search` as its query.
#[expect(
    clippy::future_not_send,
    clippy::single_call_fn,
    clippy::too_many_lines,
    reason = "MainWorker is !Send; called from single-threaded tokio; assembles every MainWorker option in one place"
)]
pub async fn run_js_module(
    entry_url: &str,
    http_base: &str,
    hub: &WsConfig,
    location_search: &str,
    rest: et_rest_client::Client,
    coverage: bool,
) -> Result<(), CoreError> {
    let module_loader: Rc<dyn deno_core::ModuleLoader> = Rc::new(ServerModuleLoader { rest: rest.clone() });

    let sys = RealSys;
    let permission_desc_parser = Arc::new(RuntimePermissionDescriptorParser::new(sys));
    let permissions = PermissionsContainer::allow_all(permission_desc_parser);

    let fs: FileSystemRc = Arc::new(RealFs);
    let sab_store: CrossIsolateStore<SharedRef<BackingStore>> = CrossIsolateStore::default();

    let service_options = WorkerServiceOptions::<DenoInNpmPackageChecker, NpmResolver<RealSys>, RealSys> {
        fs: Arc::clone(&fs),
        module_loader,
        permissions,
        shared_array_buffer_store: Some(sab_store.clone()),
        blob_store: Arc::new(BlobStore::default()),
        broadcast_channel: InMemoryBroadcastChannel::default(),
        bundle_provider: None,
        compiled_wasm_module_store: None,
        deno_rt_native_addon_loader: None,
        feature_checker: Arc::default(),
        fetch_dns_resolver: Resolver::default(),
        node_services: None,
        npm_process_state_provider: None,
        root_cert_store_provider: None,
        v8_code_cache: None,
    };

    let mut location = ModuleSpecifier::parse(http_base).map_js_err()?;
    location.set_query((!location_search.is_empty()).then_some(location_search));
    let bootstrap = BootstrapOptions {
        close_on_idle: true,
        location: Some(location),
        mode: WorkerExecutionMode::Run,
        user_agent: concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")).to_string(),
        ..Default::default()
    };

    let create_web_worker_cb = create_web_worker_cb(rest, fs, sab_store, http_base.to_string(), hub.clone(), coverage);
    let main_specifier = ModuleSpecifier::parse(entry_url).map_js_err()?;
    let mut worker = MainWorker::bootstrap_from_options::<DenoInNpmPackageChecker, NpmResolver<RealSys>, RealSys>(
        &main_specifier,
        service_options,
        WorkerOptions {
            bootstrap,
            create_web_worker_cb,
            extensions: vec![],
            startup_snapshot: None,
            ..Default::default()
        },
    );

    // Apply our browser-environment shims on top of Deno's globals. The `Global<v8::Value>` returned by
    // `execute_script` is just the last-expression result; we don't need it.
    drop(
        worker
            .js_runtime
            .execute_script("<web-runner-shim>", shim_js(http_base, hub, coverage))?,
    );

    // Coverage capture (compiled in only under the `coverage` feature), run in the wrapper's `finally`.
    let wrapper_code = build_wrapper_code(entry_url);
    let wrapper_specifier = ModuleSpecifier::parse("internal:///runner-wrapper.js")?;
    let wrapper_id = worker
        .js_runtime
        .load_side_es_module_from_code(&wrapper_specifier, wrapper_code)
        .await?;
    let eval_future = std::pin::pin!(worker.js_runtime.mod_evaluate(wrapper_id));
    worker
        .js_runtime
        .with_event_loop_promise(eval_future, deno_core::PollEventLoopOptions::default())
        .await?;

    drop(worker);
    Ok(())
}
