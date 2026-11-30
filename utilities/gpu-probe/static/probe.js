// The probe page's script: it runs every probe set the browser offers, shows each GPU's row and signatures, and
// submits them to the server that serves the page, or proposes them on GitHub where none does.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import { architectureOf, browserOf, collectFacts, isIos, systemHintsOf, systemOf } from "/facts.js";
import { loadProbes } from "/load_probes.js";
import { angleParts, browserMajorOf, deviceOf, gpuModelOf, identify, judged, maskNames, proposals } from "/propose.js";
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

// The API a browser drives its GPU through, as the registry names it, from where ANGLE names it.
const apis = [
  [/Vulkan/, "vulkan"],
  [/OpenGL ES/, "opengl-es"],
  [/OpenGL/, "opengl"],
  [/Direct3D11|D3D11/, "d3d11"],
  [/Metal/, "metal"],
];

// The registry's GPU vendor for each name a driver gives its vendor by, as ANGLE passes it on or WebGL reports it,
// lowercased, or as WebGPU's adapter names it, `img-tec` for Imagination's; a name the registry already uses maps to
// itself. A Map rather than an object, so that looking a name up needs nothing newer than the oldest browsers the page
// runs on, and no inherited key is ever mistaken for one.
const vendorNames = new Map([
  ["arm", "arm"],
  ["ati technologies inc.", "amd"],
  ["img-tec", "imgtec"],
  ["imagination technologies", "imgtec"],
  ["nvidia", "nvidia"],
  ["nvidia corporation", "nvidia"],
  ["qualcomm", "qualcomm"],
  ["samsung electronics co. ltd.", "samsung"],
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
  const [vendor, named = "", ...rest] = angleParts(inner);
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
// through, in the forms `angleParts` reads.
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

// What the page was opened with: `device` names the machine, `os_version` the system's version and `cpu_version` the
// processor, in place of what the browser says of any, `defence` the privacy setting the browser has in force,
// `environment` the driver settings the browser was started under, such as `INTEL_DEBUG=nofc`, which neither a page
// nor its visitor can see -- only whoever started the browser knows them -- and `submit` submits every probe
// set once probed. `browser`, `browser_version` and `window` say what a driver knows and the page cannot: LibreWolf,
// Mullvad Browser and Tor Browser each report themselves as Firefox, and Mullvad Browser always browses privately.
// `brand_version` is the browser's own version where it is not the engine's: Brave reports only its Chromium version,
// which the row records, so its own goes in the labels alone.
const query = new URLSearchParams(location.search);
const brandVersion = query.get("brand_version") ?? "";

// Where the page remembers the device a visitor named, so the next browser they open the page in on the same site
// names it too. Storage a browser refuses, as some do in a private window, leaves it unremembered.
const deviceKey = "gpu-probe-device";
const rememberedDevice = () => {
  try {
    return localStorage.getItem(deviceKey) ?? "";
  } catch {
    return "";
  }
};
const rememberDevice = () => {
  try {
    localStorage.setItem(deviceKey, field("device").value.trim());
  } catch {
    // Not remembered; the field still holds it for this visit.
  }
};

// Where a visitor looks up each part of the row a browser does not give, on each system. A system a part has no entry
// for has nowhere a visitor can read it, so the page does not ask it there: an iPhone shows nobody its chip, and an
// Android phone's Settings rarely name its processor.
const whereToFind = {
  device: {
    macos:
      "Apple menu, About This Mac: the name at the top and the line under it, such as MacBook Pro 16-inch, M5 Pro.",
    ios: "Settings, General, About: Model Name.",
    android: "Settings, About phone: the model name.",
    windows: "Type msinfo32 in Start to open System Information: System Manufacturer and System Model.",
    linux: "In a terminal, hostnamectl: the Hardware Vendor then the Hardware Model, such as Dell Precision 5570.",
  },
  os_version: {
    macos: "Apple menu, About This Mac: the macOS line, such as 27.2.1 (26B131).",
    ios: "Settings, General, About: iOS Version, or iPadOS Version on an iPad.",
    android: "Settings, About phone: Android version.",
    windows: "Settings, System, About: the Windows Edition's 10 or 11 and the OS build, written as 11 (26200).",
    linux: "Settings, About, or the PRETTY_NAME line of /etc/os-release, such as Pop!_OS 24.04 or Ubuntu 24.04.",
  },
  cpu_version: {
    macos: "Apple menu, About This Mac: the Chip or Processor line.",
    windows: "Settings, System, About: the Processor line.",
    linux: "In a terminal, lscpu: the Model name line.",
  },
};

// Ask the visitor for part `id` of the row where the page has no value for it and the visitor can look it up, saying
// where; a driver that gave it in the query has answered already.
const askFor = (id, os, unanswered) => {
  const where = whereToFind[id][os];
  field(`ask-${id}`).hidden = !(where && unanswered && !query.has(id));
  field(`where-${id}`).textContent = where ?? "";
};

// The architecture a processor's name implies: Apple's M chips and Qualcomm's Snapdragon are ARM, Intel's and AMD's
// x86-64. A name that says neither leaves the architecture as the browser gave it.
const architectureNamed = (name) => {
  if (/\b(Apple M\d|Snapdragon|Ampere|Graviton|Cortex)/i.test(name)) return "aarch64";
  if (/\b(Intel|AMD|Ryzen|Xeon|EPYC|Athlon|Pentium|Celeron)\b/i.test(name)) return "x86_64";
  return "";
};

// An Apple silicon Mac's GPU is part of its chip, so a GPU the browser names as an M chip's names the processor too.
const chipOf = (gpu) => /^(Apple M\d+(?: Pro| Max| Ultra)?) GPU$/.exec(gpu)?.[1] ?? "";

// The privacy settings each browser has that change what a probe reads, as the registry records them, which of them
// the browser has on as it ships, and where its visitor finds which is in force. LibreWolf, Mullvad Browser and
// Tor Browser ship with resistFingerprinting on, Firefox with fingerprintingProtection on in a private window only,
// and Safari with its fingerprinting protection on in Private Browsing only.
const forkNames = { librewolf: "LibreWolf", "mullvad-browser": "Mullvad Browser", "tor-browser": "Tor Browser" };
const aboutConfig =
  "Type about:config in the address bar and search for fingerprinting: a setting shown in bold has been changed.";
const safariPlaces = {
  macos: "Safari, Settings, Advanced: Use advanced tracking and fingerprinting protection.",
  ios: "Settings, Apps, Safari, Advanced: Advanced Tracking and Fingerprinting Protection.",
};
const defencesOf = (browser, os, isPrivate) => {
  const fork = forkNames[browser];
  if (fork) {
    const shipped = `privacy.resistFingerprinting, on as ${fork} ships`;
    const choices = [
      [shipped, "On, as it ships"],
      ["", "Turned off"],
    ];
    return { choices, chosen: shipped, where: aboutConfig };
  }
  if (browser === "firefox") {
    const protection = "privacy.fingerprintingProtection on";
    const choices = [
      ["", "Off, or not sure"],
      [protection, "fingerprintingProtection on"],
      ["privacy.resistFingerprinting on", "resistFingerprinting on"],
    ];
    const where = `${aboutConfig} A private window has fingerprintingProtection on.`;
    return { choices, chosen: isPrivate ? protection : "", where };
  }
  if (browser === "safari" && safariPlaces[os]) {
    const protection = "Advanced Fingerprinting Protection on";
    const choices = [
      ["", "Off, or not sure"],
      [protection, "On"],
    ];
    const where = `${safariPlaces[os]} Private Browsing has it on unless it was turned off there.`;
    return { choices, chosen: isPrivate ? protection : "", where };
  }
  return null;
};

// What Brave's Shields record as when they farble, which they do as Brave ships; whether they did is read from the
// probes, as noise in what they read, so a Brave visitor is not asked.
const braveDefence = "Shields farbling, on as Brave ships";

// The browser and version as the user agent gives them, before a visitor names the Firefox it really is.
let reportedBrowser = ["", ""];

// What the serving probe server says of its machine, where the page runs on that machine, or null elsewhere.
let serverMachine = null;

// The server's machine, where the page is served from it and the server finds the page's request came from one of its
// own addresses; null where it is not served, or the request came from another machine. A driver opening the page
// through a tunnel, which reaches the server from the server's own machine, says so with `remote`, and is asked none.
const sameMachine = async () => {
  if (!served || query.has("remote")) return null;
  // A failed request and an answer that is not JSON alike leave the machine unnamed rather than stop the run.
  const machine = await fetch("/machine")
    .then((response) => (response.ok ? response.json() : null))
    .catch(() => null);
  return machine?.local ? machine : null;
};

// Put the visitor's answers on which Firefox this is, its version, the window and the defence into the row's fields,
// re-asking what depends on them.
const answerBrowser = () => {
  const [browser, version] = reportedBrowser;
  const fork = field("fork").value;
  const isFork = !query.has("browser") && browser === "firefox" && fork !== "firefox";
  field("browser").value = query.get("browser") ?? (isFork ? fork : browser);
  field("ask-fork_version").hidden = !isFork;
  field("where-fork_version").textContent = isFork
    ? `Its own version, in the menu (three lines) under Help, About ${forkNames[fork]}.`
    : "";
  const given = field("fork_version").value.trim();
  const own = given || `reports itself as Firefox ${version}`;
  field("browser_version").value = query.get("browser_version") ?? (isFork ? own : version);
  // Mullvad Browser has no other kind of window, which leaves the visitor's own answer as they gave it for another.
  const isPrivate = field("private").checked || (isFork && fork === "mullvad-browser");
  if (!query.has("window")) field("window").value = isPrivate ? "private" : "normal";
  answerDefence();
  // The intro speaks to the questions, so it shows only while one is asked, and is worded for how many are.
  const asked = [...document.querySelectorAll("#questions .ask")].filter((question) => !question.hidden).length;
  const one = "The browser cannot tell the page this. Your answer is sent with every probe set; leave it if unsure.";
  const many = "The browser cannot tell the page these. Each answer is sent with every probe set; leave any if unsure.";
  field("questions-intro").hidden = asked === 0;
  field("questions-intro").textContent = asked === 1 ? one : many;
};

// Ask which privacy setting is in force where the browser has one a visitor can look up, unless a driver named it.
const answerDefence = () => {
  if (query.has("defence")) return;
  const os = field("os").value;
  // The window the row records decides it, whether a driver named it or the visitor's answer made it.
  const defences = defencesOf(field("browser").value, os, field("window").value === "private");
  field("ask-defence").hidden = !defences;
  if (!defences) return;
  const choice = field("defence-choice");
  const kept = choice.dataset.answered ? choice.value : defences.chosen;
  choice.replaceChildren(
    ...defences.choices.map(([value, text]) => {
      const option = document.createElement("option");
      option.value = value;
      option.textContent = text;
      return option;
    }),
  );
  choice.value = defences.choices.some(([value]) => value === kept) ? kept : defences.chosen;
  field("where-defence").textContent = defences.where;
  field("defence").value = choice.value;
};

// Fill the row's shared part from what the browser reports, then ask the visitor only what it cannot report and they
// can look up. The GPU the browser named stands in for the processor where it is an Apple silicon chip.
const fillShared = async () => {
  const system = await systemHintsOf();
  const os = systemOf(navigator.userAgent);
  field("os").value = os;
  serverMachine = await sameMachine();
  const given = serverMachine?.fields ?? {};
  field("machine-note").hidden = !serverMachine;
  const release = [shownName(os), given.os_version].filter(Boolean).join(" ");
  const named = [given.device, given.cpu_version, release].filter(Boolean).join(", ");
  field("machine-note").textContent = `The server runs on this machine and named it: ${named}.`;
  field("device").value = query.get("device") ?? (given.device || system.model || rememberedDevice());
  field("device").addEventListener("change", rememberDevice);
  askFor("device", os, !given.device);
  // Chromium gives Linux's kernel version where the registry records the distribution, which only the visitor knows,
  // and Windows' release without its build.
  const version = given.os_version || (os === "linux" ? "" : system.version);
  field("os_version").value = query.get("os_version") ?? version;
  askFor("os_version", os, !version || (os === "windows" && !given.os_version));
  const chip = given.cpu_version || (os === "macos" ? chipOf(facts?.identity?.gpu ?? "") : "");
  field("cpu_version").value = query.get("cpu_version") ?? chip;
  askFor("cpu_version", os, !chip);
  const reported = await architectureOf();
  const architecture = reported === "unknown" ? (serverMachine?.cpu_arch ?? reported) : reported;
  const answerArchitecture = () => {
    const named = architectureNamed(field("cpu_version").value);
    field("cpu_arch").value = architecture === "unknown" ? named || architecture : architecture;
  };
  if (serverMachine) showFacts();
  answerArchitecture();
  field("cpu_version").addEventListener("input", answerArchitecture);
  field("environment").value = query.get("environment") ?? "";
  field("defence").value = query.get("defence") ?? "";
  reportedBrowser = await browserOf(navigator.userAgent);
  field("ask-fork").hidden = reportedBrowser[0] !== "firefox" || query.has("browser");
  field("ask-window").hidden = query.has("window");
  if (query.has("window")) field("window").value = query.get("window");
  answerBrowser();
  for (const id of ["fork", "fork_version", "private"]) field(id).addEventListener("input", answerBrowser);
  field("fork").addEventListener("change", answerBrowser);
  field("private").addEventListener("change", answerBrowser);
  field("defence-choice").addEventListener("change", () => {
    field("defence-choice").dataset.answered = "yes";
    field("defence").value = field("defence-choice").value;
  });
};

// Brave's defence, read from whether its probes came back with noise in them, unless a driver named it.
const answerBrave = (submitters) => {
  if (field("browser").value !== "brave" || query.has("defence")) return;
  const noisy = submitters.some((shown) => JSON.parse(shown.line()).blocked);
  field("defence").value = noisy ? braveDefence : "";
};

// The shared part of the row as the form holds it, leaving out free text left empty.
const sharedRow = () => {
  const row = {};
  for (const id of ["browser", "browser_version", "os", "os_version", "cpu_arch", "cpu_version"]) {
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

const submit = async (body, outcome) => {
  const { kind, message } = await register(body);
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
      await submit(submission(signature, gpuFields), outcome);
      document.dispatchEvent(new Event("gpu-probe-submitted"));
    });
    section.append(button, outcome);
  }
  section.append(lines);
  into.append(section);
  return {
    line: () => submission(signature, gpuFields),
    // `body` is the submission as it stood when the visitor asked for it, so an edit made while it waits its turn
    // goes into the next submission rather than this one.
    submit: async (body) => {
      const kind = await submit(body, outcome);
      return {
        kind,
        line: `${title}, ${signature.interface}: ${outcome.textContent}`,
      };
    },
  };
};

// One GPU's section, folded to its name and a badge saying what the registry made of it, then each signature it gave
// with its own submit button. Each submitter it gives back carries the badge. The GPU's part of the row is what the
// page measured, sent as measured: each field is read when a submission is made, the label made then from the device
// named by that time.
const showGpu = (title, values, answer) => {
  const section = document.createElement("details");
  section.className = "gpu";
  const heading = document.createElement("summary");
  const badge = document.createElement("span");
  badge.className = "badge";
  badge.hidden = true;
  heading.append(title, badge);
  const gpuFields = {};
  for (const name of ["label", "gpu", "gpu_version", "backend", "reported"]) {
    const given = values[name];
    gpuFields[name] = {
      get value() {
        if (typeof given === "function") return given();
        return given ?? "";
      },
    };
  }
  section.append(heading);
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
  // browser's own version where that is not the one the row records. It is read when sent, as the visitor may yet
  // name which Firefox it is.
  const browser = () => [field("browser").value, brandVersion].filter(Boolean).join(" ");
  // WebKit reports every GPU as an Apple one, so off Apple's systems that is what it said, not what the GPU is; and
  // Brave's Shields name Brave in place of the GPU anywhere.
  const masked = maskNames.has(model) && !(model === "Apple GPU" && ["macos", "ios"].includes(os));
  const stood = reported && vendor ? `${vendor} GPU` : "";
  // The model in the registry's one spelling of it, so a row the page writes matches the rows already recorded. The
  // browser's own words for it are kept as `reported` wherever they differ, so nothing it said is lost.
  const named = gpuModelOf(model) || model;
  const name = gpuName(masked, named, stood);
  const renamed = named !== model ? model : "";
  return {
    // Made when it is sent, so it names the device the visitor has named by then.
    label: () => `${name} through ${backend} on ${os}${onDevice()} -- ${api} on ${browser()}`,
    gpu: masked ? "unknown" : vendorOf(vendor),
    gpu_version: masked ? "" : named,
    backend,
    reported: masked ? model : reported || renamed,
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

// `webglModel` is the GPU WebGL named, which names the WebGPU adapter's GPU too where WebGPU gives only its
// architecture, such as `metal-3`, both name the same vendor, and WebGPU gave no other hardware adapter of that vendor:
// two would leave which of them WebGL drew on unknown, so neither borrows the name, and keeps the GPU WebGPU gave.
// Only a browser with no high-performance adapter has a problem worth showing: most give no software fallback
// adapter, and many no separate low-power one.
const probeWebGpu = async (submitters, problems, webgl) => {
  if (!navigator.gpu) {
    problems.push("the browser offers no WebGPU");
    return;
  }
  const adapters = await measuredAdapters(problems);
  const vendors = adapters.filter(({ info }) => !info.isFallbackAdapter).map(({ info }) => info.vendor);
  const answered = new Set();
  for (const { choice, answer, info } of adapters) {
    const given = adapterModel(info);
    // WebGL gives the vendor apart from the model only on some systems; elsewhere the model starts with its name.
    const webglModel = gpuModelOf(webgl.model);
    const vendorNamed = webgl.vendor && vendorOf(webgl.vendor) === vendorOf(info.vendor);
    const sameVendor = info.vendor && (vendorNamed || webglModel.toLowerCase().startsWith(info.vendor.toLowerCase()));
    const alone = vendors.filter((vendor) => vendor === info.vendor).length === 1;
    const borrowed = !gpuModelOf(given) && !info.isFallbackAdapter && sameVendor && alone ? webglModel : "";
    const model = borrowed || given;
    const reported = borrowed ? given : "";
    const values = gpuValues(info.vendor, model, webgpuBackendOf(field("os").value), "WebGPU", reported);
    // An adapter that gives no identifier is measured however many choices give it, and one that answers every probe
    // set as an earlier one did, with the same row, would only submit that adapter's results again.
    const sameAnswers = answersKey(values, answer);
    if (answered.has(sameAnswers)) continue;
    answered.add(sameAnswers);
    const named = values.gpu_version || given || "GPU not named";
    submitters.push(...showGpu(`WebGPU ${choice}: ${named}`, values, answer));
  }
};

// Measure each adapter WebGPU's choices give, in order, as its choice, its answers and its info.
const measuredAdapters = async (problems) => {
  const adapters = [];
  const seen = new Set();
  for (const { power, fallback } of adapterChoices) {
    const choice = fallback ? "fallback" : power;
    await step(`Probing WebGPU's ${choice} adapter...`);
    const { answer, adapter } = await measured(fallback, () => probes.probe_webgpu(power, fallback));
    if (!adapter) {
      if (choice === "high-performance") problems.push("WebGPU gave no adapter");
      continue;
    }
    const info = adapter.info;
    // Two choices given the same adapter are measured once. An adapter is told apart by every identifier WebGPU gives,
    // its model's `device` among them; one that gives none could be any GPU, so it is never skipped.
    const identifiers = [info.vendor, info.architecture, info.description, info.device];
    const key = [...identifiers, info.isFallbackAdapter].join("/");
    if (identifiers.some(Boolean) && seen.has(key)) continue;
    seen.add(key);
    adapters.push({ choice, answer, info });
  }
  return adapters;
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

// A browser or system the registry names `value`, as its maker spells it.
const shownName = (value) => spelled.get(value) ?? value.charAt(0).toUpperCase() + value.slice(1);

// The field `id` names, as its maker spells it.
const spelledField = (id) => shownName(field(id).value);

// Run every probe set, showing each GPU's section, and give back the submitters and why any set was not probed.
const probeAll = async () => {
  const submitters = [];
  const problems = [];
  // WebGL 1 is its own row: a browser can offer it while withholding WebGL 2, and name another GPU through it.
  const webgls = [
    ["webgl2", "WebGL 2", probes.probe_webgl2],
    ["webgl", "WebGL 1", probes.probe_webgl1],
  ];
  let named = { vendor: "", model: "" };
  for (const [kind, title, probe] of webgls) {
    await step(`Probing ${title}...`);
    const webgl = webglGpu(kind);
    if (!named.model && webgl.model) named = webgl;
    const webglValues = gpuValues(webgl.vendor, webgl.model, webgl.backend, title, webgl.reported);
    const webglAnswer = JSON.parse(probe());
    problems.push(...webglAnswer.problems);
    submitters.push(...showGpu(`${title}: ${webglValues.gpu_version || "GPU not named"}`, webglValues, webglAnswer));
  }
  await probeWebGpu(submitters, problems, named);
  // The canvas fingerprints say nothing of which GPU drew them, so their row names none.
  await step("Probing canvas 2D...");
  const canvasAnswer = JSON.parse(probes.probe_canvas());
  problems.push(...canvasAnswer.problems);
  // The browser and its version are read as the label is made, so a visitor's later answer to either is in it.
  const version = () => brandVersion || field("browser_version").value;
  const canvasValues = {
    label: () => `${spelledField("browser")} ${version()} on ${spelledField("os")}${onDevice()} -- canvas 2D`,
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

// Everything the browser reported of itself before the probes ran, and the identity it came to; null until read.
let facts = null;

// A row of a table: its heading, then a cell for each of `cells`, each, like the heading, text or elements.
const tableRow = (heading, ...cells) => {
  const row = document.createElement("tr");
  const head = document.createElement("th");
  head.scope = "row";
  head.append(...[heading].flat());
  row.append(head);
  for (const cell of cells) {
    const data = document.createElement("td");
    data.append(cell);
    row.append(data);
  }
  return row;
};

// A short coloured word, saying how one thing compares with another.
const chip = (word, kind) => {
  const shown = document.createElement("span");
  shown.className = `chip ${kind}`;
  shown.textContent = word;
  return shown;
};

// The values of `list` joined as a sentence lists them: "a", "a and b", "a, b and c".
const listed = (list) => (list.length < 2 ? list.join("") : `${list.slice(0, -1).join(", ")} and ${list.at(-1)}`);

// The device as the facts show it: the model a browser reports, which only Chromium-based browsers on Android do,
// through client hints; else the one the probe server names, where the page runs on the server's own machine.
const deviceShown = () => {
  const named = serverMachine?.fields?.device;
  if (facts.identity.device) return facts.identity.device;
  if (named) return `${named}, as the server on this machine names it`;
  return "n/a, only supported on Chromium-based browsers on Android";
};

// Why the browser named no GPU model: it offers no WebGL or WebGPU to ask, withholds the renderer behind both, or names
// something that is no model, as WebKit's `Apple GPU` and Brave's own name are.
const gpuGap = ({ webgl2, webgl1, high }) => {
  const gl = webgl2 ?? webgl1;
  if (!gl && !high) return "the browser offers neither WebGL nor WebGPU";
  const given = gl?.unmaskedRenderer || high?.description || "";
  if (!given) return "the browser withholds WEBGL_debug_renderer_info and the WebGPU adapter's description";
  return `the browser names only "${given}", which is no GPU model`;
};

// Show what the browser reports: the identity it comes to as one short table, any way its sources contradict each
// other, and every fact the page read, grouped, with the API each came from.
const showFacts = () => {
  const { identity, groups, conflicts } = facts;
  const byName = new Map(groups.flatMap((group) => group.facts).map((each) => [each.name, each.value]));
  const cores = byName.get("Logical cores");
  const arch = identity.cpuArch === "unknown" ? "" : identity.cpuArch;
  const ratio = byName.get("Pixel ratio");
  const cpu = [arch, cores ? `${cores} logical cores` : ""].filter(Boolean).join(", ");
  const display = [byName.get("Screen"), ratio ? `at ${ratio}x` : ""].filter(Boolean).join(" ");
  const noCpu = "the browser gives neither client hints' architecture nor navigator.hardwareConcurrency";
  // Each row beside why it is empty where it is.
  const rows = [
    ["Browser", `${shownName(identity.browser)} ${identity.version}`, "the user agent names no browser"],
    ["Engine", identity.engine, "no feature only Blink, Gecko or WebKit has was found"],
    ["System", `${shownName(identity.os)} ${identity.osVersion}`, "the user agent names no system"],
    ["CPU", cpu, noCpu],
    ["GPU", identity.gpu, gpuGap(facts.gpus ?? {})],
    ["Device", deviceShown(), ""],
    ["Display", display, "no screen size was read"],
  ];
  const shownRows = rows.map(([name, value, gap]) => tableRow(name, value.trim() || `n/a, ${gap}`));
  field("identity-table").replaceChildren(...shownRows);
  field("fact-conflicts").replaceChildren(
    ...conflicts.map((conflict) => {
      const item = document.createElement("li");
      item.textContent = conflict;
      return item;
    }),
  );
  field("fact-conflicts").hidden = conflicts.length === 0;
  const sections = groups.map((group) => {
    const heading = document.createElement("h3");
    heading.textContent = group.title;
    const table = document.createElement("table");
    table.className = "facts";
    for (const each of group.facts) {
      const source = document.createElement("span");
      source.className = "source";
      source.textContent = each.source;
      table.append(tableRow(each.name, each.value, source));
    }
    return [heading, table];
  });
  field("facts-groups").replaceChildren(...sections.flat());
  const count = groups.reduce((sum, group) => sum + group.facts.length, 0);
  field("facts-summary").textContent = `Every fact the page read (${count})`;
  field("facts-card").hidden = false;
};

// The visit's own value for each part of the identity the probes are compared on, as the browser reports it. The
// device is the one the visitor named, where they named one.
const reportedParts = () => {
  const { identity } = facts;
  return new Map([
    ["GPU", identity.gpu],
    ["device", deviceOf(field("device").value) || identity.device],
    ["system", identity.os],
    ["engine", identity.engine],
    ["browser", identity.browser],
    ["browser version", identity.major ? `${identity.browser} ${identity.major}` : ""],
  ]);
};

// Who gave the value compared for a part: the visitor, for a device they named that the browser did not, and
// otherwise the browser.
const reporterOf = (name) => {
  const named = field("device").value.trim();
  if (name !== "device" || !named) return "Browser reports";
  if (serverMachine && deviceOf(named) === deviceOf(serverMachine.fields?.device)) return "Server reports";
  return deviceOf(named) === facts.identity.device ? "Browser reports" : "You named";
};

// A part's value as the page shows it: a browser or system by the name its maker spells it with, and a release as
// that browser's name and its version.
const shownPart = (name, value) => {
  if (name === "browser version") {
    const [browser, ...version] = value.split(" ");
    return `${shownName(browser)} ${version.join(" ")}`;
  }
  return ["browser", "system"].includes(name) ? shownName(value) : value;
};

// How the value reported for a part compares with the `values` the probes identify for it, each with how many of the
// `sets` probe sets that say anything of the part support it, best first: a short word to show, and its kind for
// colouring. "confirmed" is the probes naming this value alone; "one of N" is it among N they cannot tell apart; "in
// K of N sets" is a value only some of the sets are on record for, as a browser release recorded in only some is.
const compared = (reported, values, sets, canConflict) => {
  if (values.length === 0) {
    return reported ? { word: "not on record", kind: "new" } : { word: "unknown", kind: "unknown" };
  }
  if (!reported) return { word: "not reported", kind: "unknown" };
  const best = values[0].sets;
  const leaders = values.filter((each) => each.sets === best);
  const found = values.find((each) => each.value.toLowerCase() === reported.toLowerCase());
  if (!found) {
    // A browser release is never contradicted: releases give the same answers, so sets recorded from others say
    // nothing against one not yet on record.
    const sure = canConflict && leaders.length === 1 && best === sets;
    return sure ? { word: "conflicts", kind: "bad" } : { word: "not on record", kind: "new" };
  }
  if (found.sets < best) return { word: `in ${found.sets} of ${sets} sets`, kind: "partial" };
  return leaders.length === 1
    ? { word: "confirmed", kind: "good" }
    : { word: `one of ${leaders.length}`, kind: "partial" };
};

// What the probes identify for a part, as text: the values the most sets support, and, where no value has every set
// behind it, how many support them and how many other values fewer sets support.
const identifiedText = (name, values, sets) => {
  if (values.length === 0) return "nothing on record";
  const best = values[0].sets;
  const leaders = values.filter((each) => each.sets === best).map((each) => shownPart(name, each.value));
  const shownLeaders = leaders.length > 4 ? [...leaders.slice(0, 4), `${leaders.length - 4} more`] : leaders;
  if (best === sets) return shownLeaders.join(" or ");
  const others = values.length - leaders.length;
  const fewer = others ? `, and ${others} other${others > 1 ? "s" : ""} in fewer` : "";
  return `${shownLeaders.join(" or ")} (in ${best} of ${sets} sets${fewer})`;
};

// What the probes alone cannot tell apart, of the parts that matter most, as a sentence for the verdict: the GPU and
// the device, each where more than one value has every set behind it. Empty where each is told apart.
const ambiguityOf = (identified) => {
  const groups = [];
  for (const { values, sets } of identified.parts.filter((part) => ["GPU", "device"].includes(part.name))) {
    const leaders = values.filter((each) => each.sets === sets && sets > 0).map((each) => each.value);
    if (leaders.length > 1) groups.push(listed(leaders));
  }
  return groups.length ? ` On their own, the probes cannot tell apart ${groups.join("; nor ")}.` : "";
};

// A part a sighting adds to the registry, as the page says it: the browser and version, system, GPU, device or
// defence of the visit's row `seen`. A browser is always named with its version, as a browser build is what is new:
// another build of the same browser, or another browser on the same engine, may already have given these answers.
const addedPart = (name, seen) => {
  const browser = shownName(seen.browser);
  const release = `${browser} ${browserMajorOf(seen.browser_version)}`.trim();
  const parts = {
    browser: release,
    "browser version": release,
    system: shownName(seen.os),
    GPU: seen.gpu_version || "this GPU",
    device: deviceOf(seen.device) || "this device",
    defence: seen.defence ? `the defence "${seen.defence}"` : "no defence",
  };
  return parts[name] ?? name;
};

// The parts a sighting adds to the registry, each as the page says it.
const addedParts = ({ adds, submission: given }) => adds.map((name) => addedPart(name, given.seen));

// Releases named as `chrome 158`, grouped by browser as the page says them: "Chrome 157 and 158, and Edge 158".
const releasesText = (releases) => {
  const byBrowser = new Map();
  for (const release of releases) {
    const [browser, ...version] = release.split(" ");
    if (!byBrowser.has(browser)) byBrowser.set(browser, []);
    if (version.length) byBrowser.get(browser).push(version.join(" "));
  }
  const named = [...byBrowser].map(([browser, versions]) => `${shownName(browser)} ${listed(versions)}`.trim());
  return named.length > 1 ? `${named.slice(0, -1).join(", ")}, and ${named.at(-1)}` : named.join("");
};

// What a judgement would add to the registry, as a reason for sending it, and where it adds a browser build, the
// builds of the same engine that already gave these answers.
const reasonOf = (judgement) => {
  if (judgement.kind === "new") return "answers the registry has not recorded";
  const adds = `adds ${listed(addedParts(judgement))}`;
  const addsBrowser = judgement.adds.some((name) => name.startsWith("browser"));
  const others = judgement.recordedFrom ?? [];
  return addsBrowser && others.length ? `${adds}; already on record from ${releasesText(others)}` : adds;
};

// The verdict on the whole visit, from what the registry makes of each probe set: its heading, a sentence saying why,
// and its kind, which colours the card. Failed probes are answers too; only a browser that withheld every set, by
// adding noise to it, leaves nothing to identify the device by.
const verdictOf = (judgements) => {
  const fresh = judgements.filter((judgement) => judgement.kind === "new").length;
  const adding = judgements.filter((judgement) => judgement.kind === "sighting");
  const sets = `${judgements.length} probe set${judgements.length === 1 ? "" : "s"}`;
  if (judgements.length === 0) {
    const none = "No probe set gave an answer, so the probes cannot say which device this is.";
    return { title: "Not identifiable", detail: none, kind: "withheld" };
  }
  if (!judgements.some((judgement) => judgement.measured)) {
    const none = "The browser withheld every probe set, so the probes cannot say which device this is.";
    return { title: "Not identifiable", detail: none, kind: "withheld" };
  }
  if (fresh === judgements.length) {
    const none = `None of the answers to the ${sets} are on record yet.`;
    return { title: "New to the registry", detail: none, kind: "new" };
  }
  if (fresh > 0) {
    const some = `${fresh} of the ${sets} gave answers the registry has not recorded.`;
    return { title: "Partly new to the registry", detail: some, kind: "partial" };
  }
  if (adding.length > 0) {
    const what = new Set(adding.flatMap(addedParts));
    const have = adding.length === 1 ? "has" : "have";
    const unrecorded = `${adding.length} ${have} not been recorded from ${listed([...what])}`;
    const detail = `The registry holds the answers to all ${sets}, but ${unrecorded}.`;
    return { title: "Recognised, with something to add", detail, kind: "partial" };
  }
  const all = `The registry holds the answers to all ${sets}, from this browser and GPU.`;
  return { title: "Recognised: nothing new to send", detail: all, kind: "unique" };
};

// Show, on each GPU's badge, what the registry makes of that GPU's probe sets.
const showBadges = (submitters, judgements) => {
  const badges = new Map();
  submitters.forEach((submitter, index) => {
    if (!badges.has(submitter.badge)) badges.set(submitter.badge, []);
    badges.get(submitter.badge).push(judgements[index]);
  });
  for (const [badge, own] of badges) {
    const fresh = own.filter((judgement) => judgement.kind === "new").length;
    const adding = own.filter((judgement) => judgement.kind === "sighting").length;
    let shown = ["on record", "unique"];
    if (fresh) shown = [`${fresh} new`, "new"];
    else if (adding) shown = [`${adding} to add`, "partial"];
    badge.className = `badge ${shown[1]}`;
    badge.textContent = shown[0];
    badge.hidden = false;
  }
};

// Show what the registry `known` makes of the visit: the verdict, the comparison of what the browser reports with what
// the probes alone identify, each GPU's badge, and what is worth sending, each with why. It gives back the verdict's
// heading and the submitters worth sending, in the order shown.
const showOutcome = (submitters, known) => {
  const judgements = judged(submissionsOf(submitters), known);
  const verdict = verdictOf(judgements);
  field("verdict").className = `card ${verdict.kind}`;
  field("verdict-title").textContent = verdict.title;
  field("verdict-detail").textContent = verdict.detail;
  const identified = identify(judgements, known);
  field("verdict-detail").textContent = `${verdict.detail}${ambiguityOf(identified)}`;
  const reported = reportedParts();
  field("comparison-rows").replaceChildren(
    ...identified.parts.map(({ name, values, sets }) => {
      const own = reported.get(name) ?? "";
      const { word, kind } = compared(own, values, sets, name !== "browser version");
      const label = name.charAt(0).toUpperCase() + name.slice(1);
      // Two lines a narrow screen keeps whole: the browser's word above the probes' word.
      const line = (side, text) => {
        const shown = document.createElement("div");
        const who = document.createElement("span");
        who.className = "side";
        who.textContent = `${side}: `;
        shown.append(who, text);
        return shown;
      };
      const both = document.createDocumentFragment();
      both.append(
        line(reporterOf(name), own ? shownPart(name, own) : "not reported"),
        line("Probes identify", identifiedText(name, values, sets)),
      );
      return tableRow([label, chip(word, kind)], both);
    }),
  );
  const ruled = identified.parts.flatMap(({ ruledOut }) => ruledOut);
  const otherwise = ruled.length ? ` Ruled out, as they answered otherwise in the same browser: ${listed(ruled)}.` : "";
  const basis = `The probes identify from the registry's signatures alone, using nothing the browser reported`;
  field("comparison-note").textContent = `${basis}, over ${identified.sets} probe sets.${otherwise}`;
  field("verdict").hidden = false;
  showBadges(submitters, judgements);
  const worth = (judgement) => judgement.kind !== "recorded";
  const proposed = judgements.filter(worth);
  field("send-title").textContent = proposed.length ? "Send what is new" : "Nothing new to send";
  field("judged").textContent = proposed.length
    ? `${proposed.length} of ${judgements.length} probe sets would add to the registry:`
    : "The registry already records every probe set from this browser, GPU and device.";
  field("sightings-list").replaceChildren(
    ...proposed.map((judgement) => {
      const item = document.createElement("li");
      const where = judgement.submission.seen.gpu_version ? ` on ${judgement.submission.seen.gpu_version}` : "";
      item.textContent = `${judgement.submission.interface}${where}: ${reasonOf(judgement)}`;
      return item;
    }),
  );
  const masked = judgements.filter((judgement) => !judgement.measured);
  const withheld = [...new Set(masked.map(({ submission: given }) => given.interface))];
  field("withheld").textContent = withheld.length
    ? `The browser added noise to ${listed(withheld)}, so they are recorded as withheld and identify nothing here.`
    : "";
  field("withheld").hidden = withheld.length === 0;
  field("send").hidden = false;
  return { title: verdict.title, proposed: submitters.filter((_submitter, index) => worth(judgements[index])) };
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

// Propose what the run found on GitHub, as a page no server serves does: only the probe sets that would add to the
// registry, each listed with what it adds. A site without the registry proposes everything, and says so. The proposals
// follow every edit to a row, so what is proposed is what the rows say. Making them is asynchronous, so only the
// latest edit's are shown.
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
    const outcome = known ? showOutcome(submitters, known) : { title: "", proposed: submitters };
    const made = await proposals(submissionsOf(outcome.proposed));
    if (edit !== edits) return;
    title = outcome.title;
    if (!known) {
      field("send").hidden = false;
      field("judged").textContent = "The registry could not be read, so every probe set is proposed.";
    }
    field("proposals").replaceChildren(...made.map(showProposal(made.length)));
    field("proposals").hidden = made.length === 0;
    field("more").hidden = made.length < 2;
  };
  await fill();
  // An older browser tells a checkbox's change only by `change`; the edit counter drops a fill made twice.
  document.addEventListener("input", fill);
  document.addEventListener("change", fill);
  const next = "Answer what you can below, then propose the results on GitHub.";
  status.textContent = title ? `Probed. ${title}.` : `Probed. ${next}`;
  // The verdict says what the status would, so the status is kept for a driver alone.
  field("progress").hidden = Boolean(title);
  await tell(outcomeReport());
};

// The status, then what the page concluded, as lines the server's log reads in place of the page: the verdict and
// how much is worth sending. The page tells the server this unasked, so it names nothing of the browser, GPU or device
// unless a driver opened it, with `remote` or `submit`: then it adds how each part of the identity compares, which
// machine it is, and each probe set worth sending with why. A visitor's identity goes only into what they submit.
const outcomeReport = () => {
  const summary = [status.textContent, `verdict: ${field("verdict-detail").textContent}`];
  const send = `send: ${field("judged").textContent}`;
  if (!query.has("remote") && !query.has("submit")) return [...summary, send].join("\n");
  const rows = [...field("comparison-rows").children].map((row) => `compared: ${row.innerText.replace(/\s+/g, " ")}`);
  const sending = [...field("sightings-list").children].map((item) => `to send: ${item.textContent}`);
  const machine = serverMachine
    ? `machine: named by the server: ${field("device").value}, ${field("cpu_version").value}`
    : "machine: not the server's";
  return [...summary, ...rows, machine, send, ...sending].join("\n");
};

// Offer the run's submitters to the server that serves the page: only the probe sets that would add to the registry,
// as a static site proposes them. Each is submitted in turn, the button off meanwhile so a second press cannot send
// them twice, and how each went is written to the status. It opens "Submitted." when every set went in or was there
// already, or there was nothing new to send: that is what a driver reading it is told the run succeeded by. What the
// registry makes of the device is shown again after every edit to a row and every submission, since either changes the
// answer; only the latest is shown.
const offer = async (submitters, missing) => {
  let judgings = 0;
  let chosen = submitters;
  const recognise = async () => {
    judgings += 1;
    const judging = judgings;
    const known = await readRegistry();
    if (judging !== judgings) return "";
    // Without the registry nothing can be judged, so every set is offered and the visitor told why.
    const outcome = known ? showOutcome(submitters, known) : { title: "", proposed: submitters };
    if (!known) {
      field("send").hidden = false;
      field("judged").textContent = "The registry could not be read, so every probe set is offered.";
    }
    chosen = outcome.proposed;
    const sets = `${chosen.length} probe set${chosen.length === 1 ? "" : "s"}`;
    field("submit-all").textContent = `Submit ${sets} to this server`;
    field("submit-all").hidden = chosen.length === 0;
    return outcome.title;
  };
  const submitAll = async () => {
    const button = field("submit-all");
    button.disabled = true;
    status.className = "";
    field("progress").hidden = false;
    // Every body is made before the first is sent, so the sets go in as the rows stood when the button was pressed.
    const sending = chosen.map((shown) => [shown, shown.line()]);
    const outcomes = [];
    for (const [shown, body] of sending) {
      status.textContent = `Submitting ${outcomes.length + 1} of ${sending.length} probe sets...`;
      outcomes.push(await shown.submit(body));
    }
    const lines = outcomes.map((outcome) => outcome.line).join("\n");
    const refused = outcomes.filter((outcome) => outcome.kind === "bad").map((outcome) => outcome.line);
    const taken = refused.length === 0;
    const nothing = outcomes.length === 0 ? " Nothing new to submit: the registry already records every set." : "";
    const count = outcomes.length - refused.length;
    const went = outcomes.length ? ` The registry took ${count} of ${outcomes.length} probe sets.` : "";
    status.className = taken ? "" : "bad";
    // What each set added is folded away, as the verdict below already says what the registry now makes of the
    // device; a set the registry refused stays in view, as that needs looking into.
    const summary = `${taken ? "Submitted." : "Not submitted."}${went}${nothing}${missing}`;
    status.textContent = [summary, ...refused].join("\n");
    field("submitted-lines").textContent = lines;
    field("submitted").hidden = !lines;
    button.disabled = false;
    await recognise();
    await tell(`${status.textContent}${lines ? `\n${lines}` : ""}`);
  };
  // The button stays off until every probe set has been measured, which is only now.
  field("submit-all").hidden = false;
  field("submit-all").disabled = submitters.length === 0;
  field("submit-all").addEventListener("click", submitAll);
  const title = await recognise();
  document.addEventListener("input", recognise);
  document.addEventListener("gpu-probe-submitted", recognise);
  const recognised = title ? ` ${title}.` : "";
  const next = chosen.length ? " Answer what you can below, then submit." : "";
  status.textContent = `Probed.${recognised}${next}${missing}`;
  field("progress").hidden = Boolean(title);
  await tell(outcomeReport());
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
    // What the browser says of itself comes first, before any probe holds the GPU: it is shown at once, and is what
    // the probes' signatures are compared with once they are in.
    await step("Reading what the browser reports...");
    facts = await collectFacts();
    showFacts();
    probes = await probesReady();
    await fillShared();
    const { submitters, problems } = await probeAll();
    answerBrave(submitters);
    await step("Finishing...");
    await probeMemory();
    const missing = problems.length ? ` Not probed: ${problems.join("; ")}.` : "";
    field("missing").textContent = missing.trim();
    field("missing").hidden = !missing;
    field("gpus-section").hidden = false;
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
