// Propose a probe page's submissions to the registry on GitHub, for a page no gpu-probe-server serves.
// Each proposal is a file for the registry's submitted/ directory, laid out as the gpu-probe-server crate's submitted
// module reads one, and a link to GitHub's new-file page with it filled in: GitHub forks the repository for a visitor
// who cannot write to it, and opens a pull request from the fork when they press "Propose changes". Each file is a
// pull request of its own.

// Where the files go: the repository, the branch a pull request is opened against, and the directory in it.
const repository = "edge-toolkit/core";
const branch = "main";
const folder = "libs/gpu-probe/signatures/submitted";

// The longest link GitHub opens. A visitor who is not signed in is sent to sign in with the link carried along, which
// answered 500 for links past about 6,100 characters when measured on 2026-11-18, and GitHub refuses any link past
// about 8,000 with 414 whoever follows it. A visit's GPUs are split across as many files as keep each under it.
const longestLink = 6000;

// The longest line a tracked file may hold. A longer one is broken at a space, the rest on a line opening `continued`,
// or where there is no space to break at, between two characters, the rest on a line opening `joined`.
const longestLine = 120;
const continued = "  ";
const joined = "   ";

// The fields of a row in the order the registry writes them; a field it does not name follows them, in the order given.
const rowOrder = [
  "browser",
  "browser_version",
  "os",
  "os_version",
  "cpu_arch",
  "cpu_version",
  "gpu",
  "gpu_version",
  "driver",
  "driver_version",
  "api_version",
  "backend",
  "device",
  "runtime",
  "environment",
  "defence",
  "reported",
  "window",
  "date",
  "source",
];

// `text` in ASCII alone, as a tracked file is: a backslash as `\\`, and each character past ASCII, and each control
// character, as `\u{...}`, its code point in hex.
const escaped = (text) => {
  let body = "";
  for (const character of String(text)) {
    const code = character.codePointAt(0);
    if (code === 0x5c) body += "\\\\";
    else if (code > 0x7e || code < 0x20) body += `\\u{${code.toString(16)}}`;
    else body += character;
  }
  return body;
};

// The text `atoms` make.
const textOf = (atoms) => atoms.join("");

// The last space among `atoms` at or before `last` and after `first` that is a single space with a character either
// side, so that breaking there leaves no line ending in a space and no continuation opening with one; or `first`.
const spaceBefore = (atoms, first, last) => {
  for (let index = last; index > first; index -= 1) {
    const single = atoms[index - 1] !== " " && atoms[index + 1] !== undefined && atoms[index + 1] !== " ";
    if (atoms[index] === " " && single) return index;
  }
  return first;
};

// The line `name` then `text`, after a space, broken into lines no longer than the longest. It is broken at a space
// where one fits, and otherwise between two characters short of the longest, never inside an escape and never just
// after a space.
const lineOf = (name, text) => {
  const lines = [];
  // An escape is kept whole, so a break never falls inside one, and so is a character past the Basic Multilingual
  // Plane, as the surrogate pair JavaScript holds it as. The pair is matched by its halves rather than with the `u`
  // flag, which a browser before ES2015 refuses even through the legacy build: Safari 9 on an iPad 3 failed the page
  // with "SyntaxError: Invalid flags supplied to RegExp constructor", since core-js cannot polyfill the flag.
  let atoms = `${name} ${text}`.match(/\\u\{[0-9a-f]+\}|\\\\|[\uD800-\uDBFF][\uDC00-\uDFFF]|[^]/g);
  // The atoms before `first` open a continuation, and are never broken at.
  let first = 0;
  while (textOf(atoms).length > longestLine) {
    let fits = 0;
    let length = 0;
    while (length + atoms[fits].length <= longestLine) {
      length += atoms[fits].length;
      fits += 1;
    }
    const space = spaceBefore(atoms, first, fits);
    if (space > first) {
      lines.push(textOf(atoms.slice(0, space)));
      atoms = [continued, ...atoms.slice(space + 1)];
    } else {
      let cut = fits;
      while (cut > first + 1 && atoms[cut - 1] === " ") cut -= 1;
      lines.push(textOf(atoms.slice(0, cut)));
      atoms = [joined, ...atoms.slice(cut)];
    }
    first = 1;
  }
  lines.push(textOf(atoms));
  return lines.map((each) => `${each}\n`).join("");
};

