#![expect(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::default_numeric_fallback,
    clippy::float_arithmetic,
    clippy::future_not_send,
    clippy::indexing_slicing,
    clippy::single_call_fn,
    clippy::suboptimal_flops,
    unused_results,
    reason = "browser WASM HAR module: tensor math, sensor buffers, JsFuture, Reflect::set, inline f64 are inherent"
)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use et_web::{
    JsFunctionExt as _, JsPromiseExt as _, SENSOR_PERMISSION_GRANTED, describe_js_error, request_sensor_permission,
    sleep_ms, websocket_url,
};
use et_ws_wasm_agent::{
    WsClient, WsClientConfig, js_bool_field, js_nested_object, js_number_field, set_textarea_value, wait_for_connected,
};
use js_sys::{Array, Float32Array, Function, Reflect};
use serde_json::json;
use tracing::info;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::Event;

const HAR_MODEL_PATH: &str = concat!(
    "/modules/",
    et_org::npm_scope!(),
    "et-model-har-motion1/har-motion1.onnx",
);
const HAR_SEQUENCE_LENGTH: usize = 150;
const HAR_FEATURE_COUNT: usize = 8;
const HAR_FEAT_INPUT_SIZE: usize = 36;
const HAR_SAMPLE_INTERVAL_MS: u32 = 20;
const HAR_INFERENCE_INTERVAL_MS: f64 = 250.0;
const STANDARD_GRAVITY: f64 = 9.80665;
const GRAVITY_FILTER_ALPHA: f64 = 0.8;
const HAR_CLASS_LABELS: [&str; 4] = ["class_0", "class_1", "class_2", "class_3"];

#[derive(Clone, Default)]
struct OrientationReadingState {
    alpha: Option<f64>,
    beta: Option<f64>,
    gamma: Option<f64>,
    absolute: Option<bool>,
}

#[derive(Clone, Default)]
struct MotionReadingState {
    acceleration_x: Option<f64>,
    acceleration_y: Option<f64>,
    acceleration_z: Option<f64>,
    acceleration_including_gravity_x: Option<f64>,
    acceleration_including_gravity_y: Option<f64>,
    acceleration_including_gravity_z: Option<f64>,
    rotation_rate_alpha: Option<f64>,
    rotation_rate_beta: Option<f64>,
    rotation_rate_gamma: Option<f64>,
    interval_ms: Option<f64>,
}

#[wasm_bindgen]
pub struct OrientationReading {
    inner: OrientationReadingState,
}

#[wasm_bindgen]
impl OrientationReading {
    #[must_use]
    pub fn alpha(&self) -> f64 {
        self.inner.alpha.unwrap_or(0.0)
    }

    #[must_use]
    pub fn beta(&self) -> f64 {
        self.inner.beta.unwrap_or(0.0)
    }

    #[must_use]
    pub fn gamma(&self) -> f64 {
        self.inner.gamma.unwrap_or(0.0)
    }

    #[must_use]
    pub fn absolute(&self) -> bool {
        self.inner.absolute.unwrap_or(false)
    }
}

#[wasm_bindgen]
pub struct MotionReading {
    inner: MotionReadingState,
}

#[wasm_bindgen]
impl MotionReading {
    #[must_use]
    #[wasm_bindgen(js_name = accelerationX)]
    pub fn acceleration_x(&self) -> f64 {
        self.inner.acceleration_x.unwrap_or(0.0)
    }

    #[must_use]
    #[wasm_bindgen(js_name = accelerationY)]
    pub fn acceleration_y(&self) -> f64 {
        self.inner.acceleration_y.unwrap_or(0.0)
    }

    #[must_use]
    #[wasm_bindgen(js_name = accelerationZ)]
    pub fn acceleration_z(&self) -> f64 {
        self.inner.acceleration_z.unwrap_or(0.0)
    }

    #[must_use]
    #[wasm_bindgen(js_name = accelerationIncludingGravityX)]
    pub fn acceleration_including_gravity_x(&self) -> f64 {
        self.inner.acceleration_including_gravity_x.unwrap_or(0.0)
    }

    #[must_use]
    #[wasm_bindgen(js_name = accelerationIncludingGravityY)]
    pub fn acceleration_including_gravity_y(&self) -> f64 {
        self.inner.acceleration_including_gravity_y.unwrap_or(0.0)
    }

