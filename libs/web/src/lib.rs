#![cfg_attr(feature = "docs", doc = "## Feature flags")]
#![cfg_attr(feature = "docs", doc = document_features::document_features!())]

use wasm_bindgen::prelude::*;

mod error;

pub use self::error::{JsCastExt, JsFunctionExt, JsPromiseExt, JsResultExt};

pub const SENSOR_PERMISSION_GRANTED: &str = "granted";

/// What a timer call rejects with when its delay is past what the browser can be given.
pub const TIMER_DELAY_TOO_LONG: &str = "timer delay is longer than the browser accepts";

/// Discard `value`, marking a `Result` (or other `#[must_use]`) as intentionally ignored.
///
/// The workspace denies `let_underscore*` and `unused_results`, and `DeepSource RS-E1021` flags `drop()` on a
/// non-`Drop` type (e.g. `Result`), so neither `let _ = expr` nor `drop(expr)` is available for discarding one. Passing
/// the value here consumes it -- satisfying `must_use` / `unused_results` -- via neither. Intended for best-effort JS
/// DOM calls in `()`-returning closures and event handlers where the error is deliberately dropped.
pub fn ignore<T>(_value: T) {}

/// Return this module's raw minicov coverage buffer (a `.profraw`), or empty on failure.
///
/// Present only in the wasm `coverage` build. `wasm-bindgen` collects this export into every dependent browser module's
/// JS glue, so the web-runner can pull each module's coverage after running it -- `wasm32-unknown-unknown` has no
/// filesystem, so the bytes come back through JS rather than a file. The web-runner then routes them through the same
/// llc + llvm-cov pipeline the WASI guests use.
#[cfg(all(feature = "coverage", target_arch = "wasm32"))]
#[wasm_bindgen]
#[expect(
    unsafe_code,
    reason = "minicov::capture_coverage is unsafe; the browser wasm module is single-threaded",
)]
#[must_use]
pub fn __et_capture_coverage() -> Vec<u8> {
    let mut data = Vec::new();
    // SAFETY: single-threaded browser wasm; called once after the module's run() completes.
    match unsafe { minicov::capture_coverage(&mut data) } {
        Ok(()) => data,
        Err(_) => Vec::new(),
    }
}

pub fn get_media_devices(navigator: &web_sys::Navigator) -> Result<web_sys::MediaDevices, JsValue> {
    let media_devices = js_sys::Reflect::get(navigator, &JsValue::from_str("mediaDevices"))?;

    if media_devices.is_undefined() || media_devices.is_null() {
        return Err(JsValue::from_str(
            "navigator.mediaDevices is unavailable. Use https://... or http://localhost and allow access.",
        ));
    }

    media_devices.dyn_into_msg("navigator.mediaDevices is not accessible in this browser")
}

#[expect(
    clippy::future_not_send,
    reason = "wasm_bindgen_futures::JsFuture is Rc-backed and never Send; runs in single-threaded browser WASM",
)]
pub async fn request_sensor_permission(target: JsValue) -> Result<String, JsValue> {
    if target.is_null() || target.is_undefined() {
        return Ok(SENSOR_PERMISSION_GRANTED.to_string());
    }

    let request_permission = js_sys::Reflect::get(&target, &JsValue::from_str("requestPermission"))?;
    if request_permission.is_null() || request_permission.is_undefined() {
        return Ok(SENSOR_PERMISSION_GRANTED.to_string());
    }

    let request_permission = request_permission.into_function("requestPermission")?;
    let promise = request_permission.call0(&target)?.into_promise("requestPermission")?;
    let result = wasm_bindgen_futures::JsFuture::from(promise).await?;
    Ok(
        result
            .as_string()
            .unwrap_or_else(|| SENSOR_PERMISSION_GRANTED.to_string()),
    )
}

/// Convert a millisecond delay into the type the browser's timer calls take.
///
/// A delay is unsigned everywhere above this line, and becomes signed only here. `WebIDL` types a timer's delay as
/// a `long`, so every web-sys binding takes `i32`; carrying that outward lets a caller ask to wait a negative
/// time, which the browser silently clamps to zero -- a wrong answer rather than a refused one -- and it spreads,
/// since a constant handed to one of those bindings has to be declared `i32` to match. The only `u32` with no
/// `i32` to become is a delay beyond 24.8 days, which is a mistake in the caller, so it is refused, not truncated.
fn timer_delay(duration_ms: u32) -> Result<i32, JsValue> {
    let Ok(delay_ms) = i32::try_from(duration_ms) else {
        return Err(JsValue::from_str(TIMER_DELAY_TOO_LONG));
    };
    Ok(delay_ms)
}

