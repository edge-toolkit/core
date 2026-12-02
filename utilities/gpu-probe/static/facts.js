// What the browser says about itself and the machine it runs on, read from every Web API that says something useful
// without asking the visitor's permission, before any probe runs. Each fact keeps the API it came from, so where two
// sources disagree the page can say which said what. From the facts comes the identity the browser reports: its name,
// version and engine, the system, the CPU, the GPU and the device, which the probes' signatures are then compared
// with. Nothing here is sent anywhere: the facts are shown, and go only into a submission the visitor chooses to send.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import { angleParts, browserMajorOf, gpuModelOf } from "/propose.js";

// The high-entropy hints named, which only Chromium gives; elsewhere nothing.
const highEntropy = async (names) => {
  try {
    return (await navigator.userAgentData?.getHighEntropyValues?.(names)) ?? null;
  } catch {
    return null;
  }
};

// The value `read` gives, or `fallback` where reading it throws, as an API a browser lacks or forbids does.
const safely = (read, fallback = "") => {
  try {
    const value = read();
    return value === undefined || value === null ? fallback : value;
  } catch {
    return fallback;
  }
};

// The brands a Chromium browser names its maker's product by, each with the registry's name for it.
const branded = [
  ["Google Chrome", "chrome"],
  ["Microsoft Edge", "edge"],
  ["Opera", "opera"],
];

// The registry's name and version for a Chromium browser, from its brands, or null for a browser that names none.
// One that embeds Chromium, such as an Electron app, names only Chromium there, and its own product just before Chrome
// in the user agent, which the version then carries.
const chromiumOf = (agent, versions, chrome) => {
  for (const [brand, name] of branded) {
    if (versions.has(brand)) return [name, versions.get(brand)];
  }
  if (!versions.has("Chromium")) return null;
  const host = agent.match(/\) ([A-Za-z]+)\/([\d.]+) Chrome\//);
  return ["chromium", host ? `${host[1]} ${host[2]} (Chromium ${chrome})` : chrome];
};

// The registry's name and version for a browser, from the token its user agent names it by.
const namedOf = (agent) => {
  const named = [
    ["samsung-internet", /SamsungBrowser\/([\d.]+)/],
    // Edge names itself `Edg` on the desktop, `EdgA` on Android and `EdgiOS` on iOS, beside a Chrome or Safari token,
    // so it is matched before those.
    ["edge", /Edg(?:A|iOS)?\/([\d.]+)/],
    ["firefox", /Firefox\/([\d.]+)/],
    ["chrome", /Chrome\/([\d.]+)/],
    // On iOS every browser is WebKit, and Chrome and Firefox name themselves by these tokens instead.
    ["chrome", /CriOS\/([\d.]+)/],
    ["firefox", /FxiOS\/([\d.]+)/],
    ["safari", /Version\/([\d.]+).*Safari/],
  ];
  for (const [name, pattern] of named) {
    const match = agent.match(pattern);
    if (match) return [name, match[1]];
  }
  return ["unknown", ""];
};

// The registry's name for the browser, and its full version, from what it says it is.
// A Chromium browser names itself in its brands, and gives its full version only through the high-entropy hints.
// One that withholds them still names itself in its low-entropy brands: one embedding Chromium, naming no maker's
// product there, is then known by them, with the version its user agent's Chrome token gives, while a maker's product
// is named by its user agent's own token, which carries that product's version.
export const browserOf = async (agent) => {
  const hints = await highEntropy(["fullVersionList"]);
  const given = agent.match(/Chrome\/([\d.]+)/)?.[1] ?? "";
  const listed = (hints?.fullVersionList ?? []).map((brand) => [brand.brand, brand.version]);
  const brands = (navigator.userAgentData?.brands ?? []).map((brand) => brand.brand);
  const embedded = brands.includes("Chromium") && !branded.some(([brand]) => brands.includes(brand));
  const withheld = embedded ? [["Chromium", given]] : [];
  const versions = new Map(listed.length ? listed : withheld);
  const chrome = versions.get("Chromium") ?? given;
  if (navigator.brave) return ["brave", chrome];
  return chromiumOf(agent, versions, chrome) ?? namedOf(agent);
};

// An iPhone's agent says "like Mac OS X", and an iPad's since iPadOS 13 is a Mac's outright; only a touch screen tells
// that iPad from a Mac, which has none.
export const isIos = (agent) =>
  /iPhone|iPad|iPod/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);

