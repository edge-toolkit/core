//! Deterministic Web Speech callbacks, cancellation and the three-result application workflow.
#![cfg(test)]
#![cfg(target_arch = "wasm32")]
#![cfg_attr(wasm_bindgen_unstable_test_coverage, feature(coverage_attribute))]
#![expect(
    clippy::future_not_send,
    clippy::single_call_fn,
    reason = "browser tests exercise local JS futures and fixture callbacks through the wasm-bindgen harness",
)]

use std::rc::Rc;

use et_ws_speech_recognition::{SpeechRecognitionResult, SpeechRecognitionSession, init, is_running, run, stop};
use pretty_assertions::assert_eq;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(module = "/tests/recognizer.js")]
extern "C" {
    #[wasm_bindgen(js_name = prepareSpeech)]
    fn prepare_speech(scenario: &str);
    #[wasm_bindgen(js_name = speechState)]
    fn speech_state() -> String;
    #[wasm_bindgen(js_name = resetSpeech)]
    fn reset_speech();
}

struct SpeechBrowser;

impl SpeechBrowser {
    fn new(scenario: &str) -> Self {
        prepare_speech(scenario);
        Self
    }
}

impl Drop for SpeechBrowser {
    fn drop(&mut self) {
        stop().unwrap();
        reset_speech();
    }
}

fn state() -> serde_json::Value {
    serde_json::from_str(&speech_state()).unwrap()
}

#[wasm_bindgen_test]
async fn final_and_interim_results_join_transcripts_and_average_confidence() {
    for scenario in ["final", "interim", "prefixed"] {
        let _browser = SpeechBrowser::new(scenario);
        let result = SpeechRecognitionResult::recognize_once().await.unwrap();
        assert_eq!(result.transcript(), "port vessel");
        assert!((0.799_999_f64..=0.800_001_f64).contains(&result.confidence()));
        assert_eq!(
            state()["settings"][0],
            serde_json::json!({
                "lang": "en-US", "interimResults": true, "maxAlternatives": 1_u32,
            }),
        );
    }
}

#[wasm_bindgen_test]
async fn absent_confidence_is_zero_and_sessions_can_restart() {
    let _browser = SpeechBrowser::new("no-confidence");
    let session = SpeechRecognitionSession::new().unwrap();
    for _ in 0_u32..2 {
        let result = session.start().await.unwrap();
        assert_eq!(result.transcript(), "port vessel");
        assert!(result.confidence().abs() < f64::EPSILON);
    }
    session.stop().unwrap();
    assert_eq!(state()["started"][0], 2_u32);
    assert_eq!(state()["stopped"][0], 1_u32);
}

#[wasm_bindgen_test]
async fn unreadable_results_and_non_text_alternatives_do_not_replace_valid_speech() {
    let _browser = SpeechBrowser::new("malformed");
    let result = SpeechRecognitionResult::recognize_once().await.unwrap();
    assert_eq!(result.transcript(), "safe vessel");
    assert!((0.499_999_f64..=0.500_001_f64).contains(&result.confidence()));
}

#[wasm_bindgen_test]
async fn a_transient_recognition_error_retries_before_publishing_three_results() {
    let _browser = SpeechBrowser::new("retry-once");
    run().await.unwrap();
    let evidence = state();
    assert_eq!(evidence["started"][0], 4_u32);
    assert_eq!(evidence["retries"], 1_u32);
    assert!(
        evidence["log"]
            .as_str()
            .unwrap()
            .contains("recognition error: not-allowed")
    );
    assert!(!is_running());
}

#[wasm_bindgen_test]
async fn an_expired_workflow_stops_without_starting_a_recognition_request() {
    let _browser = SpeechBrowser::new("elapsed");
    run().await.unwrap();
    assert_eq!(state()["started"][0], 0_u32);
    assert_eq!(state()["stopped"][0], 1_u32);
    assert!(!is_running());
}

