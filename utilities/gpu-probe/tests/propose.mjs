// Covers the probe page's judging against the registry: how GPU, device and browser names are read in one spelling,
// which probe sets the registry already records and what the others would add, what the signatures alone identify,
// and the files a visit's submissions are proposed on GitHub in.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  angleParts,
  browserMajorOf,
  deviceOf,
  engineOf,
  gpuModelOf,
  identify,
  judged,
  majorsOf,
  proposals,
  releaseNamesOf,
} from "/propose.js";

// A row of this MacBook in Chrome 158, as the registry records one.
const chrome158 = {
  browser: "chrome",
  browser_version: "158.0.8127.37",
  os: "macos",
  os_version: "27.2.1",
  gpu: "apple",
  gpu_version: "Apple M5 Pro GPU",
  device: "M5 Pro MacBook Pro",
  window: "normal",
};

// The results a probe set gave, and the same set where every probe failed.
const answers = { multiply_add: "33800000", fma: "33800000" };
const failed = { c1: "????????", c2: "????????" };

// A registry holding one entry for `answers` on `interface`, seen at `rows`.
const registryOf = (rows, name = "webgpu-split") => ({
  signatures: [{ interface: name, label: "Apple M5 Pro GPU -- WebGPU", results: answers, seen: rows }],
});

// A visit's submission of `results` on `interface`, measured at `seen`.
const visit = (seen, results = answers, name = "webgpu-split") => ({ interface: name, label: "here", seen, results });

// What the registry `known` makes of one submission.
const judgedOne = (submission, known) => judged([submission], known)[0];

describe("gpuModelOf", () => {
  it("reads every spelling of an Apple chip as its GPU", () => {
    assert.equal(gpuModelOf("ANGLE Metal Renderer: Apple M5 Pro"), "Apple M5 Pro GPU");
    assert.equal(gpuModelOf("Apple M5 Pro"), "Apple M5 Pro GPU");
    assert.equal(gpuModelOf("Apple M5 Pro GPU"), "Apple M5 Pro GPU");
    assert.equal(gpuModelOf("Apple A19 Pro"), "Apple A19 Pro GPU");
    assert.equal(gpuModelOf("Apple M4"), "Apple M4 GPU");
  });

  it("drops a PCI id and doubled spaces from any other model", () => {
    assert.equal(gpuModelOf("NVIDIA GeForce RTX 3060 (0x00002504)"), "NVIDIA GeForce RTX 3060");
    assert.equal(gpuModelOf("  Intel(R)  UHD Graphics 630 "), "Intel(R) UHD Graphics 630");
  });

  it("names no model for a family word, a mask or a stand-in", () => {
    const named = ["metal-3", "rdna-1", "gen-9", "apple", "Apple GPU", "Brave", "Apple M1, or similar", "", undefined];
    assert.deepEqual(
      named.map(gpuModelOf),
      named.map(() => ""),
    );
  });
});

describe("angleParts", () => {
  it("splits ANGLE's parts at the commas outside parentheses", () => {
    assert.deepEqual(angleParts("ARM, Vulkan 1.3.0 (Mali-G76 (0x72110000)), Mali driver"), [
      "ARM",
      "Vulkan 1.3.0 (Mali-G76 (0x72110000))",
      "Mali driver",
    ]);
  });

  it("takes the parts of an ANGLE string nested in the model part, split around its Vulkan part", () => {
    const system = "Imagination Technologies Vulkan 1.4.317 (PowerVR C-Series (0x70061042)) PowerVR Driver-1.6";
    assert.deepEqual(angleParts(`Google Inc. (Imagination Technologies), ANGLE (${system}), OpenGL ES 3.2`), [
      "Imagination Technologies",
      "Vulkan 1.4.317 (PowerVR C-Series (0x70061042))",
      "PowerVR Driver-1.6",
      "OpenGL ES 3.2",
    ]);
    assert.deepEqual(angleParts("Apple"), ["Apple"]);
  });

  it("reads a nested ANGLE string naming the model alone as the model part over Vulkan", () => {
    const inner = "Samsung Electronics Co. Ltd., ANGLE ((Samsung Xclipse 940) on Vulkan 1.3.279), OpenGL ES 3.2";
    assert.deepEqual(angleParts(inner), [
      "Samsung Electronics Co. Ltd.",
      "Vulkan 1.3.279 (Samsung Xclipse 940)",
      "OpenGL ES 3.2",
    ]);
  });
});

