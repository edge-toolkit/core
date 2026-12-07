let original = new Map();
let camera = null;
let source = null;
let calls = 0;
let options = null;
let intervals = new Map();
let timeouts = [];
let frames = [];
let mode = "";
let deadlines = [];
let metadataReady = true;
let metadataScheduled = false;
let metadataWaits = 0;

function FaceTensor(elementType, values, dimensions) {
  if (elementType !== "float32" || dimensions.join() !== "1,608,640,3") {
    throw new Error("incorrect face tensor layout");
  }
  this.data = values;
}

function prepareElements() {
  for (const id of ["video-preview", "video-output-canvas", "module-output", "log"]) {
    const tag = id === "video-preview" ? "video" : id === "video-output-canvas" ? "canvas" : "textarea";
    document.getElementById(id)?.remove();
    document.body.append(Object.assign(document.createElement(tag), { id, hidden: true }));
  }
}

function videoDimension(video, portrait, landscape) {
  if (!metadataReady && video.srcObject !== null && !metadataScheduled) {
    metadataScheduled = true;
    timeouts.push(
      original.get("setTimeout").value.call(
        window,
        () => {
          metadataReady = true;
        },
        10,
      ),
    );
  }
  if (!metadataReady || mode === "no-metadata" || mode === "not-ready") return 0;
  return mode === "portrait" ? portrait : landscape;
}

function verifyRuntime(modelPath, sessionOptions) {
  const wasm = window.ort.env.wasm;
  const threaded = window.crossOriginIsolated && "SharedArrayBuffer" in window;
  if (wasm.numThreads !== (threaded ? 0 : 1)) throw new Error("incorrect runtime thread configuration");
  const base = "/modules/onnxruntime-web/dist/ort-wasm-simd-threaded";
  if (wasm.wasmPaths.mjs !== `${base}.mjs` || wasm.wasmPaths.wasm !== `${base}.wasm`) {
    throw new Error("incorrect runtime asset paths");
  }
  if (!modelPath.endsWith(".onnx") || sessionOptions.executionProviders.join() !== "wasm") {
    throw new Error("incorrect model session configuration");
  }
}

function prepareCamera() {
  const video = document.getElementById("video-preview");
  Object.defineProperty(video, "videoWidth", { get: () => videoDimension(video, 480, 640) });
  Object.defineProperty(video, "videoHeight", { get: () => videoDimension(video, 640, 480) });
  video.play = () => {
    if (mode === "legacy-play") return undefined;
    return mode === "play-error" ? Promise.reject(new Error("autoplay denied")) : Promise.resolve();
  };
  source = document.createElement("canvas");
  source.width = 640;
  source.height = 480;
  const context = source.getContext("2d");
  context.fillStyle = "rgb(20, 40, 60)";
  context.fillRect(0, 0, 640, 480);
  camera = source.captureStream(0);
  navigator.mediaDevices.getUserMedia = async (constraints) => {
    options = constraints;
    if (mode === "denied") throw new Error("camera denied");
    if (camera.getVideoTracks()[0].readyState === "ended") camera = source.captureStream(0);
    return camera;
  };
  CanvasRenderingContext2D.prototype.drawImage = function drawFrame(image, ...args) {
    return original.get("drawImage").call(this, image === video ? source : image, ...args);
  };
  return video;
}