#[wasm_bindgen_test]
async fn a_result_send_failure_is_returned_and_the_session_can_be_stopped() {
    let _browser = SpeechBrowser::new("send-error");
    let error = run().await.unwrap_err();
    assert!(et_web::describe_js_error(&error).contains("speech event send failed"));
    stop().unwrap();
    assert!(!is_running());
    assert_eq!(state()["stopped"][0], 1_u32);
}

#[wasm_bindgen_test]
async fn workflow_also_completes_without_a_log_panel() {
    let _browser = SpeechBrowser::new("no-log");
    run().await.unwrap();
    assert_eq!(state()["started"][0], 3_u32);
    assert!(!is_running());
}

#[wasm_bindgen_test]
async fn recognition_errors_and_empty_results_reject_the_pending_request() {
    for (scenario, expected) in [
        ("error", "not-allowed"),
        ("generic-error", "speech recognition failed"),
        ("empty", "ended without a transcript"),
        ("missing-start", "SpeechRecognition.start"),
    ] {
        let _browser = SpeechBrowser::new(scenario);
        let session = SpeechRecognitionSession::new().unwrap();
        let outcome = session.start().await;
        assert!(outcome.is_err());
        assert!(et_web::describe_js_error(&outcome.err().unwrap()).contains(expected));
    }
}

#[wasm_bindgen_test]
async fn stop_rejects_a_session_that_has_not_received_a_transcript() {
    let _browser = SpeechBrowser::new("pending");
    let session = Rc::new(SpeechRecognitionSession::new().unwrap());
    let recognizer = Rc::clone(&session);
    let pending = future_to_promise(async move {
        recognizer
            .start()
            .await
            .map(|result| JsValue::from_str(&result.transcript()))
    });
    et_web::sleep_ms(10).await.unwrap();
    session.stop().unwrap();
    let error = JsFuture::from(pending).await.unwrap_err();
    assert!(error.as_string().unwrap().contains("stopped before any transcript"));
}

#[wasm_bindgen_test]
fn unavailable_recognition_and_missing_stop_have_specific_errors() {
    {
        let _browser = SpeechBrowser::new("unsupported");
        let outcome = SpeechRecognitionSession::new();
        assert!(outcome.is_err());
        assert!(outcome.err().unwrap().as_string().unwrap().contains("not available"));
    }
    let _browser = SpeechBrowser::new("missing-stop");
    let error = SpeechRecognitionSession::new().unwrap().stop().unwrap_err();
    assert!(et_web::describe_js_error(&error).contains("SpeechRecognition.stop"));
}

#[wasm_bindgen_test]
async fn workflow_publishes_three_results_and_stops_its_session() {
    let _browser = SpeechBrowser::new("final");
    init();
    init();
    assert!(!is_running());
    stop().unwrap();
    run().await.unwrap();
    assert!(!is_running());
    let evidence = state();
    assert_eq!(evidence["started"][0], 3_u32);
    assert_eq!(evidence["stopped"][0], 1_u32);
    assert_eq!(evidence["status"], "speech-recognition: stopped");
    let results: Vec<_> = evidence["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["event"]["type"] == "et.speech.recognition_result")
        .collect();
    assert_eq!(results.len(), 3);
    assert!(
        results
            .iter()
            .all(|message| message["event"]["data"]["transcript"] == "port vessel")
    );
}

#[wasm_bindgen_test]
async fn an_active_workflow_is_idempotent_and_can_be_stopped_while_waiting() {
    let _browser = SpeechBrowser::new("pending");
    let pending = future_to_promise(async { run().await.map(|()| JsValue::UNDEFINED) });
    for _ in 0_u32..100 {
        if is_running() {
            break;
        }
        et_web::sleep_ms(10).await.unwrap();
    }
    assert!(is_running());
    run().await.unwrap();
    assert_eq!(state()["sessions"], 1_u32);
    stop().unwrap();
    assert!(JsFuture::from(pending).await.unwrap().is_undefined());
    assert!(!is_running());
}
