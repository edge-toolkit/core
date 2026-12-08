let saved = new Map();
let sampling = 0;
let sockets = [];
let predictions = 0;
let feeds = [];
let listeners = new Set();

function HarTensor(type, data, dims) {
  Object.assign(this, { type, data, dims });
}

function permissions(mode) {
  const requestPermission = () => {
    if (mode === "permission-error") return Promise.reject(new Error("permission prompt failed"));
    return Promise.resolve(mode === "denied" ? "denied" : "granted");
  };
  const sensor = { requestPermission };
  window.DeviceMotionEvent = mode === "unsupported" ? undefined : sensor;
  window.DeviceOrientationEvent = ["unsupported", "motion-only"].includes(mode) ? undefined : sensor;
}

// skipcq: JS-0833 -- browser fixture is an ES module; script-mode parsing is a false positive
export function installHar(mode) {
  if (saved.size) restoreHar();
  const sensorKeys = ["DeviceMotionEvent", "DeviceOrientationEvent"];
  const browserKeys = ["ort", "WebSocket", "setTimeout", "addEventListener", "removeEventListener"];
  saved = new Map([...sensorKeys, ...browserKeys].map((key) => [key, Object.getOwnPropertyDescriptor(window, key)]));
  const add = window.addEventListener.bind(window);
  const remove = window.removeEventListener.bind(window);
  listeners = new Set();
  window.addEventListener = (type, callback, ...options) => {
    if (type === "devicemotion" || type === "deviceorientation") listeners.add(callback);
    if (mode === "no-motion" && type === "devicemotion") return;
    add(type, callback, ...options);
  };
  window.removeEventListener = (type, callback, ...options) => {
    listeners.delete(callback);
    remove(type, callback, ...options);
  };
  sockets = [];
  predictions = 0;
  feeds = [];
  for (const id of ["module-output", "sensor-output", "log"]) {
    document.getElementById(id)?.remove();
    const element = document.createElement(id === "log" ? "pre" : "textarea");
    element.id = id;
    document.body.append(element);
  }
  permissions(mode);
  const Socket = saved.get("WebSocket").value;
  window.WebSocket = class extends Socket {
    constructor() {
      super("ws://127.0.0.1:8080/ws");
      sockets.push(this);
    }
    send(value) {
      if (mode === "send-error" && JSON.parse(value).event?.type === "et.har.class_changed") {
        throw new Error("HAR event send failed");
      }
      super.send(value);
    }
  };
  const timeout = saved.get("setTimeout").value.bind(window);
  window.setTimeout = (callback, delay, ...args) => {
    const accelerated = delay === 20 || (mode === "no-motion" && delay === 100);
    return timeout(callback, accelerated ? 0 : delay, ...args);
  };
  window.ort = {
    env: { wasm: {} },
    Tensor: HarTensor,
    InferenceSession: {
      async create() {
        if (mode === "model-error") throw new Error("model unavailable");
        return {
          inputNames: ["features", "raw"],
          outputNames: ["scores"],
          async run(values) {
            if (mode === "inference-error") throw new Error("inference failed");
            feeds.push(
              Object.fromEntries(
                Object.entries(values).map(([key, tensor]) => [
                  key,
                  {
                    dims: tensor.dims,
                    length: tensor.data.length,
                    finite: Array.from(tensor.data).every(Number.isFinite),
                  },
                ]),
              ),
            );
            const data = new Float32Array(mode === "empty-output" ? 0 : 4);
            if (data.length) data[[0, 0, 1, 2][Math.min(predictions, 3)]] = 1;
            predictions++;
            return { scores: { data } };
          },
        };
      },
    },
  };
  if (mode === "missing-runtime") window.ort = undefined;
  if (mode === "missing-environment") window.ort.env.wasm = undefined;
  const sampled = ["workflow", "inference-error", "empty-output", "send-error", "no-log"];
  if (sampled.includes(mode)) {
    sampling = window.setInterval(() => emitHar(false), 10);
  }
  if (mode === "no-log") document.getElementById("log").remove();
}

export function emitHar(empty) {
  const orientation = new Event("deviceorientation");
  const motion = new Event("devicemotion");
  if (!empty) {
    Object.assign(orientation, { alpha: 10, beta: -20, gamma: 30, absolute: true });
    const acceleration = vector(1, 2, 3);
    const accelerationIncludingGravity = vector(4, 5, 9.80665);
    const rotationRate = { alpha: 90, beta: 180, gamma: -90 };
    Object.assign(motion, { acceleration, accelerationIncludingGravity, rotationRate, interval: 20 });
  }
  window.dispatchEvent(orientation);
  window.dispatchEvent(motion);
}

function vector(first, second, third) {
  const fields = ["x", "y", "z"];
  const values = [first, second, third];
  return Object.fromEntries(fields.map((field, index) => [field, values[index]]));
}

export function harEvidence() {
  return JSON.stringify({
    predictions,
    feeds,
    status: document.getElementById("module-output").value,
    readings: document.getElementById("sensor-output").value,
    log: document.getElementById("log")?.textContent ?? "",
    listeners: listeners.size,
    closed: sockets.every((socket) => socket.readyState === WebSocket.CLOSED),
  });
}

export function restoreHar() {
  window.clearInterval(sampling);
  for (const callback of listeners) {
    window.removeEventListener("devicemotion", callback);
    window.removeEventListener("deviceorientation", callback);
  }
  for (const socket of sockets) socket.close();
  for (const [key, descriptor] of saved) {
    if (descriptor) Object.defineProperty(window, key, descriptor);
    else Reflect.deleteProperty(window, key);
  }
  for (const id of ["module-output", "sensor-output", "log"]) document.getElementById(id)?.remove();
  saved.clear();
}