// A submission's line: its values in output order, or the reason it was withheld.
const submissionLine = (submission) => {
  if (submission.blocked) {
    return lineOf(submission.interface, `blocked: ${escaped(submission.reason)}`);
  }
  return lineOf(submission.interface, Object.values(submission.results).join(" "));
};

// One GPU's block: its label, its row, then a line per submission.
const blockOf = (submissions) => {
  const [first] = submissions;
  const named = Object.keys(first.seen);
  const fields = [
    ...rowOrder.filter((field) => named.includes(field)),
    ...named.filter((field) => !rowOrder.includes(field)),
  ];
  const lines = [
    lineOf("label", escaped(first.label)),
    ...fields.map((field) => lineOf(field, escaped(first.seen[field]))),
    ...submissions.map(submissionLine),
  ];
  return lines.join("");
};

// The text of a file holding `blocks`, a blank line between each two.
const fileOf = (blocks) => blocks.join("\n");

// `submissions` grouped by GPU: those with the same label and row, in the order the first of each was given.
const byGpu = (submissions) => {
  const groups = new Map();
  for (const submission of submissions) {
    const key = JSON.stringify([submission.label, submission.seen]);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(submission);
  }
  return [...groups.values()];
};

// How many hex digits of its SHA-256 a file is named with. typos reads a shorter run of hex digits as words: three of
// the 16 a name once had spelled a word it reports as one that "should be `safe`", failing the pull request the file
// was proposed in (https://github.com/edge-toolkit/core/actions/runs/45112698960/job/137488424464). From 32 digits on
// it is a hash, which typos passes over.
const nameDigits = 32;

// The name a file holding `text` takes: the start of its SHA-256, so a visit proposed twice names the same file, which
// GitHub will not make a second time.
const nameOf = async (text) => {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  const hex = Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, nameDigits)}.txt`;
};

// Where a proposal's file is made: the registry's own repository and branch, which opens a pull request.
const registry = { repository, branch };

// The link to GitHub's page making the file `name`, holding `text`, in the submitted/ directory of `target`.
const linkTo = (target, name, text) => {
  const query = new URLSearchParams({ filename: `${folder}/${name}`, value: text });
  return `https://github.com/${target.repository}/new/${target.branch}?${query}`;
};

// A name as long as every file's, for measuring a link before its file's name is known.
const anyName = `${"0".repeat(nameDigits)}.txt`;

// The longest place a link can make a file in: a fork owned by a 39-character login, the longest GitHub allows, on
// the branch GitHub names for that login's hundredth proposal. A file is measured with it, so its link opens whoever
// follows it.
const widest = { repository: `${"x".repeat(39)}/core`, branch: `${"x".repeat(39)}-patch-100` };

// A registry value as text, as the registry reads it: a value its YAML leaves unquoted, such as a browser version,
// is a number in the JSON.
const asText = (value) => (value === undefined || value === null ? undefined : String(value));

// Whether `entry` of the registry is the signature, or the withheld interface, that `submission` gives. A withheld
// interface is matched by its reason, the answer it gives in place of results; its label only says where it was seen.
const holds = (entry, submission) => {
  if (entry.interface !== submission.interface || Boolean(entry.blocked) !== Boolean(submission.blocked)) return false;
  if (submission.blocked) return entry.reason === submission.reason;
  const held = entry.results ?? {};
  const given = Object.entries(submission.results);
  const sameNames = Object.keys(held).length === given.length;
  const same = sameNames && given.every(([name, value]) => asText(held[name]) === asText(value));
  return same || drawnAlike(held, entry, submission);
};

