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

  const settled = () =>
    /Held|Fill stopped|ran out of memory|no WebGPU/.test(document.getElementById("oom-status").textContent);
  await page
    .waitForFunction(settled, undefined, { timeout: 180000 })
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
  const settled = () =>
    /Probed|Recognised|not recognised|new|withheld|Submit|refused|could not/i.test(
      document.getElementById("status").textContent,
    );
  await page
    .waitForFunction(settled, undefined, { timeout: 60000 })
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

// The device name a submission run files its rows under: Playwright's WebKit and the version its user agent reports,
// which is the version the page reads, so a build that reads as Safari is not filed as Safari. It is read from the
// blank tab the page has not yet loaded into, since the page takes it from the address and judges the run by it.
const deviceName = async (page) => {
  const version = await page.evaluate(() => /Version\/([\d.]+).*Safari/.exec(navigator.userAgent)?.[1] ?? "");
  const suffix = headless ? " (headless)" : "";
  return `Playwright WebKit ${version}${suffix}`.replace(/\s+/g, " ").trim();
};

// Submit the probe sets the registry the server serves does not yet record. The page offers no button when there is
// nothing new to send, which is said and is no failure; a run whose probes could not run is one. The row keeps
// browser=safari (the user agent's own word) but gains the device the address named, which every label the page makes
// as it sends names too.
const submit = async (page) => {
  const finished = await page
    .waitForFunction(
      () => /^(Probed|The probes could not run)/.test(document.getElementById("status")?.textContent ?? ""),
      undefined,
      { timeout: 60000 },
    )
    .then(() => true)
    .catch((error) => {
      say(`the run never finished: ${error.message}`);
      return false;
    });
  // A run that never finished has nothing to submit, but that is a failure, not a registry already complete.
  if (!finished) {
    process.exitCode = 1;
    return;
  }
  const outcome = await page.evaluate(() => document.getElementById("status")?.textContent ?? "");
  if (outcome.startsWith("The probes could not run")) {
    say(outcome);
    process.exitCode = 1;
    return;
  }
  const offered = await page.evaluate(() => {
    const button = document.getElementById("submit-all");
    return Boolean(button && !button.hidden && !button.disabled);
  });
  if (!offered) {
    say("submit: nothing new to submit, as the registry already records every informative probe set");
    return;
  }
  await page.click("#submit-all");
  await page
    .waitForFunction(() => /Submitted|Not submitted/.test(document.getElementById("status").textContent), undefined, {
      timeout: 120000,
    })
    .catch((error) => say(`submit wait ended: ${error.message}`));
  const told = await page.evaluate(() => {
    const textOf = (id) => document.getElementById(id)?.textContent ?? "";
    return [textOf("status"), textOf("submitted-lines")].join("\n");
  });
  say(`submit:\n${told}`);
  if (!told.startsWith("Submitted")) process.exitCode = 1;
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
    const address = new URL(url);
    if (mode === "submit") {
      const device = await deviceName(page);
      say(`device row: ${device}`);
      address.searchParams.set("device", device);
    }
    await page.goto(address.href, { waitUntil: "load" });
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