describe("deviceOf", () => {
  it("names a device by the name the registry knows it as", () => {
    assert.equal(deviceOf("MacBook Pro (M5 Pro, 2026)"), "M5 Pro MacBook Pro");
    assert.equal(deviceOf(" SM-G973F "), "SM-G973F");
    assert.equal(deviceOf(undefined), "");
  });
});

describe("browserMajorOf", () => {
  it("takes the Chromium version an embedding browser names, else the first number", () => {
    assert.equal(browserMajorOf("Claude 6.28899.6 (Chromium 156.0.8078.100)"), "156");
    assert.equal(browserMajorOf("158.0.8127.37"), "158");
    assert.equal(browserMajorOf("reports itself as Firefox 160.0.0"), "160");
    assert.equal(browserMajorOf(27.2), "27");
  });

  it("gives nothing for a version with no number", () => {
    assert.equal(browserMajorOf(undefined), "");
    assert.equal(browserMajorOf("unknown"), "");
  });
});

describe("majorsOf", () => {
  it("takes in every major version of a range, and the one of a single release", () => {
    assert.deepEqual(majorsOf("157.0.8103.78 to 159.0.1"), [157, 158, 159]);
    assert.deepEqual(majorsOf("Claude 5.1 (Chromium 155.0.1) to Claude 6.2 (Chromium 156.0.1)"), [155, 156]);
    assert.deepEqual(majorsOf("158.0.8127.37"), [158]);
    assert.deepEqual(majorsOf(27.2), [27]);
  });

  it("takes in none for a version with no number, or a range running backwards", () => {
    assert.deepEqual(majorsOf(undefined), []);
    assert.deepEqual(majorsOf("unknown to 158"), []);
    assert.deepEqual(majorsOf("159 to 157"), []);
  });

  it("names a range too wide to list one by one by its two ends", () => {
    assert.deepEqual(majorsOf("1 to 5000000000"), [1, 5000000000]);
    assert.equal(majorsOf("1 to 100").length, 100);
  });
});

describe("releaseNamesOf", () => {
  it("names each release by its browser and major version", () => {
    assert.deepEqual(releaseNamesOf(chrome158), ["chrome 158"]);
    assert.deepEqual(releaseNamesOf({ browser: "safari", browser_version: 27.2 }), ["safari 27"]);
    assert.deepEqual(releaseNamesOf({ browser: "edge", browser_version: "157.0.1 to 158.0.2" }), [
      "edge 157",
      "edge 158",
    ]);
  });

  it("names none for a row without a version, and only the version for one without a browser", () => {
    assert.deepEqual(releaseNamesOf({ browser: "chromium" }), []);
    assert.deepEqual(releaseNamesOf({ browser_version: "1.2" }), [" 1"]);
  });
});

describe("engineOf", () => {
  it("names the engine each browser draws with, and WebKit for every browser on iOS", () => {
    assert.equal(engineOf({ browser: "edge", os: "windows" }), "Blink");
    assert.equal(engineOf({ browser: "librewolf", os: "linux" }), "Gecko");
    assert.equal(engineOf({ browser: "safari", os: "macos" }), "WebKit");
    assert.equal(engineOf({ browser: "chrome", os: "ios" }), "WebKit");
  });

  it("names none for a browser the registry has no engine for", () => {
    assert.equal(engineOf({ browser: "none", os: "linux" }), "");
    assert.equal(engineOf({ os: "linux" }), "");
  });
});

