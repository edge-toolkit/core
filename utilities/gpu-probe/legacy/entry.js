// The probe page's script for a browser with neither ES modules nor WebAssembly, such as Safari 9 on an iPad 3: the
// published polyfills for what such a browser lacks first, then the page's own script, which tsconfig.json beside
// this file points at the probes as JavaScript. swc adds the core-js modules for the language built-ins the bundle
// uses; these cover the browser APIs core-js does not.
// skipcq: JS-0833 -- committed ES module; the analyzer's script-mode parse is a false positive
import "dom4";
import "@ungap/replace-children";
import "fastestsmallesttextencoderdecoder/EncoderDecoderTogether.min.js";
import { fetch as xhrFetch } from "whatwg-fetch";
// It installs AbortController where the browser has none, and changes nothing else.
import "abortcontroller-polyfill/dist/abortcontroller-polyfill-only";
import "./subtle_digest.js";

// A native fetch from before abortable requests, such as Safari 10.3's, ignores the signal it is given, so a request
// the page gives up on stays open. There whatwg-fetch's fetch takes its place: it sends the request with
// XMLHttpRequest, and aborts that when the signal fires. A native fetch whose requests take a signal is kept.
if (!Object.prototype.hasOwnProperty.call(Request.prototype, "signal")) globalThis.fetch = xhrFetch;

// The page's own script starts its first request as it loads, so it is loaded only once the fetch above is chosen.
void import("/probe.js");
