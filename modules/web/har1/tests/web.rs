//! Sensor lifecycle and complete HAR rounds with deterministic readings and model outputs.
#![cfg(test)]
#![cfg(target_arch = "wasm32")]
#![cfg_attr(wasm_bindgen_unstable_test_coverage, feature(coverage_attribute))]
#![expect(
    clippy::default_numeric_fallback,
    clippy::float_cmp,
    clippy::future_not_send,
    clippy::single_call_fn,
    reason = "browser futures are local; sensor fixtures use exact floats and numeric literals; helpers are single-use",
)]

use et_ws_har1::{DeviceSensors, MotionReading, init, run};
use pretty_assertions::assert_eq;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(module = "/tests/fixtures.js")]
extern "C" {
    #[wasm_bindgen(js_name = installHar)]
    fn install_har(mode: &str);
    #[wasm_bindgen(js_name = emitHar)]
    fn emit_har(empty: bool);
    #[wasm_bindgen(js_name = harEvidence)]
    fn har_evidence() -> String;
    #[wasm_bindgen(js_name = restoreHar)]
    fn restore_har();
}

struct Environment;

impl Environment {
    fn install(mode: &str) -> Self {
        install_har(mode);
        Self
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        restore_har();
    }
}

fn evidence() -> serde_json::Value {
    serde_json::from_str(&har_evidence()).unwrap()
}

#[wasm_bindgen_test]
fn init_can_be_called_more_than_once() {
    init();
    init();
}

#[wasm_bindgen_test]
async fn sensors_publish_readings_and_detach_listeners_on_stop() {
    let _environment = Environment::install("sensors");
    let mut sensors = DeviceSensors::new();
    assert!(!sensors.is_active());
    assert!(sensors.orientation_snapshot().is_err());
    assert!(sensors.motion_snapshot().is_err());
    sensors.stop().unwrap();
    sensors.start().await.unwrap();
    sensors.start().await.unwrap();
    assert!(sensors.is_active());
    emit_har(false);

    let orientation = sensors.orientation_snapshot().unwrap();
    assert_eq!(
        [orientation.alpha(), orientation.beta(), orientation.gamma()],
        [10.0, -20.0, 30.0],
    );
    assert!(orientation.absolute());
    assert_motion_values(&sensors.motion_snapshot().unwrap());

    sensors.stop().unwrap();
    sensors.stop().unwrap();
    emit_har(true);
    assert_eq!(sensors.orientation_snapshot().unwrap().alpha(), 10.0);
    sensors.start().await.unwrap();
    assert!(!sensors.has_motion());
    assert!(!sensors.has_orientation());
    sensors.stop().unwrap();
}

fn assert_motion_values(motion: &MotionReading) {
    assert_eq!(
        [
            motion.acceleration_x(),
            motion.acceleration_y(),
            motion.acceleration_z(),
        ],
        [1.0, 2.0, 3.0],
    );
    assert_eq!(motion.acceleration_including_gravity_x(), 4.0);
    assert_eq!(motion.acceleration_including_gravity_y(), 5.0);
    assert_eq!(motion.acceleration_including_gravity_z(), 9.80665);
    assert_eq!(
        [
            motion.rotation_rate_alpha(),
            motion.rotation_rate_beta(),
            motion.rotation_rate_gamma(),
        ],
        [90.0, 180.0, -90.0],
    );
    assert_eq!(motion.interval_ms(), 20.0);
}