describe("judged", () => {
  const known = registryOf([chrome158, { browser: "chromium", os: "macos", gpu_version: "metal-3", window: "both" }]);

  it("records a sighting differing only in a point release, the system's version or the window", () => {
    const seen = { ...chrome158, browser_version: "158.0.9999.1", os_version: "27.2.2", window: "private" };
    const judgement = judgedOne(visit(seen), known);
    assert.equal(judgement.kind, "recorded");
    assert.deepEqual(judgement.adds, []);
    assert.equal(judgement.measured, true);
    assert.equal(judgement.entry, known.signatures[0]);
  });

  it("matches a device named by an alias, and a part the visit leaves out matches anything", () => {
    const aliased = judgedOne(visit({ ...chrome158, device: "MacBook Pro (M5 Pro, 2026)" }), known);
    assert.equal(aliased.kind, "recorded");
    const unnamed = judgedOne(visit({ ...chrome158, device: "", gpu_version: "metal-3" }), known);
    assert.equal(unnamed.kind, "recorded");
  });

  it("says a new major version is what a sighting of a recorded browser adds", () => {
    const judgement = judgedOne(visit({ ...chrome158, browser_version: "159.0.1" }), known);
    assert.equal(judgement.kind, "sighting");
    assert.deepEqual(judgement.adds, ["browser version"]);
    assert.equal(judgement.label, "Apple M5 Pro GPU -- WebGPU");
  });

  it("takes a row recording a range of versions as recording every release in it", () => {
    const ranged = registryOf([{ ...chrome158, browser_version: "157.0.1 to 159.0.2" }]);
    assert.equal(judgedOne(visit(chrome158), ranged).kind, "recorded");
    const later = judgedOne(visit({ ...chrome158, browser_version: "160.0.1" }), ranged);
    assert.deepEqual([later.kind, later.adds], ["sighting", ["browser version"]]);
  });

  it("names the browser a Mac's visit adds, not its system, beside an iPhone row that names no GPU", () => {
    const iphone = { ...chrome158, browser_version: "158.0.1", os: "ios", gpu_version: "apple", device: "iPhone 17" };
    const claude = { ...chrome158, browser: "chromium", browser_version: "Claude 6.2 (Chromium 156.0.1)" };
    const air = { ...chrome158, browser_version: "157.0.1", gpu_version: "Apple M4 GPU", device: "M4 MacBook Air" };
    const judgement = judgedOne(visit(chrome158), registryOf([iphone, air, claude]));
    assert.deepEqual(judgement.adds, ["browser"]);
    assert.deepEqual(judgement.recordedFrom, ["chromium 156"]);
    // Another GPU is further than another browser, even where that GPU's row names no device.
    const unnamedAir = { ...air, device: undefined };
    assert.deepEqual(judgedOne(visit(chrome158), registryOf([unnamedAir, claude])).adds, ["browser"]);
  });

  it("takes a row with no browser version as recording no release of it", () => {
    const versionless = { ...chrome158, browser_version: undefined };
    const judgement = judgedOne(visit(chrome158), registryOf([versionless]));
    assert.deepEqual([judgement.kind, judgement.adds], ["sighting", ["browser version"]]);
    assert.deepEqual(judgement.recordedFrom, ["chrome"]);
  });

  it("names a browser not on record without naming its version again", () => {
    const judgement = judgedOne(visit({ ...chrome158, browser: "edge", browser_version: "158.0.4370.33" }), known);
    assert.deepEqual(judgement.adds, ["browser"]);
  });

  it("says which builds of the same engine already gave the answers a new browser build gives", () => {
    const rows = [
      chrome158,
      { ...chrome158, browser: "edge", browser_version: "157.0.1" },
      { ...chrome158, browser: "brave" },
    ];
    const others = [
      { ...chrome158, browser: "safari", browser_version: "27.2" },
      { browser: "none", os: "macos" },
    ];
    const seen = { ...chrome158, browser: "chromium", browser_version: "Claude 6.2 (Chromium 156.0.1)" };
    const judgement = judgedOne(visit(seen), registryOf([...rows, ...others]));
    assert.deepEqual(judgement.adds, ["browser"]);
    assert.deepEqual(judgement.recordedFrom, ["brave 158", "chrome 158", "edge 157"]);
  });

  it("names only the builds that gave the answers on this GPU, or on one they do not name", () => {
    const m1 = { ...chrome158, browser_version: "156.0.1", gpu_version: "Apple M1 GPU" };
    const unnamed = { ...chrome158, browser: "edge", gpu_version: "metal-3" };
    const seen = { ...chrome158, browser: "chromium", browser_version: "156.0.1" };
    const judgement = judgedOne(visit(seen), registryOf([chrome158, m1, unnamed]));
    assert.deepEqual(judgement.recordedFrom, ["chrome 158", "edge 158"]);
    const canvas = judgedOne(visit({ ...seen, gpu_version: "" }), registryOf([chrome158, m1]));
    assert.deepEqual(canvas.recordedFrom, ["chrome 156", "chrome 158"]);
  });

  it("names no builds for a browser whose engine the registry does not know", () => {
    const judgement = judgedOne(visit({ ...chrome158, browser: "netsurf" }), known);
    assert.deepEqual([judgement.adds, judgement.recordedFrom], [["browser"], []]);
  });

  it("names a GPU, a device or a defence no row records", () => {
    const gpu = judgedOne(visit({ ...chrome158, gpu_version: "Apple M4" }), known);
    assert.deepEqual(gpu.adds, ["GPU"]);
    const device = judgedOne(visit({ ...chrome158, device: "M5 Pro Mac Studio" }), known);
    assert.deepEqual(device.adds, ["device"]);
    const defence = judgedOne(visit({ ...chrome158, defence: "privacy.resistFingerprinting" }), known);
    assert.deepEqual(defence.adds, ["defence"]);
  });

  it("holds an empty set in an entry that records no results", () => {
    const bare = { signatures: [{ interface: "webgpu-split", label: "bare", seen: [chrome158] }] };
    assert.equal(judgedOne(visit(chrome158, {}), bare).kind, "recorded");
  });

  it("reads a version the registry's JSON gives as a number", () => {
    const numbered = registryOf([{ ...chrome158, browser_version: 158 }]);
    assert.equal(judgedOne(visit(chrome158), numbered).kind, "recorded");
  });

  it("takes a row that leaves out the browser or system as recording neither, nor the visit's device", () => {
    const bare = registryOf([{ gpu_version: "Apple M5 Pro GPU" }]);
    assert.deepEqual(judgedOne(visit(chrome158), bare).adds, ["browser", "system", "device"]);
  });

  it("names every part of a sighting of an entry seen nowhere", () => {
    const unseen = { signatures: [{ interface: "webgpu-split", label: "unseen", results: answers }] };
    const judgement = judgedOne(visit(chrome158), unseen);
    assert.equal(judgement.kind, "sighting");
    assert.deepEqual(judgement.adds, ["browser", "system", "GPU", "device", "defence"]);
  });

  it("judges answers no entry holds as new", () => {
    const otherAnswers = judgedOne(visit(chrome158, { ...answers, fma: "00000000" }), known);
    assert.deepEqual([otherAnswers.kind, otherAnswers.adds], ["new", []]);
    const fewerAnswers = judgedOne(visit(chrome158, { multiply_add: "33800000" }), known);
    assert.equal(fewerAnswers.kind, "new");
    const otherInterface = judgedOne(visit(chrome158, answers, "webgl2-split"), known);
    assert.equal(otherInterface.kind, "new");
    assert.equal(judgedOne(visit(chrome158), {}).kind, "new");
  });

  it("takes a set whose every probe failed as measured, and judges it as any other", () => {
    const allFailed = { signatures: [{ interface: "x", label: "x", results: failed, seen: [chrome158] }] };
    const recorded = judgedOne(visit(chrome158, failed, "x"), allFailed);
    assert.deepEqual([recorded.kind, recorded.measured], ["recorded", true]);
    const newer = judgedOne(visit({ ...chrome158, browser_version: "159.0.1" }, failed, "x"), allFailed);
    assert.deepEqual([newer.kind, newer.adds], ["sighting", ["browser version"]]);
  });

  it("takes the same pixels encoded otherwise by a browser on record as the same answer", () => {
    const firefox = { ...chrome158, browser: "firefox", browser_version: "161.0" };
    const results = { md5: "aa", pixels: "p1" };
    const entry = { interface: "canvas-browserleaks", label: "f", results, seen: [firefox] };
    const known = { signatures: [entry] };
    const drawn = (md5, pixels, seen) => visit(seen, { md5, pixels }, "canvas-browserleaks");
    assert.equal(judgedOne(drawn("bb", "p1", firefox), known).kind, "recorded");
    assert.equal(judgedOne(drawn("bb", "p1", chrome158), known).kind, "new");
    assert.equal(judgedOne(drawn("bb", "p2", firefox), known).kind, "new");
    assert.equal(judgedOne(visit(firefox, { md5: "bb" }, "canvas-browserleaks"), known).kind, "new");
    const unseen = { signatures: [{ ...entry, seen: undefined }] };
    assert.equal(judgedOne(drawn("bb", "p1", firefox), unseen).kind, "new");
  });

  it("takes a range however wide as recording every release in it", () => {
    const wide = registryOf([{ ...chrome158, browser_version: "1 to 5000000000" }]);
    assert.equal(judgedOne(visit(chrome158), wide).kind, "recorded");
  });

  it("takes an entry recording the sighting before an earlier one holding it", () => {
    const firefox = { ...chrome158, browser: "firefox", browser_version: "161.0" };
    const md5Only = { interface: "canvas-browserleaks", label: "c", results: { md5: "aa" }, seen: [chrome158] };
    const drawing = { md5: "aa", pixels: "p1" };
    const full = { interface: "canvas-browserleaks", label: "f", results: drawing, seen: [firefox] };
    const known = { signatures: [md5Only, full] };
    const judgement = judgedOne(visit(firefox, drawing, "canvas-browserleaks"), known);
    assert.deepEqual([judgement.kind, judgement.label], ["recorded", "f"]);
  });

  it("takes results named as the canvas ones through another interface as an answer of their own", () => {
    const entry = { interface: "webgpu-split", label: "w", results: { md5: "aa", pixels: "p1" }, seen: [chrome158] };
    const known = { signatures: [entry] };
    assert.equal(judgedOne(visit(chrome158, { md5: "bb", pixels: "p1" }), known).kind, "new");
    const older = { signatures: [{ ...entry, results: { md5: "aa" } }] };
    assert.equal(judgedOne(visit(chrome158, { md5: "aa", pixels: "p1" }), older).kind, "new");
  });

  it("matches an entry recorded before its pixels were by its encoding alone", () => {
    const entry = { interface: "canvas-browserleaks", label: "c", results: { md5: "aa" }, seen: [chrome158] };
    const known = { signatures: [entry] };
    const drawn = (md5) => visit(chrome158, { md5, pixels: "p1" }, "canvas-browserleaks");
    assert.equal(judgedOne(drawn("aa"), known).kind, "recorded");
    assert.equal(judgedOne(drawn("bb"), known).kind, "new");
  });

  it("takes a set the browser withheld as not measured, matched by its reason whatever its label", () => {
    const blocked = { interface: "canvas", label: "noise", seen: chrome158, blocked: true, reason: "noise" };
    const entry = { interface: "canvas", label: "noise", blocked: true, reason: "noise", seen: [chrome158] };
    const withheld = { signatures: [entry] };
    const judgement = judgedOne(blocked, withheld);
    assert.deepEqual([judgement.kind, judgement.measured], ["recorded", false]);
    assert.equal(judgedOne({ ...blocked, label: "other" }, withheld).kind, "recorded");
    assert.equal(judgedOne({ ...blocked, reason: "unavailable" }, withheld).kind, "new");
  });
});

