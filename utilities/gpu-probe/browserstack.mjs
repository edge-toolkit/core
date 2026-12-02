// Drive the probe page on a real phone on BrowserStack, served by the LAN server on this machine. The
// gpu-probe-browserstack-android and -ios mise tasks check that server is up and run this: it opens BrowserStack's
// Local tunnel, asks BrowserStack for the device, system version and browser the task's flags name, opens the page on
// it through the tunnel, and reports what the page made of the phone. With --submit it then submits what the registry
// lacks.
//
// An Android phone is driven through Playwright, an iPhone or iPad through WebDriver: BrowserStack's Playwright on iOS
// accepts no untrusted certificate, while its WebDriver takes `acceptInsecureCerts` there. Both evaluate the same page
// expressions, so a run reads the page the same way on either.
//
// The tunnel reaches the server from this machine, so the server would take the phone for itself and name this
// machine's device and processor; the page is opened with `remote` so it asks no server for its machine. On a real
// phone the tunnel answers at bs-local.com rather than localhost. The server's certificate is self-signed, which the
// browser is told to accept; the page is then still a secure context, so WebGPU is offered.
//
// Playwright and BrowserStack's Local wrapper are installed into the webprobe env, so each is reached by its absolute
// module path through `createRequire`, as gpu-probe-webkit reaches Playwright.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import { randomUUID } from "node:crypto";
import { createRequire } from "node:module";
import { resolve as absolute } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const { _android } = createRequire(process.env.GPU_PROBE_PLAYWRIGHT_BASE)("playwright");
const { Local } = createRequire(process.env.GPU_PROBE_BROWSERSTACK_LOCAL_BASE)("browserstack-local");

const username = process.env.BROWSERSTACK_USERNAME ?? "";
const accessKey = process.env.BROWSERSTACK_ACCESS_KEY ?? "";
// The task's flags, in the order it passes them: device, system version and browser, each defaulted in its usage, and
// `submit`, empty unless it is given.
const [deviceName, osVersion, browserName, submit] = process.argv.slice(2);
const mode = submit === "true" ? "submit" : "fingerprint";
const port = "8444";
const ios = /^(iPhone|iPad)/.test(deviceName);

// The probe page's address, naming the device and system version as `given` holds them.
const pageUrl = (given) => `https://bs-local.com:${port}/?remote&${new URLSearchParams(given)}`;

// BrowserStack's WebDriver hub, which an iPhone is driven through.
const hub = "https://hub-cloud.browserstack.com/wd/hub";

// How long a run waits for the page to finish its probes, or its submissions, before it gives up.
const patience = Number.parseInt(process.env.GPU_PROBE_PATIENCE ?? "300000", 10);

const say = (line) => console.log(`browserstack: ${line}`);

// What the page shows once a run is over: the status, then each line of the outcome the server's log is told too.
const OUTCOME = `["status", "verdict-detail", "comparison-rows", "judged", "sightings-list"]
  .map((id) => document.getElementById(id)?.innerText ?? "").filter(Boolean).join("\\n")`;

// The status line alone, which says when a run or a submission is over.
const STATUS = `document.getElementById("status")?.textContent ?? ""`;

// Whether the page offers anything to submit.
const OFFERED = `(() => { const button = document.getElementById("submit-all");
  return Boolean(button && !button.hidden && !button.disabled); })()`;

// The status and each submission's line, once the submissions are over.
const SUBMITTED = `["status", "submitted-lines"]
  .map((id) => document.getElementById(id)?.textContent ?? "").join("\\n")`;

// The renderer WebGL 2 names, quoted as JSON, so a character the page's text would hide shows.
const RENDERER = `(() => { const gl = document.createElement("canvas").getContext("webgl2");
  const debug = gl?.getExtension("WEBGL_debug_renderer_info");
  return JSON.stringify(debug ? gl.getParameter(debug.UNMASKED_RENDERER_WEBGL) : null); })()`;

// Start the tunnel under `identifier`, so this run's device reaches this machine and no other run's. Its log goes under
// target/, where it would otherwise land as local.log in the working directory.
const openTunnel = (identifier) =>
  new Promise((resolve, reject) => {
    const tunnel = new Local();
    const started = (error) => (error ? reject(error) : resolve(tunnel));
    const logFile = absolute("target/browserstack-local.log");
    tunnel.start({ key: accessKey, localIdentifier: identifier, force: true, logFile }, started);
  });

const closeTunnel = (tunnel) => new Promise((resolve) => tunnel.stop(resolve));

// Where the browser is and what it shows: its address, title and the start of its text, for a page that never
// finished, which may be no probe page at all, such as a certificate warning.
const WHERE = `[location.href, document.title, (document.body?.innerText ?? "").slice(0, 400)].join("\\n")`;

// Evaluate the page's status until it matches `done`, then give it back.
const waitFor = async (evaluate, done) => {
  const deadline = Date.now() + patience;
  while (Date.now() < deadline) {
    const status = await evaluate(STATUS);
    if (done.test(status)) return status;
    await sleep(2000);
  }
  throw new Error(`the page never finished, ${patience / 1000} seconds on; it shows:\n${await evaluate(WHERE)}`);
};