// Whether `submission`'s results are `entry`'s drawing encoded otherwise: a canvas read as a PNG records the PNG's hash
// as `md5` and its pixels' as `pixels`, and a browser can encode the same pixels as other PNG bytes from one session to
// the next. Results differing only in `md5`, giving the same `pixels`, are one answer where the entry records that
// browser already; another browser's encoding differing is an answer of its own. An entry recorded before the pixels
// were is matched by its encoding alone. Only canvas-browserleaks results are a PNG and its pixels, so no other
// interface's are taken as alike.
const drawnAlike = (held, entry, submission) => {
  if (entry.interface !== "canvas-browserleaks" || !("pixels" in submission.results)) return false;
  const leftOut = "pixels" in held ? "md5" : "pixels";
  const given = Object.entries(submission.results).filter(([name]) => name !== leftOut);
  const kept = Object.keys(held).filter((name) => name !== leftOut);
  const same = kept.length === given.length && given.every(([name, value]) => asText(held[name]) === value);
  if (leftOut === "pixels") return same;
  const sameBrowser = (entry.seen ?? []).some((row) => asText(row.browser) === asText(submission.seen.browser));
  return same && sameBrowser;
};

// The vendor, GPU and driver parts of `inner`, what an ANGLE renderer string's parentheses hold. ANGLE gives them as
// `vendor, model, API` over OpenGL, `vendor, Vulkan 1.4 (vendor model (0xid)), driver` over Vulkan, and
// `vendor, vendor model (0xid) Direct3D11 vs_5_0 ps_5_0, D3D11` over Direct3D on Windows, split at the commas outside
// parentheses. A Pixel 11's Chrome 152 draws through the system's own ANGLE on Vulkan, so its model part is a second
// ANGLE string, `ANGLE (Imagination Technologies Vulkan 1.4.317 (PowerVR C-Series CXTP-48-1536 MC1 (0x70061042))
// PowerVR C-Series Vulkan Driver-1.662.3024)`, whose parts, written with no commas, are split around its Vulkan part
// and stand for the outer vendor and model; the outer API follows them. A Galaxy S24's Chrome 152 nests one that names
// the model alone, `ANGLE ((Samsung Xclipse 940) on Vulkan 1.3.279)`, which stands for the model part in the form
// Vulkan's takes elsewhere, `Vulkan 1.3.279 (Samsung Xclipse 940)`, beside the outer vendor.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const angleParts = (inner) => {
  const parts = [""];
  let depth = 0;
  for (const character of inner) {
    if (character === "," && depth === 0) {
      parts.push("");
      continue;
    }
    if (character === "(") depth += 1;
    if (character === ")") depth -= 1;
    parts[parts.length - 1] += character;
  }
  const trimmed = parts.map((part) => part.trim());
  const nested = trimmed[1]?.match(/^ANGLE \((.*)\)$/);
  if (nested) return [...nestedParts(trimmed[0], nested[1]), ...trimmed.slice(2)];
  const commaless = parts.length === 1 && inner.match(/^(.+?) (Vulkan [\d.]+ \(.*\)) (\S.*)$/);
  return commaless ? commaless.slice(1) : trimmed;
};

// The parts `nested`, an ANGLE string inside another's model part, stands for in place of `vendor` and that model.
const nestedParts = (vendor, nested) => {
  const modelOnly = nested.match(/^\((.*)\) on (Vulkan [\d.]+)$/);
  return modelOnly ? [vendor, `${modelOnly[2]} (${modelOnly[1]})`] : angleParts(nested);
};

// What a browser names in place of every GPU, masking the model rather than naming one: WebKit's `Apple GPU`, and
// Brave's own name, which its Shields give as the WebGL renderer.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const maskNames = new Set(["Apple GPU", "Brave"]);

// A word naming a GPU's family or API rather than its model, as WebGPU's `architecture` and some rows give it:
// `metal-3`, `rdna-1`, `gen-9`, `bifrost`, `apple`. It names no particular GPU, so it is matched as no model at all.
const familyWord = /^[a-z]+(?:-[a-z0-9]+)*$/;

// The GPU model `text` names, spelled one way whoever wrote it, or "" where it names none: ANGLE's Metal prefix, a PCI
// id in parentheses and doubled spaces are dropped, and an Apple chip is named as its GPU, so `ANGLE Metal Renderer:
// Apple M5 Pro`, `Apple M5 Pro` and `Apple M5 Pro GPU` are the same model. A stand-in Firefox names in place of the GPU
// (", or similar") names none.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const gpuModelOf = (text) => {
  const given = String(text ?? "").trim();
  if (!given || given.endsWith(", or similar") || familyWord.test(given) || maskNames.has(given)) return "";
  const named = given
    .replace(/^ANGLE Metal Renderer: /, "")
    .replace(/ \(0x[0-9A-Fa-f]+\)$/, "")
    .replace(/\s+/g, " ");
  const apple = named.match(/^Apple ((?:M|A)\d+[A-Z]?(?: (?:Pro|Max|Ultra|Bionic))?)(?: GPU)?$/);
  return apple ? `Apple ${apple[1]} GPU` : named;
};