    #[must_use]
    #[wasm_bindgen(js_name = accelerationIncludingGravityZ)]
    pub fn acceleration_including_gravity_z(&self) -> f64 {
        self.inner.acceleration_including_gravity_z.unwrap_or(0.0)
    }

    #[must_use]
    #[wasm_bindgen(js_name = rotationRateAlpha)]
    pub fn rotation_rate_alpha(&self) -> f64 {
        self.inner.rotation_rate_alpha.unwrap_or(0.0)
    }

    #[must_use]
    #[wasm_bindgen(js_name = rotationRateBeta)]
    pub fn rotation_rate_beta(&self) -> f64 {
        self.inner.rotation_rate_beta.unwrap_or(0.0)
    }

    #[must_use]
    #[wasm_bindgen(js_name = rotationRateGamma)]
    pub fn rotation_rate_gamma(&self) -> f64 {
        self.inner.rotation_rate_gamma.unwrap_or(0.0)
    }

    #[must_use]
    #[wasm_bindgen(js_name = intervalMs)]
    pub fn interval_ms(&self) -> f64 {
        self.inner.interval_ms.unwrap_or(0.0)
    }
}

#[wasm_bindgen]
#[derive(Default)]
pub struct DeviceSensors {
    active: bool,
    orientation_state: Rc<RefCell<Option<OrientationReadingState>>>,
    motion_state: Rc<RefCell<Option<MotionReadingState>>>,
    orientation_listener: Option<Closure<dyn FnMut(Event)>>,
    motion_listener: Option<Closure<dyn FnMut(Event)>>,
}