describe("identify", () => {
  // The same answers seen from two Macs in Chrome 158, and a wgpu-alone row, which names a GPU but no browser.
  const m4 = { ...chrome158, gpu_version: "Apple M4 GPU", device: "M4 MacBook Air" };
  const wgpuAlone = { browser: "none", os: "macos", gpu_version: "Apple M5 Pro", runtime: "wgpu 29" };
  const canvasRow = { browser: "chrome", browser_version: "158.0.1", os: "macos", gpu: "unknown" };
  const known = {
    signatures: [
      { interface: "webgpu-split", label: "a", results: answers, seen: [chrome158, m4, wgpuAlone] },
      { interface: "canvas", label: "c", results: { scene: "95560b85" }, seen: [canvasRow] },
      { interface: "coop", label: "f", results: failed, seen: [chrome158] },
    ],
  };
  const submissions = [
    visit(chrome158),
    visit(chrome158, { scene: "95560b85" }, "canvas"),
    visit(chrome158, failed, "coop"),
  ];

  // The part `name` of what the signatures in `registry` identify.
  const partOf = (registry, name) =>
    identify(judged(submissions, registry), registry).parts.find((part) => part.name === name);

  it("counts every measured set whose entries name the part, failed ones among them", () => {
    const result = identify(judged(submissions, known), known);
    assert.equal(result.sets, 3);
    const gpu = result.parts.find((part) => part.name === "GPU");
    assert.equal(gpu.sets, 2);
    assert.deepEqual(gpu.values, [
      { value: "Apple M5 Pro GPU", sets: 2 },
      { value: "Apple M4 GPU", sets: 1 },
    ]);
    assert.deepEqual(gpu.ruledOut, []);
  });

  it("names browsers and releases only from rows measured in a browser", () => {
    const browser = partOf(known, "browser");
    assert.deepEqual([browser.sets, browser.values], [3, [{ value: "chrome", sets: 3 }]]);
    assert.deepEqual(partOf(known, "browser version").values, [{ value: "chrome 158", sets: 3 }]);
    assert.deepEqual(partOf(known, "engine").values, [{ value: "Blink", sets: 3 }]);
    assert.deepEqual(partOf(known, "device").values, [
      { value: "M5 Pro MacBook Pro", sets: 2 },
      { value: "M4 MacBook Air", sets: 1 },
    ]);
  });

  it("rules out a GPU the same browser release records answering otherwise", () => {
    const otherwise = { interface: "webgpu-split", label: "b", results: { multiply_add: "0" }, seen: [m4] };
    const ruled = { signatures: [...known.signatures, otherwise] };
    const gpu = partOf(ruled, "GPU");
    assert.deepEqual(gpu.values, [{ value: "Apple M5 Pro GPU", sets: 2 }]);
    assert.deepEqual(gpu.ruledOut, ["Apple M4 GPU"]);
  });

  it("rules out a GPU that answered a set this one failed", () => {
    const m4Answered = { interface: "coop", label: "g", results: { c1: "3f800000", c2: "3f800000" }, seen: [m4] };
    const matched = { interface: "coop", label: "f", results: failed, seen: [chrome158, m4] };
    const gpu = partOf({ signatures: [matched, m4Answered] }, "GPU");
    assert.deepEqual(gpu.values, [{ value: "Apple M5 Pro GPU", sets: 1 }]);
    assert.deepEqual(gpu.ruledOut, ["Apple M4 GPU"]);
  });

  it("lists every GPU it rules out, by name", () => {
    const m3 = { ...chrome158, gpu_version: "Apple M3 GPU", device: "M3 iMac" };
    const matched = { interface: "webgpu-split", label: "a", results: answers, seen: [chrome158, m4, m3] };
    const otherwise = { interface: "webgpu-split", label: "b", results: { multiply_add: "0" }, seen: [m4, m3] };
    const gpu = partOf({ signatures: [matched, otherwise] }, "GPU");
    assert.deepEqual(gpu.ruledOut, ["Apple M3 GPU", "Apple M4 GPU"]);
    assert.deepEqual(gpu.values, [{ value: "Apple M5 Pro GPU", sets: 1 }]);
  });

  it("reads the GPU on the system the signatures identify, where Macs share an iPhone's answers", () => {
    const iphone = { ...chrome158, os: "ios", gpu_version: "Apple A19 GPU", device: "iPhone 17" };
    const shared = { interface: "webgpu-split", label: "a", results: answers, seen: [chrome158, iphone] };
    const unnamed = { ...iphone, gpu_version: "" };
    const iosOnly = { interface: "canvas", label: "c", results: { scene: "1" }, seen: [unnamed] };
    const registry = { signatures: [shared, iosOnly] };
    const both = [visit(chrome158), visit(chrome158, { scene: "1" }, "canvas")];
    const parts = identify(judged(both, registry), registry).parts;
    const gpu = parts.find((part) => part.name === "GPU");
    assert.deepEqual(gpu.values, [{ value: "Apple A19 GPU", sets: 1 }]);
    // Where no system leads, every row is read.
    const alone = identify(judged([visit(chrome158)], { signatures: [shared] }), { signatures: [shared] });
    assert.equal(alone.parts.find((part) => part.name === "GPU").values.length, 2);
  });

  it("rules out a GPU a range of releases records answering otherwise, and names each release in it", () => {
    const ranged = { ...m4, browser_version: "157.0.1 to 158.0.1" };
    const otherwise = { interface: "webgpu-split", label: "b", results: { multiply_add: "0" }, seen: [ranged] };
    const gpu = partOf({ signatures: [...known.signatures, otherwise] }, "GPU");
    assert.deepEqual(gpu.ruledOut, ["Apple M4 GPU"]);
    const matched = { interface: "webgpu-split", label: "a", results: answers, seen: [ranged] };
    assert.deepEqual(partOf({ signatures: [matched] }, "browser version").values, [
      { value: "chrome 157", sets: 1 },
      { value: "chrome 158", sets: 1 },
    ]);
  });

  it("rules out no GPU where the rows answering otherwise name no release, as they may be of two", () => {
    const versionless = { ...m4, browser_version: undefined };
    const matched = { interface: "webgpu-split", label: "a", results: answers, seen: [chrome158, versionless] };
    const otherwise = { interface: "webgpu-split", label: "b", results: { multiply_add: "0" }, seen: [versionless] };
    assert.deepEqual(partOf({ signatures: [matched, otherwise] }, "GPU").ruledOut, []);
  });

  it("rules out a device only where the same GPU of it answered otherwise", () => {
    const amd = { ...chrome158, gpu_version: "AMD Radeon Pro 5500M", device: "MacBook Pro (16-inch, 2019)" };
    const intel = { ...amd, gpu_version: "Intel(R) UHD Graphics 630" };
    const matched = { interface: "webgpu-split", label: "a", results: answers, seen: [chrome158, amd] };
    const throughIntel = { interface: "webgpu-split", label: "b", results: { multiply_add: "0" }, seen: [intel] };
    assert.deepEqual(partOf({ signatures: [matched, throughIntel] }, "device").ruledOut, []);
    const throughAmd = { ...throughIntel, seen: [amd] };
    assert.deepEqual(partOf({ signatures: [matched, throughAmd] }, "device").ruledOut, ["MacBook Pro (16-inch, 2019)"]);
    const unnamed = { ...amd, gpu_version: "" };
    const blind = { interface: "webgpu-split", label: "a", results: answers, seen: [chrome158, unnamed] };
    const throughUnnamed = { ...throughIntel, seen: [unnamed] };
    assert.deepEqual(partOf({ signatures: [blind, throughUnnamed] }, "device").ruledOut, []);
  });

  it("keeps a GPU another release of the browser answered otherwise on", () => {
    const older = { ...m4, browser_version: "157.0.1" };
    const otherwise = { interface: "webgpu-split", label: "b", results: { multiply_add: "0" }, seen: [older] };
    const gpu = partOf({ signatures: [...known.signatures, otherwise] }, "GPU");
    assert.deepEqual(gpu.ruledOut, []);
  });

  it("reads rows that name no browser or system, and entries that record no rows, as naming neither", () => {
    const sparse = {
      signatures: [
        {
          interface: "webgpu-split",
          label: "a",
          results: answers,
          seen: [{ gpu_version: "Apple M5 Pro" }, { browser: "opera" }],
        },
        { interface: "webgpu-split", label: "b", results: { multiply_add: "0" } },
      ],
    };
    const result = identify(judged([visit(chrome158)], sparse), sparse);
    const values = Object.fromEntries(result.parts.map((part) => [part.name, part.values.map((each) => each.value)]));
    assert.deepEqual(values, {
      GPU: ["Apple M5 Pro GPU"],
      device: [],
      system: [],
      engine: ["Blink"],
      browser: ["opera"],
      "browser version": [],
    });
    const unseen = { signatures: [{ interface: "webgpu-split", label: "c", results: answers }] };
    assert.equal(identify(judged([visit(chrome158)], unseen), unseen).sets, 1);
  });

  it("asks a registry holding no signatures for nothing else", () => {
    const judgements = judged([visit(chrome158)], known);
    assert.deepEqual(identify(judgements, {}).parts[0].values, [
      { value: "Apple M4 GPU", sets: 1 },
      { value: "Apple M5 Pro GPU", sets: 1 },
    ]);
  });

  it("names nothing where no measured set is on record", () => {
    const result = identify(judged([visit(chrome158, { other: "1" })], known), known);
    assert.equal(result.sets, 0);
    for (const part of result.parts) assert.deepEqual([part.sets, part.values], [0, []]);
  });
});