// Every other name a device has been recorded under, by the name the registry knows it as.
const deviceAliases = new Map([["MacBook Pro (M5 Pro, 2026)", "M5 Pro MacBook Pro"]]);

// The name the registry knows the device `name` as.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const deviceOf = (name) => {
  const given = String(name ?? "").trim();
  return deviceAliases.get(given) ?? given;
};

// A browser's major version from how a row gives its version: the Chromium version an embedding browser names, as
// `Claude 6.28899.6 (Chromium 156.0.8078.100)` does, or else the first number in it.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const browserMajorOf = (version) => {
  const given = String(version ?? "");
  const match = given.match(/Chromium (\d+)/) ?? given.match(/(\d+)/);
  return match ? match[1] : "";
};

// The first and last major version a row's browser version takes in, as numbers: the ends of a range, as
// `157.0.8103.78 to 158.0.8127.36` gives one, or the one a single release names twice; none where it names no number
// or runs backwards.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const majorSpanOf = (version) => {
  const [first, last = first] = String(version ?? "").split(" to ");
  const low = Number.parseInt(browserMajorOf(first), 10);
  const high = Number.parseInt(browserMajorOf(last), 10);
  return Number.isNaN(low) || Number.isNaN(high) || high < low ? [] : [low, high];
};

// The most major versions a range is listed by one by one; a wider one is listed by its two ends, as no browser has
// had that many releases since a range of them could be measured, and listing it would only spend memory.
const widestListed = 100;

// The major versions a row's browser version takes in, as numbers, for naming them: every one from the first release
// of a range to its last, or the one a single release names; none where it names no number. A range wider than
// `widestListed` is named by its two ends; whether it takes a release in is asked of its span.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const majorsOf = (version) => {
  const span = majorSpanOf(version);
  if (span.length === 0) return [];
  const [low, high] = span;
  return high - low >= widestListed ? span : Array.from({ length: high - low + 1 }, (_unused, step) => low + step);
};

// Whether the span `held` takes in `major`.
const takesIn = (held, major) => held.length === 2 && held[0] <= major && major <= held[1];

// The parts of a row a sighting is told apart by, each read in one spelling, and whether a row that leaves the part out
// is taken as giving any value. The system's point release, the window, what the browser reported in place of the GPU,
// the CPU and the driver settings are left out: a sighting that differs only in them adds nothing the registry needs.
// Each part weighs how far a row missing it is from the sighting, so the closest row is the one differing least: a
// row of another browser, system or GPU is further than one of another release of the same browser, and a row of
// another GPU is the furthest, as the GPU is what the signatures are of: a visit on a GPU already recorded from
// another browser adds that browser, not the GPU. A row with no
// browser version records no release, so a visit from a known release still adds it: which releases gave an answer
// is what the signatures identify a browser's version by.
const sightingParts = [
  { name: "browser", of: (row) => asText(row.browser) ?? "", open: false, weight: 4 },
  { name: "browser version", of: (row) => browserMajorOf(row.browser_version), open: false, weight: 1 },
  { name: "system", of: (row) => asText(row.os) ?? "", open: false, weight: 4 },
  { name: "GPU", of: (row) => gpuModelOf(row.gpu_version), open: true, weight: 5 },
  { name: "device", of: (row) => deviceOf(row.device), open: true, weight: 1 },
  { name: "defence", of: (row) => asText(row.defence) ?? "", open: false, weight: 2 },
];

// How far a row missing `parts` is from the sighting.
const distance = (parts) => parts.reduce((sum, part) => sum + part.weight, 0);

