//! Camera lifecycle, model failures and inference/rendering with deterministic browser fixtures.
#![cfg(test)]
#![cfg(target_arch = "wasm32")]
#![cfg_attr(wasm_bindgen_unstable_test_coverage, feature(coverage_attribute))]
#![expect(
    clippy::future_not_send,
    clippy::single_call_fn,
    reason = "#[wasm_bindgen_test] calls each test once from its generated wrapper; browser futures are !Send",
)]

use et_ws_face_detection::{VideoCapture, init, is_running, run, start, stop};
use pretty_assertions::assert_eq;
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(module = "/tests/fixtures.js")]
extern "C" {
    #[wasm_bindgen(js_name = installFace)]
    fn install_face(mode: &str);
    #[wasm_bindgen(js_name = tickFace)]
    fn tick_face(render: bool);
    #[wasm_bindgen(js_name = faceEvidence)]
    fn face_evidence() -> String;
    #[wasm_bindgen(js_name = restoreFace)]
    fn restore_face();
    #[wasm_bindgen(js_name = expireFace)]
    fn expire_face();
    #[wasm_bindgen(js_name = expireFaceAt)]
    fn expire_face_at(index: u32);
    #[wasm_bindgen(js_name = changeFaceMode)]
    fn change_face_mode(mode: &str);
}

struct Browser;

impl Browser {
    fn prepare(mode: &str) -> Self {
        stop().unwrap();
        init();
        install_face(mode);
        Self
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        stop().unwrap();
        restore_face();
    }
}

fn snapshot() -> serde_json::Value {
    serde_json::from_str(&face_evidence()).unwrap()
}

async fn infer_and_render() {
    tick_face(false);
    tick_face(false);
    et_web::sleep_ms(10).await.unwrap();
    if is_running() {
        tick_face(true);
    }
}

async fn startup_failure(mode: &str, expected: &str) -> serde_json::Value {
    let _browser = Browser::prepare(mode);
    let error = run().await.unwrap_err();
    assert!(et_web::describe_js_error(&error).contains(expected));
    assert!(!is_running());
    let data = snapshot();
    assert_eq!(data["intervals"], 0_u32);
    data
}

#[wasm_bindgen_test]
fn init_can_be_called_more_than_once() {
    init();
    init();
}

#[wasm_bindgen_test]
fn stop_is_idempotent_when_runtime_has_not_started() {
    assert!(!is_running());
    stop().unwrap();
    assert!(!is_running());
}

#[wasm_bindgen_test]
async fn capture_requests_video_only_and_releases_its_tracks() {
    let _browser = Browser::prepare("capture");
    let capture = VideoCapture::request().await.unwrap();
    assert_eq!(capture.track_count(), 1);
    assert!(capture.raw_stream().is_object());
    assert_eq!(
        snapshot()["options"],
        serde_json::json!({"audio": false, "video": true}),
    );
    assert_eq!(snapshot()["track"], "live");
    capture.stop();
    assert_eq!(snapshot()["track"], "ended");
}

#[wasm_bindgen_test]
async fn inference_reports_faces_and_stop_releases_camera_and_timers() {
    let _browser = Browser::prepare("detected");
    start().await.unwrap();
    assert!(is_running());
    run().await.unwrap();
    infer_and_render().await;
    let data = snapshot();
    assert_eq!(data["calls"], 1_u32);
    assert!(!data["canvasHidden"].as_bool().unwrap());
    let events: Vec<_> = data["frames"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|frame| frame["event"]["type"] == "et.face_detection.inference")
        .collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["event"]["data"]["detected_class"], "face");
    assert!(data["status"].as_str().unwrap().contains("detections: 1"));
    stop().unwrap();
    assert!(!is_running());
    let stopped = snapshot();
    assert_eq!(stopped["track"], "ended");
    assert_eq!(stopped["intervals"], 0_u32);
    assert!(stopped["videoHidden"].as_bool().unwrap());
    assert!(stopped["canvasHidden"].as_bool().unwrap());
}

#[wasm_bindgen_test]
async fn overlapping_detections_keep_the_strongest_face_and_a_separate_face() {
    let _browser = Browser::prepare("overlapping");
    run().await.unwrap();
    infer_and_render().await;
    let data = snapshot();
    let event = data["frames"]
        .as_array()
        .unwrap()
        .iter()
        .find(|frame| frame["event"]["type"] == "et.face_detection.inference")
        .unwrap();
    let detections = event["event"]["data"]["detections"].as_array().unwrap();
    assert_eq!(detections.len(), 2);
    assert!(detections[0]["score"].as_f64().unwrap() > detections[1]["score"].as_f64().unwrap());
    assert!(detections[0]["box"][2].as_f64().unwrap() < detections[1]["box"][0].as_f64().unwrap());
    assert!(data["status"].as_str().unwrap().contains("detections: 2"));
}

