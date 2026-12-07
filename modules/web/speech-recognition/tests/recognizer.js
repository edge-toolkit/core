let properties = new Map();
let recognizers = [];
let messages = [];
let behavior = "";
let clock = null;
let retries = 0;

function unreadable(message) {
  const get = () => {
    throw new Error(message);
  };
  return { get };
}

function recognitionResults() {
  const results = [];
  results.push(
    Object.assign([{ transcript: "  port  ", confidence: 0.9 }], { isFinal: behavior !== "interim" }),
    Object.assign([{ transcript: " vessel ", confidence: 0.7 }], { isFinal: behavior !== "interim" }),
    Object.assign([{ transcript: "   " }], { isFinal: false }),
  );
  if (behavior === "no-confidence") {
    for (const result of results) delete result[0].confidence;
  }
  if (behavior === "malformed") {
    results.push(Object.assign([{ transcript: 17 }], { isFinal: false }));
    Object.defineProperty(results, "0", unreadable("result unavailable"));
    Object.defineProperty(results[1], "0", unreadable("alternative unavailable"));
    results.push(Object.assign([{ transcript: "safe vessel", confidence: 0.5 }], { isFinal: true }));
  }
  return results;
}

// skipcq: JS-0833 -- browser fixture is an ES module; script-mode parsing is a false positive
export function prepareSpeech(scenario) {
  if (properties.size) resetSpeech();
  behavior = scenario;
  recognizers = [];
  messages = [];
  retries = 0;
  clock = Object.getOwnPropertyDescriptor(Date, "now");
  const keys = ["SpeechRecognition", "webkitSpeechRecognition", "WebSocket", "setTimeout"];
  properties = new Map(keys.map((name) => [name, Object.getOwnPropertyDescriptor(window, name)]));
  document.getElementById("module-output")?.remove();
  const status = document.createElement("textarea");
  status.id = "module-output";
  document.body.append(status);
  document.getElementById("log")?.remove();
  if (scenario !== "no-log") {
    const log = document.createElement("pre");
    log.id = "log";
    document.body.append(log);
  }
  if (scenario === "elapsed") {
    let elapsed = 0;
    Date.now = () => {
      elapsed += 31000;
      return elapsed;
    };
  }
  const later = window.setTimeout.bind(window);
  window.setTimeout = (callback, delay, ...args) => {
    if (scenario === "retry-once" && delay === 1000) {
      retries++;
      return later(callback, 0, ...args);
    }
    return later(callback, delay, ...args);
  };
  class Recognizer {
    constructor() {
      this.started = 0;
      this.stopped = 0;
      recognizers.push(this);
      if (scenario === "missing-start") this.start = undefined;
      if (scenario === "missing-stop") this.stop = undefined;
    }
    start() {
      this.started++;
      queueMicrotask(() => {
        if (behavior === "pending") return;
        if (behavior === "error" || behavior === "generic-error" || (behavior === "retry-once" && this.started === 1)) {
          this.onerror(behavior === "generic-error" ? {} : { error: "not-allowed" });
          this.onerror({ error: "late error" });
        } else if (behavior !== "empty") {
          const results = recognitionResults();
          this.onresult({ results });
          this.onresult({ results });
          this.onresult({ results: [] });
        } else {
          this.onresult({ results: [] });
          this.onresult({});
        }
        this.onend();
      });
    }
    stop() {
      this.stopped++;
      queueMicrotask(() => this.onend?.());
    }
  }
  window.SpeechRecognition = scenario === "prefixed" || scenario === "unsupported" ? undefined : Recognizer;
  window.webkitSpeechRecognition = scenario === "unsupported" ? undefined : Recognizer;
  const BrowserSocket = properties.get("WebSocket").value;
  window.WebSocket = class extends BrowserSocket {
    constructor() {
      super("ws://127.0.0.1:8080/ws");
    }
    send(message) {
      messages.push(JSON.parse(message));
      if (scenario === "send-error" && JSON.parse(message).event?.type === "et.speech.recognition_result") {
        throw new Error("speech event send failed");
      }
      return super.send(message);
    }
  };
}

export function speechState() {
  return JSON.stringify({
    sessions: recognizers.length,
    started: recognizers.map((recognizer) => recognizer.started),
    stopped: recognizers.map((recognizer) => recognizer.stopped),
    settings: recognizers.map(({ lang, interimResults, maxAlternatives }) => ({
      lang,
      interimResults,
      maxAlternatives,
    })),
    messages,
    retries,
    log: document.getElementById("log")?.textContent ?? "",
    status: document.getElementById("module-output").value,
  });
}

export function resetSpeech() {
  for (const [name, descriptor] of properties) {
    if (descriptor) Object.defineProperty(window, name, descriptor);
    else Reflect.deleteProperty(window, name);
  }
  document.getElementById("module-output")?.remove();
  document.getElementById("log")?.remove();
  Object.defineProperty(Date, "now", clock);
  properties.clear();
}