// The parts of `seen`, a visit's row, that `row` of the registry does not record: each part `seen` gives a value for
// that `row` gives otherwise, or leaves out where leaving it out does not stand for any value. A part `seen` leaves
// out, such as a device nobody named or a GPU the browser masked, is never missing. A row leaving out the GPU or the
// device stands for any only on the visit's own system: an iPhone row whose browser masked its GPU says nothing of a
// Mac's GPU.
const missingFrom = (row, seen) => {
  const sameSystem = asText(row.os) === asText(seen.os);
  return sightingParts.filter(({ name, of, open }) => {
    const given = of(seen);
    if (name === "browser version") return given !== "" && !takesIn(majorSpanOf(row.browser_version), Number(given));
    const held = of(row);
    if (name === "defence") return given !== held;
    if (!given) return false;
    if (!held) return !(open && sameSystem);
    return given.toLowerCase() !== held.toLowerCase();
  });
};

// The order rows are taken in as the closest to a visit: the one differing least, and of those the one differing in
// fewest parts, so one part new to the registry is named rather than three that together weigh as much.
const nearestFirst = (one, other) => distance(one) - distance(other) || one.length - other.length;

// What the registry `known`, the document signatures.json holds, makes of each of `submissions`: `recorded` when an
// entry holds its signature and a row of it records the sighting, `sighting` when the signature is held but no row
// records this browser, version, system, GPU, device or defence, with `adds` naming the parts no row records, closest
// row first, and `new` when no entry holds the signature. A sighting also gives `recordedFrom`, the releases of
// browsers drawing with the visit's engine that the entry records, so a sighting of a new browser build can say which
// builds of the same engine already gave these answers. Each also says whether its set was `measured`: a set the
// browser withheld, by adding noise to it, says nothing of the GPU, though it is still worth recording; one whose
// probes failed says which GPUs and browsers lack what they ask for, and is evidence like any other. Each known one
// gives the `entry` holding it: where more than one holds it, as an encoding of the same drawing can, one recording the
// sighting is taken before the first of them.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const judged = (submissions, known) =>
  submissions.map((submission) => {
    const measured = !submission.blocked;
    const holding = (known.signatures ?? []).filter((candidate) => holds(candidate, submission));
    if (holding.length === 0) return { submission, kind: "new", measured, adds: [] };
    const entry = holding.find((candidate) => addsTo(candidate, submission.seen).length === 0) ?? holding[0];
    const adds = addsTo(entry, submission.seen);
    const kind = adds.length === 0 ? "recorded" : "sighting";
    const recordedFrom = sameEngineReleases(entry, submission.seen);
    return { submission, kind, measured, adds, recordedFrom, label: entry.label, entry };
  });

// The parts of `seen` no row of `entry` records, as `judged` names them, the closest row's first.
const addsTo = (entry, seen) => {
  const gaps = (entry.seen ?? []).map((row) => missingFrom(row, seen));
  gaps.sort(nearestFirst);
  const closest = (gaps[0] ?? sightingParts).map(({ name }) => name);
  // A browser not on record brings its version with it, so the version is not named again.
  return closest.includes("browser") ? closest.filter((name) => name !== "browser version") : closest;
};

// The engine each browser the registry names draws with: browsers sharing one answer alike on the same GPU. On iOS
// every browser draws with WebKit.
const engines = new Map([
  ["brave", "Blink"],
  ["chrome", "Blink"],
  ["chromium", "Blink"],
  ["edge", "Blink"],
  ["opera", "Blink"],
  ["samsung-internet", "Blink"],
  ["firefox", "Gecko"],
  ["librewolf", "Gecko"],
  ["mullvad-browser", "Gecko"],
  ["tor-browser", "Gecko"],
  ["gnome-web", "WebKit"],
  ["safari", "WebKit"],
]);

// The engine the browser of `row` draws with, or "" where the registry knows none for it.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const engineOf = (row) => (row.os === "ios" ? "WebKit" : (engines.get(asText(row.browser) ?? "") ?? ""));

// The parts of a device a set of signatures can name, and how each reads a registry row. Only rows measured in a
// browser say which browser answered; any row, wgpu alone too, says which GPU did. A GPU or device is read from the
// rows on the system the signatures identify, where an entry has any: the Macs that give an iPhone's answers say
// nothing of which iPhone it is.
const identityParts = [
  { name: "GPU", of: (row) => gpuModelOf(row.gpu_version), anyRow: true, onSystem: true },
  { name: "device", of: (row) => deviceOf(row.device), anyRow: true, onSystem: true },
  { name: "system", of: (row) => asText(row.os) ?? "", anyRow: false },
  { name: "engine", of: engineOf, anyRow: false },
  // Only rows measured in a browser are read for these, and every one of those names its browser.
  { name: "browser", of: (row) => asText(row.browser), anyRow: false },
  { name: "browser version", of: (row) => releaseNamesOf(row), anyRow: false },
];