#[wasm_bindgen_test]
async fn runtime_configuration_and_timer_errors_release_startup_resources() {
    for (mode, expected) in [
        ("reject-executionProviders", "runtime rejected executionProviders"),
        ("reject-numThreads", "runtime rejected numThreads"),
        ("reject-mjs", "runtime rejected mjs"),
        ("reject-wasm", "runtime rejected wasm"),
        ("timer-error-750", "timer rejected 750"),
        ("timer-error-60", "timer rejected 60"),
        ("timer-error-30000", "timer rejected 30000"),
    ] {
        let data = startup_failure(mode, expected).await;
        assert_eq!(data["track"], "ended");
        assert!(data["videoHidden"].as_bool().unwrap());
    }
}

#[wasm_bindgen_test]
async fn empty_detections_are_reported_and_twenty_inferences_stop_the_workflow() {
    let _browser = Browser::prepare("empty");
    run().await.unwrap();
    for _ in 0_u32..20 {
        infer_and_render().await;
        if !is_running() {
            break;
        }
    }
    assert!(!is_running());
    let data = snapshot();
    assert_eq!(data["calls"], 20_u32);
    assert_eq!(data["track"], "ended");
}

#[wasm_bindgen_test]
async fn startup_failures_leave_no_running_workflow() {
    for (mode, expected) in [
        ("denied", "camera denied"),
        ("load-error", "model failed to load"),
        ("few-outputs", "expected outputs"),
        ("missing-runtime", "onnxruntime-web did not load"),
        ("missing-video", "Missing #video-preview"),
        ("missing-environment", "environment is unavailable"),
    ] {
        let data = startup_failure(mode, expected).await;
        if mode != "denied" {
            assert_eq!(data["track"], "ended");
            if mode != "missing-video" {
                assert!(data["videoHidden"].as_bool().unwrap());
            }
        }
    }
}

#[wasm_bindgen_test]
async fn model_execution_and_shape_errors_do_not_publish_successful_inference() {
    for (mode, expected) in [
        ("inference-error", "model execution failed"),
        ("bad-shape", "unexpected shapes"),
    ] {
        let _browser = Browser::prepare(mode);
        run().await.unwrap();
        infer_and_render().await;
        let data = snapshot();
        assert!(data["status"].as_str().unwrap().contains(expected));
        assert!(
            !data["frames"]
                .as_array()
                .unwrap()
                .iter()
                .any(|frame| frame["event"]["type"] == "et.face_detection.inference")
        );
    }
}

#[wasm_bindgen_test]
async fn missing_video_metadata_releases_capture_and_hides_the_preview() {
    let _browser = Browser::prepare("no-metadata");
    let error = run().await.unwrap_err();
    assert!(et_web::describe_js_error(&error).contains("metadata did not load"));
    assert!(!is_running());
    assert_eq!(snapshot()["track"], "ended");
    assert!(snapshot()["videoHidden"].as_bool().unwrap());
}

#[wasm_bindgen_test]
async fn delayed_metadata_portrait_frames_and_autoplay_rejection_are_supported() {
    for mode in ["delayed-metadata", "portrait", "play-error", "legacy-play", "no-log"] {
        let _browser = Browser::prepare(mode);
        run().await.unwrap();
        if mode == "delayed-metadata" {
            assert!(snapshot()["metadataWaits"].as_u64().unwrap() > 0);
        }
        infer_and_render().await;
        assert_eq!(snapshot()["calls"], 1_u32);
        assert!(snapshot()["status"].as_str().unwrap().contains("detections: 1"));
    }
}

#[wasm_bindgen_test]
async fn automatic_deadline_stops_capture_and_is_safe_after_a_manual_stop() {
    for manual_stop in [false, true] {
        let _browser = Browser::prepare("detected");
        run().await.unwrap();
        if manual_stop {
            stop().unwrap();
        }
        expire_face();
        assert!(!is_running());
        assert_eq!(snapshot()["track"], "ended");
        assert_eq!(snapshot()["intervals"], 0_u32);
    }
}

#[wasm_bindgen_test]
async fn invalid_priors_and_send_errors_remain_visible_as_inference_failures() {
    for (mode, expected) in [
        ("wrong-priors", "priors did not match"),
        ("send-error", "face event send failed"),
    ] {
        let _browser = Browser::prepare(mode);
        run().await.unwrap();
        infer_and_render().await;
        assert!(snapshot()["status"].as_str().unwrap().contains(expected));
    }
}

#[wasm_bindgen_test]
async fn losing_video_dimensions_rejects_inference_without_drawing_a_frame() {
    let _browser = Browser::prepare("detected");
    run().await.unwrap();
    change_face_mode("not-ready");
    infer_and_render().await;
    assert_eq!(snapshot()["calls"], 0_u32);
    assert!(snapshot()["status"].as_str().unwrap().contains("not ready yet"));
}

#[wasm_bindgen_test]
async fn stopped_session_deadline_cannot_stop_a_restarted_session() {
    let _browser = Browser::prepare("detected");
    run().await.unwrap();
    stop().unwrap();
    run().await.unwrap();

    expire_face_at(0);
    assert!(is_running());
    assert_eq!(snapshot()["track"], "live");

    expire_face_at(1);
    assert!(!is_running());
    assert_eq!(snapshot()["track"], "ended");
}