#[wasm_bindgen_test]
async fn absent_sensor_fields_have_documented_defaults() {
    let _environment = Environment::install("sensors");
    let mut sensors = DeviceSensors::new();
    sensors.start().await.unwrap();
    emit_har(true);
    let orientation = sensors.orientation_snapshot().unwrap();
    assert_eq!([orientation.alpha(), orientation.beta(), orientation.gamma()], [0.0; 3]);
    assert!(!orientation.absolute());
    let motion = sensors.motion_snapshot().unwrap();
    assert_eq!(
        [
            motion.acceleration_x(),
            motion.acceleration_y(),
            motion.acceleration_z(),
            motion.acceleration_including_gravity_x(),
            motion.acceleration_including_gravity_y(),
            motion.acceleration_including_gravity_z(),
            motion.rotation_rate_alpha(),
            motion.rotation_rate_beta(),
            motion.rotation_rate_gamma(),
            motion.interval_ms(),
        ],
        [0.0; 10],
    );
    sensors.stop().unwrap();
}

#[wasm_bindgen_test]
async fn unavailable_or_denied_sensors_do_not_become_active() {
    for (mode, expected) in [
        ("unsupported", "not supported"),
        ("denied", "permission denied"),
        ("permission-error", "permission prompt failed"),
    ] {
        let _environment = Environment::install(mode);
        let mut sensors = DeviceSensors::new();
        let error = sensors.start().await.unwrap_err();
        assert!(et_web::describe_js_error(&error).contains(expected));
        assert!(!sensors.is_active());
        assert!(!sensors.has_motion());
        sensors.stop().unwrap();
    }
}

#[wasm_bindgen_test]
async fn motion_only_devices_can_start_and_release_their_listeners() {
    let _environment = Environment::install("motion-only");
    let mut sensors = DeviceSensors::new();
    sensors.start().await.unwrap();
    assert!(sensors.is_active());
    assert_eq!(evidence()["listeners"], 2_u32);
    sensors.stop().unwrap();
    assert_eq!(evidence()["listeners"], 0_u32);
}

#[wasm_bindgen_test]
async fn workflow_does_not_require_a_log_panel() {
    let _environment = Environment::install("no-log");
    run().await.unwrap();
    assert_eq!(evidence()["status"], "har1: workflow complete");
    assert_eq!(evidence()["listeners"], 0_u32);
}

#[wasm_bindgen_test]
async fn workflow_builds_tensors_and_reports_three_class_changes() {
    let _environment = Environment::install("workflow");
    run().await.unwrap();
    let result = evidence();
    assert_eq!(result["predictions"], 4);
    assert_eq!(result["status"], "har1: workflow complete");
    assert!(
        result["log"]
            .as_str()
            .unwrap()
            .contains("class change 3 of 3: class_1 -> class_2")
    );
    assert!(result["readings"].as_str().unwrap().contains("alpha: 10.000"));
    for feed in result["feeds"].as_array().unwrap() {
        assert_eq!(feed["raw"]["dims"], serde_json::json!([1, 150, 8]));
        assert_eq!(feed["features"]["dims"], serde_json::json!([1, 36]));
        assert_eq!(feed["raw"]["length"], 1200);
        assert_eq!(feed["features"]["length"], 36);
        assert!(feed["raw"]["finite"].as_bool().unwrap());
        assert!(feed["features"]["finite"].as_bool().unwrap());
    }
}

#[wasm_bindgen_test]
async fn runtime_and_inference_failures_are_returned_and_displayed() {
    for (mode, expected) in [
        ("missing-runtime", "onnxruntime-web did not load"),
        ("missing-environment", "environment is unavailable"),
        ("model-error", "model unavailable"),
        ("inference-error", "inference failed"),
        ("empty-output", "no prediction scores"),
        ("no-motion", "initial motion sample"),
        ("send-error", "HAR event send failed"),
    ] {
        let _environment = Environment::install(mode);
        let error = run().await.unwrap_err();
        assert!(et_web::describe_js_error(&error).contains(expected));
        assert!(evidence()["status"].as_str().unwrap().contains(expected));
        assert_eq!(evidence()["listeners"], 0_u32);
        for _ in 0_u32..100 {
            if evidence()["closed"].as_bool().unwrap() {
                break;
            }
            et_web::sleep_ms(10).await.unwrap();
        }
        assert!(evidence()["closed"].as_bool().unwrap());
    }
}