/// Run `callback` every `interval_ms` via `window.setInterval`, returning the handle `clearInterval` takes.
///
/// The handle stays `i32` because that is what the browser hands back and what cancelling it wants, so nothing is
/// gained by widening it; it is the delay going in that had no business being signed.
pub fn set_interval_ms(
    window: &web_sys::Window,
    callback: &js_sys::Function,
    interval_ms: u32,
) -> Result<i32, JsValue> {
    let interval_ms = timer_delay(interval_ms)?;
    window.set_interval_with_callback_and_timeout_and_arguments_0(callback, interval_ms)
}

/// Run `callback` once after `delay_ms` via `window.setTimeout`, returning the handle `clearTimeout` takes.
pub fn set_timeout_ms(window: &web_sys::Window, callback: &js_sys::Function, delay_ms: u32) -> Result<i32, JsValue> {
    let delay_ms = timer_delay(delay_ms)?;
    window.set_timeout_with_callback_and_timeout_and_arguments_0(callback, delay_ms)
}

/// Resolve after `duration_ms` milliseconds via `window.setTimeout`.
#[expect(
    clippy::future_not_send,
    reason = "wasm_bindgen_futures::JsFuture is Rc-backed and never Send; runs in single-threaded browser WASM",
)]
pub async fn sleep_ms(duration_ms: u32) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("No window available"))?;
    sleep_ms_on(&window, duration_ms).await
}

/// Resolve after `duration_ms` milliseconds via `window`'s `setTimeout`, rejecting if that call throws.
///
/// Takes the window rather than reading it, for the reason [`websocket_url_from_location`] takes the location: the
/// browser's own `setTimeout` never throws for a callback and a delay, so the rejection this returns when it does can
/// only be asserted against a window handed in.
#[expect(
    clippy::future_not_send,
    reason = "wasm_bindgen_futures::JsFuture is Rc-backed and never Send; runs in single-threaded browser WASM",
)]
pub async fn sleep_ms_on(window: &web_sys::Window, duration_ms: u32) -> Result<(), JsValue> {
    let duration_ms = timer_delay(duration_ms)?;
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let callback = Closure::once_into_js(move || {
            ignore(resolve.call0(&JsValue::NULL));
        });

        if let Err(error) =
            window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), duration_ms)
        {
            ignore(reject.call1(&JsValue::NULL, &error));
        }
    });
    wasm_bindgen_futures::JsFuture::from(promise).await.map(ignore)
}

/// Build this page's `/ws` endpoint URL from `window.location`, upgrading to `wss:` on an https page.
pub fn websocket_url() -> Result<String, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("No window available"))?;
    let location = js_sys::Reflect::get(window.as_ref(), &JsValue::from_str("location"))?;
    websocket_url_from_location(&location)
}

/// The `/ws` endpoint URL for a page at `location`, upgrading to `wss:` when its protocol is `https:`.
///
/// Takes the location rather than reading `window.location`, so the `wss:` upgrade can be asserted against a location
/// handed in, whatever protocol served the page. `location` needs just the `protocol` and `host` properties, which is
/// what makes a plain object stand in for the real one.
pub fn websocket_url_from_location(location: &JsValue) -> Result<String, JsValue> {
    let protocol = js_sys::Reflect::get(location, &JsValue::from_str("protocol"))?
        .as_string()
        .ok_or_else(|| JsValue::from_str("window.location.protocol is unavailable"))?;
    let host = js_sys::Reflect::get(location, &JsValue::from_str("host"))?
        .as_string()
        .ok_or_else(|| JsValue::from_str("window.location.host is unavailable"))?;
    let ws_protocol = if protocol == "https:" { "wss:" } else { "ws:" };
    Ok(format!("{ws_protocol}//{host}/ws"))
}

/// Render a `JsValue` error as a displayable string, falling back to `JSON.stringify` then `Debug`.
///
/// An `Error` is rendered by its own `toString`, as `name: message`: neither is an enumerable property, so
/// `JSON.stringify` would give `{}` for every exception a browser or Deno throws.
#[must_use]
pub fn describe_js_error(error: &JsValue) -> String {
    error
        .as_string()
        .or_else(|| {
            error
                .dyn_ref::<js_sys::Error>()
                .map(|error| String::from(error.to_string()))
        })
        .or_else(|| js_sys::JSON::stringify(error).ok().map(String::from))
        .unwrap_or_else(|| format!("{error:?}"))
}
