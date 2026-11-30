// Covers what the probe page reads of the browser before any probe runs: the browser and system it names, the GPU it
// reports through WebGL and WebGPU, every other fact it reads, and where those facts contradict each other. Each test
// builds the browser it needs as globals, since the module reads `navigator`, `document` and the rest directly.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";

import { architectureOf, browserOf, collectFacts, isIos, systemHintsOf, systemOf } from "/facts.js";

// A user agent on `platform`, its engine's token, then the browser's own.
const agentOf = (platform, ...tokens) => `Mozilla/5.0 (${platform}) ${tokens.join(" ")}`;

// The platforms and engine tokens the agents below are made of.
const mac = "Macintosh; Intel Mac OS X 10_15_7";
const iphone = "iPhone; CPU iPhone OS 26_0 like Mac OS X";
const blink = "AppleWebKit/537.36 (KHTML, like Gecko)";
const webkit = "AppleWebKit/605.1.15 (KHTML, like Gecko)";

// The user agents the tests name browsers by.
const agents = {
  chromeMac: agentOf(mac, blink, "Chrome/158.0.0.0 Safari/537.36"),
  claude: agentOf(mac, blink, "Claude/6.28899.6 Chrome/156.0.8078.100 Electron/40.0.0 Safari/537.36"),
  firefoxMac: agentOf("Macintosh; Intel Mac OS X 10.15; rv:160.0", "Gecko/20100101 Firefox/160.0"),
  safariMac: agentOf(mac, webkit, "Version/27.2 Safari/605.1.15"),
  iphoneChrome: agentOf(iphone, webkit, "CriOS/158.0.1 Mobile/15E148 Safari/604.1"),
  iphoneFirefox: agentOf(iphone, webkit, "FxiOS/160.0 Mobile/15E148 Safari/605.1.15"),
  edgeAndroid: agentOf("Linux; Android 15", blink, "Chrome/158.0.0.0 Mobile Safari/537.36 EdgA/158.0.1"),
  samsung: agentOf("Linux; Android 15; SM-S928B", blink, "SamsungBrowser/28.0 Chrome/130.0.0.0 Mobile Safari/537.36"),
  windowsChrome: agentOf("Windows NT 10.0; Win64; x64", blink, "Chrome/158.0.0.0 Safari/537.36"),
  linuxFirefox: agentOf("X11; Linux x86_64; rv:160.0", "Gecko/20100101 Firefox/160.0"),
  bot: "curl/8.0",
};

// The globals a test replaces, kept so each is put back as it was.
const replaced = new Map();

// Replace the global `name` with `value` for the length of one test.
const stub = (name, value) => {
  if (!replaced.has(name)) replaced.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
  Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
};

afterEach(() => {
  for (const [name, descriptor] of replaced) {
    if (descriptor) Object.defineProperty(globalThis, name, descriptor);
    else delete globalThis[name];
  }
  replaced.clear();
});

// Chromium's client hints, answering `hints` to every high-entropy request, or throwing where `hints` is an Error.
const clientHints = (brands, hints) => ({
  brands: brands.map(([brand, version]) => ({ brand, version: version.split(".")[0] })),
  mobile: false,
  platform: hints.platform ?? "macOS",
  getHighEntropyValues: async () => {
    if (hints instanceof Error) throw hints;
    return { fullVersionList: brands.map(([brand, version]) => ({ brand, version })), ...hints };
  },
});

// A navigator for the agent `agent`, with `more` beside it.
const browser = (agent, more = {}) => stub("navigator", { userAgent: agent, maxTouchPoints: 0, ...more });

// The constant WebGL's debug extension names the unmasked vendor and renderer by.
const UNMASKED_VENDOR = 37445;
const UNMASKED_RENDERER = 37446;

