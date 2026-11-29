// Drive the probe page under Playwright's WebKit -- the engine behind Safari -- on a host where Safari itself cannot be
// run. The gpu-probe-webkit mise task serves the page, installs the WebKit build, and runs this in one of two modes set
// by GPU_PROBE_MODE: "oom" (the default) fills the GPU to see what WebKit does under memory pressure, and "fingerprint"
// reads the fingerprint tab's verdict. The OOM mode runs a fill capped by GPU_PROBE_CAP mebibytes (0, the default,
// exhausts) and reports how far it reached and whether the page, the tab, or the browser went down with it.
//
// Playwright is a dev-only tool installed into the webprobe env, so it is reached by its absolute module path through
// `createRequire` rather than imported: an ESM `import` resolves against this file's own directory, which has no
// node_modules, while `createRequire` follows the CommonJS algorithm from the base the task passes.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import { createRequire } from "node:module";

const require = createRequire(process.env.GPU_PROBE_PLAYWRIGHT_BASE);
const { webkit } = require("playwright");

const url = process.env.GPU_PROBE_URL ?? "http://localhost:8099/";
const mode = process.env.GPU_PROBE_MODE ?? "oom";
const capMib = Number.parseInt(process.env.GPU_PROBE_CAP ?? "0", 10);
const headless = process.env.GPU_PROBE_HEADLESS === "1";

const say = (line) => console.log(`webkit: ${line}`);

// Fill the GPU and report what WebKit does: whether it offers WebGPU at all, how far the fill reached, and whether it
// went down with it.
const fill = async (page) => {
  const webgpu = await page.evaluate(async () => {
    if (!navigator.gpu) return { gpu: false, adapter: false };
    const adapter = await navigator.gpu.requestAdapter().catch(() => null);
    return { gpu: true, adapter: Boolean(adapter) };
  });
  say(`navigator.gpu=${webgpu.gpu}, adapter=${webgpu.adapter}`);
  if (!webgpu.gpu) {
    say("no WebGPU here, so there is nothing to exhaust");
    return;
  }

  // The fingerprint run holds the adapter until it ends, which is when the fill buttons enable.
  await page.waitForFunction(() => !document.getElementById("oom-fill").disabled, undefined, { timeout: 60000 });
  await page.click("#tab-memory");
  if (capMib > 0) {
    say(`filling up to ${capMib} MiB`);
    await page.fill("#oom-limit", String(capMib));
    await page.click("#oom-fill");
  } else {
    say("exhausting GPU memory with no cap");
    await page.click("#oom-exhaust");
  }

  const settled = /Held|Fill stopped|ran out of memory|no WebGPU/;
  await page
    .waitForFunction((re) => new RegExp(re).test(document.getElementById("oom-status").textContent), settled.source, {
      timeout: 180000,
    })
    .catch((error) => say(`stopped waiting on a status: ${error.message}`));

  const read = (id) =>
    page.evaluate((elementId) => document.getElementById(elementId).textContent, id).catch(() => null);
  const status = await read("oom-status");
  const last = await read("oom-last");
  say(`status: ${status ?? "(no page to read -- it went down)"}`);
  if (last) say(`last-attempt: ${last}`);
};

// Read the fingerprint tab's verdict once the run that starts on load has settled, and print it.
const fingerprint = async (page) => {
  const settled = /Probed|Recognised|not recognised|new|withheld|Submit|refused|could not/i;
  await page
    .waitForFunction((re) => new RegExp(re, "i").test(document.getElementById("status").textContent), settled.source, {
      timeout: 60000,
    })
    .catch((error) => say(`stopped waiting on the fingerprint: ${error.message}`));
  // Let the per-adapter rows and verdict finish rendering after the status settles.
  await page.waitForTimeout(2500);
  const view = await page.evaluate(() => {
    const el = document.getElementById("view-fingerprint");
    return el ? el.innerText.replace(/\n{3,}/g, "\n\n") : "(no fingerprint view)";
  });
  say(`fingerprint:\n${view}`);
};

