// Resolve the paths the probe page imports its modules by, as the server and the static site serve them, to the files
// they are served from, so the page's modules load under Node for their tests. Loaded with `node --import` ahead of
// the tests in tests/; any other specifier resolves as Node resolves it.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import { registerHooks } from "node:module";

// Each path the page imports, by the file it is served from.
const served = new Map([
  ["/facts.js", new URL("static/facts.js", import.meta.url).href],
  ["/propose.js", new URL("src/propose.mjs", import.meta.url).href],
]);

registerHooks({
  resolve(specifier, context, nextResolve) {
    const url = served.get(specifier);
    return url ? { url, format: "module", shortCircuit: true } : nextResolve(specifier, context);
  },
});