// A WebGL context naming `renderer` as its unmasked renderer, or masking it where `renderer` is null.
const glContext = (renderer) => {
  const parameters = new Map([
    [1, "WebKit"],
    [2, "WebKit WebGL"],
    [3, "WebGL 2.0"],
    [4, "WebGL GLSL ES 3.00"],
    [5, 16384],
    [6, 16384],
    [7, new Int32Array([16384, 16384])],
    [8, 1024],
    [UNMASKED_VENDOR, "Google Inc. (Apple)"],
    [UNMASKED_RENDERER, renderer],
  ]);
  const debug = { UNMASKED_VENDOR_WEBGL: UNMASKED_VENDOR, UNMASKED_RENDERER_WEBGL: UNMASKED_RENDERER };
  const extensions = {
    WEBGL_debug_renderer_info: renderer === null ? null : debug,
    WEBGL_lose_context: { loseContext: () => undefined },
  };
  return {
    VENDOR: 1,
    RENDERER: 2,
    VERSION: 3,
    SHADING_LANGUAGE_VERSION: 4,
    MAX_TEXTURE_SIZE: 5,
    MAX_RENDERBUFFER_SIZE: 6,
    MAX_VIEWPORT_DIMS: 7,
    MAX_VERTEX_UNIFORM_VECTORS: 8,
    FRAGMENT_SHADER: 9,
    HIGH_FLOAT: 10,
    getParameter: (name) => parameters.get(name),
    getExtension: (name) => extensions[name] ?? null,
    getShaderPrecisionFormat: () => ({ precision: 23, rangeMax: 127 }),
    getSupportedExtensions: () => ["EXT_color_buffer_float", "WEBGL_debug_renderer_info"],
  };
};

// A document whose canvases give `context` for every kind of WebGL, or throw where it is an Error.
const pageWith = (context) =>
  stub("document", {
    createElement: () => ({
      getContext: () => {
        if (context instanceof Error) throw context;
        return context;
      },
    }),
  });

// WebGPU giving `adapter` for every request, or none where it is null.
const webgpu = (adapter) => ({
  requestAdapter: async () => adapter,
  getPreferredCanvasFormat: () => "bgra8unorm",
});

// An adapter whose info is `info`, with shader-f16 and the limits that differ between GPUs.
const adapterOf = (info) => ({
  info,
  features: new Set(["shader-f16", "timestamp-query"]),
  limits: { maxBufferSize: 4294967292, maxStorageBufferBindingSize: 4294967292, maxComputeWorkgroupStorageSize: 32768 },
});

// The media queries that match.
const media = (matching) => stub("matchMedia", (query) => ({ matches: matching.includes(query) }));

// Decoding as Media Capabilities answers it for each codec: hardware AV1, no HEVC, software VP9, and a rejected H.264.
const mediaCapabilities = {
  decodingInfo: async ({ video }) => {
    if (video.contentType.includes("av01")) return { supported: true, powerEfficient: true };
    if (video.contentType.includes("hvc1")) return { supported: false };
    if (video.contentType.includes("vp09")) return { supported: true, powerEfficient: false };
    throw new Error("not asked");
  },
};

// An audio context of a 48 kHz stereo output.
class StereoContext {
  sampleRate = 48000;
  destination = { maxChannelCount: 2 };
  baseLatency = 0.005;
  close = async () => undefined;
}

// A screen 1728 by 1117 pixels, all of it available.
const screen = {
  width: 1728,
  height: 1117,
  availWidth: 1728,
  availHeight: 1080,
  colorDepth: 30,
  orientation: { type: "landscape-primary" },
};

