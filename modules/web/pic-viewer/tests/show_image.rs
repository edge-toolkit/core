//! Browser tests for image rendering and the capture-notification workflow.
//!
//! Runs under `wasm-pack test --headless` (the `test-pic-viewer-firefox` / `-chrome` mise tasks) in a real
//! browser against an owned test hub. Image decoding and canvas drawing use the embedded favicon and a generated
//! image; a storage-image fixture isolates the notification workflow from HTTP storage.

#![cfg(test)]
#![cfg(target_arch = "wasm32")]
#![cfg_attr(wasm_bindgen_unstable_test_coverage, feature(coverage_attribute))]
#![expect(
    clippy::future_not_send,
    clippy::single_call_fn,
    reason = "#[wasm_bindgen_test] calls each test once from its generated wrapper; browser futures are !Send",
)]

use et_ws_pic_viewer::{is_running, run, show_image, stop};
use et_ws_wasm_agent::{WsClient, WsClientConfig, wait_for_connected};
use pretty_assertions::assert_eq;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use wasm_bindgen_test::wasm_bindgen_test;

/// The page favicon, staged by build.rs; dimensions come from its PNG IHDR header.
const FAVICON_PNG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/favicon.png"));
const FAVICON_WIDTH: u32 = ihdr_u32(16);
const FAVICON_HEIGHT: u32 = ihdr_u32(20);

wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(module = "/tests/workflow.js")]
extern "C" {
    #[wasm_bindgen(js_name = openPictureBrowser)]
    fn open_picture_browser(idle: bool);
    #[wasm_bindgen(js_name = pictureStatus)]
    fn picture_status() -> String;
    #[wasm_bindgen(js_name = requestedPictures)]
    fn requested_pictures() -> String;
    #[wasm_bindgen(js_name = replacePictureCanvas)]
    fn replace_picture_canvas(wrong_type: bool);
    #[wasm_bindgen(js_name = closePictureBrowser)]
    fn close_picture_browser();
    #[wasm_bindgen(js_name = configurePicture)]
    fn configure_picture(mode: &str);
    #[wasm_bindgen(js_name = picturePeersClosed)]
    fn picture_peers_closed() -> bool;
    #[wasm_bindgen(js_name = fillPictureQueue)]
    fn fill_picture_queue();
}

struct PictureBrowser;

impl PictureBrowser {
    fn open(idle: bool) -> Self {
        stop();
        open_picture_browser(idle);
        Self
    }
}

#[wasm_bindgen_test]
fn module_initialization_configures_tracing() {
    et_ws_pic_viewer::init();
}

#[wasm_bindgen_test]
async fn a_delayed_agent_id_is_awaited_before_the_viewer_runs() {
    let _browser = PictureBrowser::open(false);
    configure_picture("delayed-id");
    let pending = future_to_promise(async { run().await.map(|()| JsValue::UNDEFINED) });
    wait_for_status("waiting for pictures").await;
    stop();
    assert!(JsFuture::from(pending).await.unwrap().is_undefined());
}

#[wasm_bindgen_test]
async fn a_missing_agent_id_times_out_and_releases_the_connection() {
    let _browser = PictureBrowser::open(false);
    configure_picture("no-id");
    let error = run().await.unwrap_err();
    assert!(error.as_string().unwrap().contains("assigned agent_id"));
    assert_disconnected().await;
}

#[wasm_bindgen_test]
async fn a_display_event_send_failure_is_returned_and_the_socket_is_closed() {
    let _browser = PictureBrowser::open(false);
    configure_picture("send-error");
    let pending = future_to_promise(async { run().await.map(|()| JsValue::UNDEFINED) });
    wait_for_status("waiting for pictures").await;
    fill_picture_queue();
    let error = JsFuture::from(pending).await.unwrap_err();
    assert!(et_web::describe_js_error(&error).contains("picture event send failed"));
    assert_disconnected().await;
}

async fn assert_disconnected() {
    assert!(!is_running());
    for _ in 0_u32..100 {
        if picture_peers_closed() {
            break;
        }
        et_web::sleep_ms(10).await.unwrap();
    }
    assert!(picture_peers_closed());
}

#[wasm_bindgen_test]
async fn sustained_picture_arrivals_still_obey_the_overall_runtime_limit() {
    let _browser = PictureBrowser::open(false);
    configure_picture("busy");
    let pending = future_to_promise(async { run().await.map(|()| JsValue::UNDEFINED) });
    wait_for_status("waiting for pictures").await;
    fill_picture_queue();
    assert!(JsFuture::from(pending).await.unwrap().is_undefined());
    let requests: Vec<String> = serde_json::from_str(&requested_pictures()).unwrap();
    assert!((2500..3001).contains(&requests.len()));
    assert!(!is_running());
}

impl Drop for PictureBrowser {
    fn drop(&mut self) {
        stop();
        close_picture_browser();
    }
}

async fn wait_for_status(expected: &str) {
    for _ in 0_u32..200 {
        if picture_status().contains(expected) {
            return;
        }
        et_web::sleep_ms(10).await.unwrap();
    }
    panic!("expected {expected:?}, got {:?}", picture_status());
}