#[wasm_bindgen]
impl DeviceSensors {
    #[must_use]
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one sequence of sensor and model wiring sharing JS closures"
    )]
    pub async fn start(&mut self) -> Result<(), JsValue> {
        if self.active {
            return Ok(());
        }

        let window = web_sys::window().ok_or_else(|| JsValue::from_str("No window available"))?;

        if js_sys::Reflect::get(&window, &JsValue::from_str("DeviceOrientationEvent"))?.is_undefined()
            && js_sys::Reflect::get(&window, &JsValue::from_str("DeviceMotionEvent"))?.is_undefined()
        {
            return Err(JsValue::from_str(
                "Device orientation and motion APIs are not supported in this browser.",
            ));
        }

        let orientation_permission = request_sensor_permission(js_sys::Reflect::get(
            &window,
            &JsValue::from_str("DeviceOrientationEvent"),
        )?)
        .await?;
        let motion_permission =
            request_sensor_permission(js_sys::Reflect::get(&window, &JsValue::from_str("DeviceMotionEvent"))?).await?;

        if orientation_permission != SENSOR_PERMISSION_GRANTED || motion_permission != SENSOR_PERMISSION_GRANTED {
            return Err(JsValue::from_str(&format!(
                "Sensor permission denied (orientation={orientation_permission}, motion={motion_permission})"
            )));
        }

        *self.orientation_state.borrow_mut() = None;
        *self.motion_state.borrow_mut() = None;

        let orientation_state = Rc::clone(&self.orientation_state);
        let orientation_listener_box: Box<dyn FnMut(Event)> = Box::new(move |event: Event| {
            let value: JsValue = event.into();
            *orientation_state.borrow_mut() = Some(OrientationReadingState {
                alpha: js_number_field(&value, "alpha"),
                beta: js_number_field(&value, "beta"),
                gamma: js_number_field(&value, "gamma"),
                absolute: js_bool_field(&value, "absolute"),
            });
        });
        let orientation_listener = Closure::wrap(orientation_listener_box);

        let motion_state = Rc::clone(&self.motion_state);
        let motion_listener_box: Box<dyn FnMut(Event)> = Box::new(move |event: Event| {
            let value: JsValue = event.into();
            let acceleration = js_nested_object(&value, "acceleration");
            let acceleration_including_gravity = js_nested_object(&value, "accelerationIncludingGravity");
            let rotation_rate = js_nested_object(&value, "rotationRate");

            *motion_state.borrow_mut() = Some(MotionReadingState {
                acceleration_x: acceleration.as_ref().and_then(|reading| js_number_field(reading, "x")),
                acceleration_y: acceleration.as_ref().and_then(|reading| js_number_field(reading, "y")),
                acceleration_z: acceleration.as_ref().and_then(|reading| js_number_field(reading, "z")),
                acceleration_including_gravity_x: acceleration_including_gravity
                    .as_ref()
                    .and_then(|reading| js_number_field(reading, "x")),
                acceleration_including_gravity_y: acceleration_including_gravity
                    .as_ref()
                    .and_then(|reading| js_number_field(reading, "y")),
                acceleration_including_gravity_z: acceleration_including_gravity
                    .as_ref()
                    .and_then(|reading| js_number_field(reading, "z")),
                rotation_rate_alpha: rotation_rate
                    .as_ref()
                    .and_then(|reading| js_number_field(reading, "alpha")),
                rotation_rate_beta: rotation_rate
                    .as_ref()
                    .and_then(|reading| js_number_field(reading, "beta")),
                rotation_rate_gamma: rotation_rate
                    .as_ref()
                    .and_then(|reading| js_number_field(reading, "gamma")),
                interval_ms: js_number_field(&value, "interval"),
            });
        });
        let motion_listener = Closure::wrap(motion_listener_box);

        let target: &web_sys::EventTarget = window.as_ref();
        target.add_event_listener_with_callback("deviceorientation", orientation_listener.as_ref().unchecked_ref())?;
        target.add_event_listener_with_callback("devicemotion", motion_listener.as_ref().unchecked_ref())?;

        self.orientation_listener = Some(orientation_listener);
        self.motion_listener = Some(motion_listener);
        self.active = true;
        info!("Device sensors started");
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), JsValue> {
        if !self.active {
            return Ok(());
        }

        let window = web_sys::window().ok_or_else(|| JsValue::from_str("No window available"))?;
        let target: &web_sys::EventTarget = window.as_ref();

        if let Some(listener) = self.orientation_listener.as_ref() {
            target.remove_event_listener_with_callback("deviceorientation", listener.as_ref().unchecked_ref())?;
        }

        if let Some(listener) = self.motion_listener.as_ref() {
            target.remove_event_listener_with_callback("devicemotion", listener.as_ref().unchecked_ref())?;
        }

        self.orientation_listener = None;
        self.motion_listener = None;
        self.active = false;
        info!("Device sensors stopped");
        Ok(())
    }

    #[must_use]
    #[wasm_bindgen(js_name = isActive)]
    #[expect(clippy::missing_const_for_fn, reason = "wasm_bindgen rejects const fns")]
    pub fn is_active(&self) -> bool {
        self.active
    }

    #[must_use]
    #[wasm_bindgen(js_name = hasOrientation)]
    pub fn has_orientation(&self) -> bool {
        self.orientation_state.borrow().is_some()
    }

    #[must_use]
    #[wasm_bindgen(js_name = hasMotion)]
    pub fn has_motion(&self) -> bool {
        self.motion_state.borrow().is_some()
    }

    #[wasm_bindgen(js_name = orientationSnapshot)]
    pub fn orientation_snapshot(&self) -> Result<OrientationReading, JsValue> {
        self.orientation_state
            .borrow()
            .clone()
            .map(|inner| OrientationReading { inner })
            .ok_or_else(|| JsValue::from_str("No orientation reading available yet"))
    }

    #[wasm_bindgen(js_name = motionSnapshot)]
    pub fn motion_snapshot(&self) -> Result<MotionReading, JsValue> {
        self.motion_state
            .borrow()
            .clone()
            .map(|inner| MotionReading { inner })
            .ok_or_else(|| JsValue::from_str("No motion reading available yet"))
    }
}

#[wasm_bindgen(start)]
pub fn init() {
    et_web::ignore(tracing_wasm::try_set_as_global_default());
    info!("har1 workflow module initialized");
}