// The whole environment of Chrome 158 on an M5 Pro MacBook Pro, with `navigatorMore` over its navigator.
const chromeOnMac = (navigatorMore = {}) => {
  const hints = {
    platformVersion: "27.2.1",
    architecture: "arm",
    bitness: "64",
    model: "",
    formFactors: ["Desktop"],
  };
  const brands = [
    ["Google Chrome", "158.0.8127.37"],
    ["Chromium", "158.0.8127.37"],
  ];
  browser(agents.chromeMac, {
    userAgentData: clientHints(brands, hints),
    hardwareConcurrency: 18,
    deviceMemory: 8,
    languages: ["en-AU", "en"],
    gpu: webgpu(adapterOf({ vendor: "apple", architecture: "metal-3", subgroupMinSize: 4, subgroupMaxSize: 128 })),
    mediaCapabilities,
    storage: { estimate: async () => ({ quota: 300 * 2 ** 30 }) },
    usb: {},
    hid: {},
    globalPrivacyControl: false,
    webdriver: false,
    ...navigatorMore,
  });
  stub("window", { chrome: {}, devicePixelRatio: 2, AudioContext: StereoContext });
  stub("CSS", { supports: () => false });
  stub("screen", screen);
  stub("performance", { memory: { jsHeapSizeLimit: 4 * 2 ** 30 } });
  media(["(color-gamut: p3)", "(dynamic-range: high)", "(pointer: fine)", "(hover: hover)"]);
  pageWith(glContext("ANGLE Metal Renderer: Apple M5 Pro"));
};

// A browser other than Chromium on a Mac: no client hints, `navigator` and `window` over its own, Gecko's CSS where
// `gecko`, the media queries in `matching`, and WebGL giving `context`.
const otherBrowser = ({ agent, navigator = {}, window = {}, gecko = false, matching = [], context }) => {
  browser(agent, { languages: ["en"], ...navigator });
  stub("window", { devicePixelRatio: 2, ...window });
  stub("CSS", { supports: (property) => gecko && property === "-moz-appearance" });
  stub("screen", screen);
  stub("performance", {});
  media(matching);
  pageWith(context);
};

// The value of the fact named `name` among `facts`' groups, or undefined where none was read.
const factOf = (facts, name) => facts.groups.flatMap((group) => group.facts).find((each) => each.name === name)?.value;

describe("browserOf", () => {
  it("names a Chromium browser by its brand and full version", async () => {
    browser(agents.chromeMac, { userAgentData: clientHints([["Google Chrome", "158.0.8127.37"]], {}) });
    assert.deepEqual(await browserOf(agents.chromeMac), ["chrome", "158.0.8127.37"]);
    const edge = [
      ["Microsoft Edge", "158.0.4370.33"],
      ["Chromium", "158.0.8127.37"],
    ];
    browser(agents.chromeMac, { userAgentData: clientHints(edge, {}) });
    assert.deepEqual(await browserOf(agents.chromeMac), ["edge", "158.0.4370.33"]);
    browser(agents.chromeMac, { userAgentData: clientHints([["Opera", "120.0.1"]], {}) });
    assert.deepEqual(await browserOf(agents.chromeMac), ["opera", "120.0.1"]);
  });

  it("names a browser embedding Chromium by its own product, carrying the Chromium version", async () => {
    browser(agents.claude, { userAgentData: clientHints([["Chromium", "156.0.8078.100"]], {}) });
    assert.deepEqual(await browserOf(agents.claude), ["chromium", "Claude 6.28899.6 (Chromium 156.0.8078.100)"]);
    browser(agents.chromeMac, { userAgentData: clientHints([["Chromium", "158.0.1"]], {}) });
    assert.deepEqual(await browserOf(agents.chromeMac), ["chromium", "158.0.1"]);
  });

  it("names a browser withholding its full versions by its brands and its user agent's tokens", async () => {
    const refused = new Error("refused");
    browser(agents.claude, { userAgentData: clientHints([["Chromium", "156.0.8078.100"]], refused) });
    assert.deepEqual(await browserOf(agents.claude), ["chromium", "Claude 6.28899.6 (Chromium 156.0.8078.100)"]);
    const chrome = [
      ["Google Chrome", "158.0.8127.37"],
      ["Chromium", "158.0.8127.37"],
    ];
    browser(agents.windowsChrome, { userAgentData: clientHints(chrome, refused) });
    assert.deepEqual(await browserOf(agents.windowsChrome), ["chrome", "158.0.0.0"]);
  });

  it("names Brave by its Chromium version, as Brave reports no other", async () => {
    browser(agents.chromeMac, { brave: {}, userAgentData: clientHints([["Chromium", "158.0.1"]], {}) });
    assert.deepEqual(await browserOf(agents.chromeMac), ["brave", "158.0.1"]);
  });

  it("names a browser without client hints by its user agent's token", async () => {
    const named = {
      samsung: ["samsung-internet", "28.0"],
      edgeAndroid: ["edge", "158.0.1"],
      firefoxMac: ["firefox", "160.0"],
      windowsChrome: ["chrome", "158.0.0.0"],
      iphoneChrome: ["chrome", "158.0.1"],
      iphoneFirefox: ["firefox", "160.0"],
      safariMac: ["safari", "27.2"],
      bot: ["unknown", ""],
    };
    for (const [agent, expected] of Object.entries(named)) {
      browser(agents[agent]);
      assert.deepEqual(await browserOf(agents[agent]), expected);
    }
  });

  it("reads no hints where the browser refuses them", async () => {
    browser(agents.firefoxMac, { userAgentData: clientHints([], new Error("refused")) });
    assert.deepEqual(await browserOf(agents.firefoxMac), ["firefox", "160.0"]);
  });
});