// Chrome on an Android tablet asks for sites' desktop pages by default, and then reports desktop Linux in its agent
// and its client hints alike, as a Galaxy Tab S10 Plus's Chrome 152 does: `X11; Linux x86_64`, platform `Linux`, no
// model. Its `navigator.platform` stays `Linux armv81`, the one Chrome on Android gives, where desktop Linux on ARM
// gives `Linux aarch64`.
const isAndroid = (agent) => /Android/.test(agent) || navigator.platform === "Linux armv81";

// Each system the registry names, by how a user agent shows it, in the order they are tried: an iPad's agent can say
// Macintosh, and Android's says Linux.
const systems = [
  ["android", isAndroid],
  ["windows", (agent) => /Windows/.test(agent)],
  ["ios", isIos],
  ["macos", (agent) => /Mac OS X/.test(agent)],
  ["linux", (agent) => /Linux/.test(agent)],
];

export const systemOf = (agent) => systems.find(([, shows]) => shows(agent))?.[0] ?? "unknown";

// Only Chromium says which CPU it runs on; everywhere else the field is left for the person submitting. On Android it
// names none, and on a tablet asking for desktop pages it names a desktop's x86, so none is taken there.
export const architectureOf = async () => {
  if (isAndroid(navigator.userAgent)) return "unknown";
  const hints = await highEntropy(["architecture", "bitness"]);
  if (hints?.bitness !== "64") return "unknown";
  return { x86: "x86_64", arm: "aarch64" }[hints.architecture] ?? "unknown";
};

// The name of the Windows release whose platform version is `version`: Windows 11 counts from 13 and Windows 10 from 1.
const windowsRelease = (version) => {
  const major = Number.parseInt(version, 10);
  if (major >= 13) return "11";
  return major >= 1 ? "10" : "";
};

// The device's model and the system's version, which only Chromium says, and on Android alone the model: a code such
// as SM-G973F, which a person can name the phone from. Windows gives its version as a number, so it is given as the
// name of the release instead.
export const systemHintsOf = async () => {
  const hints = (await highEntropy(["model", "platformVersion"])) ?? {};
  const model = hints.model ?? "";
  const version = hints.platformVersion ?? "";
  const windows = navigator.userAgentData?.platform?.startsWith("Windows");
  return { model, version: windows ? windowsRelease(version) : version };
};

// The engine the browser draws with, from what only that engine has, whatever the user agent claims: Gecko's own CSS
// property, Blink's `window.chrome` and client hints, and WebKit's gesture events, which Safari alone has.
const engineByFeature = () => {
  if (safely(() => CSS.supports("-moz-appearance", "none"), false)) return "Gecko";
  if (window.chrome || navigator.userAgentData) return "Blink";
  if ("GestureEvent" in window || (/AppleWebKit/.test(navigator.userAgent) && !/Chrome/.test(navigator.userAgent))) {
    return "WebKit";
  }
  return "";
};

