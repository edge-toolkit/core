//! The `wasi:webgpu` context a store hands `wasi-webgpu-wasmtime`: its wgpu instance appears on the first borrow.
#![cfg(test)]

use std::sync::Arc;

use et_ws_runner_common::config::WsConfig;
use et_ws_wasi_runner::HostState;
use wasi_webgpu_wasmtime::WasiWebGpuCtxView as _;

/// A store that reaches no hub, which a context borrow never contacts.
fn host() -> HostState {
    HostState::new("http://127.0.0.1:9", WsConfig::for_server("ws://127.0.0.1:9/ws"), false)
}

#[test]
fn a_new_store_has_no_wgpu_instance() {
    let state = host();

    assert!(state.wgpu_instance.get().is_none());
}

#[test]
fn the_first_borrow_creates_the_instance_and_later_ones_reuse_it() {
    let mut state = host();

    let first = Arc::clone(state.webgpu_ctx().instance);
    let second = Arc::clone(state.webgpu_ctx().instance);

    assert!(Arc::ptr_eq(&first, &second));
    assert!(state.wgpu_instance.get().is_some_and(|held| Arc::ptr_eq(held, &first)));
}