describe("systemOf and isIos", () => {
  it("names each system by how its user agent shows it", () => {
    browser(agents.chromeMac);
    const named = {
      edgeAndroid: "android",
      windowsChrome: "windows",
      iphoneChrome: "ios",
      chromeMac: "macos",
      linuxFirefox: "linux",
      bot: "unknown",
    };
    for (const [agent, system] of Object.entries(named)) assert.equal(systemOf(agents[agent]), system);
  });

  it("tells an iPad, whose agent is a Mac's, by its touch screen", () => {
    browser(agents.safariMac, { maxTouchPoints: 5 });
    assert.equal(isIos(agents.safariMac), true);
    assert.equal(systemOf(agents.safariMac), "ios");
    browser(agents.safariMac, { maxTouchPoints: 0 });
    assert.equal(isIos(agents.safariMac), false);
  });

  it("tells an Android tablet asking for desktop pages, whose agent is desktop Linux's, by its platform", () => {
    const desktop = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0";
    browser(desktop, { platform: "Linux armv81" });
    assert.equal(systemOf(desktop), "android");
    browser(desktop, { platform: "Linux aarch64" });
    assert.equal(systemOf(desktop), "linux");
  });
});

describe("architectureOf", () => {
  it("names a 64-bit CPU from Chromium's hints, and nothing else", async () => {
    const asked = async (hints) => {
      browser(agents.chromeMac, { userAgentData: clientHints([], hints) });
      return architectureOf();
    };
    assert.equal(await asked({ architecture: "arm", bitness: "64" }), "aarch64");
    assert.equal(await asked({ architecture: "x86", bitness: "64" }), "x86_64");
    assert.equal(await asked({ architecture: "risc-v", bitness: "64" }), "unknown");
    assert.equal(await asked({ architecture: "x86", bitness: "32" }), "unknown");
    browser(agents.firefoxMac);
    assert.equal(await architectureOf(), "unknown");
  });

  it("names none on an Android tablet asking for desktop pages, whose hints name a desktop's x86", async () => {
    const desktop = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0";
    const userAgentData = clientHints([], { architecture: "x86", bitness: "64" });
    browser(desktop, { platform: "Linux armv81", userAgentData });
    assert.equal(await architectureOf(), "unknown");
  });
});

describe("systemHintsOf", () => {
  it("names Windows by its release from the platform version", async () => {
    const release = async (platformVersion) => {
      browser(agents.windowsChrome, { userAgentData: clientHints([], { platform: "Windows", platformVersion }) });
      return (await systemHintsOf()).version;
    };
    assert.equal(await release("19.0.0"), "11");
    assert.equal(await release("10.0.0"), "10");
    assert.equal(await release("0.3.0"), "");
  });

  it("gives the model and version as other systems give them, and nothing without hints", async () => {
    const hints = { platform: "Android", platformVersion: "15.0.0", model: "SM-G973F" };
    browser(agents.edgeAndroid, { userAgentData: clientHints([], hints) });
    assert.deepEqual(await systemHintsOf(), { model: "SM-G973F", version: "15.0.0" });
    browser(agents.firefoxMac);
    assert.deepEqual(await systemHintsOf(), { model: "", version: "" });
  });
});