// The engine the user agent names, for comparing with the engine the features show.
const engineByAgent = (agent, os) => {
  if (os === "ios") return "WebKit";
  if (/Firefox\//.test(agent)) return "Gecko";
  if (/Chrome\/|CriOS\//.test(agent)) return "Blink";
  if (/AppleWebKit\//.test(agent)) return "WebKit";
  return "";
};

// The GPU a WebGL context of `kind` reports: its vendor and renderer as given to any page, the unmasked ones where the
// browser gives them, its versions, and the limits that differ between GPUs. Null where the browser offers no such
// context.
const webglFacts = (kind) => {
  const context = safely(() => document.createElement("canvas").getContext(kind), null);
  if (!context) return null;
  const debug = safely(() => context.getExtension("WEBGL_debug_renderer_info"), null);
  const read = (name) => safely(() => context.getParameter(name), "");
  const precision = safely(() => context.getShaderPrecisionFormat(context.FRAGMENT_SHADER, context.HIGH_FLOAT), null);
  const facts = {
    vendor: String(read(context.VENDOR)),
    renderer: String(read(context.RENDERER)),
    unmaskedVendor: debug ? String(read(debug.UNMASKED_VENDOR_WEBGL)) : "",
    unmaskedRenderer: debug ? String(read(debug.UNMASKED_RENDERER_WEBGL)) : "",
    version: String(read(context.VERSION)),
    shadingLanguage: String(read(context.SHADING_LANGUAGE_VERSION)),
    maxTextureSize: String(read(context.MAX_TEXTURE_SIZE)),
    maxRenderbufferSize: String(read(context.MAX_RENDERBUFFER_SIZE)),
    maxViewportDims: Array.from(read(context.MAX_VIEWPORT_DIMS) || []).join(" x "),
    maxVertexUniformVectors: String(read(context.MAX_VERTEX_UNIFORM_VECTORS)),
    highFloatPrecision: precision ? `${precision.precision} bits, range 2^${precision.rangeMax}` : "",
    extensions: String(safely(() => context.getSupportedExtensions(), []).length),
  };
  safely(() => context.getExtension("WEBGL_lose_context")?.loseContext());
  return facts;
};

// The limits of a WebGPU adapter that differ between GPUs, by name.
const adapterLimits = ["maxBufferSize", "maxStorageBufferBindingSize", "maxComputeWorkgroupStorageSize"];

// The WebGPU adapter a power preference gives: everything its info says, how many features it has and whether it has
// `shader-f16`, and its main limits. Null where the browser gives none. The adapter is only looked at, never opened.
const webgpuFacts = async (options) => {
  if (!navigator.gpu) return null;
  const adapter = await navigator.gpu.requestAdapter(options).catch(() => null);
  if (!adapter) return null;
  const info = adapter.info ?? {};
  const limits = adapterLimits.map((name) => `${name} ${adapter.limits?.[name] ?? ""}`).join(", ");
  return {
    vendor: info.vendor ?? "",
    architecture: info.architecture ?? "",
    device: info.device ?? "",
    description: info.description ?? "",
    subgroups: info.subgroupMinSize ? `${info.subgroupMinSize} to ${info.subgroupMaxSize}` : "",
    fallback: Boolean(info.isFallbackAdapter),
    features: adapter.features ? String(adapter.features.size) : "",
    f16: adapter.features?.has?.("shader-f16") ? "yes" : "no",
    limits,
  };
};

// The first media query of `queries` that matches, by the value it names, or "".
const firstMatching = (queries) => queries.find(([query]) => safely(() => matchMedia(query).matches, false))?.[1] ?? "";

// Whether the browser decodes `codec` at `height` lines, and whether it does so power-efficiently, as Media
// Capabilities says. Power efficiency usually means a hardware decoder, but the API promises only the power.
const decoding = async (codec, height) => {
  const width = Math.round((height * 16) / 9);
  const video = { contentType: codec, width, height, bitrate: 8000000, framerate: 30 };
  const info = await navigator.mediaCapabilities?.decodingInfo({ type: "file", video }).catch(() => null);
  if (!info) return "";
  if (!info.supported) return "no";
  return info.powerEfficient ? "yes, power-efficiently" : "yes, not power-efficiently";
};

// The video formats asked about, each a decoding a GPU generation may or may not do in hardware.
const codecs = [
  ["AV1", "video/mp4; codecs=av01.0.08M.08"],
  ["HEVC", "video/mp4; codecs=hvc1.1.6.L120.90"],
  ["VP9", "video/webm; codecs=vp09.00.40.08"],
  ["H.264", "video/mp4; codecs=avc1.640028"],
];

// The audio output's rate and channels. An AudioContext made without a gesture starts suspended, which is enough to
// read these, and is closed at once.
const audioFacts = async () => {
  const Context = window.AudioContext ?? window.webkitAudioContext;
  if (!Context) return null;
  const context = safely(() => new Context(), null);
  if (!context) return null;
  const facts = {
    sampleRate: String(context.sampleRate),
    channels: String(context.destination?.maxChannelCount ?? ""),
    baseLatency: context.baseLatency ? `${(context.baseLatency * 1000).toFixed(1)} ms` : "",
  };
  await context.close?.().catch(() => undefined);
  return facts;
};

// The hardware APIs the browser offers, by whether each object exists; none is called, so nothing asks permission.
const hardwareApis = [
  ["Web Bluetooth", () => navigator.bluetooth],
  ["WebUSB", () => navigator.usb],
  ["WebHID", () => navigator.hid],
  ["Web Serial", () => navigator.serial],
  ["WebNN", () => navigator.ml],
  ["Keyboard map", () => navigator.keyboard],
  ["Battery status", () => "getBattery" in navigator],
  ["Gamepads", () => "getGamepads" in navigator],
  ["Generic sensors", () => window.Accelerometer],
  ["WebXR", () => navigator.xr],
];

// The storage quota the browser gives the page, which is far smaller in a private window.
const quotaOf = async () => {
  const estimate = await navigator.storage?.estimate?.().catch(() => null);
  return estimate?.quota ? `${Math.round(estimate.quota / 2 ** 30)} GiB` : "";
};

// One fact: what it is, its value, and the API it came from. A fact with no value is left out of the table.
const fact = (name, value, source) => {
  const given = value === undefined || value === null ? "" : String(value);
  return { name, value: given, source };
};

// The facts about the browser and the system it runs on.
const browserGroup = async (agent) => {
  const [browser, version] = await browserOf(agent);
  const hints = await highEntropy(["platform", "platformVersion", "architecture", "bitness", "model", "formFactors"]);
  const brands = (navigator.userAgentData?.brands ?? []).map((brand) => `${brand.brand} ${brand.version}`).join(", ");
  const os = systemOf(agent);
  return {
    browser,
    version,
    os,
    facts: [
      fact("Browser", `${browser} ${version}`.trim(), "user agent and client hints"),
      fact("Engine, by its features", engineByFeature(), "CSS.supports, window.chrome, GestureEvent"),
      fact("Engine, by its user agent", engineByAgent(agent, os), "navigator.userAgent"),
      fact("Brands", brands, "navigator.userAgentData.brands"),
      fact("System", os, "navigator.userAgent"),
      fact("System version", hints?.platformVersion, "client hints platformVersion"),
      fact("Platform", hints?.platform ?? navigator.platform, "client hints platform, or navigator.platform"),
      fact("Mobile", navigator.userAgentData ? String(navigator.userAgentData.mobile) : "", "navigator.userAgentData"),
      fact("Form factors", (hints?.formFactors ?? []).join(", "), "client hints formFactors"),
      fact("Model", hints?.model, "client hints model"),
      fact("User agent", agent, "navigator.userAgent"),
    ],
  };
};

// The facts about the CPU and memory.
const cpuGroup = async () => {
  const hints = await highEntropy(["architecture", "bitness"]);
  const heap = performance.memory?.jsHeapSizeLimit;
  return [
    fact("Architecture", await architectureOf(), "client hints architecture and bitness"),
    fact("Architecture as given", hints ? `${hints.architecture} ${hints.bitness}-bit` : "", "client hints"),
    fact("Logical cores", navigator.hardwareConcurrency, "navigator.hardwareConcurrency"),
    fact("Memory", navigator.deviceMemory ? `at least ${navigator.deviceMemory} GB` : "", "navigator.deviceMemory"),
    fact("Script heap limit", heap ? `${Math.round(heap / 2 ** 20)} MiB` : "", "performance.memory"),
  ];
};

// The facts a WebGL context `gl` gives about the GPU, each named after `title`, or that there is none.
const glFactsOf = (title, gl) => {
  if (!gl) return [fact(title, "not offered", "canvas.getContext")];
  return [
    fact(`${title} renderer`, gl.unmaskedRenderer || `${gl.renderer} (masked)`, "WEBGL_debug_renderer_info"),
    fact(`${title} vendor`, gl.unmaskedVendor || gl.vendor, "WEBGL_debug_renderer_info"),
    fact(`${title} version`, gl.version, "VERSION"),
    fact(`${title} shading language`, gl.shadingLanguage, "SHADING_LANGUAGE_VERSION"),
    fact(`${title} largest texture`, gl.maxTextureSize, "MAX_TEXTURE_SIZE"),
    fact(`${title} largest viewport`, gl.maxViewportDims, "MAX_VIEWPORT_DIMS"),
    fact(`${title} vertex uniform vectors`, gl.maxVertexUniformVectors, "MAX_VERTEX_UNIFORM_VECTORS"),
    fact(`${title} high float precision`, gl.highFloatPrecision, "getShaderPrecisionFormat"),
    fact(`${title} extensions`, gl.extensions, "getSupportedExtensions"),
  ];
};

// The facts a WebGPU adapter gives about the GPU, each named after `title`, or why there is none.
const adapterFactsOf = (title, adapter) => {
  if (!adapter) return [fact(title, navigator.gpu ? "no adapter" : "not offered", "navigator.gpu.requestAdapter")];
  return [
    fact(`${title} vendor`, adapter.vendor, "GPUAdapterInfo.vendor"),
    fact(`${title} architecture`, adapter.architecture, "GPUAdapterInfo.architecture"),
    fact(`${title} description`, adapter.description, "GPUAdapterInfo.description"),
    fact(`${title} device id`, adapter.device, "GPUAdapterInfo.device"),
    fact(`${title} subgroup sizes`, adapter.subgroups, "GPUAdapterInfo.subgroupMinSize/MaxSize"),
    fact(`${title} features`, adapter.features, "GPUAdapter.features"),
    fact(`${title} shader-f16`, adapter.f16, "GPUAdapter.features"),
    fact(`${title} limits`, adapter.limits, "GPUAdapter.limits"),
  ];
};

// The facts each graphics API gives about the GPU, named by the API.
const gpuGroup = async () => {
  const webgl2 = webglFacts("webgl2");
  const webgl1 = webglFacts("webgl");
  const high = await webgpuFacts({ powerPreference: "high-performance" });
  const low = await webgpuFacts({ powerPreference: "low-power" });
  const preferred = safely(() => navigator.gpu?.getPreferredCanvasFormat?.(), "");
  const facts = [
    ...glFactsOf("WebGL 2", webgl2),
    ...glFactsOf("WebGL 1", webgl1),
    ...adapterFactsOf("WebGPU high-performance", high),
    ...adapterFactsOf("WebGPU low-power", low),
    fact("WebGPU canvas format", preferred, "navigator.gpu.getPreferredCanvasFormat"),
  ];
  return { facts, webgl2, webgl1, high, low };
};

// The facts about the screen.
const displayGroup = () => {
  const gamut = firstMatching([
    ["(color-gamut: rec2020)", "Rec. 2020"],
    ["(color-gamut: p3)", "Display P3"],
    ["(color-gamut: srgb)", "sRGB"],
  ]);
  return [
    fact("Screen", `${screen.width} x ${screen.height} CSS pixels`, "screen.width, screen.height"),
    fact("Available", `${screen.availWidth} x ${screen.availHeight}`, "screen.availWidth, screen.availHeight"),
    fact("Pixel ratio", window.devicePixelRatio, "devicePixelRatio"),
    fact("Colour depth", `${screen.colorDepth} bits`, "screen.colorDepth"),
    fact("Colour gamut", gamut, "matchMedia color-gamut"),
    fact("High dynamic range", matches("(dynamic-range: high)") ? "yes" : "no", "matchMedia dynamic-range"),
    fact(
      "Orientation",
      safely(() => screen.orientation.type, ""),
      "screen.orientation",
    ),
    fact("Colour scheme", matches("(prefers-color-scheme: dark)") ? "dark" : "light", "matchMedia color scheme"),
  ];
};

// Whether the media query `query` matches, false where the browser cannot say.
const matches = (query) => safely(() => matchMedia(query).matches, false);

// The pointers a media query can name, finest first.
const pointers = [
  ["(pointer: fine)", "fine"],
  ["(pointer: coarse)", "coarse"],
  ["(pointer: none)", "none"],
];

// The facts about how the device is touched and pointed at.
const inputGroup = () => [
  fact("Touch points", navigator.maxTouchPoints, "navigator.maxTouchPoints"),
  fact("Pointer", firstMatching(pointers), "matchMedia pointer"),
  fact("Hover", matches("(hover: hover)") ? "yes" : "no", "matchMedia hover"),
];

// The facts about video decoding and audio output.
const mediaGroup = async () => {
  const facts = [];
  for (const [name, codec] of codecs) {
    facts.push(fact(`${name} decoding at 2160p`, await decoding(codec, 2160), "mediaCapabilities.decodingInfo"));
  }
  const audio = await audioFacts();
  if (audio) {
    facts.push(
      fact("Audio sample rate", `${audio.sampleRate} Hz`, "AudioContext.sampleRate"),
      fact("Audio channels", audio.channels, "AudioDestinationNode.maxChannelCount"),
      fact("Audio latency", audio.baseLatency, "AudioContext.baseLatency"),
    );
  }
  return facts;
};

// The facts about the visitor's locale and the browser's defences.
const localeGroup = async () => {
  const zone = safely(() => Intl.DateTimeFormat().resolvedOptions().timeZone, "");
  const offered = hardwareApis.filter(([, has]) => safely(has, null)).map(([name]) => name);
  return [
    fact("Time zone", zone, "Intl.DateTimeFormat"),
    fact("Languages", (navigator.languages ?? [navigator.language]).join(", "), "navigator.languages"),
    fact("Hardware APIs offered", offered.join(", ") || "none", "feature detection"),
    fact("Global Privacy Control", navigator.globalPrivacyControl, "navigator.globalPrivacyControl"),
    fact("Driven by automation", String(Boolean(navigator.webdriver)), "navigator.webdriver"),
    fact("Storage quota", await quotaOf(), "navigator.storage.estimate"),
  ];
};

// The GPU the browser names, by the most specific source: WebGL's unmasked renderer, then WebGPU's description, each
// canonicalised so every spelling of one model reads the same. "" where the browser names none.
const reportedGpu = ({ webgl2, webgl1, high }) => {
  const candidates = [webgl2?.unmaskedRenderer, webgl1?.unmaskedRenderer, high?.description];
  for (const given of candidates) {
    const model = gpuModelOf(angleModel(given ?? ""));
    if (model) return model;
  }
  return "";
};

// The GPU model ANGLE names inside its renderer string, or the string itself where ANGLE does not wrap it: the second
// part of `ANGLE (vendor, model, API)`, with a Vulkan or Direct3D wrapper around the model taken off.
const angleModel = (renderer) => {
  const inner = renderer.match(/^ANGLE \((.*)\)$/)?.[1];
  if (!inner) return renderer;
  const named = angleParts(inner)[1] ?? "";
  const vulkan = named.match(/^Vulkan [\d.]+ \((.*?)(?: \(0x[0-9A-Fa-f]+\))?\)$/);
  const direct3d = named.match(/^(.*?)(?: \(0x[0-9A-Fa-f]+\))? Direct3D\w* vs_\w+ ps_\w+$/);
  return (vulkan ?? direct3d)?.[1] ?? named;
};

// The ways the facts contradict each other, each a sentence: an engine other than the one the user agent names, a GPU
// WebGL and WebGPU name differently, or a browser driven by automation.
const conflictsOf = (facts, gpus) => {
  const conflicts = [];
  const byName = new Map(facts.map((each) => [each.name, each.value]));
  const featured = byName.get("Engine, by its features");
  const claimed = byName.get("Engine, by its user agent");
  if (featured && claimed && featured !== claimed) {
    conflicts.push(`The user agent claims ${claimed}, but the browser's features are ${featured}'s.`);
  }
  const glModel = gpuModelOf(angleModel(gpus.webgl2?.unmaskedRenderer ?? ""));
  const gpuModel = gpuModelOf(gpus.high?.description ?? "");
  if (glModel && gpuModel && glModel !== gpuModel) {
    conflicts.push(`WebGL names the GPU ${glModel}, but WebGPU names it ${gpuModel}.`);
  }
  if ((gpus.webgl2?.unmaskedRenderer ?? "").endsWith(", or similar")) {
    conflicts.push("WebGL names a stand-in GPU of the same vendor rather than the GPU itself.");
  }
  if (navigator.webdriver) conflicts.push("The browser is driven by automation.");
  return conflicts;
};

// Every fact the page can read, grouped, and the identity they come to: `groups` for the table, `identity` with the
// browser, its version and major version, the engine, the system and its version, the CPU's architecture, the GPU and
// the device as the browser reports them, and `conflicts` where the facts disagree.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const collectFacts = async () => {
  const agent = navigator.userAgent;
  const browser = await browserGroup(agent);
  const gpus = await gpuGroup();
  const system = await systemHintsOf();
  const read = [
    { title: "Browser and system", facts: browser.facts },
    { title: "CPU and memory", facts: await cpuGroup() },
    { title: "GPU", facts: gpus.facts },
    { title: "Display", facts: displayGroup() },
    { title: "Input", facts: inputGroup() },
    { title: "Video and audio", facts: await mediaGroup() },
    { title: "Locale and defences", facts: await localeGroup() },
  ];
  const groups = read.map((group) => ({ ...group, facts: group.facts.filter((each) => each.value !== "") }));
  const engine = engineByFeature() || engineByAgent(agent, browser.os);
  const identity = {
    browser: browser.browser,
    version: browser.version,
    major: browserMajorOf(browser.version),
    engine,
    os: browser.os,
    osVersion: system.version,
    cpuArch: await architectureOf(),
    gpu: reportedGpu(gpus),
    device: system.model,
  };
  const allFacts = groups.flatMap((group) => group.facts);
  return { groups, identity, conflicts: conflictsOf(allFacts, gpus), gpus };
};