/// Connect to the hub, run the HAR workflow, then stop the sensors and disconnect, whether or not it succeeded.
///
/// A failure is also shown in the module's status element before it is returned.
#[wasm_bindgen]
pub async fn run() -> Result<(), JsValue> {
    set_har_status("har1: entered run()")?;
    log("entered run()");
    log("using existing tracing setup");

    let outcome = async {
        let ws_url = websocket_url()?;
        set_har_status(&format!("har1: resolved websocket URL\n{ws_url}"))?;
        log(&format!("resolved websocket URL: {ws_url}"));
        let mut client = WsClient::new(WsClientConfig::new(ws_url));
        log("connecting websocket client");
        client.connect()?;
        wait_for_connected(&client).await?;
        log(&format!("websocket connected with agent_id={}", client.get_agent_id()));

        let mut sensors = DeviceSensors::default();
        log("starting har1 workflow");

        let result = run_inner(&client, &mut sensors).await;
        let stop_result = sensors.stop();
        client.disconnect();

        match (result, stop_result) {
            (Ok(()), Ok(())) => {
                log("har1 workflow finished");
                Ok(())
            }
            (Err(error), Ok(()) | Err(_)) | (Ok(()), Err(error)) => Err(error),
        }
    }
    .await;

    if let Err(error) = &outcome {
        let message = describe_js_error(error);
        et_web::ignore(set_har_status(&format!("har1: error\n{message}")));
        log(&format!("error: {message}"));
    }

    outcome
}

/// Classify the sensor stream until three class changes are recorded, the first prediction counting as one.
///
/// Each change is reported to the hub through `client`. A prediction is made at most once per
/// `HAR_INFERENCE_INTERVAL_MS`, and only once the sample window is full.
async fn run_inner(client: &WsClient, sensors: &mut DeviceSensors) -> Result<(), JsValue> {
    let model = HarModel::load().await?;
    start_sensors(sensors).await?;

    let mut window = SampleWindow::default();
    let mut changes = ClassChanges::default();
    let mut last_inference_at = 0.0_f64;
    while changes.count < 3 {
        sleep_ms(HAR_SAMPLE_INTERVAL_MS).await?;
        if !take_sample(sensors, &mut window)? {
            continue;
        }
        let now = js_sys::Date::now();
        if now - last_inference_at < HAR_INFERENCE_INTERVAL_MS {
            continue;
        }
        last_inference_at = now;
        let prediction = model.predict(&window).await?;
        changes.record(client, prediction, window.samples.len())?;
    }

    set_har_status("har1: workflow complete")?;
    Ok(())
}

/// The HAR model's session, with the names of the two inputs and the output it is driven through.
struct HarModel {
    feat_input_name: String,
    output_name: String,
    raw_input_name: String,
    session: JsValue,
}

impl HarModel {
    /// Load the model from `HAR_MODEL_PATH`, reporting each step on the status panel and in the log.
    async fn load() -> Result<Self, JsValue> {
        set_har_status("har1: loading HAR model")?;
        log(&format!("loading HAR model from {HAR_MODEL_PATH}"));
        let session = create_har_session(HAR_MODEL_PATH).await?;
        let model = Self {
            feat_input_name: nth_string_entry(&session, "inputNames", 0)?,
            output_name: first_string_entry(&session, "outputNames")?,
            raw_input_name: nth_string_entry(&session, "inputNames", 1)?,
            session,
        };
        let Self {
            feat_input_name,
            output_name,
            raw_input_name,
            ..
        } = &model;
        set_har_status(&format!(
            "model loaded\npath: {HAR_MODEL_PATH}\ninputs: {feat_input_name}, {raw_input_name}\noutput: {output_name}"
        ))?;
        log(&format!(
            "HAR model loaded: feat_input={feat_input_name} raw_input={raw_input_name} output={output_name}"
        ));
        Ok(model)
    }

    /// Classify the samples `window` holds.
    async fn predict(&self, window: &SampleWindow) -> Result<Prediction, JsValue> {
        infer_prediction(
            &self.session,
            &self.feat_input_name,
            &self.raw_input_name,
            &self.output_name,
            &window.samples,
        )
        .await
    }
}

/// Start the device sensors and wait for their first motion sample.
async fn start_sensors(sensors: &mut DeviceSensors) -> Result<(), JsValue> {
    log("requesting sensor access");
    sensors.start().await?;
    log("sensors started");
    render_sensor_output(sensors)?;
    log("waiting for first motion sample");
    wait_for_motion_sample(sensors).await?;
    log("first motion sample received");
    Ok(())
}

/// The rolling window of motion features the model reads, with the gravity estimate they are taken against.
#[derive(Default)]
struct SampleWindow {
    gravity_estimate: [f64; 3],
    samples: VecDeque<[f32; HAR_FEATURE_COUNT]>,
}