// Each release a row records, as its browser and major version, `chrome 158`, or none where the row gives no version:
// each browser numbers its releases its own way, so a version means something only beside the browser it belongs to.
// A row recording a range of versions records every release in it.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const releaseNamesOf = (row) =>
  majorsOf(row.browser_version).map((major) => `${asText(row.browser) ?? ""} ${major}`);

// The releases of browsers drawing with the engine `seen` draws with that the rows of `entry` record on the visit's
// GPU, each as its browser and major version, or its browser alone where a row gives no version, sorted; none where
// the registry knows no engine for the visit's browser. A row naming another GPU model is left out, as another GPU
// giving the same answers says nothing of this one; a visit naming no model, or a row naming none on the visit's own
// system, is taken as this GPU's, as matching takes it.
const sameEngineReleases = (entry, seen) => {
  const engine = engineOf(seen);
  if (!engine) return [];
  const gpu = gpuModelOf(seen.gpu_version);
  const sameGpu = (row) => {
    const model = gpuModelOf(row.gpu_version);
    return !gpu || (model ? model === gpu : asText(row.os) === asText(seen.os));
  };
  const rows = (entry.seen ?? []).filter((row) => inBrowser(row) && engineOf(row) === engine && sameGpu(row));
  const namesOf = (row) => {
    const names = releaseNamesOf(row);
    return names.length > 0 ? names : [asText(row.browser)];
  };
  const releases = new Set(rows.flatMap(namesOf));
  return [...releases].sort((one, other) => one.localeCompare(other));
};

// Whether `row` was measured in a browser, as a visit to the probe page is.
const inBrowser = (row) => !["none", "deno"].includes(asText(row.browser) ?? "none");

// The values `part` takes in the rows of `entry`: for a part read on a system, the rows on `system` where it has any.
const valuesIn = (entry, part, system) => {
  const rows = (entry.seen ?? []).filter((row) => part.anyRow || inBrowser(row));
  const onSystem = rows.filter((row) => asText(row.os) === system);
  const read = part.onSystem && onSystem.length > 0 ? onSystem : rows;
  return new Set(read.flatMap((row) => [part.of(row)].flat()).filter(Boolean));
};

// The system `values`, the systems the signatures support, name alone: the one more sets support than any other, or
// "" where none does.
const leading = (values) => {
  const [first, second] = values;
  return first && (!second || first.sets > second.sets) ? first.value : "";
};

// What the signatures alone say the device is, from the `judgements` of the visit's probe sets against the registry
// `known`, reading nothing the browser reported of itself. Each part of the device -- its GPU, the device, the system,
// the engine, the browser and its major version -- is given the values the matching entries record, each with how
// many of the measured probe sets support it, the best supported first. A set whose probes failed counts as any other
// does: failing is an answer the GPU and browser give. A GPU or device is ruled out where another entry of the same
// probe set records it answering otherwise in the same browser, as the probes give the same answers every time on the
// same GPU and browser. `sets` is how many measured probe sets the registry holds.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const identify = (judgements, known) => {
  const telling = judgements.filter(({ measured, entry }) => measured && entry);
  // The system is identified first, as the GPU and device are read on it.
  const systemPart = identityParts.find(({ name }) => name === "system");
  const system = leading(identifiedPart(telling, known, systemPart, "").values);
  return {
    sets: telling.length,
    parts: identityParts.map((part) => identifiedPart(telling, known, part, system)),
  };
};