// skipcq: JS-0833 -- browser fixture is an ES module; script-mode parsing is a false positive
export function installFace(scenario) {
  if (original.size) restoreFace();
  mode = scenario;
  intervals = new Map();
  timeouts = [];
  calls = 0;
  frames = [];
  deadlines = [];
  metadataReady = scenario !== "delayed-metadata";
  metadataScheduled = false;
  metadataWaits = 0;
  const keys = ["ort", "WebSocket", "setInterval", "clearInterval", "setTimeout", "clearTimeout"];
  original = new Map(keys.map((key) => [key, Object.getOwnPropertyDescriptor(window, key)]));
  original.set("getUserMedia", Object.getOwnPropertyDescriptor(navigator.mediaDevices, "getUserMedia"));
  original.set("drawImage", Object.getOwnPropertyDescriptor(CanvasRenderingContext2D.prototype, "drawImage").value);
  original.set("Reflect.set", Reflect.set);
  Reflect.set = (target, key, value, ...rest) => {
    if (mode === `reject-${key}`) throw new Error(`runtime rejected ${key}`);
    return original.get("Reflect.set")(target, key, value, ...rest);
  };
  prepareElements();
  const video = prepareCamera();
  const NativeSocket = original.get("WebSocket").value;
  window.WebSocket = class extends NativeSocket {
    constructor() {
      super("ws://127.0.0.1:8080/ws");
    }
    send(value) {
      frames.push(JSON.parse(value));
      if (mode === "send-error" && JSON.parse(value).event?.type === "et.face_detection.inference") {
        throw new Error("face event send failed");
      }
      super.send(value);
    }
  };
  window.setInterval = (callback, delay) => {
    if (mode === `timer-error-${delay}`) throw new Error(`timer rejected ${delay}`);
    intervals.set(delay, callback);
    return delay;
  };
  window.clearInterval = (id) => intervals.delete(id);
  const later = original.get("setTimeout").value.bind(window);
  window.setTimeout = (callback, delay, ...args) => {
    if (mode === `timer-error-${delay}`) throw new Error(`timer rejected ${delay}`);
    const metadataMode = mode === "no-metadata" || mode === "delayed-metadata";
    const quickMetadata = video.srcObject !== null && delay === 100 && metadataMode;
    if (quickMetadata && mode === "delayed-metadata") metadataWaits++;
    const handle = later(callback, quickMetadata ? 0 : delay, ...args);
    if (delay === 30000) {
      deadlines.push({ handle, callback, active: true });
      timeouts.push(handle);
    }
    return handle;
  };
  window.clearTimeout = (handle) => {
    for (const timer of deadlines) {
      if (timer.handle === handle) timer.active = false;
    }
    original.get("clearTimeout").value.call(window, handle);
  };
  window.ort = {
    env: { wasm: {} },
    Tensor: FaceTensor,
    InferenceSession: {
      async create(modelPath, sessionOptions) {
        verifyRuntime(modelPath, sessionOptions);
        if (mode === "load-error") throw new Error("model failed to load");
        return {
          inputNames: ["input"],
          outputNames: mode === "few-outputs" ? ["loc"] : ["loc", "conf", "landm"],
          async run(feeds) {
            calls++;
            if (mode === "inference-error") throw new Error("model execution failed");
            if (feeds.input.data[0] !== -44 || feeds.input.data[1] !== -77 || feeds.input.data[2] !== -103) {
              throw new Error("incorrect BGR preprocessing");
            }
            let count = 0;
            for (const step of [8, 16, 32]) count += Math.ceil(608 / step) * Math.ceil(640 / step) * 2;
            if (mode === "wrong-priors") count = 1;
            const loc = new Float32Array(mode === "bad-shape" ? 0 : count * 4);
            const conf = new Float32Array(count * 2);
            const landm = new Float32Array(count * 10);
            if (mode !== "empty") conf[1] = 10;
            if (mode === "overlapping") {
              conf[3] = 8;
              loc[6] = -Math.log(2) / 0.2;
              loc[7] = -Math.log(2) / 0.2;
              conf[count * 2 - 1] = 9;
            }
            return { loc: { data: loc }, conf: { data: conf }, landm: { data: landm } };
          },
        };
      },
    },
  };
  if (mode === "missing-video") video.remove();
  if (mode === "no-log") document.getElementById("log").remove();
  if (mode === "missing-environment") window.ort.env.wasm = undefined;
  if (mode === "missing-runtime") window.ort = undefined;
}

export function expireFace() {
  expireFaceAt(deadlines.length - 1);
}

export function expireFaceAt(index) {
  const timer = deadlines[index];
  if (!timer) throw new Error("module deadline was not installed");
  const active = timer.active;
  window.clearTimeout(timer.handle);
  if (active) timer.callback();
}

export function changeFaceMode(value) {
  mode = value;
}

export function tickFace(render) {
  const callback = intervals.get(render ? 60 : 750);
  if (!callback) throw new Error("module interval was not installed");
  callback();
}

export function faceEvidence() {
  const track = camera.getVideoTracks()[0].readyState;
  return JSON.stringify({
    calls,
    frames,
    options,
    metadataWaits,
    intervals: intervals.size,
    track,
    videoHidden: document.getElementById("video-preview")?.hidden,
    canvasHidden: document.getElementById("video-output-canvas")?.hidden,
    status: document.getElementById("module-output").value,
  });
}

export function restoreFace() {
  Reflect.set = original.get("Reflect.set");
  for (const handle of timeouts) window.clearTimeout(handle);
  for (const track of camera.getTracks()) track.stop();
  CanvasRenderingContext2D.prototype.drawImage = original.get("drawImage");
  const media = original.get("getUserMedia");
  if (media) Object.defineProperty(navigator.mediaDevices, "getUserMedia", media);
  else Reflect.deleteProperty(navigator.mediaDevices, "getUserMedia");
  for (const key of ["ort", "WebSocket", "setInterval", "clearInterval", "setTimeout", "clearTimeout"]) {
    const descriptor = original.get(key);
    if (descriptor) Object.defineProperty(window, key, descriptor);
    else Reflect.deleteProperty(window, key);
  }
  for (const id of ["video-preview", "video-output-canvas", "module-output", "log"]) {
    document.getElementById(id)?.remove();
  }
  original.clear();
}