impl SampleWindow {
    /// Append one reading's features, dropping the oldest past `HAR_SEQUENCE_LENGTH`, and say whether it is full.
    fn push(&mut self, reading: &MotionReading) -> Result<bool, JsValue> {
        self.samples
            .push_back(feature_vector(reading, &mut self.gravity_estimate));
        if self.samples.len() > HAR_SEQUENCE_LENGTH {
            self.samples.pop_front();
        }
        if matches!(self.samples.len(), 1 | 64 | 128) {
            log(&format!(
                "buffering HAR samples: {}/{}",
                self.samples.len(),
                HAR_SEQUENCE_LENGTH,
            ));
        }
        if self.samples.len() < HAR_SEQUENCE_LENGTH {
            return Ok(false);
        }
        set_har_status("har1: HAR sample window full; inference loop active")?;
        log("HAR sample window full; starting inference loop");
        Ok(true)
    }
}

/// Fold the latest motion reading into `window`, saying whether the window is full enough to classify.
fn take_sample(sensors: &DeviceSensors, window: &mut SampleWindow) -> Result<bool, JsValue> {
    if !sensors.has_motion() {
        return Ok(false);
    }
    let reading = sensors.motion_snapshot()?;
    render_sensor_output(sensors)?;
    window.push(&reading)
}

/// The classes the model has reported, counted each time a prediction differs from the one before it.
#[derive(Default)]
struct ClassChanges {
    count: u32,
    /// The last class reported: `None` until the first prediction, whose event then names no previous class.
    last_label: Option<String>,
}

impl ClassChanges {
    /// Record `prediction`, reporting it to the hub and on the page when its class differs from the last one.
    fn record(&mut self, client: &WsClient, prediction: Prediction, buffered: usize) -> Result<(), JsValue> {
        if self.last_label.as_deref() == Some(prediction.best_label.as_str()) {
            return Ok(());
        }
        self.count += 1;
        client.send_client_event(
            et_org::served_npm_module_path!(),
            "har",
            "class_changed",
            json!({
                "detected_class": prediction.best_label,
                "previous_class": self.last_label,
                "class_index": prediction.best_index,
                "confidence": prediction.best_probability,
                "probabilities": prediction.probabilities,
                "logits": prediction.logits,
                "buffered_samples": buffered,
                "detected_at": String::from(js_sys::Date::new_0().to_iso_string()),
            }),
        )?;
        log(&format!(
            "class change {} of 3: {} -> {}",
            self.count,
            self.last_label.as_deref().unwrap_or("none"),
            prediction.best_label,
        ));
        set_har_status(&format!(
            "har1: inference running\nlatest class: {}\nclass changes: {}/3\nbuffered samples: {}",
            prediction.best_label, self.count, buffered,
        ))?;
        self.last_label = Some(prediction.best_label);
        Ok(())
    }
}

/// Append a blank-line-separated section header to the status-panel lines.
///
/// Pure (no DOM/interop calls), so the separator formatting the sensor display builds its orientation/motion sections
/// through runs off the browser too.
pub fn push_section(lines: &mut Vec<String>, title: &str) {
    lines.push(String::default());
    lines.push(String::from(title));
}