describe("proposals", () => {
  const seen = { browser: "chrome", browser_version: "158.0.1", os: "macos", window: "normal", gpu_version: "X" };

  it("makes one file of a GPU's sets, named by its hash, with a link that opens a pull request", async () => {
    // A label past ASCII, built from its code point so this file stays ASCII.
    const label = `GPU ${String.fromCodePoint(0xb2)}`;
    const made = await proposals([
      { interface: "webgpu-split", label, seen, results: answers },
      { interface: "canvas", label, seen, blocked: true, reason: "noise\\added" },
    ]);
    assert.equal(made.length, 1);
    const [file] = made;
    assert.equal(file.count, 2);
    assert.equal(file.opens, true);
    assert.match(file.name, /^[0-9a-f]{32}\.txt$/);
    const link = new URL(file.link);
    assert.equal(`${link.origin}${link.pathname}`, "https://github.com/edge-toolkit/core/new/main");
    assert.equal(link.searchParams.get("filename"), `libs/gpu-probe/signatures/submitted/${file.name}`);
    assert.equal(link.searchParams.get("value"), file.text);
    const lines = file.text.split("\n");
    assert.equal(lines[0], "label GPU \\u{b2}");
    assert.deepEqual(lines.slice(1, 6), [
      "browser chrome",
      "browser_version 158.0.1",
      "os macos",
      "gpu_version X",
      "window normal",
    ]);
    assert.equal(lines[6], "webgpu-split 33800000 33800000");
    assert.equal(lines[7], "canvas blocked: noise\\\\added");
  });

  it("names the same text the same file", async () => {
    const one = await proposals([{ interface: "a", label: "l", seen, results: answers }]);
    const two = await proposals([{ interface: "a", label: "l", seen, results: answers }]);
    assert.equal(one[0].name, two[0].name);
  });

  it("breaks a long line at a space, and one with no space between characters", async () => {
    const words = Array.from({ length: 40 }, (_slot, index) => `w${index}`).join(" ");
    const [file] = await proposals([{ interface: "a", label: words, seen, results: { x: "x".repeat(150) } }]);
    const lines = file.text.trimEnd().split("\n");
    assert.ok(lines.every((line) => line.length <= 120));
    assert.ok(lines.some((line) => line.startsWith("  w")));
    assert.ok(lines.some((line) => line.startsWith("   x")));
  });

  it("never ends a line broken between characters with a space", async () => {
    // The label breaks after `label`; its continuation then fills to the limit exactly at a run of spaces, where no
    // single space is left to break at, so the break between characters backs up over the run.
    const label = `${"x".repeat(114)}    ${"y".repeat(20)}`;
    const [file] = await proposals([{ interface: "a", label, seen, results: answers }]);
    const lines = file.text.trimEnd().split("\n");
    assert.deepEqual(lines.slice(0, 2), ["label", `  ${"x".repeat(114)}`]);
    assert.ok(lines.every((line) => !line.endsWith(" ")));
  });

  it("splits GPUs across files so each link stays short enough to open", async () => {
    const many = Array.from({ length: 12 }, (_slot, index) => ({
      interface: "webgpu-split",
      label: `GPU ${index}`,
      seen,
      results: Object.fromEntries(Array.from({ length: 40 }, (_slot, probe) => [`p${probe}`, "3f8edd1f"])),
    }));
    const made = await proposals(many);
    assert.ok(made.length > 1);
    assert.equal(
      made.reduce((sum, file) => sum + file.count, 0),
      12,
    );
    assert.ok(made.every((file) => file.opens));
  });

  it("gives a GPU too long for any link alone a file that cannot open", async () => {
    const huge = {
      interface: "webgpu-split",
      label: "huge",
      seen,
      results: Object.fromEntries(Array.from({ length: 256 }, (_slot, probe) => [`p${probe}`, "3f8edd1f".repeat(4)])),
    };
    const [file] = await proposals([huge]);
    assert.equal(file.opens, false);
  });
});
