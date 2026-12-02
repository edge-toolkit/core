// The SHA-256 digest the probe page names each proposed file by, from js-sha256, where the browser has no
// `crypto.subtle` of its own: Safari 9 has none, and Chrome gives none to a page served over plain HTTP. It is tested
// by value, not by name, as a browser can name `subtle` and give none. Only SHA-256 is asked for.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import jsSha256 from "js-sha256";

if (!globalThis.crypto) globalThis.crypto = {};
if (!globalThis.crypto.subtle) {
  const digest = (_algorithm, data) => Promise.resolve(jsSha256.sha256.arrayBuffer(data));
  Object.defineProperty(globalThis.crypto, "subtle", { configurable: true, writable: true, value: { digest } });
}