fn render_sensor_output(sensors: &DeviceSensors) -> Result<(), JsValue> {
    let orientation = if sensors.has_orientation() {
        Some(sensors.orientation_snapshot()?)
    } else {
        None
    };
    let motion = if sensors.has_motion() {
        Some(sensors.motion_snapshot()?)
    } else {
        None
    };

    let mut lines = vec![
        String::from("Device sensor stream"),
        format!(
            "updated: {}",
            String::from(js_sys::Date::new_0().to_locale_time_string("en-US")),
        ),
    ];
    push_section(&mut lines, "orientation");

    if let Some(orientation) = orientation {
        lines.push(format!("alpha: {}", format_number(orientation.alpha(), 3)));
        lines.push(format!("beta: {}", format_number(orientation.beta(), 3)));
        lines.push(format!("gamma: {}", format_number(orientation.gamma(), 3)));
        lines.push(format!("absolute: {}", orientation.absolute()));
    } else {
        lines.push(String::from("waiting for orientation event..."));
    }

    push_section(&mut lines, "motion");
    if let Some(motion) = motion {
        lines.push(format!(
            "acceleration: x={} y={} z={}",
            format_number(motion.acceleration_x(), 3),
            format_number(motion.acceleration_y(), 3),
            format_number(motion.acceleration_z(), 3),
        ));
        lines.push(format!(
            "acceleration including gravity: x={} y={} z={}",
            format_number(motion.acceleration_including_gravity_x(), 3),
            format_number(motion.acceleration_including_gravity_y(), 3),
            format_number(motion.acceleration_including_gravity_z(), 3),
        ));
        lines.push(format!(
            "rotation rate: alpha={} beta={} gamma={}",
            format_number(motion.rotation_rate_alpha(), 3),
            format_number(motion.rotation_rate_beta(), 3),
            format_number(motion.rotation_rate_gamma(), 3),
        ));
        lines.push(format!("interval: {} ms", format_number(motion.interval_ms(), 1)));
    } else {
        lines.push(String::from("waiting for motion event..."));
    }

    set_textarea_value("sensor-output", &lines.join("\n"))
}

struct Prediction {
    best_index: usize,
    best_label: String,
    best_probability: f64,
    probabilities: Vec<f64>,
    logits: Vec<f64>,
}

fn log(message: &str) {
    let line = format!("[har1] {message}");
    web_sys::console::log_1(&JsValue::from_str(&line));

    if let Some(window) = web_sys::window()
        && let Some(document) = window.document()
        && let Some(log_el) = document.get_element_by_id("log")
    {
        let current = log_el.text_content().unwrap_or_default();
        let next = if current.is_empty() {
            line
        } else {
            format!("{current}\n{line}")
        };
        log_el.set_text_content(Some(&next));
    }
}

fn set_har_status(message: &str) -> Result<(), JsValue> {
    set_textarea_value("module-output", message)
}

/// Format a finite number, returning n/a for non-finite values.
#[must_use]
pub fn format_number(value: f64, digits: usize) -> String {
    if value.is_finite() {
        format!("{value:.digits$}")
    } else {
        String::from("n/a")
    }
}

fn method(target: &JsValue, name: &str) -> Result<Function, JsValue> {
    Reflect::get(target, &JsValue::from_str(name))?.into_function(name)
}

async fn wait_for_motion_sample(sensors: &DeviceSensors) -> Result<(), JsValue> {
    for _ in 0_u32..100 {
        if sensors.has_motion() {
            return Ok(());
        }
        sleep_ms(100).await?;
    }

    Err(JsValue::from_str("Timed out waiting for initial motion sample"))
}

async fn create_har_session(model_path: &str) -> Result<JsValue, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("No window available"))?;
    let ort = Reflect::get(window.as_ref(), &JsValue::from_str("ort"))?;
    if ort.is_null() || ort.is_undefined() {
        return Err(JsValue::from_str("onnxruntime-web did not load"));
    }

    configure_onnx_runtime_wasm(&window, &ort)?;

    let inference_session = Reflect::get(&ort, &JsValue::from_str("InferenceSession"))?;
    let create = method(&inference_session, "create")?;
    let options = js_sys::Object::new();
    Reflect::set(
        &options,
        &JsValue::from_str("executionProviders"),
        &Array::of1(&JsValue::from_str("wasm")),
    )?;

    let value = create.call2(&inference_session, &JsValue::from_str(model_path), &options)?;
    JsFuture::from(value.into_promise("InferenceSession.create")?).await
}

