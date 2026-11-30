// The probe page's script: it runs every probe set the browser offers, shows each GPU's row and signatures, and
// submits them to the server that serves the page, or proposes them on GitHub where none does.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import { loadProbes } from "/load_probes.js";
import { judged, proposals } from "/propose.js";
import { register } from "/register.js";

window.gpuProbeStarted = true;

// The probe sets, once loaded: `probe_canvas`, `probe_webgl1`, `probe_webgl2` and `probe_webgpu`, `probe_memory`, and
// `exhaust_memory`.
let probes = null;

// Loaded once, whichever of the run and the memory stress tab asks for it first: loadProbes initialises the WASM, and
// that must happen only once.
let probesPromise = null;
const probesReady = () => (probesPromise ??= loadProbes());

const field = (id) => document.getElementById(id);
const status = field("status");

// Whether a gpu-probe-server serves this page, which it is told by the registry being there to read. A static host,
// such as a Vercel deploy that Tor Browser can reach where it cannot reach a LAN, has no registry to add to, so there
// the submissions are proposed on GitHub instead. It is settled as the run starts.
let served = false;

// True while the fingerprint run holds navigator.gpu.requestAdapter through its measuring wrapper.
// A memory fill started then would have its adapter captured or forced to fallback, so the fill buttons stay off.
let probing = true;

// Tell a driver how a run went: in the console, one line per line of the status, each opening `gpu-probe: `, and to
// the server, which logs them. A browser with no WebDriver is read from whichever of the two reaches it. A post the
// server never takes, or does not answer within a few seconds, leaves the console lines standing, and is no failure of
// the probes themselves. It answers whether the server took them. The wait is an AbortController's rather than
// `AbortSignal.timeout`, which Chrome lacks before 103: there the post threw, so an old phone's failure never reached
// the server.
const statusWait = 5000;
const tell = async (text) => {
  const lines = text.split("\n");
  for (const line of lines) console.log(`gpu-probe: ${line}`);
  if (!served) return false;
  const waited = new AbortController();
  const timer = setTimeout(() => waited.abort(), statusWait);
  try {
    const response = await fetch("/status", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ status: lines }),
      signal: waited.signal,
    });
    return response.ok;
  } catch (error) {
    console.log(`gpu-probe: the server was not told: ${String(error)}`);
    return false;
  } finally {
    clearTimeout(timer);
  }
};

// The high-entropy hints named, which only Chromium gives; elsewhere nothing.
const highEntropy = (names) => navigator.userAgentData?.getHighEntropyValues?.(names);

// Each brand a Chromium browser names in its hints, by its full version.
const brandVersions = async () => {
  const hints = await highEntropy(["fullVersionList"]);
  return new Map((hints?.fullVersionList ?? []).map((brand) => [brand.brand, brand.version]));
};

// The registry's name and version for a Chromium browser, from its brands, or null for a browser that names none.
// One that embeds Chromium, such as an Electron app, names only Chromium there, and its own product just before Chrome
// in the user agent, which the version then carries.
const chromiumOf = (agent, versions, chrome) => {
  const branded = [
    ["Google Chrome", "chrome"],
    ["Microsoft Edge", "edge"],
    ["Opera", "opera"],
  ];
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
const browserOf = async (agent) => {
  const versions = await brandVersions();
  const chrome = versions.get("Chromium") ?? agent.match(/Chrome\/([\d.]+)/)?.[1] ?? "";
  if (navigator.brave) return ["brave", chrome];
  return chromiumOf(agent, versions, chrome) ?? namedOf(agent);
};

// `text` split at its commas outside parentheses.
const topLevel = (text) => {
  const parts = [""];
  let depth = 0;
  for (const character of text) {
    if (character === "," && depth === 0) {
      parts.push("");
      continue;
    }
    if (character === "(") depth += 1;
    if (character === ")") depth -= 1;
    parts[parts.length - 1] += character;
  }
  return parts.map((part) => part.trim());
};

// The API a browser drives its GPU through, as the registry names it, from where ANGLE names it.
const apis = [
  [/Vulkan/, "vulkan"],
  [/OpenGL ES/, "opengl-es"],
  [/OpenGL/, "opengl"],
  [/Direct3D11|D3D11/, "d3d11"],
  [/Metal/, "metal"],
];

// The registry's GPU vendor for each name a driver gives its vendor by, as ANGLE passes it on or WebGL reports it,
// lowercased; a name the registry already uses maps to itself. A Map rather than an object, so that looking a name up
// needs nothing newer than the oldest browsers the page runs on, and no inherited key is ever mistaken for one.
const vendorNames = new Map([
  ["arm", "arm"],
  ["ati technologies inc.", "amd"],
  ["imagination technologies", "imgtec"],
  ["nvidia", "nvidia"],
  ["nvidia corporation", "nvidia"],
  ["qualcomm", "qualcomm"],
]);

// The GPU a renderer ANGLE does not wrap names, which is the driver's own. On Android that driver is OpenGL ES, which
// Chrome before ANGLE reached it, such as Chrome 95 on Android 5, drew through alone, and WebGL gives the driver's
// vendor beside it, by the driver's name for it: only those the registry names a GPU vendor by are taken. Safari on
// iOS gives it too, as `Imagination Technologies` for an iPad 3's PowerVR SGX 543 under Safari 9.
const driverGpu = (unmasked, similar) => {
  const { context, debug, renderer } = unmasked;
  const os = field("os").value;
  const android = renderer && os === "android";
  const vendorGiven = renderer && (android || os === "ios");
  const named = debug && vendorGiven ? String(context.getParameter(debug.UNMASKED_VENDOR_WEBGL)) : "";
  const driverVendor = named.toLowerCase();
  const vendor = vendorNames.has(driverVendor) ? driverVendor : "";
  const backend = android ? "opengl-es" : "unknown";
  return similar ? { vendor, model: "", backend, reported: renderer } : { vendor, model: renderer, backend };
};

// `name` without the vendor it starts with, whatever its case; the vendor is the browser's text, so it is compared as
// text rather than made into a pattern.
const withoutVendor = (name, vendor) => {
  const prefix = `${vendor} `.toLowerCase();
  return name.toLowerCase().startsWith(prefix) ? name.slice(prefix.length) : name;
};

// The GPU ANGLE names inside its renderer string, `inner` being what its parentheses hold.
const angleGpu = (inner, similar, renderer) => {
  const [vendor, named = "", ...rest] = topLevel(inner);
  const api = apis.find(([pattern]) => [named, ...rest].some((part) => pattern.test(part)));
  const vulkan = named.match(/^Vulkan [\d.]+ \((.*?)(?: \(0x[0-9A-Fa-f]+\))?\)$/);
  const direct3d = named.match(/^(.*?)(?: \(0x[0-9A-Fa-f]+\))? Direct3D\w* vs_\w+ ps_\w+$/);
  const listed = vulkan ?? direct3d;
  const model = listed ? withoutVendor(listed[1], vendor) : named;
  const backend = api ? api[1] : "unknown";
  if (similar) return { vendor, model: "", backend, reported: renderer };
  return { vendor, model, backend };
};

// The GPU WebGL reports, where the browser unmasks it: its vendor, its name, and the API the browser drives it
// through. ANGLE gives them as "ANGLE (vendor, model, API)" over OpenGL, and as
// "ANGLE (vendor, Vulkan 1.4 (vendor model (0xid)), driver)" over Vulkan, and as
// "ANGLE (vendor, vendor model (0xid) Direct3D11 vs_5_0 ps_5_0, D3D11)" over Direct3D on Windows.
// Firefox names a stand-in GPU of the same vendor and API instead, followed by ", or similar": its vendor and API are
// still the GPU's, but its model is not, so the string is kept only as what was reported.
const webglGpu = (kind) => {
  const context = document.createElement("canvas").getContext(kind);
  const debug = context?.getExtension("WEBGL_debug_renderer_info");
  const renderer = debug ? context.getParameter(debug.UNMASKED_RENDERER_WEBGL) : "";
  const similar = renderer.match(/^(.*), or similar$/);
  const angle = (similar ? similar[1] : renderer).match(/^ANGLE \((.*)\)$/);
  if (!angle) return driverGpu({ context, debug, renderer }, similar);
  return angleGpu(angle[1], similar, renderer);
};

// An iPhone's agent says "like Mac OS X", and an iPad's since iPadOS 13 is a Mac's outright; only a touch screen tells
// that iPad from a Mac, which has none.
const isIos = (agent) => /iPhone|iPad|iPod/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);

