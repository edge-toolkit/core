//! Fetch a module's WASI component from the hub, compile it, and run it with WASI Preview 2 and the `et:ws-wasi` world
//! hosted.

use std::collections::BTreeMap;
use std::time::Duration;

use et_ws_runner_common::config::WsConfig;
use et_ws_runner_common::{derive_http_base, fetch_main_field};
use tokio::task::JoinHandle;
use tracing::{Instrument as _, info, info_span, instrument};
use wasmparser::Parser;
use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Config, Engine, Store};

use crate::{GuestStdio, HostState, RunnerError, bindings};

/// How long a component runs before it hands control back to the executor.
const EPOCH_TICK: Duration = Duration::from_millis(10);

/// Download, link, and run the WASI component for `module_name`.
///
/// Returns when the guest's exported `entry.run` finishes (either by returning `ok` or trapping). Guest `err` returns
/// are surfaced as `RunnerError::Guest`.
///
/// The whole call is wrapped in a `run_module` span -- every outgoing request inherits its trace context, and ws-
/// server's request span ends up as a child of it.
///
/// `serial_ports` are the ports `et:ws-wasi/serial` lends a component, by name, and are lent only in a `lidar` build.
pub async fn run_module(
    module_name: &str,
    hub: &WsConfig,
    coverage: bool,
    serial_ports: BTreeMap<String, String>,
) -> Result<(), RunnerError> {
    run_module_with_stdio(module_name, hub, coverage, serial_ports, GuestStdio::Inherit).await
}

/// [`run_module`], with the guest's standard output and error going to `stdio`.
///
/// Only a component has standard output and error: a core module imports none, so `stdio` stays empty for one, and what
/// it says reaches the host through the `et` imports' log instead.
#[cfg_attr(
    not(feature = "lidar"),
    expect(
        unused_variables,
        reason = "lidar gates the serial ports, linked only under the feature",
    ),
)]
#[instrument(name = "run_module", skip_all, fields(module = module_name))]
pub async fn run_module_with_stdio(
    module_name: &str,
    hub: &WsConfig,
    coverage: bool,
    serial_ports: BTreeMap<String, String>,
    stdio: GuestStdio,
) -> Result<(), RunnerError> {
    let http_base = derive_http_base(&hub.server_url)?;

    let rest = et_rest_client::Client::new(&http_base);
    let main = fetch_main_field(&rest, module_name).await?;
    info!(module = module_name, %main, "fetching WASI component");
    let wasm_bytes = et_ws_runner_common::fetch_module_file(&rest, module_name, &main)
        .instrument(info_span!("fetch_component", module = module_name, file = %main))
        .await?;

    // A core module cannot import the `et:ws-wasi` world, so it runs on SpaceWasm with the `et` imports instead.
    if Parser::is_core_wasm(&wasm_bytes) {
        #[cfg(feature = "core-modules")]
        {
            info!(module = module_name, "running the core module on SpaceWasm");
            let host_state = HostState::with_stdio(&http_base, hub.clone(), coverage, stdio);
            return super::core_module::run_core_module(wasm_bytes, host_state).await;
        }
        #[cfg(not(feature = "core-modules"))]
        return Err(RunnerError::CoreModulesDisabled);
    }

    let mut config = Config::new();
    #[expect(
        unused_results,
        reason = "wasmtime::Config::wasm_component_model returns &mut Self for builder chaining; mutation is the intent",
    )]
    {
        config.wasm_component_model(true);
        // wasi:webgpu@0.3.0-rc.2 declares `request-adapter`, `request-device` and `map-async` as `async func`, which is
        // component-model-async (WASI Preview 3) ABI. Without this the guest's webgpu imports fail to instantiate.
        config.wasm_component_model_async(true);
        // Checked by the guest's code as it runs, so a guest that computes without calling the host still hands control
        // back at each tick of `EpochTicker`.
        config.epoch_interruption(true);
        // Every device iOS runs on is 64-bit.
        #[cfg(target_os = "ios")]
        config.target("pulley64")?;
    }
    let engine = Engine::new(&config)?;

    let component = Component::from_binary(&engine, &wasm_bytes)?;

    let mut linker: Linker<HostState> = Linker::new(&engine);
    wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
    bindings::Runner::add_to_linker::<HostState, HasSelf<HostState>>(&mut linker, |state| state)?;
    #[cfg(feature = "nn")]
    wasmtime_wasi_nn::wit::add_to_linker(&mut linker, super::wasi_nn::view)?;
    #[cfg(feature = "webgpu")]
    wasi_webgpu_wasmtime::add_to_linker(&mut linker)?;
    #[cfg(feature = "lidar")]
    bindings::serial_host::SerialHost::add_to_linker::<HostState, HasSelf<HostState>>(&mut linker, |state| state)?;

    #[cfg_attr(
        not(feature = "lidar"),
        expect(unused_mut, reason = "only the lidar feature lends it ports"),
    )]
    let mut host_state = HostState::with_stdio(&http_base, hub.clone(), coverage, stdio);
    #[cfg(feature = "lidar")]
    {
        host_state.serial_ports = serial_ports;
    }
    let mut store = Store::new(&engine, host_state);
    // At every tick the guest yields to the executor, so a timeout, or a caller that stops the run by dropping this
    // future, takes effect even on a guest that never calls the host.
    store.epoch_deadline_async_yield_and_update(1);
    let _ticker = EpochTicker::start(&engine);

    let module = bindings::Runner::instantiate_async(&mut store, &component, &linker).await?;

    // `entry.run` is an async export, so it is driven through the concurrent API rather than called directly against
    // the store: the guest may await a host import (wasi-webgpu's `request-adapter`, `request-device`, `map-async`)
    // mid-call, and only an `Accessor` can hand the store back to the host while the guest task is suspended.
    store
        .run_concurrent(async |accessor| module.et_ws_wasi_entry().call_run(accessor).await)
        .await???;
    Ok(())
}

/// Advances an engine's epoch every [`EPOCH_TICK`] for as long as it is held.
struct EpochTicker(JoinHandle<()>);

impl EpochTicker {
    /// Start ticking `engine`'s epoch on the current runtime.
    #[expect(clippy::single_call_fn, reason = "kept beside the Drop that ends what it starts")]
    fn start(engine: &Engine) -> Self {
        let engine = engine.clone();
        Self(tokio::spawn(async move {
            let mut ticks = tokio::time::interval(EPOCH_TICK);
            loop {
                let _now = ticks.tick().await;
                engine.increment_epoch();
            }
        }))
    }
}

impl Drop for EpochTicker {
    fn drop(&mut self) {
        self.0.abort();
    }
}