fn configure_onnx_runtime_wasm(window: &web_sys::Window, ort: &JsValue) -> Result<(), JsValue> {
    let env = Reflect::get(ort, &JsValue::from_str("env"))?;
    let wasm = Reflect::get(&env, &JsValue::from_str("wasm"))?;
    if wasm.is_null() || wasm.is_undefined() {
        return Err(JsValue::from_str("onnxruntime-web environment is unavailable"));
    }

    let dist_base_url = "/modules/onnxruntime-web/dist";

    let supports_threads = Reflect::get(window.as_ref(), &JsValue::from_str("crossOriginIsolated"))?
        .as_bool()
        .unwrap_or(false)
        && Reflect::has(window.as_ref(), &JsValue::from_str("SharedArrayBuffer"))?;

    Reflect::set(
        &wasm,
        &JsValue::from_str("numThreads"),
        &JsValue::from_f64(if supports_threads { 0.0 } else { 1.0 }),
    )?;

    let wasm_paths = js_sys::Object::new();
    Reflect::set(
        &wasm_paths,
        &JsValue::from_str("mjs"),
        &JsValue::from_str(&format!("{dist_base_url}/ort-wasm-simd-threaded.mjs")),
    )?;
    Reflect::set(
        &wasm_paths,
        &JsValue::from_str("wasm"),
        &JsValue::from_str(&format!("{dist_base_url}/ort-wasm-simd-threaded.wasm")),
    )?;
    Reflect::set(&wasm, &JsValue::from_str("wasmPaths"), &wasm_paths)?;
    Ok(())
}

fn first_string_entry(target: &JsValue, field: &str) -> Result<String, JsValue> {
    nth_string_entry(target, field, 0)
}

fn nth_string_entry(target: &JsValue, field: &str, index: usize) -> Result<String, JsValue> {
    let values = Reflect::get(target, &JsValue::from_str(field))?;
    let entry = Reflect::get(&values, &JsValue::from_f64(index as f64))?;
    entry
        .as_string()
        .ok_or_else(|| JsValue::from_str(&format!("Missing entry {index} for {field}")))
}

async fn infer_prediction(
    session: &JsValue,
    feat_input_name: &str,
    raw_input_name: &str,
    output_name: &str,
    sample_buffer: &VecDeque<[f32; HAR_FEATURE_COUNT]>,
) -> Result<Prediction, JsValue> {
    let flat_samples = flatten_samples(sample_buffer);
    let raw_tensor = create_raw_tensor(&flat_samples)?;
    let feat_features = compute_feat_input(sample_buffer);
    let feat_tensor = create_feat_tensor(&feat_features)?;

    let feeds = js_sys::Object::new();
    Reflect::set(&feeds, &JsValue::from_str(feat_input_name), &feat_tensor)?;
    Reflect::set(&feeds, &JsValue::from_str(raw_input_name), &raw_tensor)?;

    let run_value = method(session, "run")?.call1(session, &feeds)?;
    let result = JsFuture::from(run_value.into_promise("InferenceSession.run")?).await?;

    let output = Reflect::get(&result, &JsValue::from_str(output_name))?;
    let data = Reflect::get(&output, &JsValue::from_str("data"))?;
    let probs_f32 = Float32Array::new(&data).to_vec();
    let probabilities: Vec<f64> = probs_f32.into_iter().map(f64::from).collect();
    let (best_index, best_probability) = probabilities
        .iter()
        .copied()
        .enumerate()
        .max_by(|(_, left), (_, right)| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal))
        .ok_or_else(|| JsValue::from_str("Model returned no prediction scores"))?;
    let best_label = HAR_CLASS_LABELS
        .get(best_index)
        .copied()
        .unwrap_or("unknown")
        .to_string();

    Ok(Prediction {
        best_index,
        best_label,
        best_probability,
        probabilities: probabilities.clone(),
        logits: probabilities,
    })
}

fn create_raw_tensor(values: &[f32]) -> Result<JsValue, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("No window available"))?;
    let ort = Reflect::get(window.as_ref(), &JsValue::from_str("ort"))?;
    let tensor_ctor = Reflect::get(&ort, &JsValue::from_str("Tensor"))?.into_function("ort.Tensor")?;

    let dims = Array::new();
    dims.push(&JsValue::from_f64(1.0));
    dims.push(&JsValue::from_f64(HAR_SEQUENCE_LENGTH as f64));
    dims.push(&JsValue::from_f64(HAR_FEATURE_COUNT as f64));

    let args = Array::new();
    args.push(&JsValue::from_str("float32"));
    args.push(&Float32Array::from(values).into());
    args.push(&dims.into());

    Reflect::construct(&tensor_ctor, &args)
}