// Tee WebGPU's own view of a fill, before the page's own scripts run: the device.lost reason and message, any
// uncaptured GPUError, and the last createBuffer call, so the OOM run reports the WebGPU operation and error that ended
// it rather than only the wrapper's "device lost". Patched at the prototype so it covers the device wgpu opens itself.
const teeWebgpu = () => {
  if (!navigator.gpu) return;
  const open = GPUAdapter.prototype.requestDevice;
  GPUAdapter.prototype.requestDevice = async function requestDevice(...args) {
    const device = await open.apply(this, args);
    let buffers = 0;
    let last = "none";
    void device.lost.then((info) => {
      console.log(`webgpu-lost: reason=${info.reason} message=${JSON.stringify(info.message)}; last op ${last}`);
    });
    device.addEventListener("uncapturederror", (event) => {
      console.log(`webgpu-uncaptured: ${event.error?.constructor?.name}: ${event.error?.message ?? ""}`);
    });
    const create = device.createBuffer.bind(device);
    device.createBuffer = (descriptor) => {
      buffers += 1;
      last = `createBuffer #${buffers} size ${descriptor?.size}`;
      try {
        return create(descriptor);
      } catch (error) {
        console.log(`webgpu-threw: ${last} -> ${error?.constructor?.name}: ${error?.message}`);
        throw error;
      }
    };
    return device;
  };
};

// Submit every probe set to the registry the server serves, labelling each explicitly as Playwright's WebKit and its
// version so a build that reads as Safari is not filed as Safari. The device field and every editable label are
// rewritten before the page posts: the row keeps browser=safari (the user agent's own word) but gains a device naming
// Playwright WebKit, and each label names it in place of the bare browser.
const submit = async (page) => {
  await page
    .waitForFunction(
      () => {
        const button = document.getElementById("submit-all");
        return button && !button.hidden && !button.disabled;
      },
      undefined,
      { timeout: 60000 },
    )
    .catch((error) => say(`submit button never readied: ${error.message}`));
  const labelled = await page.evaluate((isHeadless) => {
    const value = (id) => document.getElementById(id)?.value ?? "";
    const browser = value("browser");
    const version = value("browser_version");
    const suffix = isHeadless ? " (headless)" : "";
    const device = `Playwright WebKit ${version}${suffix}`.replace(/\s+/g, " ").trim();
    const field = document.getElementById("device");
    if (field) field.value = device;
    const was = [browser, version].filter(Boolean).join(" ");
    const labels = [...document.querySelectorAll("input[id$='-label']")];
    for (const input of labels) {
      let text = input.value;
      if (was) text = text.split(was).join(device);
      if (browser) text = text.split(browser).join(device);
      input.value = text;
    }
    return { device, labels: labels.map((input) => input.value) };
  }, headless);
  say(`device row: ${labelled.device}`);
  for (const label of labelled.labels) say(`label: ${label}`);
  await page.click("#submit-all");
  await page
    .waitForFunction(() => /Submitted|Not submitted/.test(document.getElementById("status").textContent), undefined, {
      timeout: 120000,
    })
    .catch((error) => say(`submit wait ended: ${error.message}`));
  say(`submit:\n${await page.evaluate(() => document.getElementById("status").textContent)}`);
};

const main = async () => {
  const browser = await webkit.launch({ headless });
  say(`launched ${await browser.version()} (headless=${headless}, mode=${mode})`);
  let crashed = false;
  try {
    const page = await browser.newPage();
    page.on("crash", () => {
      crashed = true;
      say("the page crashed");
    });
    page.on("console", (message) => say(`console: ${message.text()}`));
    page.on("pageerror", (error) => say(`pageerror: ${error.message}`));
    if (mode !== "fingerprint") await page.addInitScript(teeWebgpu);
    await page.goto(url, { waitUntil: "load" });
    if (mode === "fingerprint") {
      await fingerprint(page);
    } else if (mode === "submit") {
      await submit(page);
    } else {
      await fill(page);
    }
  } finally {
    say(`crashed=${crashed}`);
    await browser.close().catch(() => {});
  }
};

await main();