// Read what the page made of the phone through `evaluate`, and submit what is new where asked; `click` presses a
// button by its id. A submission run whose probes could not run fails, as it has nothing to submit.
const probe = async (evaluate, click) => {
  const outcome = await waitFor(evaluate, /^(Probed|The probes could not run)/);
  say(`outcome:\n${await evaluate(OUTCOME)}`);
  say(`WebGL 2 renderer, exactly: ${await evaluate(RENDERER)}`);
  if (mode !== "submit") return;
  if (outcome.startsWith("The probes could not run")) {
    process.exitCode = 1;
    return;
  }
  if (!(await evaluate(OFFERED))) {
    say("submit: nothing new to submit");
    return;
  }
  await click("submit-all");
  const status = await waitFor(evaluate, /^(Submitted|Not submitted)/);
  say(`submit:\n${await evaluate(SUBMITTED)}`);
  if (status.startsWith("Not submitted")) process.exitCode = 1;
};

// Run `cleanup` and log its failure rather than throw it, so it never replaces the error a run already threw.
const quietly = (what, cleanup) => cleanup().catch((error) => say(`${what} failed: ${error.message}`));

// The capabilities BrowserStack's own options take, beside the tunnel this run opened as `identifier`.
const bstackOptions = (identifier) => ({
  deviceName,
  osVersion,
  realMobile: "true",
  local: "true",
  localIdentifier: identifier,
  userName: username,
  accessKey,
  buildName: "gpu-probe",
  sessionName: `gpu-probe ${mode}`,
});

// Run on an Android phone through Playwright, which BrowserStack hands the device to.
const onAndroid = async (identifier) => {
  const options = bstackOptions(identifier);
  const caps = {
    deviceName,
    osVersion,
    browserName,
    realMobile: "true",
    name: options.sessionName,
    build: options.buildName,
    "browserstack.username": username,
    "browserstack.accessKey": accessKey,
    "browserstack.local": "true",
    "browserstack.localIdentifier": identifier,
  };
  const device = await _android.connect(
    `wss://cdp.browserstack.com/playwright?caps=${encodeURIComponent(JSON.stringify(caps))}`,
  );
  say(`connected to ${device.model()} (${device.serial()})`);
  try {
    await device.shell("am force-stop com.android.chrome");
    // Chrome on a tablet asks for desktop pages, and then names neither the model nor the system's version, so both are
    // named for it as Chrome's client hints give them on a phone: the model, and the release as three numbers.
    const release = [...osVersion.split("."), "0", "0"].slice(0, 3).join(".");
    const context = await device.launchBrowser({ ignoreHTTPSErrors: true });
    const page = await context.newPage();
    page.on("pageerror", (error) => say(`pageerror: ${error.message}`));
    await page.goto(pageUrl({ device: device.model(), os_version: release }), { timeout: 120000 });
    await probe(
      (expression) => page.evaluate(expression),
      (id) => page.click(`#${id}`),
    );
  } finally {
    await quietly("closing the device", () => device.close());
  }
};

// One WebDriver command to the hub: `method` on `path`, with `body` where given; its value, or its error as thrown.
const command = async (method, path, body) => {
  const request = { method, headers: { "content-type": "application/json" } };
  const sent = body === undefined ? request : { ...request, body: JSON.stringify(body) };
  const response = await fetch(`${hub}${path}`, sent);
  const answer = await response.json();
  if (!response.ok) throw new Error(answer.value?.message ?? `${response.status} ${response.statusText}`);
  return answer.value;
};

// Run on an iPhone or iPad through WebDriver. Safari there shows its certificate warning for the server's certificate
// whatever W3C's `acceptInsecureCerts` says, and passes it only where BrowserStack's own options carry it too.
const onIos = async (identifier) => {
  const options = { ...bstackOptions(identifier), acceptInsecureCerts: "true" };
  const capabilities = { browserName, acceptInsecureCerts: true, "bstack:options": options };
  const session = await command("POST", "/session", { capabilities: { alwaysMatch: capabilities } });
  const id = session.sessionId;
  say(`session ${id} on ${deviceName} with ${browserName}`);
  try {
    // A browser on iOS names no device, so the device BrowserStack gave is named for it.
    await command("POST", `/session/${id}/url`, { url: pageUrl({ device: deviceName }) });
    const evaluate = (expression) =>
      command("POST", `/session/${id}/execute/sync`, { script: `return ${expression};`, args: [] });
    const click = (button) => evaluate(`document.getElementById(${JSON.stringify(button)}).click()`);
    await probe(evaluate, click);
  } finally {
    await quietly("ending the session", () => command("DELETE", `/session/${id}`));
  }
};

const main = async () => {
  if (!username || !accessKey) {
    throw new Error("set BROWSERSTACK_USERNAME and BROWSERSTACK_ACCESS_KEY, as in .mise/config.local.toml's [env]");
  }
  const identifier = `gpu-probe-${randomUUID()}`;
  const tunnel = await openTunnel(identifier);
  say(`tunnel open as ${identifier}, to ${mode} ${browserName} on ${deviceName} ${osVersion}`);
  try {
    await (ios ? onIos(identifier) : onAndroid(identifier));
  } finally {
    await closeTunnel(tunnel);
  }
};

main().catch((error) => {
  say(`failed: ${error.message}`);
  process.exitCode = 1;
});