/// The model's `[1, HAR_FEAT_INPUT_SIZE]` float32 feature input, built with the page's `ort.Tensor`.
fn create_feat_tensor(values: &[f32]) -> Result<JsValue, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("No window available"))?;
    let ort = Reflect::get(window.as_ref(), &JsValue::from_str("ort"))?;
    let tensor_ctor = Reflect::get(&ort, &JsValue::from_str("Tensor"))?.into_function("ort.Tensor")?;

    let dims = Array::new();
    dims.push(&JsValue::from_f64(1.0));
    dims.push(&JsValue::from_f64(HAR_FEAT_INPUT_SIZE as f64));

    let args = Array::new();
    args.push(&JsValue::from_str("float32"));
    args.push(&Float32Array::from(values).into());
    args.push(&dims.into());

    Reflect::construct(&tensor_ctor, &args)
}

/// Compute 36 hand-crafted features from the sample buffer.
///
/// 8 channels x 4 stats (mean, std, min, max) = 32, plus 4 stats on the per-sample vector magnitude (mean, std, min,
/// max) = 36 total.
fn compute_feat_input(sample_buffer: &VecDeque<[f32; HAR_FEATURE_COUNT]>) -> [f32; HAR_FEAT_INPUT_SIZE] {
    let sample_count = sample_buffer.len() as f32;
    let mut out = [0.0f32; HAR_FEAT_INPUT_SIZE];

    // Per-channel stats (32 values)
    for channel in 0..HAR_FEATURE_COUNT {
        let vals: Vec<f32> = sample_buffer.iter().map(|sample| sample[channel]).collect();
        let mean = vals.iter().sum::<f32>() / sample_count;
        let std = (vals.iter().map(|val| (val - mean).powi(2)).sum::<f32>() / sample_count).sqrt();
        let min = vals.iter().copied().fold(f32::INFINITY, f32::min);
        let max = vals.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let base = channel * 4;
        out[base] = mean;
        out[base + 1] = std;
        out[base + 2] = min;
        out[base + 3] = max;
    }

    // Magnitude stats (4 values, indices 32-35)
    let mags: Vec<f32> = sample_buffer
        .iter()
        .map(|sample| sample.iter().map(|val| val * val).sum::<f32>().sqrt())
        .collect();
    let mean = mags.iter().sum::<f32>() / sample_count;
    let std = (mags.iter().map(|val| (val - mean).powi(2)).sum::<f32>() / sample_count).sqrt();
    let min = mags.iter().copied().fold(f32::INFINITY, f32::min);
    let max = mags.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    out[32] = mean;
    out[33] = std;
    out[34] = min;
    out[35] = max;

    out
}

/// Flatten samples in chronological order, retaining the model feature order.
#[must_use]
pub fn flatten_samples(sample_buffer: &VecDeque<[f32; HAR_FEATURE_COUNT]>) -> Vec<f32> {
    sample_buffer.iter().flat_map(|sample| sample.iter().copied()).collect()
}

fn feature_vector(reading: &MotionReading, gravity_estimate: &mut [f64; 3]) -> [f32; HAR_FEATURE_COUNT] {
    let total_acceleration = [
        reading.acceleration_including_gravity_x(),
        reading.acceleration_including_gravity_y(),
        reading.acceleration_including_gravity_z(),
    ];

    for (index, value) in total_acceleration.iter().enumerate() {
        gravity_estimate[index] = GRAVITY_FILTER_ALPHA * gravity_estimate[index] + (1.0 - GRAVITY_FILTER_ALPHA) * value;
    }

    let body_acceleration = [
        total_acceleration[0] - gravity_estimate[0],
        total_acceleration[1] - gravity_estimate[1],
        total_acceleration[2] - gravity_estimate[2],
    ];

    [
        to_g(body_acceleration[0]) as f32,
        to_g(body_acceleration[1]) as f32,
        to_g(body_acceleration[2]) as f32,
        degrees_to_radians(reading.rotation_rate_beta()) as f32,
        degrees_to_radians(reading.rotation_rate_gamma()) as f32,
        degrees_to_radians(reading.rotation_rate_alpha()) as f32,
        to_g(total_acceleration[0]) as f32,
        to_g(total_acceleration[1]) as f32,
    ]
}

/// Convert an angle from degrees to radians.
#[must_use]
pub fn degrees_to_radians(value: f64) -> f64 {
    value * (std::f64::consts::PI / 180.0)
}

/// Convert acceleration in metres per second squared to standard gravity units.
#[must_use]
pub fn to_g(value: f64) -> f64 {
    value / STANDARD_GRAVITY
}
