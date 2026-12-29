//! The GPU probe sets and canvas fingerprints as WASM, for a page to put to the browser's WebGL 2 with
//! [`probe_webgl2`], to each of its WebGPU adapters with [`probe_webgpu`], in `f32` and in `f16`, and to its 2-D canvas
//! with [`probe_canvas`].
#![cfg_attr(feature = "docs", doc = document_features::document_features!())]
#![cfg_attr(
    target_arch = "wasm32",
    expect(
        clippy::future_not_send,
        reason = "a page's WebGPU objects are JavaScript's, which stay on the one thread a page has",
    ),
)]

use et_gpu_probe::Signature;
use et_gpu_probe::native::Gpu;
// rustc links only the crates a crate names, and the coverage build needs et-web's profiler runtime linked.
#[cfg(all(feature = "coverage", target_arch = "wasm32"))]
use et_web as _;
use serde_json::{Value, json};
use wasm_bindgen::prelude::{JsError, JsValue, wasm_bindgen};

mod batch;
mod canvas;
mod targets;
mod webgl1;
mod webgl2;

/// Take both canvas fingerprints, and give back what each answered.
///
/// The answer is JSON text: an object whose `signatures` hold each fingerprint the browser answered the same way
/// every time it was read, as [`probe_webgl2`] gives them, whose `withheld` hold each it answered with noise, by its
/// `interface`, `reason` and `describe` lines, whose `report` says, a line each, how every way the page makes and reads
/// a canvas gave back a scene whose values are all known, and whose `problems` say why one could not be taken at all.
#[wasm_bindgen]
pub fn probe_canvas() -> Result<String, JsError> {
    let mut signatures = Vec::new();
    let mut withheld = Vec::new();
    let mut problems = Vec::new();
    let paths = canvas::read_paths()?;
    for (interface, outcome) in [
        (et_gpu_probe::CANVAS, canvas::scene(&paths)),
        (et_gpu_probe::CANVAS_BROWSERLEAKS, canvas::browserleaks(&paths)),
    ] {
        match outcome {
            Ok(answer) if answer.get("reason").is_some() => withheld.push(answer),
            Ok(answer) => signatures.push(answer),
            Err(problem) => problems.push(format!("{interface}: {problem}")),
        }
    }
    let answer = json!({
        "signatures": signatures,
        "withheld": withheld,
        "report": paths.into_lines(),
        "problems": problems,
    });
    Ok(serde_json::to_string(&answer)?)
}

/// Put every probe set WebGL 2 can run to the browser's WebGL 2, and give back what each answered.
///
/// The answer is JSON text: an object whose `signatures` hold one object a probe set, and whose `problems` say why a
/// set gave nothing. Each signature gives the `interface` the registry files it under, its `results` as `[name, word]`
/// pairs in output order, and its `fingerprint`, `traits` and `describe` lines.
#[wasm_bindgen]
pub fn probe_webgl2() -> Result<String, JsError> {
    let (signatures, problems) = gather([
        ("webgl2-split", webgl2::signature()),
        (et_gpu_probe::WEBGL2_COMBINED, webgl2::combined_signature()),
        ("webgl2-clear", targets::clear_signature()),
        ("webgl2-fixed-function", targets::fixed_function_signature()),
    ]);
    let answer = json!({ "signatures": signatures, "problems": problems });
    Ok(serde_json::to_string(&answer)?)
}

/// Put the probe set to the browser's WebGL 1, a shader a probe and then all in one, and give back what each answered.
///
/// The answer is JSON text as [`probe_webgl2`] gives it. A browser that gives no WebGL 1, or none with highp float in
/// its fragment shaders, answers with one problem saying so.
#[wasm_bindgen]
pub fn probe_webgl1() -> Result<String, JsError> {
    let (signatures, problems) = gather(webgl1::signatures());
    let answer = json!({ "signatures": signatures, "problems": problems });
    Ok(serde_json::to_string(&answer)?)
}

/// Put every probe set to the WebGPU adapter the browser gives for `power` and `fallback`, and give back the answers.
///
/// `power` is a `GPUPowerPreference`, `high-performance` or `low-power`, and `fallback` asks for the browser's fallback
/// adapter, a software renderer, instead. The answer is JSON text as [`probe_webgl2`] gives it, with a `report` beside
/// the signatures: the adapter's description, one `name: value` line each.
#[wasm_bindgen]
pub async fn probe_webgpu(power: &str, fallback: bool) -> Result<String, JsError> {
    let (signatures, report, problems) = match Gpu::open_with(&adapter_options(power, fallback)).await {
        Ok(gpu) => {
            // A set that fails leaves the others answered and submittable, and is reported beside them.
            let (signatures, problems) = gather(gpu.every_set().await);
            (signatures, gpu.report().lines, problems)
        }
        Err(problem) => (Vec::new(), Vec::new(), vec![format!("WebGPU: {problem}")]),
    };
    let answer = json!({ "signatures": signatures, "report": report, "problems": problems });
    Ok(serde_json::to_string(&answer)?)
}

/// How far allocating on the WebGPU adapter the browser gives for `power` and `fallback` goes before it refuses.
///
/// The walk holds no more than `cap_mib` mebibytes at once, and frees it all when it ends. The answer is JSON text:
/// an object whose `bytes` is how much was held when the walk stopped, `refused` whether the browser refused it rather
/// than the walk reaching `cap_mib`, and `problems` why there was no walk. A page reaches nothing beneath WebGPU, so
/// this is the one figure a page can give of a GPU's memory.
#[wasm_bindgen]
pub async fn probe_memory(power: &str, fallback: bool, cap_mib: u32) -> Result<String, JsError> {
    let cap = u64::from(cap_mib) << 20_u32;
    let walked = match Gpu::open_with(&adapter_options(power, fallback)).await {
        Ok(gpu) => gpu.walk_memory(cap).await,
        Err(problem) => Err(problem),
    };
    let answer = match walked {
        Ok(walk) => json!({ "bytes": walk.bytes, "refused": walk.refused, "problems": [] }),
        Err(problem) => json!({ "problems": [format!("WebGPU memory: {problem}")] }),
    };
    Ok(serde_json::to_string(&answer)?)
}