// What the `telling` judgements identify of `part`, read on `system`, with the registry `known` ruling values out.
const identifiedPart = (telling, known, part, system) => {
  const support = new Map();
  const ruledOut = new Set();
  // Only the sets whose entries record this part say anything of it: a canvas set names no GPU.
  let sets = 0;
  for (const { entry, submission } of telling) {
    const values = valuesIn(entry, part, system);
    if (values.size > 0) sets += 1;
    for (const value of values) support.set(value, (support.get(value) ?? 0) + 1);
    if (part.anyRow) {
      for (const value of answeredOtherwise(entry, submission, known, part)) ruledOut.add(value);
    }
  }
  const values = [...support]
    .filter(([value]) => !ruledOut.has(value))
    .sort(([one, many], [other, more]) => more - many || one.localeCompare(other))
    .map(([value, count]) => ({ value, sets: count }));
  return { name: part.name, values, sets, ruledOut: [...ruledOut].sort((one, other) => one.localeCompare(other)) };
};

// The releases a browser row records: its browser and the span of major versions it takes in, or none where it gives
// no version it can be read from. A browser's answers change between its releases, so two rows answering otherwise
// say something of the GPU only when they come from the same release, which a row naming none is not known to.
const releasesOfRow = (row) => {
  const span = majorSpanOf(row.browser_version);
  return span.length === 0 ? undefined : { browser: asText(row.browser), span, gpu: gpuModelOf(row.gpu_version) };
};

// Whether two rows recording the same `part` were measured on one GPU, as far as that matters to it. A device with
// two GPUs answers through each, so its answering otherwise through another GPU says nothing of which device this is,
// and two rows that name no GPU are not known to share one. A GPU is always its own.
const sameGpu = (part, one, other) => part.name !== "device" || (one.gpu !== "" && one.gpu === other.gpu);

// Whether the releases `one` and `other` recorded share one: the same browser, at a major version both take in.
const sameRelease = (one, other) =>
  one.browser === other.browser && one.span[0] <= other.span[1] && other.span[0] <= one.span[1];

// Each value of `part` the browser rows of `entry` record, with the releases of the rows that record it.
const releasesByValue = (entry, part) => {
  const releasesOf = new Map();
  for (const row of (entry.seen ?? []).filter(inBrowser)) {
    const value = part.of(row);
    const releases = releasesOfRow(row);
    if (!value || !releases) continue;
    if (!releasesOf.has(value)) releasesOf.set(value, []);
    releasesOf.get(value).push(releases);
  }
  return releasesOf;
};

// The values of `part`, a GPU or a device, that another entry of `submission`'s probe set records from a browser
// release the matched `entry` records the same value from: that GPU, in that release, answered otherwise, so it is not
// this one.
const answeredOtherwise = (entry, submission, known, part) => {
  const releasesOf = releasesByValue(entry, part);
  const other = new Set();
  for (const candidate of known.signatures ?? []) {
    if (candidate === entry || candidate.interface !== submission.interface) continue;
    for (const row of (candidate.seen ?? []).filter(inBrowser)) {
      const value = part.of(row);
      const releases = releasesOfRow(row);
      const held = releasesOf.get(value) ?? [];
      const alike = (recorded) => sameRelease(recorded, releases) && sameGpu(part, recorded, releases);
      if (releases && held.some(alike)) other.add(value);
    }
  }
  return other;
};

// The proposals for `submissions`, each submission an object in the shape the server's /register takes: the files
// they are split across, in order, each with its name, its text, how many submissions it holds, the link opening a
// pull request with it, and whether a link to it is short enough for GitHub to open, which one GPU alone too long for
// it is not. A file holds every submission of each GPU in it, so a GPU is never split across two pull requests.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
export const proposals = async (submissions) => {
  const files = [];
  let file = [];
  for (const gpu of byGpu(submissions)) {
    const block = { text: blockOf(gpu), count: gpu.length };
    const grown = [...file, block];
    const text = fileOf(grown.map((each) => each.text));
    if (file.length > 0 && linkTo(widest, anyName, text).length > longestLink) {
      files.push(file);
      file = [block];
    } else {
      file = grown;
    }
  }
  if (file.length > 0) files.push(file);
  return Promise.all(
    files.map(async (blocks) => {
      const text = fileOf(blocks.map((block) => block.text));
      const name = await nameOf(text);
      const opens = linkTo(widest, name, text).length <= longestLink;
      const count = blocks.reduce((sum, block) => sum + block.count, 0);
      return { name, text, count, link: linkTo(registry, name, text), opens };
    }),
  );
};
