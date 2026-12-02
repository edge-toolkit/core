//! Covers each runner's `runner_config!` config: what serde-env reads into it, and its `Telemetered` view.
#![cfg(test)]

use std::path::PathBuf;
use std::time::Duration;

use et_otlp::Telemetered as _;
use et_ws_runner_common::{pyo3_config, wasi_config, web_config};
use pretty_assertions::assert_eq;

#[test]
fn wasi_config_reads_the_shared_groups_and_reports_no_otlp_when_unset() {
    let config: wasi_config::Config = serde_env::from_iter([("RUNNER_MODULE", "et-ws-wasi-data1")]).unwrap();

    assert_eq!(config.runner.module, "et-ws-wasi-data1");
    assert!(config.otlp().is_none());
    assert!(config.serial_ports.is_empty());
}

#[test]
fn wasi_config_lends_each_serial_port_under_its_variables_suffix() {
    let config: wasi_config::Config = serde_env::from_iter([
        ("RUNNER_MODULE", "et-ws-wasi-lidar1"),
        ("SERIAL_PORTS_LIDAR", "/dev/ttyUSB0"),
        ("SERIAL_PORTS_MOTOR_BOARD", "tcp://robot.local:4001"),
    ])
    .unwrap();

    assert_eq!(config.serial_ports["lidar"], "/dev/ttyUSB0");
    assert_eq!(config.serial_ports["motor_board"], "tcp://robot.local:4001");
}

#[test]
fn web_config_reads_v8_flags_and_reports_its_otlp_group() {
    let config: web_config::Config = serde_env::from_iter([
        ("RUNNER_MODULE", "et-ws-data1"),
        ("V8_FLAGS", "--no-liftoff"),
        ("OTLP_COLLECTOR_URL", "http://host:4318"),
    ])
    .unwrap();

    assert_eq!(config.v8_flags.as_deref(), Some("--no-liftoff"));
    assert_eq!(config.otlp().unwrap().collector_url, "http://host:4318");
}

#[test]
fn pyo3_config_splits_its_python_path_dropping_empty_segments() {
    let config: pyo3_config::Config =
        serde_env::from_iter([("RUNNER_MODULE", "echo"), ("PYO3_PYTHONPATH", "/a::/b")]).unwrap();

    assert_eq!(config.pyo3.python_path(), [PathBuf::from("/a"), PathBuf::from("/b")]);
    assert!(config.otlp().is_none());
}

#[test]
fn every_runner_reads_the_agent_id_to_request() {
    let env = [("RUNNER_MODULE", "echo"), ("WS_AGENT_ID", "agent-7")];
    let pyo3: pyo3_config::Config = serde_env::from_iter(env).unwrap();
    let wasi: wasi_config::Config = serde_env::from_iter(env).unwrap();
    let web: web_config::Config = serde_env::from_iter(env).unwrap();

    assert_eq!(pyo3.ws.agent_id.as_deref(), Some("agent-7"));
    assert_eq!(wasi.ws.agent_id.as_deref(), Some("agent-7"));
    assert_eq!(web.ws.agent_id.as_deref(), Some("agent-7"));
}

#[test]
fn a_runner_rejoins_without_a_bound_unless_told_how_long() {
    let unbounded: web_config::Config = serde_env::from_iter([("RUNNER_MODULE", "echo")]).unwrap();
    let bounded: web_config::Config =
        serde_env::from_iter([("RUNNER_MODULE", "echo"), ("WS_RECONNECT_TIMEOUT", "30s")]).unwrap();

    assert_eq!(unbounded.ws.agent_id, None);
    assert_eq!(unbounded.ws.reconnect_timeout, None);
    assert!(unbounded.ws.rejoins());
    assert_eq!(bounded.ws.reconnect_timeout, Some(Duration::from_secs(30)));
    assert!(bounded.ws.rejoins());
}

#[test]
fn a_zero_reconnect_timeout_turns_rejoining_off() {
    let config: wasi_config::Config =
        serde_env::from_iter([("RUNNER_MODULE", "echo"), ("WS_RECONNECT_TIMEOUT", "0s")]).unwrap();

    assert!(!config.ws.rejoins());
}