// Each system the registry names, by how a user agent shows it, in the order they are tried: an iPad's agent can say
// Macintosh, and Android's says Linux.
const systems = [
  ["android", (agent) => /Android/.test(agent)],
  ["windows", (agent) => /Windows/.test(agent)],
  ["ios", isIos],
  ["macos", (agent) => /Mac OS X/.test(agent)],
  ["linux", (agent) => /Linux/.test(agent)],
];

const systemOf = (agent) => systems.find(([, shows]) => shows(agent))?.[0] ?? "unknown";

// The API a browser's WebGPU runs on, which it does not say: the one each browser uses on that system, where there is
// only one. On Windows Chrome and Edge's Dawn and Firefox's wgpu each run on Direct3D 12.
const webgpuBackendOf = (os) =>
  ({
    linux: "vulkan",
    android: "vulkan",
    macos: "metal",
    ios: "metal",
    windows: "d3d12",
  })[os] ?? "unknown";

// Only Chromium says which CPU it runs on; everywhere else the field is left for the person submitting.
const architectureOf = async () => {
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
const systemHintsOf = async () => {
  const hints = (await highEntropy(["model", "platformVersion"])) ?? {};
  const model = hints.model ?? "";
  const version = hints.platformVersion ?? "";
  const windows = navigator.userAgentData?.platform?.startsWith("Windows");
  return { model, version: windows ? windowsRelease(version) : version };
};

// The device the row names, as a label puts it after the system, or nothing when the row names none.
const onDevice = () => {
  const device = field("device").value.trim();
  return device ? `, ${device}` : "";
};

// The registry takes a vendor it has no name for as the name the browser gives, so only a vendor the browser does not
// name at all is unknown. A driver's long name for a vendor the registry names is taken as that name.
const vendorOf = (name) => {
  const given = name.trim().toLowerCase();
  return vendorNames.get(given) ?? (given || "unknown");
};

// What the page was opened with: `device` names the machine and `os_version` the system's version, in place of what
// the browser says of either, `defence` the privacy setting the browser has in force, `environment` the driver settings
// the browser was started under, such as `INTEL_DEBUG=nofc`, which a page cannot see, and `submit` submits every probe
// set once probed. `browser`, `browser_version` and `window` say what a driver knows and the page cannot: LibreWolf,
// Mullvad Browser and Tor Browser each report themselves as Firefox, and Mullvad Browser always browses privately.
// `brand_version` is the browser's own version where it is not the engine's: Brave reports only its Chromium version,
// which the row records, so its own goes in the labels alone.
const query = new URLSearchParams(location.search);
const brandVersion = query.get("brand_version") ?? "";

const fillShared = async () => {
  const system = await systemHintsOf();
  field("device").value = query.get("device") ?? system.model;
  field("os_version").value = query.get("os_version") ?? system.version;
  field("defence").value = query.get("defence") ?? "";
  field("environment").value = query.get("environment") ?? "";
  const [browser, version] = await browserOf(navigator.userAgent);
  field("browser").value = query.get("browser") ?? browser;
  field("browser_version").value = query.get("browser_version") ?? version;
  field("window").value = query.get("window") ?? field("window").value;
  field("os").value = systemOf(navigator.userAgent);
  field("cpu_arch").value = await architectureOf();
};

// The shared part of the row as the form holds it, leaving out free text left empty.
const sharedRow = () => {
  const row = {};
  for (const id of ["browser", "browser_version", "os", "os_version", "cpu_arch"]) {
    if (field(id).value.trim()) row[id] = field(id).value.trim();
  }
  return row;
};

// A row for one GPU: the shared part, with that GPU's fields where the registry puts them.
const rowFor = (gpuFields) => {
  const row = sharedRow();
  for (const name of ["gpu", "gpu_version", "backend", "reported"]) {
    const value = gpuFields[name].value.trim();
    if (value) row[name] = value;
  }
  row.window = field("window").value;
  for (const id of ["device", "defence", "environment"]) {
    if (field(id).value.trim()) row[id] = field(id).value.trim();
  }
  return row;
};

// A signature's submission as JSON text: its results, or for one the browser answered with noise, withheld with the
// reason.
const submission = (signature, gpuFields) => {
  const body = {
    interface: signature.interface,
    label: gpuFields.label.value,
    seen: rowFor(gpuFields),
  };
  if (signature.reason) {
    body.blocked = true;
    body.reason = signature.reason;
  } else {
    // An object keeps its keys in the order they are added, so the results go in in output order.
    body.results = {};
    for (const [name, word] of signature.results) {
      body.results[name] = word;
    }
  }
  return JSON.stringify(body);
};

const submit = async (signature, gpuFields, outcome) => {
  const { kind, message } = await register(submission(signature, gpuFields));
  outcome.className = kind;
  outcome.textContent = message;
  return kind;
};

// A signature's section, with its submit button where a server serves the page. It gives back its submission's line
// as it stands, and the submitter, which says how the submission went: the registry's kind of answer, and a line
// naming the GPU and the interface.
const showSignature = (signature, gpuFields, into, title) => {
  const section = document.createElement("section");
  const heading = document.createElement("h3");
  heading.textContent = signature.interface;
  const traits = document.createElement("p");
  traits.textContent = signature.reason ?? (signature.traits || signature.fingerprint);
  const lines = document.createElement("pre");
  lines.textContent = signature.describe.join("\n");
  const outcome = document.createElement("p");
  section.append(heading, traits);
  if (served) {
    const button = document.createElement("button");
    button.textContent = `Submit ${signature.interface}`;
    // The registry may now hold the signature, so what it makes of the device is judged again once it answers.
    button.addEventListener("click", async () => {
      await submit(signature, gpuFields, outcome);
      document.dispatchEvent(new Event("gpu-probe-submitted"));
    });
    section.append(button, outcome);
  }
  section.append(lines);
  into.append(section);
  return {
    line: () => submission(signature, gpuFields),
    submit: async () => {
      const kind = await submit(signature, gpuFields, outcome);
      return {
        kind,
        line: `${title}, ${signature.interface}: ${outcome.textContent}`,
      };
    },
  };
};

// One GPU's section, folded to its name and a badge saying what the registry made of it: its part of the row, editable,
// then each signature it gave with its own submit button. Each submitter it gives back carries the badge.
const showGpu = (title, values, answer) => {
  const section = document.createElement("details");
  section.className = "gpu";
  const heading = document.createElement("summary");
  const badge = document.createElement("span");
  badge.className = "badge";
  badge.hidden = true;
  heading.append(title, badge);
  const fieldset = document.createElement("fieldset");
  const legend = document.createElement("legend");
  legend.textContent = "This GPU's part of the row";
  fieldset.append(legend);
  const gpuFields = {};
  for (const name of ["label", "gpu", "gpu_version", "backend", "reported"]) {
    const label = document.createElement("label");
    label.textContent = name;
    const input = document.createElement("input");
    input.value = values[name] ?? "";
    input.size = name === "label" ? 80 : 40;
    label.htmlFor = input.id = `${title}-${name}`;
    gpuFields[name] = input;
    fieldset.append(label, input);
  }
  section.append(heading, fieldset);
  if (answer.problems.length) {
    const problems = document.createElement("p");
    problems.className = "note";
    problems.textContent = `Not probed: ${answer.problems.join("; ")}`;
    section.append(problems);
  }
  const shown = [...answer.signatures, ...(answer.withheld ?? [])];
  const submitters = shown.map((signature) => showSignature(signature, gpuFields, section, title));
  if (answer.report?.length) {
    const report = document.createElement("pre");
    report.textContent = answer.report.join("\n");
    section.append(report);
  }
  field("gpus").append(section);
  for (const submitter of submitters) submitter.badge = badge;
  return submitters;
};

// How long a step waits for the page to draw before going on regardless, in milliseconds: a browser draws no frame
// for a page in a tab behind another, which would otherwise hold the run until the tab was shown.
const drawWait = 100;

// Say what the run is doing, and let the page draw it, with the spinner turning, before the next step holds the
// browser: the WebGL and canvas probes run without giving it back until they finish.
const step = async (text) => {
  status.textContent = text;
  await new Promise((drawn) => {
    requestAnimationFrame(() => setTimeout(drawn, 0));
    setTimeout(drawn, drawWait);
  });
};

// The device a downloaded file is named for: the one the row names, or else the kind of Apple device the browser says
// it is, or else its system, lowercased with each run of other characters than letters and digits a hyphen.
const guessedDevice = () => {
  const kind = navigator.userAgent.match(/iPhone|iPad|iPod/)?.[0];
  const named = field("device").value.trim() || kind || field("os").value;
  return named
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
};

// A proposal as an item of the list, one of `parts`: its link, which opens a pull request of its own, then the file
// it makes, to read before following it. A file too long for GitHub to take from a link is given to add by hand
// instead.
const showProposal = (parts) => (proposal, index) => {
  const item = document.createElement("li");
  const part = parts > 1 ? `, part ${index + 1} of ${parts}` : "";
  const numbered = parts > 1 ? `-${index + 1}` : "";
  const downloaded = `gpu-probe-${guessedDevice() || "unknown"}${numbered}.txt`;
  const sets = `${proposal.count} probe set${proposal.count > 1 ? "s" : ""}`;
  if (proposal.opens) {
    const link = document.createElement("a");
    link.href = proposal.link;
    link.target = "_blank";
    link.rel = "noopener";
    link.textContent = `Propose ${sets} on GitHub${part}`;
    item.append(link);
  } else {
    const tooLong = document.createElement("p");
    const byHand = "add it to the repository by hand.";
    tooLong.className = "bad";
    tooLong.textContent = `${sets}${part} make a file too long for GitHub to take from a link: ${byHand}`;
    item.append(tooLong);
  }
  // The file to download, for emailing in place of a pull request. A data URL rather than a blob one, as the list is
  // made again on every edit and a blob URL would hold its file until the page closed.
  const download = document.createElement("a");
  const encoded = encodeURIComponent(proposal.text);
  download.href = `data:text/plain;charset=utf-8,${encoded}`;
  download.download = downloaded;
  download.textContent = `Download ${downloaded} to email`;
  item.append(" ", download);
  const file = document.createElement("details");
  const summary = document.createElement("summary");
  summary.textContent = `The file: ${proposal.name}`;
  const text = document.createElement("pre");
  text.textContent = proposal.text;
  file.append(summary, text);
  item.append(file);
  return item;
};

// The name a GPU's label gives it: its model, or the vendor a stand-in was named for, or failing both, an unknown GPU.
const gpuName = (masked, model, stood) => (masked ? "unknown GPU" : model || stood || "unknown GPU");

// A GPU's part of the row, and the label an entry first seen on it would take.
// `reported` is what the browser named in place of the GPU, where it named a stand-in.
const gpuValues = (vendor, model, backend, api, reported = "") => {
  const os = field("os").value;
  // The version is the row's to record; the label names only the browser, which keeps it to one line, and the
  // browser's own version where that is not the one the row records.
  const browser = [field("browser").value, brandVersion].filter(Boolean).join(" ");
  // WebKit reports every GPU as an Apple one, so off Apple's systems that is what it said, not what the GPU is.
  const masked = model === "Apple GPU" && !["macos", "ios"].includes(os);
  const stood = reported && vendor ? `${vendor} GPU` : "";
  const name = gpuName(masked, model, stood);
  return {
    label: `${name} through ${backend} on ${os}${onDevice()} -- ${api} on ${browser}`,
    gpu: masked ? "unknown" : vendorOf(vendor),
    gpu_version: masked ? "" : model,
    backend,
    reported: masked ? model : reported,
  };
};

// Each adapter a page can ask WebGPU for: the GPU it prefers for speed, the one it prefers for power, and its software
// fallback. A browser gives the same adapter to more than one of these where it has fewer GPUs.
const adapterChoices = [
  { power: "high-performance", fallback: false },
  { power: "low-power", fallback: false },
  { power: "", fallback: true },
];

// Run `measure`, giving back what it answered beside the adapter its WebGPU requests were given. wgpu asks for its
// adapter through the page's own `navigator.gpu`, so the request is watched there for the length of the run: the row
// then describes the very adapter the signatures came from, even if the browser would pick another one now. The
// request is amended to ask for the fallback adapter when `fallback` is set, since wgpu 29's WebGPU backend forwards a
// request's power preference to the browser but not `force_fallback_adapter`.
const measured = async (fallback, measure) => {
  const gpu = navigator.gpu;
  const request = gpu.requestAdapter.bind(gpu);
  let adapter = null;
  gpu.requestAdapter = async (options) => {
    const asked = fallback ? { ...options, forceFallbackAdapter: true } : options;
    adapter = await request(asked);
    return adapter;
  };
  try {
    return { answer: JSON.parse(await measure()), adapter };
  } finally {
    delete gpu.requestAdapter;
  }
};

// An adapter's model, as WebGPU describes it: SwiftShader by that name, and any other by its description or, failing
// that, its architecture.
const adapterModel = (info) => {
  const swiftShader = info.isFallbackAdapter && info.architecture === "swiftshader";
  return swiftShader ? "SwiftShader (software renderer)" : info.description || info.architecture;
};

// What an adapter's row and answers come to, as one string to compare another adapter's by.
const answersKey = (values, answer) =>
  JSON.stringify([
    values,
    answer.signatures.map(({ interface: name, results }) => [name, results]),
    (answer.withheld ?? []).map(({ interface: name, reason }) => [name, reason]),
  ]);

const probeWebGpu = async (submitters, problems) => {
  if (!navigator.gpu) {
    problems.push("the browser offers no WebGPU");
    return;
  }
  const seen = new Set();
  const answered = new Set();
  for (const { power, fallback } of adapterChoices) {
    const choice = fallback ? "fallback" : power;
    await step(`Probing WebGPU's ${choice} adapter...`);
    const { answer, adapter } = await measured(fallback, () => probes.probe_webgpu(power, fallback));
    if (!adapter) {
      problems.push(`WebGPU gave no ${choice} adapter`);
      continue;
    }
    const info = adapter.info;
    // Two choices given the same adapter are measured once. An adapter is told apart by every identifier WebGPU gives,
    // its model's `device` among them; one that gives none could be any GPU, so it is never skipped.
    const named = [info.vendor, info.architecture, info.description, info.device];
    const key = [...named, info.isFallbackAdapter].join("/");
    if (named.some(Boolean) && seen.has(key)) continue;
    seen.add(key);
    const model = adapterModel(info);
    const values = gpuValues(info.vendor, model, webgpuBackendOf(field("os").value), "WebGPU");
    // An adapter that gives no identifier is measured however many choices give it, and one that answers every probe
    // set as an earlier one did, with the same row, would only submit that adapter's results again.
    const sameAnswers = answersKey(values, answer);
    if (answered.has(sameAnswers)) continue;
    answered.add(sameAnswers);
    submitters.push(...showGpu(`WebGPU ${choice}: ${model}`, values, answer));
  }
};

// A label names the browser and system as their makers spell them, where a row gives its fixed name.
const spelled = new Map([
  ["gnome-web", "GNOME Web"],
  ["mullvad-browser", "Mullvad Browser"],
  ["samsung-internet", "Samsung Internet"],
  ["tor-browser", "Tor Browser"],
  ["ios", "iOS"],
  ["librewolf", "LibreWolf"],
  ["macos", "macOS"],
]);

// The field `id` names, as its maker spells it.
const spelledField = (id) => {
  const value = field(id).value;
  return spelled.get(value) ?? value.charAt(0).toUpperCase() + value.slice(1);
};

// Run every probe set, showing each GPU's section, and give back the submitters and why any set was not probed.
const probeAll = async () => {
  const submitters = [];
  const problems = [];
  // WebGL 1 is its own row: a browser can offer it while withholding WebGL 2, and name another GPU through it.
  const webgls = [
    ["webgl2", "WebGL 2", probes.probe_webgl2],
    ["webgl", "WebGL 1", probes.probe_webgl1],
  ];
  for (const [kind, title, probe] of webgls) {
    await step(`Probing ${title}...`);
    const webgl = webglGpu(kind);
    const webglValues = gpuValues(webgl.vendor, webgl.model, webgl.backend, title, webgl.reported);
    const webglAnswer = JSON.parse(probe());
    problems.push(...webglAnswer.problems);
    submitters.push(...showGpu(`${title}: ${webgl.model}`, webglValues, webglAnswer));
  }
  await probeWebGpu(submitters, problems);
  // The canvas fingerprints say nothing of which GPU drew them, so their row names none.
  await step("Probing canvas 2D...");
  const canvasAnswer = JSON.parse(probes.probe_canvas());
  problems.push(...canvasAnswer.problems);
  const version = brandVersion || field("browser_version").value;
  const canvasValues = {
    label: `${spelledField("browser")} ${version} on ${spelledField("os")}${onDevice()} -- canvas 2D`,
    gpu: "unknown",
    gpu_version: "",
    backend: "unknown",
  };
  submitters.push(...showGpu("Canvas 2D", canvasValues, canvasAnswer));
  // Whether a canvas fingerprint is noise is read from these lines, so a driver is told them too.
  for (const shown of [...canvasAnswer.signatures, ...canvasAnswer.withheld]) {
    await tell(shown.describe.map((line) => `${shown.interface}: ${line}`).join("\n"));
  }
  await tell(canvasAnswer.report.map((line) => `read path ${line}`).join("\n"));
  return { submitters, problems };
};

// The most a memory walk holds when the `memory` query parameter is given no value, in MiB.
const memoryCap = 4096;

// How far allocating on the high-performance WebGPU adapter goes, shown and told to a driver, where the query asks
// for it with `memory`, its value the most to hold in MiB. It is asked for, never run unbidden: a walk fills the GPU's
// memory up to that, which a page someone is only visiting has no business doing.
const probeMemory = async () => {
  if (!query.has("memory") || !navigator.gpu) return;
  // A value that is no count, an empty one included, takes the default; 0 is kept, and walks nothing. One past what
  // `probe_memory`'s u32 holds takes the default too, which the binding would otherwise wrap to a small number.
  const given = Number.parseInt(query.get("memory"), 10);
  const cap = given >= 0 && given < 2 ** 32 ? given : memoryCap;
  const shown = field("memory");
  shown.hidden = false;
  shown.textContent = `Walking up to ${cap} MiB of GPU memory...`;
  const started = performance.now();
  // Try each power preference in turn, as the fingerprint does, so a browser that gives no adapter for one still
  // walks where any is to be had; the first that opens one is used, else the last attempt's problem is reported.
  let result = null;
  for (const { power, fallback } of adapterChoices) {
    result = await measured(fallback, () => probes.probe_memory(power, fallback, cap));
    if (!result.answer.problems.length) break;
  }
  const { answer, adapter } = result;
  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  const mib = Math.round(answer.bytes / 2 ** 20);
  const stopped = answer.refused ? "the browser refused more" : "the walk reached its cap";
  const model = adapter ? adapterModel(adapter.info) || "an adapter that names nothing" : "no adapter";
  const walked = `GPU memory on ${model}: ${mib} MiB allocated in ${seconds}s before ${stopped}.`;
  shown.textContent = answer.problems.length ? answer.problems.join("; ") : walked;
  await tell(`memory walk: ${shown.textContent}`);
};

// What the registry makes of the judgements, as one line: how many it already records, how many are new and how many
// are seen somewhere new.
const judgedText = (judgements) => {
  const count = (kind) => judgements.filter((judgement) => judgement.kind === kind).length;
  const recorded = `${count("recorded")} already on record here`;
  const kinds = `${count("sighting")} known but first seen here, and ${count("new")} new`;
  return `Of ${judgements.length} probe sets: ${recorded}, ${kinds}.`;
};

// The known signatures proposed as seen somewhere new, each as an item naming its interface and its entry's label.
const showSightings = (proposed) => {
  const items = proposed
    .filter(({ kind }) => kind === "sighting")
    .map(({ submission: given, label }) => {
      const item = document.createElement("li");
      item.textContent = `${given.interface}: ${label}`;
      return item;
    });
  field("sightings-list").replaceChildren(...items);
  field("sightings").hidden = items.length === 0;
};

// The name a registry row knows its device by: the machine it names, or failing that its GPU's model, or nothing.
const knownAs = (row) => row.device || row.gpu_version || "";

// Whether a row was measured in a browser, as a visit to this page is. wgpu run on its own records `none`, and answers
// otherwise: a browser hides features, such as cooperative matrices, that wgpu alone reaches.
const inBrowser = (row) => row.browser !== "none";

// The engine each browser the registry names draws with: browsers sharing one answer alike on the same GPU, where
// browsers on different engines answer some probe sets otherwise. On iOS every browser draws with WebKit.
const engines = new Map([
  ["brave", "blink"],
  ["chrome", "blink"],
  ["chromium", "blink"],
  ["edge", "blink"],
  ["opera", "blink"],
  ["samsung-internet", "blink"],
  ["firefox", "gecko"],
  ["librewolf", "gecko"],
  ["mullvad-browser", "gecko"],
  ["tor-browser", "gecko"],
  ["gnome-web", "webkit"],
  ["safari", "webkit"],
]);

// The engine the browser of `row` draws with, or the browser's own name where the registry knows no engine for it.
const engineOf = (row) => (row.os === "ios" ? "webkit" : (engines.get(row.browser) ?? row.browser));

// The engine the browser of a visit's row `seen` draws with, or nothing where the registry knows none for it, which
// then compares the visit with every browser's rows.
const visitEngine = (seen) => (seen.os === "ios" || engines.has(seen.browser) ? engineOf(seen) : "");

// The devices the browser rows of `entry` name, only those drawn with `engine` where it is given.
const namesOf = (entry, engine) => {
  const rows = (entry.seen ?? []).filter((row) => inBrowser(row) && (!engine || engineOf(row) === engine));
  return new Set(rows.map(knownAs).filter(Boolean));
};

// The devices the registry records answering the probe set of `judgement` otherwise, on the visit's browser engine:
// those seen on another entry of its interface and not on the one it matched. A device never seen answering that probe
// set is not among them, since a gap in the registry says nothing of how it answers; nor is one seen on another
// engine, which answers some probe sets otherwise on the same GPU.
const answeredOtherwise = (judgement, known) => {
  const { interface: name, seen } = judgement.submission;
  const engine = visitEngine(seen);
  const same = judgement.entry ? namesOf(judgement.entry, engine) : new Set();
  const others = new Set();
  for (const entry of known.signatures ?? []) {
    if (entry.interface !== name || entry === judgement.entry) continue;
    for (const device of namesOf(entry, engine)) {
      if (!same.has(device)) others.add(device);
    }
  }
  return others;
};

// The devices the registry records giving any of the `telling` answers on the visit's browser engine, each with how
// many of them it is on record for, those on record for the most first: `alike`, those it records answering none of
// them otherwise, and `seen`, every one, for the closest where no device is alike.
const devicesOf = (telling, known) => {
  const on = new Map();
  for (const { entry, submission: given } of telling) {
    if (!entry) continue;
    for (const device of namesOf(entry, visitEngine(given.seen))) on.set(device, (on.get(device) ?? 0) + 1);
  }
  const ruledOut = new Set(telling.flatMap((judgement) => [...answeredOtherwise(judgement, known)]));
  const seen = [...on.keys()]
    .sort((one, other) => on.get(other) - on.get(one) || one.localeCompare(other))
    .map((device) => ({ device, on: on.get(device) }));
  return { alike: seen.filter((candidate) => !ruledOut.has(candidate.device)), seen };
};

// The most devices the verdict lists as the closest to one no recorded device matches; the rest are counted.
const closestShown = 8;

// What the registry `known` makes of a device from the `judgements` of the probe sets it answered. A device is alike
// when the registry records it giving some of the same answers and none other, in the same browser: `unique` when one
// device alone is, `several` when more than one is, which the probes then cannot tell apart. `partial` is a device
// some of whose answers are on record but that every recorded device answered otherwise somewhere, or that are on
// record from other engines alone, and `new` one none of whose answers are. A withheld probe set says nothing of the
// device, so it is not counted, and `withheld` is a device whose browser withheld every one. It gives the kind, the
// devices alike or failing that the closest, each with how many of the answers it is on record for, and a short badge.
const verdictOf = (judgements, known) => {
  const telling = judgements.filter(({ submission: given }) => !given.blocked);
  const matched = telling.filter(({ entry }) => entry);
  const counts = { matched: matched.length, telling: telling.length };
  if (telling.length === 0) return { kind: "withheld", names: [], counts, badge: "withheld" };
  if (matched.length === 0) return { kind: "new", names: [], counts, badge: "new" };
  const { alike, seen } = devicesOf(telling, known);
  if (alike.length === 1) return { kind: "unique", names: alike, counts, badge: alike[0].device };
  if (alike.length > 1) return { kind: "several", names: alike, counts, badge: `${alike.length} devices alike` };
  return { kind: "partial", names: seen, counts, badge: "partly known" };
};

// A device the verdict names, with how many of the `telling` answers its registry signatures are identical for, where
// that is not all.
const onRecord = ({ device, on }, telling) =>
  on < telling ? `${device} (identical signatures for ${on} of ${telling})` : device;

// The invitation to send what a recognised device answered: a model the registry has not seen answering alike, such
// as an older chip of the same family, is as worth knowing as a new signature.
const welcomeAlike =
  "Is yours a different model? Name it under Your device and send the results: knowing that another device gives " +
  "identical answers is just as useful as a new signature.";

// The verdict's heading, its explanation, the devices it names, and its invitation, for the whole visit.
const verdictText = ({ kind, names, counts }) => {
  const listedNames = names.map((name) => onRecord(name, counts.telling));
  if (kind === "unique") {
    const [only] = names;
    const all = only.on === counts.telling;
    const alone = "No other device in the registry gives these answers in a browser like this one.";
    const gaps = all
      ? alone
      : `${alone} It gives identical signatures for ${only.on} of these ${counts.telling} probe sets.`;
    const title = all ? `Recognised uniquely: ${only.device}` : `Probably: ${only.device}`;
    return { title, detail: gaps, devices: [], welcome: welcomeAlike };
  }
  if (kind === "several") {
    const alike = "The registry records each of these devices giving these answers and none other, in a browser like";
    const detail = `${alike} this one, so the probes cannot tell them apart:`;
    return { title: "Recognised, but not uniquely", detail, devices: listedNames, welcome: welcomeAlike };
  }
  const welcome = "Sending the results adds your device.";
  if (kind === "partial") {
    const unknown = counts.telling - counts.matched;
    const why = unknown
      ? `${unknown} of ${counts.telling} probe sets are new to the registry, and every device on record answers`
      : "Each answer is on record, but every device on record answers";
    const more = listedNames.length - closestShown;
    const shown = listedNames.slice(0, closestShown);
    const devices = more > 0 ? [...shown, `and ${more} more`] : shown;
    const otherwise = `${why} at least one of them otherwise in a browser like this one. The closest:`;
    const elsewhere = "These answers are on record only from browsers that draw otherwise, so they name no device.";
    const detail = names.length ? otherwise : elsewhere;
    return { title: "Not recognised as a known device", detail, devices, welcome };
  }
  if (kind === "withheld") {
    const hidden = "The browser withheld every probe set, so these results cannot say which device this is.";
    return { title: "Not identifiable", detail: hidden, devices: [], welcome: "" };
  }
  const none = "None of these probe sets is on record yet.";
  return { title: "New to the registry", detail: none, devices: [], welcome };
};

// Show what the registry `known` makes of the visit as a whole, and of each GPU on its badge. Each judgement is the
// submitter's at the same place.
const showVerdicts = (submitters, judgements, known) => {
  const verdict = verdictOf(judgements, known);
  const { title, detail, devices, welcome } = verdictText(verdict);
  field("verdict").className = `card ${verdict.kind}`;
  field("verdict-title").textContent = title;
  field("verdict-detail").textContent = detail;
  const items = devices.map((name) => {
    const item = document.createElement("li");
    item.textContent = name;
    return item;
  });
  field("verdict-devices").replaceChildren(...items);
  field("verdict-devices").hidden = items.length === 0;
  field("verdict-welcome").textContent = welcome;
  field("verdict").hidden = false;
  const badges = new Map();
  submitters.forEach((submitter, index) => {
    if (!badges.has(submitter.badge)) badges.set(submitter.badge, []);
    badges.get(submitter.badge).push(judgements[index]);
  });
  for (const [badge, own] of badges) {
    const gpuVerdict = verdictOf(own, known);
    badge.className = `badge ${gpuVerdict.kind}`;
    badge.textContent = gpuVerdict.badge;
    badge.hidden = false;
  }
  return title;
};

// The registry as JSON, which every probe set is held against to say whether it knows the device: the one a static
// site was built with, or the one the serving gpu-probe-server holds now. Null where it cannot be read.
const readRegistry = () =>
  fetch("/signatures.json").then(
    (response) => (response.ok ? response.json() : null),
    () => null,
  );

// Each submitter's submission, as its row stands.
const submissionsOf = (submitters) => submitters.map((shown) => JSON.parse(shown.line()));

// Propose what the run found on GitHub, as a page no server serves does. A site without the registry proposes
// everything, and says so. A probe set the registry records is left out unless asked for, since one seen on another
// device that shares its signature is still worth sending. The proposals follow every edit to a row, so what is
// proposed is what the rows say. Making them is asynchronous, so only the latest edit's are shown.
const propose = async (submitters) => {
  const known = await readRegistry();
  field("propose").hidden = false;
  // GitHub's iOS app claims these links and drops the filled-in file, so warn where that is where they will open.
  if (isIos(navigator.userAgent)) field("iphone-note").hidden = false;
  let edits = 0;
  let title = "";
  const fill = async () => {
    edits += 1;
    const edit = edits;
    const submissions = submissionsOf(submitters);
    const judgements = known
      ? judged(submissions, known)
      : submissions.map((given) => ({ submission: given, kind: "new" }));
    const everything = field("everything").checked;
    const proposed = judgements.filter(({ kind }) => everything || kind !== "recorded");
    const made = await proposals(proposed.map(({ submission: given }) => given));
    if (edit !== edits) return;
    if (known) title = showVerdicts(submitters, judgements, known);
    const unread = "The registry could not be read, so every probe set is proposed.";
    const nothing = made.length ? "" : " There is nothing new to send, unless you tick the box below.";
    field("judged").textContent = known ? `${judgedText(judgements)}${nothing}` : unread;
    showSightings(proposed);
    field("proposals").replaceChildren(...made.map(showProposal(made.length)));
    field("more").hidden = made.length < 2;
  };
  await fill();
  // An older browser tells a checkbox's change only by `change`; the edit counter drops a fill made twice.
  document.addEventListener("input", fill);
  document.addEventListener("change", fill);
  status.textContent = title ? `Probed. ${title}.` : "Probed. Check each row, then propose the results on GitHub.";
  // The verdict says what the status would, so the status is kept for a driver alone.
  field("progress").hidden = Boolean(title);
  await tell(status.textContent);
};

// Offer the run's submitters to the server that serves the page. Every set is submitted in turn, the button off
// meanwhile so a second press cannot send them twice, and how each went is written to the status. It opens
// "Submitted." only when every set went in or was there already, and there was one to send: that is what a driver
// reading it is told the run succeeded by. What the registry makes of the device is shown as a static site shows it,
// and again after every edit to a row and every submission, since either changes the answer; only the latest is shown.
const offer = async (submitters, missing) => {
  let judgings = 0;
  const recognise = async () => {
    judgings += 1;
    const judging = judgings;
    const known = await readRegistry();
    if (!known || judging !== judgings) return "";
    return showVerdicts(submitters, judged(submissionsOf(submitters), known), known);
  };
  const submitAll = async () => {
    const button = field("submit-all");
    button.disabled = true;
    status.className = "";
    field("progress").hidden = false;
    const outcomes = [];
    for (const shown of submitters) {
      status.textContent = `Submitting ${outcomes.length + 1} of ${submitters.length} probe sets...`;
      outcomes.push(await shown.submit());
    }
    const lines = outcomes.map((outcome) => outcome.line).join("\n");
    const taken = outcomes.length > 0 && outcomes.every((outcome) => outcome.kind !== "bad");
    const verdict = taken ? "Submitted." : "Not submitted.";
    status.className = taken ? "" : "bad";
    status.textContent = `${verdict}${missing}\n${lines}`;
    button.disabled = false;
    await recognise();
    await tell(status.textContent);
  };
  // The button stays off until every probe set has been measured, which is only now.
  field("submit-all").hidden = false;
  field("submit-all").disabled = submitters.length === 0;
  field("submit-all").addEventListener("click", submitAll);
  const title = await recognise();
  document.addEventListener("input", recognise);
  document.addEventListener("gpu-probe-submitted", recognise);
  const recognised = title ? ` ${title}.` : "";
  status.textContent = `Probed.${recognised} Check each row, then submit.${missing}`;
  field("progress").hidden = Boolean(title);
  if (query.has("submit")) await submitAll();
};

// Say the run failed, and why. The server is told the browser and where the error arose too, since that is what
// finding its cause needs, and a button sends it again, saying whether it arrived, for a phone whose first post was
// lost. A static host has no server to tell, so there a link emails the same lines instead.
const fail = async (error) => {
  field("progress").hidden = false;
  status.className = "bad";
  status.textContent = `The probes could not run: ${String(error)}`;
  const stack = error?.stack ? [`stack: ${error.stack}`] : [];
  const lines = [status.textContent, `user agent: ${navigator.userAgent}`, ...stack];
  const report = lines.join("\n");
  const told = await tell(report);
  if (!served) {
    const mail = document.createElement("p");
    mail.appendChild(window.gpuProbeMailLink(lines));
    status.parentNode.insertBefore(mail, status.nextSibling);
    return;
  }
  const button = document.createElement("button");
  button.textContent = "Send this error to the server";
  const outcome = document.createElement("p");
  outcome.textContent = told ? "The server has been told." : "";
  button.addEventListener("click", async () => {
    button.disabled = true;
    outcome.textContent = "Sending...";
    const sent = await tell(report);
    outcome.textContent = sent ? "Sent: the server has logged it." : "Not sent: the server did not answer.";
    button.disabled = false;
  });
  status.after(button, outcome);
};

// The tab an arrow, Home or End key moves to from `here`, or null for a key that does not move between the tabs.
const tabForKey = (key, here, last) => {
  switch (key) {
    case "ArrowRight":
      return here === last ? 0 : here + 1;
    case "ArrowLeft":
      return here === 0 ? last : here - 1;
    case "Home":
      return 0;
    case "End":
      return last;
    default:
      return null;
  }
};

// The run, in a function rather than at the module's top level: the legacy build bundles this module into a classic
// script, which cannot await at its top level.
const run = async () => {
  served = await fetch("/signatures.yaml").then(
    (response) => response.ok,
    () => false,
  );
  try {
    probes = await probesReady();
    await fillShared();
    // A server's operator checks each row before submitting, so there the rows start unfolded.
    field("row-details").open = served;
    const { submitters, problems } = await probeAll();
    await step("Finishing...");
    await probeMemory();
    const missing = problems.length ? ` Not probed: ${problems.join("; ")}.` : "";
    field("missing").textContent = missing.trim();
    field("missing").hidden = !missing;
    field("gpus-heading").hidden = false;
    await (served ? offer(submitters, missing) : propose(submitters));
  } catch (error) {
    await fail(error);
  } finally {
    field("spinner").hidden = true;
    // The fingerprint run no longer holds navigator.gpu, so a memory fill can safely request its own adapter now.
    probing = false;
    if (navigator.gpu) {
      field("oom-exhaust").disabled = false;
      field("oom-fill").disabled = false;
    }
  }
};

// The memory stress tab: filling the GPU's memory and holding it. It is never run on load -- a visitor only looking has
// no business filling a GPU's memory -- so it waits for a tap on one of its buttons. The held memory is freed when the
// next fill starts or the Release button is pressed; a closed tab frees it too.
const showView = (name) => {
  for (const view of ["fingerprint", "memory"]) {
    field(`view-${view}`).hidden = view !== name;
    const tab = field(`tab-${view}`);
    const selected = view === name;
    tab.setAttribute("aria-selected", String(selected));
    // Roving tabindex: only the selected tab is in the tab order, as the WAI-ARIA tabs pattern expects.
    tab.tabIndex = selected ? 0 : -1;
  }
};

// The memory a fill is holding, kept so the buttons can free it; null when nothing is held.
let hold = null;
// True while a fill is running, so the global handlers below log only the errors a fill raises, not unrelated ones.
let filling = false;
// The last successful fill's held-size summary, so Release can report the memory freed without erasing how far the
// fill reached.
let heldSummary = "";
const releaseHold = () => {
  if (hold) {
    hold.free();
    hold = null;
  }
  field("oom-release").hidden = true;
};

// The held size as text, in GiB once it reaches a gibibyte so a large fill does not read as thousands of MiB.
const sizeText = (mib) => (mib >= 1024 ? `${(mib / 1024).toFixed(1)} GiB` : `${mib} MiB`);

// The last fill is remembered in localStorage so a reload after a crash can show how far it got -- even on the static
// deploy with no server to post to, and even when the tab was killed mid-fill before anything could be shown. Every
// access is guarded: storage can be absent or throw (private windows, blocked site data), and the test must still run.
const lastFillKey = "gpu-probe-oom-last";
let fillRecord = {};
const saveFillRecord = () => {
  try {
    localStorage.setItem(lastFillKey, JSON.stringify(fillRecord));
  } catch {
    // Remembering is best-effort; a browser that refuses storage simply shows no last-run line.
  }
};

// Record how far the fill reached and in what state, dated by `step` so a later heartbeat can show the page
// outlived the fill even when the state is left at "running". `reason` is the device's reason for a refusal, or the
// error where the fill failed, kept so the last-attempt line can report it.
const rememberFill = (state, mib, buffers, reason) => {
  fillRecord = { ...fillRecord, state, mib, buffers, reason, step: Date.now() };
  saveFillRecord();
};

// Show the remembered last fill as the data recorded for it, not a verdict read off it: its state, how far it reached,
// its heartbeat count, and how long the page's heartbeat ran past the last fill step (so a page that outlived a lost
// GPU is told apart from one whose tab was killed by the number, not a guess), and the reason where one was recorded.
const showLastFill = () => {
  const line = field("oom-last");
  let last = null;
  try {
    last = JSON.parse(localStorage.getItem(lastFillKey) ?? "null");
  } catch {
    last = null;
  }
  if (!last || typeof last.mib !== "number") {
    line.hidden = true;
    return;
  }
  const facts = [`state ${last.state}`, `reached ${sizeText(last.mib)} in ${last.buffers} buffers`];
  if (typeof last.beats === "number") facts.push(`${last.beats} heartbeats`);
  if (typeof last.beat === "number" && typeof last.step === "number") {
    facts.push(`page beat ${((last.beat - last.step) / 1000).toFixed(1)}s past its last fill step`);
  }
  if (last.reason) facts.push(`reason: ${last.reason}`);
  line.textContent = `Last attempt in this browser -- ${facts.join("; ")}.`;
  line.hidden = false;
};

// A heartbeat running while a fill is in flight, independent of WebGPU: it ticks a visible counter (a frozen page
// shows a frozen count), pings the server, and dates the storage record -- so a lost GPU that leaves the page alive
// is not mistaken for a killed browser.
let heartbeat = null;
let beats = 0;
const startHeartbeat = () => {
  beats = 0;
  field("oom-beat").hidden = false;
  field("oom-beat-n").textContent = "0";
  heartbeat = setInterval(() => {
    beats += 1;
    field("oom-beat-n").textContent = String(beats);
    fillRecord = { ...fillRecord, beat: Date.now(), beats };
    saveFillRecord();
    void tell(`heartbeat: page alive, ${beats} beats`);
  }, 1000);
};
const stopHeartbeat = () => {
  if (heartbeat !== null) {
    clearInterval(heartbeat);
    heartbeat = null;
  }
};

// The MiB the running total has to climb past the last one posted to the server before the next is posted, so a fill of
// thousands of MiB does not post hundreds of times.
const fillStep = 512;

// The first few steps are each posted whatever the threshold, so a browser that dies within the first gibibyte still
// leaves a trail of how far it got.
const earlySteps = 4;

// WebGPU's own account of a lost device, which the wasm fill does not surface: wgpu's lost callback keeps only that the
// device went, not why. The last GPUDevice.lost reason and message, and the last uncaptured GPUError, caught here; null
// until one happens.
let webgpuLoss = null;

// Which fill a device belongs to: bumped at the start of each fill, captured when a device opens, and checked in that
// device's loss handlers so a delayed event from an earlier fill's device cannot overwrite the current fill's loss.
let fillAttempt = 0;

// Tee every WebGPU device the page opens so its loss is described in WebGPU's own words. Patched once at the prototype,
// before any probe or fill opens a device, since wgpu opens the device itself through the page's `navigator.gpu`. The
// fill's error then carries the GPUDevice.lost reason ("destroyed" when WebKit tears the device down under pressure) or
// the uncaptured GPUOutOfMemoryError, rather than only the wrapper's "the GPU was lost".
const teeWebgpuDevices = () => {
  if (!navigator.gpu || typeof GPUAdapter === "undefined") return;
  const open = GPUAdapter.prototype.requestDevice;
  GPUAdapter.prototype.requestDevice = async function requestDevice(...args) {
    const device = await open.apply(this, args);
    // Tie this device to the fill in flight when it opened, so its loss is ignored once a later fill has begun.
    const attempt = fillAttempt;
    void device.lost.then((info) => {
      if (attempt !== fillAttempt) return;
      webgpuLoss = `GPUDevice.lost: ${info.reason}${info.message ? ` -- ${info.message}` : ""}`;
    });
    device.addEventListener("uncapturederror", (event) => {
      if (attempt !== fillAttempt) return;
      const error = event.error;
      webgpuLoss = `${error?.constructor?.name ?? "GPUError"}: ${error?.message ?? ""}`;
    });
    return device;
  };
};

// Whether something a fill surfaced is the browser's out-of-memory error: by its type where the browser names that
// type, and by its text otherwise (a thrown GPUOutOfMemoryError, a wasm panic naming it, a window error's message).
// It lets the page say an out-of-memory was what stopped a fill rather than leave it reading as an unexplained stop.
const isOutOfMemory = (error, detail = "") =>
  (typeof GPUOutOfMemoryError !== "undefined" && error instanceof GPUOutOfMemoryError) ||
  /GPUOutOfMemoryError|out of memory|out-of-memory/i.test(`${error?.message ?? ""} ${String(error ?? "")} ${detail}`);

// Name a device's refusal reason, which the fill reports as the GPUError's own text (wgpu says "Out of Memory"). The
// out-of-memory one is the GPUOutOfMemoryError the WebGPU OutOfMemory error scope catches, so say that outright; any
// other reason, such as a validation error, is shown as the device gave it.
const namedRefusal = (reason) => {
  if (!reason) return "the device gave no reason";
  return isOutOfMemory(null, reason) ? `GPUOutOfMemoryError (${reason})` : reason;
};

// Fill up to `capMib` mebibytes, or everything the browser gives where `capMib` is 0, and hold it. The wasm fill
// reports each step to `onStep`, which shows the running total and posts it to the server, so how far it reached stays
// on record even when the step that ends the attempt is the next one. `announce` says what is starting, since the fill
// may freeze the page before it returns.
const fillMemory = async (capMib, dirty, announce) => {
  const buttons = [field("oom-exhaust"), field("oom-fill")];
  const shown = field("oom-status");
  releaseHold();
  for (const button of buttons) button.disabled = true;
  shown.textContent = `${announce} -- the page may freeze or the tab may crash.`;
  filling = true;
  // Start a fresh attempt: a new fill id (so an earlier device's delayed loss is ignored), no carried-over WebGPU loss,
  // and an empty record so the previous attempt's heartbeat fields cannot show stale beats or a negative elapsed time.
  fillAttempt += 1;
  webgpuLoss = null;
  fillRecord = {};
  // Record the attempt before any allocation, so a tab that dies on the very first buffer still leaves a trail.
  rememberFill("running", 0, 0);
  startHeartbeat();
  // The high-water mark, tracked here rather than read off the hold, since a fill that errors (a lost device on a
  // discrete GPU) throws before the hold is assigned, and the catch still needs to know how far it got.
  let reachedMib = 0;
  let reachedBuffers = 0;
  try {
    const ready = await probesReady();
    if (!navigator.gpu) {
      shown.textContent = "This browser offers no WebGPU, so there is nothing to fill.";
      return;
    }
    const started = performance.now();
    const secs = () => ((performance.now() - started) / 1000).toFixed(1);
    await tell(`memory fill: starting -- ${announce}`);
    let posted = 0;
    // Called from the wasm fill after each buffer, with the mebibytes held so far and how many buffers that is.
    const onStep = (mib, buffers) => {
      reachedMib = mib;
      reachedBuffers = buffers;
      shown.textContent = `Holding ${sizeText(mib)} in ${buffers} buffers (${secs()}s)...`;
      // Remember the running total, marked "running", so a reload after a crash shows how far this attempt got.
      rememberFill("running", mib, buffers);
      // Post the running total on each of the first few steps, then on each one over the threshold, so the server's log
      // keeps the high-water mark when a crash takes the page -- a browser that dies within the first gibibyte (Safari
      // did) still leaves its growth behind. Not awaited, so the posts do not slow the fill.
      if (buffers <= earlySteps || mib - posted >= fillStep) {
        posted = mib;
        void tell(`memory fill: ${mib} MiB in ${buffers} buffers after ${secs()}s`);
      }
    };
    // Open the best adapter the browser will give, trying each power preference in turn as the fingerprint does: a
    // browser that gives no adapter for one preference (the iOS Simulator gives none for any) still fills where any is
    // to be had. A preference that opens no adapter throws before the first buffer, so an attempt that has held nothing
    // is retried with the next; one that has begun holding is the real fill, and its error stands.
    let openError = null;
    for (const { power, fallback } of adapterChoices) {
      try {
        hold = await ready.exhaust_memory(power, fallback, capMib, dirty, onStep);
        break;
      } catch (error) {
        if (reachedBuffers > 0) throw error;
        openError = error;
      }
    }
    if (!hold) throw openError ?? new Error("WebGPU gave no adapter for any power preference");
    // When the device refused, say so with its own reason named: an out-of-memory refusal is a GPUOutOfMemoryError.
    const named = hold.refused ? namedRefusal(hold.reason) : undefined;
    const stopped = hold.refused ? `the device refused more: ${named}` : "it reached the limit you set";
    heldSummary = `Held ${sizeText(hold.mib)} in ${hold.buffers} buffers (${secs()}s) -- ${stopped}.`;
    shown.textContent = `${heldSummary} Press Release to free it.`;
    field("oom-release").hidden = false;
    // The fill reached its own end, so mark it done: a reload will show it did not bring the browser down.
    rememberFill("done", hold.mib, hold.buffers, named);
    showLastFill();
    await tell(`memory fill: held ${hold.mib} MiB in ${hold.buffers} buffers -- ${stopped}`);
  } catch (error) {
    // The fill errored (often a lost device on a discrete GPU) rather than returning a hold, so the high-water mark
    // comes from the last step, not the hold -- which was never assigned. No out-of-memory error was raised: a lost
    // device leaves the error scopes empty, which is why this reads "the GPU was lost" and not a refusal.
    // Let the device's lost handler, teed above, run before the reason is read: it and this throw both fall out of the
    // same device loss, in no fixed order.
    await new Promise((resolve) => setTimeout(resolve, 0));
    const reached = reachedMib ? ` after ${sizeText(reachedMib)}` : "";
    const message = error?.message ? String(error.message) : String(error);
    // Name an out-of-memory outright, so a refusal that reaches the page as a thrown GPUOutOfMemoryError (rather than
    // the handled refusal the walk usually returns) is said plainly instead of reading as some unexplained failure.
    // Read the captured loss into a const string: webgpuLoss is a `let` the device callbacks assign, so its type
    // evolves and cannot stand in a template; "" stands for no loss, as before.
    const loss = webgpuLoss ? String(webgpuLoss) : "";
    const oom = isOutOfMemory(error, loss);
    // Carry WebGPU's own word for the loss where it gave one, so the page says GPUDevice.lost: destroyed rather than
    // only the wrapper's "the GPU was lost".
    const named = oom ? "the GPU ran out of memory (GPUOutOfMemoryError)" : `${message}${loss ? ` (${loss})` : ""}`;
    shown.textContent = `Fill stopped${reached}: ${named}.`;
    rememberFill("error", reachedMib, reachedBuffers, named);
    showLastFill();
    await tell(`memory fill error:${reached} ${named}`);
  } finally {
    stopHeartbeat();
    filling = false;
    for (const button of buttons) button.disabled = false;
  }
};

// An error a fill raises -- a lost GPU, an out-of-memory the browser throws rather than returns, a crash in the GPU
// process -- may surface as a window error or an unhandled rejection rather than from the fill call, which the fill's
// own catch never sees. Logged to the server here too, so the attempt leaves a reason behind even when it ends badly.
const logFillError = (detail, error) => {
  // An out-of-memory error is the fill's even when it arrives after the fill call has returned, so it is always
  // surfaced; without this it would be swallowed here and the page would read as if the fill simply stopped.
  const oom = isOutOfMemory(error, detail);
  if (!filling && !oom) return;
  field("oom-status").textContent = oom ? "The GPU ran out of memory (GPUOutOfMemoryError)." : `Fill error: ${detail}`;
  void tell(`memory fill error: ${oom ? "GPUOutOfMemoryError" : detail}`);
};

const wireMemoryTab = () => {
  // Without WebGPU there is nothing to stress, so the controls are hidden and the tab says so instead of offering a
  // button that could only fail. `navigator.gpu` being absent is what a browser with no WebGPU shows.
  if (!navigator.gpu) {
    field("oom-controls").hidden = true;
    field("oom-unsupported").hidden = false;
  } else {
    // The fingerprint run, which starts on load, holds navigator.gpu while it probes, so keep fills off until it ends.
    field("oom-exhaust").disabled = true;
    field("oom-fill").disabled = true;
  }
  // Show how the last attempt in this browser ended, which is how a crash that killed the tab leaves its mark.
  showLastFill();
  addEventListener("error", (event) => logFillError(event.message || String(event.error ?? "error"), event.error));
  addEventListener("unhandledrejection", (event) => {
    const reason = event.reason;
    logFillError(`unhandled rejection: ${reason?.message ? reason.message : reason}`, reason);
  });
  field("tab-fingerprint").addEventListener("click", () => showView("fingerprint"));
  field("tab-memory").addEventListener("click", () => showView("memory"));
  // Arrow, Home and End keys move between the tabs and focus the one they select, per the WAI-ARIA tabs pattern.
  const order = ["fingerprint", "memory"];
  const selectedTab = () => order.findIndex((view) => field(`tab-${view}`).getAttribute("aria-selected") === "true");
  field("tabs").addEventListener("keydown", (event) => {
    const next = tabForKey(event.key, selectedTab(), order.length - 1);
    if (next === null) return;
    event.preventDefault();
    showView(order[next]);
    field(`tab-${order[next]}`).focus();
  });
  // Start a fill, in the mode the checkbox selects: dirty fills each buffer with random, non-compressible data.
  const startFill = (capMib, label) => {
    if (probing) return;
    const dirty = field("oom-dirty").checked;
    void fillMemory(capMib, dirty, dirty ? `${label} with random data` : label);
  };
  field("oom-exhaust").addEventListener("click", () => startFill(0, "Filling the GPU's memory with no limit"));
  field("oom-fill").addEventListener("click", () => {
    const given = Number.parseInt(field("oom-limit").value, 10);
    const cap = Number.isFinite(given) && given > 0 && given < 2 ** 32 ? given : 1024;
    startFill(cap, `Filling up to ${cap} MiB`);
  });
  field("oom-release").addEventListener("click", () => {
    releaseHold();
    // Append to the fill's summary rather than replace it, so how far the fill reached stays on the page once freed.
    const freed = "Released the held memory.";
    field("oom-status").textContent = heldSummary ? `${heldSummary} ${freed}` : freed;
  });
};

teeWebgpuDevices();
wireMemoryTab();
void run();