#[wasm_bindgen_test]
async fn workflow_ignores_unrelated_traffic_recovers_from_bad_images_and_stops_cleanly() {
    let _browser = PictureBrowser::open(false);
    let pending = future_to_promise(async { run().await.map(|()| JsValue::UNDEFINED) });
    wait_for_status("waiting for pictures").await;
    assert!(is_running());
    run().await.unwrap();

    let mut sender = WsClient::new(WsClientConfig::new("ws://127.0.0.1:8080/ws".to_string()));
    sender.connect().unwrap();
    wait_for_connected(&sender).await.unwrap();
    sender
        .broadcast_message(serde_json::json!({"kind": "unrelated"}))
        .unwrap();
    for url in [
        "https://example.invalid/capture.png",
        "/other/capture.png",
        "//example.invalid/capture.png",
    ] {
        sender
            .broadcast_message(serde_json::json!({"kind": "pyeye1_capture_stored", "url": url}))
            .unwrap();
    }
    for filename in ["bad.png", "capture.png"] {
        sender
            .broadcast_message(serde_json::json!({
                "kind": "pyeye1_capture_stored", "filename": filename,
                "url": format!("/storage/test/{filename}"),
            }))
            .unwrap();
    }
    wait_for_status("pictures shown: 1").await;
    assert!(picture_status().contains("capture.png"));
    let requests: Vec<String> = serde_json::from_str(&requested_pictures()).unwrap();
    assert_eq!(requests, ["/storage/test/bad.png", "/storage/test/capture.png"]);
    stop();
    assert!(JsFuture::from(pending).await.unwrap().is_undefined());
    sender.disconnect();
    assert!(!is_running());
    assert!(picture_status().contains("stopped after showing 1 picture(s)"));
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .get_element_by_id("video-output-canvas")
        .unwrap()
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .unwrap();
    assert!(canvas.hidden());
}

#[wasm_bindgen_test]
async fn idle_workflow_exits_without_displaying_an_image() {
    let _browser = PictureBrowser::open(true);
    run().await.unwrap();
    assert!(!is_running());
    assert!(picture_status().contains("stopped after showing 0 picture(s)"));
    stop();
}

#[wasm_bindgen_test]
async fn missing_or_wrong_canvas_returns_a_specific_error() {
    for wrong_type in [false, true] {
        let _browser = PictureBrowser::open(false);
        replace_picture_canvas(wrong_type);
        let url = favicon_object_url();
        let error = show_image(&url).await.unwrap_err();
        web_sys::Url::revoke_object_url(&url).unwrap();
        let expected = if wrong_type {
            "not a canvas"
        } else {
            "Missing #video-output-canvas"
        };
        assert!(error.as_string().unwrap().contains(expected));
    }
}

/// Read the big-endian `u32` that the PNG header carries at byte `offset`.
#[expect(
    clippy::big_endian_bytes,
    reason = "the PNG specification stores every IHDR field big-endian",
)]
const fn ihdr_u32(offset: usize) -> u32 {
    let (_, field) = FAVICON_PNG.split_at(offset);
    match field {
        [first, second, third, fourth, ..] => u32::from_be_bytes([*first, *second, *third, *fourth]),
        _ => panic!("the favicon fixture is shorter than a PNG header"),
    }
}

/// Insert the page's shared output canvas (`show_image` looks it up by this id), hidden like the real page.
fn install_output_canvas() -> web_sys::HtmlCanvasElement {
    let document = web_sys::window().unwrap().document().unwrap();
    if let Some(stale) = document.get_element_by_id("video-output-canvas") {
        stale.remove();
    }
    let canvas = document
        .create_element("canvas")
        .unwrap()
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .unwrap();
    canvas.set_id("video-output-canvas");
    canvas.set_hidden(true);
    let _appended = document.body().unwrap().append_child(&canvas).unwrap();
    canvas
}

/// Serve the embedded favicon bytes as a same-origin Blob object-URL the image loader can fetch.
fn favicon_object_url() -> String {
    let bytes = js_sys::Uint8Array::from(FAVICON_PNG);
    let parts = js_sys::Array::of1(&bytes);
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts).unwrap();
    web_sys::Url::create_object_url_with_blob(&blob).unwrap()
}

#[wasm_bindgen_test]
async fn shows_the_favicon_on_the_output_canvas() {
    let canvas = install_output_canvas();
    let url = favicon_object_url();

    show_image(&url).await.unwrap();
    web_sys::Url::revoke_object_url(&url).unwrap();

    // The canvas must be unhidden and sized to the image's natural dimensions...
    assert!(!canvas.hidden(), "canvas should be unhidden after a successful display");
    assert_eq!(canvas.width(), FAVICON_WIDTH);
    assert_eq!(canvas.height(), FAVICON_HEIGHT);

    // ...and actually carry the drawn pixels: an untouched canvas is all-transparent (alpha 0), so a fully
    // opaque pixel can only have come from a real draw. The centre is sampled because the favicon carries an
    // alpha channel and only its artwork is guaranteed opaque -- a corner may legitimately be transparent.
    let context = canvas
        .get_context("2d")
        .unwrap()
        .unwrap()
        .dyn_into::<web_sys::CanvasRenderingContext2d>()
        .unwrap();
    let center_x = f64::from(FAVICON_WIDTH.checked_div(2).unwrap());
    let center_y = f64::from(FAVICON_HEIGHT.checked_div(2).unwrap());
    let center = context.get_image_data(center_x, center_y, 1.0, 1.0).unwrap();
    let pixel = center.data();
    assert_eq!(pixel[3], 255, "center pixel should be opaque after drawing the favicon");
}

#[wasm_bindgen_test]
async fn a_failed_image_load_reports_an_error_and_leaves_the_canvas_hidden() {
    let canvas = install_output_canvas();

    // A revoked object URL can no longer be fetched, so the image decode rejects.
    let url = favicon_object_url();
    web_sys::Url::revoke_object_url(&url).unwrap();

    let outcome = show_image(&url).await;
    assert!(
        outcome.is_err(),
        "a dead URL must surface as an error, not a silent no-op",
    );
    assert!(canvas.hidden(), "the canvas must stay hidden when nothing was drawn");
}