describe("collectFacts", () => {
  it("comes to the identity Chrome on a MacBook reports, with no conflict", async () => {
    chromeOnMac();
    const facts = await collectFacts();
    assert.deepEqual(facts.identity, {
      browser: "chrome",
      version: "158.0.8127.37",
      major: "158",
      engine: "Blink",
      os: "macos",
      osVersion: "27.2.1",
      cpuArch: "aarch64",
      gpu: "Apple M5 Pro GPU",
      device: "",
    });
    assert.deepEqual(facts.conflicts, []);
    assert.deepEqual(
      facts.groups.map((group) => group.title),
      ["Browser and system", "CPU and memory", "GPU", "Display", "Input", "Video and audio", "Locale and defences"],
    );
  });

  it("reads every group's facts, with the API each came from, leaving out what it could not read", async () => {
    chromeOnMac();
    const facts = await collectFacts();
    const expected = {
      "Engine, by its features": "Blink",
      Brands: "Google Chrome 158, Chromium 158",
      "Form factors": "Desktop",
      "Logical cores": "18",
      Memory: "at least 8 GB",
      "Script heap limit": "4096 MiB",
      "WebGL 2 renderer": "ANGLE Metal Renderer: Apple M5 Pro",
      "WebGL 2 largest viewport": "16384 x 16384",
      "WebGL 2 high float precision": "23 bits, range 2^127",
      "WebGL 2 extensions": "2",
      "WebGPU high-performance architecture": "metal-3",
      "WebGPU high-performance subgroup sizes": "4 to 128",
      "WebGPU high-performance shader-f16": "yes",
      "WebGPU canvas format": "bgra8unorm",
      Screen: "1728 x 1117 CSS pixels",
      "Pixel ratio": "2",
      "Colour gamut": "Display P3",
      "High dynamic range": "yes",
      "Colour scheme": "light",
      Pointer: "fine",
      Hover: "yes",
      "AV1 decoding at 2160p": "yes, power-efficiently",
      "HEVC decoding at 2160p": "no",
      "VP9 decoding at 2160p": "yes, not power-efficiently",
      "Audio sample rate": "48000 Hz",
      "Audio channels": "2",
      "Audio latency": "5.0 ms",
      Languages: "en-AU, en",
      "Hardware APIs offered": "WebUSB, WebHID",
      "Global Privacy Control": "false",
      "Storage quota": "300 GiB",
    };
    for (const [name, value] of Object.entries(expected)) assert.equal(factOf(facts, name), value);
    assert.equal(factOf(facts, "H.264 decoding at 2160p"), undefined);
    assert.equal(factOf(facts, "Model"), undefined);
    const sources = facts.groups.flatMap((group) => group.facts).map((each) => each.source);
    assert.ok(sources.every(Boolean));
  });

  it("names a GPU ANGLE wraps for Direct3D or Vulkan by its model", async () => {
    chromeOnMac();
    const direct3d = "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 (0x00002504) Direct3D11 vs_5_0 ps_5_0, D3D11)";
    pageWith(glContext(direct3d));
    assert.equal((await collectFacts()).identity.gpu, "NVIDIA GeForce RTX 3060");
    pageWith(glContext("ANGLE (ARM, Vulkan 1.3.0 (Mali-G76 (0x72110000)), Mali driver)"));
    assert.equal((await collectFacts()).identity.gpu, "Mali-G76");
    pageWith(glContext("ANGLE (Intel, Mesa Intel(R) UHD Graphics 630 (CFL GT2), OpenGL 4.6)"));
    assert.equal((await collectFacts()).identity.gpu, "Mesa Intel(R) UHD Graphics 630 (CFL GT2)");
    // A Pixel 11's Chrome 152, drawing through the system's own ANGLE on Vulkan.
    const pixel = "Imagination Technologies Vulkan 1.4.317 (PowerVR C-Series CXTP-48-1536 MC1 (0x70061042))";
    const system = `ANGLE (${pixel} PowerVR C-Series Vulkan Driver-1.662.3024)`;
    pageWith(glContext(`ANGLE (Google Inc. (Imagination Technologies), ${system}, OpenGL ES 3.2)`));
    assert.equal((await collectFacts()).identity.gpu, "PowerVR C-Series CXTP-48-1536 MC1");
  });

  it("names the GPU from WebGPU's description where WebGL masks it", async () => {
    chromeOnMac({ gpu: webgpu(adapterOf({ vendor: "nvidia", description: "NVIDIA GeForce RTX 3060" })) });
    pageWith(glContext(null));
    const facts = await collectFacts();
    assert.equal(facts.identity.gpu, "NVIDIA GeForce RTX 3060");
    assert.equal(factOf(facts, "WebGL 2 renderer"), "WebKit WebGL (masked)");
  });

  it("says where WebGL and WebGPU name different GPUs, and where automation drives the browser", async () => {
    const adapter = adapterOf({ vendor: "nvidia", description: "NVIDIA GeForce RTX 3060" });
    chromeOnMac({ gpu: webgpu(adapter), webdriver: true });
    const { conflicts } = await collectFacts();
    assert.deepEqual(conflicts, [
      "WebGL names the GPU Apple M5 Pro GPU, but WebGPU names it NVIDIA GeForce RTX 3060.",
      "The browser is driven by automation.",
    ]);
  });

  it("says where the user agent claims one engine and the features show another", async () => {
    chromeOnMac();
    stub("CSS", { supports: (property) => property === "-moz-appearance" });
    const facts = await collectFacts();
    assert.equal(facts.identity.engine, "Gecko");
    assert.deepEqual(facts.conflicts, ["The user agent claims Blink, but the browser's features are Gecko's."]);
  });

  it("reads Firefox naming a stand-in GPU, with no WebGPU, no audio and no hints", async () => {
    otherBrowser({
      agent: agents.firefoxMac,
      navigator: { languages: undefined, language: "en-AU" },
      gecko: true,
      matching: ["(pointer: coarse)"],
      context: glContext("Apple M1, or similar"),
    });
    const facts = await collectFacts();
    assert.deepEqual(facts.identity, {
      browser: "firefox",
      version: "160.0",
      major: "160",
      engine: "Gecko",
      os: "macos",
      osVersion: "",
      cpuArch: "unknown",
      gpu: "",
      device: "",
    });
    assert.deepEqual(facts.conflicts, ["WebGL names a stand-in GPU of the same vendor rather than the GPU itself."]);
    assert.equal(factOf(facts, "WebGPU high-performance"), "not offered");
    assert.equal(factOf(facts, "Languages"), "en-AU");
    assert.equal(factOf(facts, "Pointer"), "coarse");
    assert.equal(factOf(facts, "Hardware APIs offered"), "none");
    assert.equal(factOf(facts, "Audio sample rate"), undefined);
    assert.equal(factOf(facts, "Colour gamut"), undefined);
  });

  it("reads Safari as WebKit by its gesture events, with an adapter WebGPU will not give", async () => {
    otherBrowser({
      agent: agents.safariMac,
      navigator: { gpu: webgpu(null) },
      window: { GestureEvent: class {}, webkitAudioContext: StereoContext },
      context: glContext("Apple GPU"),
    });
    const facts = await collectFacts();
    assert.equal(facts.identity.engine, "WebKit");
    assert.equal(facts.identity.gpu, "");
    assert.equal(factOf(facts, "WebGPU high-performance"), "no adapter");
    assert.equal(factOf(facts, "Audio sample rate"), "48000 Hz");
  });

  it("reads Safari as WebKit by its user agent alone, and every browser on iOS as WebKit", async () => {
    otherBrowser({ agent: agents.safariMac, context: null });
    assert.equal((await collectFacts()).identity.engine, "WebKit");
    browser(agents.iphoneChrome, { languages: ["en"] });
    const facts = await collectFacts();
    assert.equal(factOf(facts, "Engine, by its user agent"), "WebKit");
    assert.equal(facts.identity.os, "ios");
  });

  it("reads what a sparse WebGL, WebGPU and audio output give, leaving out what they do not", async () => {
    chromeOnMac({ gpu: webgpu({}) });
    const sparse = {
      ...glContext("ANGLE (Apple)"),
      getShaderPrecisionFormat: () => null,
      getSupportedExtensions: () => null,
      getParameter: (name) => (name === UNMASKED_RENDERER ? "ANGLE (Apple)" : undefined),
    };
    pageWith(sparse);
    stub("window", {
      chrome: {},
      devicePixelRatio: 2,
      AudioContext: class {
        sampleRate = 44100;
      },
    });
    media(["(prefers-color-scheme: dark)"]);
    const facts = await collectFacts();
    assert.equal(facts.identity.gpu, "");
    assert.equal(factOf(facts, "WebGL 2 largest viewport"), undefined);
    assert.equal(factOf(facts, "WebGL 2 high float precision"), undefined);
    assert.equal(factOf(facts, "WebGL 2 extensions"), "0");
    assert.equal(factOf(facts, "WebGPU high-performance shader-f16"), "no");
    assert.equal(factOf(facts, "WebGPU high-performance features"), undefined);
    assert.equal(
      factOf(facts, "WebGPU high-performance limits"),
      "maxBufferSize , maxStorageBufferBindingSize , maxComputeWorkgroupStorageSize ",
    );
    assert.equal(factOf(facts, "Audio sample rate"), "44100 Hz");
    assert.equal(factOf(facts, "Audio channels"), undefined);
    assert.equal(factOf(facts, "Audio latency"), undefined);
    assert.equal(factOf(facts, "Colour scheme"), "dark");
  });

  it("reads nothing from a WebGPU, an audio output or a storage estimate that refuses", async () => {
    const refused = () => Promise.reject(new Error("refused"));
    chromeOnMac({ gpu: { requestAdapter: refused }, storage: { estimate: refused } });
    stub("window", {
      chrome: {},
      devicePixelRatio: 2,
      AudioContext: class extends StereoContext {
        close = refused;
      },
    });
    const facts = await collectFacts();
    assert.equal(factOf(facts, "WebGPU high-performance"), "no adapter");
    assert.equal(factOf(facts, "WebGPU canvas format"), undefined);
    assert.equal(factOf(facts, "Storage quota"), undefined);
    assert.equal(factOf(facts, "Audio sample rate"), "48000 Hz");
  });

  it("reads a browser offering no graphics, no audio it can open, and an engine it cannot tell", async () => {
    browser(agents.bot, { languages: ["en"] });
    stub("window", {
      devicePixelRatio: 1,
      AudioContext: class {
        constructor() {
          throw new Error("no output");
        }
      },
    });
    stub("CSS", {
      supports: () => {
        throw new Error("no CSS");
      },
    });
    stub("screen", { ...screen, orientation: undefined });
    stub("performance", {});
    stub("matchMedia", () => {
      throw new Error("no media queries");
    });
    pageWith(new Error("no canvas"));
    const facts = await collectFacts();
    assert.equal(facts.identity.engine, "");
    assert.equal(factOf(facts, "WebGL 2"), "not offered");
    assert.equal(factOf(facts, "WebGL 1"), "not offered");
    assert.equal(factOf(facts, "Orientation"), undefined);
    assert.equal(factOf(facts, "High dynamic range"), "no");
    assert.equal(factOf(facts, "Audio sample rate"), undefined);
  });
});