/// GPU memory a page is holding: the buffers stay allocated until this is dropped in JavaScript.
///
/// [`exhaust_memory`] fills the GPU and returns the hold; keeping it in a variable holds the memory, and freeing it
/// (`hold.free()`) releases it. The fill reports each step to the page as it climbs, so the page shows the memory
/// rising and leaves a trail that survives the step that crashes the tab.
#[wasm_bindgen]
pub struct MemoryHold {
    /// The fill whose buffers this hold keeps alive.
    fill: et_gpu_probe::native::MemoryFill,
}

#[wasm_bindgen]
impl MemoryHold {
    /// The mebibytes the hold is keeping allocated.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn mib(&self) -> u32 {
        u32::try_from(self.fill.bytes() >> 20_u32).unwrap_or(u32::MAX)
    }

    /// Whether the browser refused more, rather than the hold reaching the bound it was given.
    #[wasm_bindgen(getter)]
    #[must_use]
    #[expect(clippy::missing_const_for_fn, reason = "a #[wasm_bindgen] method cannot be const")]
    pub fn refused(&self) -> bool {
        self.fill.refused()
    }

    /// How many buffers the hold is keeping.
    #[wasm_bindgen(getter)]
    #[must_use]
    #[expect(clippy::missing_const_for_fn, reason = "a #[wasm_bindgen] method cannot be const")]
    pub fn buffers(&self) -> usize {
        self.fill.buffers()
    }

    /// The device's reason for refusing more, where the browser refused; absent where the hold reached its bound.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn reason(&self) -> Option<String> {
        self.fill.reason().map(str::to_owned)
    }
}

/// Fill the WebGPU adapter's memory and hold it, to stress the device, telling `on_step` how far it has climbed.
///
/// `power` is a `GPUPowerPreference`, `high-performance` or `low-power`; `fallback` asks for the browser's software
/// adapter. `cap_mib` bounds how much is held, in mebibytes, and 0 means no bound: the fill then grows until the
/// browser refuses. With `dirty`, each buffer is filled with non-compressible data rather than zeros, so a browser
/// that compresses memory reaches its real limit sooner. `on_step` is called after each buffer with the mebibytes held
/// and how many buffers that is, so the page can show the climb and post it where it survives a crash. It returns a
/// [`MemoryHold`] the page keeps in a variable to hold the memory, or throws the reason there was no fill.
#[wasm_bindgen]
pub async fn exhaust_memory(
    power: &str,
    fallback: bool,
    cap_mib: u32,
    dirty: bool,
    on_step: &js_sys::Function,
) -> Result<MemoryHold, JsError> {
    let cap = if cap_mib == 0 {
        u64::MAX
    } else {
        u64::from(cap_mib) << 20_u32
    };
    let gpu = match Gpu::open_with(&adapter_options(power, fallback)).await {
        Ok(gpu) => gpu,
        Err(problem) => return Err(memory_error(&problem)),
    };
    let step = |bytes: u64, count: usize| {
        let mib = u32::try_from(bytes >> 20_u32).unwrap_or(u32::MAX);
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        let called: Result<JsValue, JsValue> = on_step.call2(
            &JsValue::NULL,
            &JsValue::from_f64(f64::from(mib)),
            &JsValue::from_f64(f64::from(count)),
        );
        // A page's step handler does not throw; if it ever did, the fill still holds, so the throw is dropped.
        let _reported = called;
    };
    match gpu.fill_memory(cap, dirty, step).await {
        Ok(fill) => Ok(MemoryHold { fill }),
        Err(problem) => Err(memory_error(&problem)),
    }
}

/// A WebGPU memory failure as a JavaScript error the page can show.
fn memory_error(problem: &dyn core::fmt::Display) -> JsError {
    JsError::new(&format!("WebGPU memory: {problem}"))
}

/// The adapter request for `power`, a `GPUPowerPreference`, asking for the browser's fallback adapter if `fallback`.
fn adapter_options(power: &str, fallback: bool) -> wgpu::RequestAdapterOptions<'static, 'static> {
    let power_preference = match power {
        "high-performance" => wgpu::PowerPreference::HighPerformance,
        "low-power" => wgpu::PowerPreference::LowPower,
        _ => wgpu::PowerPreference::None,
    };
    wgpu::RequestAdapterOptions {
        power_preference,
        force_fallback_adapter: fallback,
        compatible_surface: None,
    }
}

/// What a page shows of each set in `measured` that answered, and why each that did not gave nothing.
///
/// A set that answered is given by the `interface` it was measured through, its `results` as `[name, word]` pairs, and
/// its `fingerprint`, `traits` and `describe` lines.
fn gather<Problem, Sets>(measured: Sets) -> (Vec<Value>, Vec<String>)
where
    Problem: core::fmt::Display,
    Sets: IntoIterator<Item = (&'static str, Result<Signature, Problem>)>,
{
    let mut signatures = Vec::new();
    let mut problems = Vec::new();
    for (interface, outcome) in measured {
        match outcome {
            Ok(signature) => signatures.push(json!({
                "interface": interface,
                "results": signature.results(),
                "fingerprint": signature.fingerprint(),
                "traits": signature.traits(),
                "describe": signature.describe(),
            })),
            Err(problem) => problems.push(format!("{interface}: {problem}")),
        }
    }
    (signatures, problems)
}
