/// The web runner: a hub's browser module, loaded in a WebView as if from the hub's own page.
///
/// The page is given the hub's origin, so the module finds the hub where a browser would, from `window.location`, and
/// fetches its files and storage from it. A WebView carries only the web APIs its platform's browser engine has, and
/// none the Deno runner shims in.
library;

import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:webview_flutter/webview_flutter.dart';

import 'runs.dart';

/// The name of the JavaScript channel the page reports through.
const String _channel = 'EtRun';

/// The localStorage key under which the hub's browser client, `et-ws-wasm-agent`, keeps the agent id it was given.
const String retainedAgentIdKey = 'ws_wasm_agent.agent_id';

/// The page that runs [module] from the hub at [hubUrl] as the Deno runner does: imports its `main`, then calls its
/// `default` and `run` exports, reporting the console and the outcome to the app.
///
/// Only the page's reports of the outcome carry [token], which the module cannot read: the script holding it removes
/// itself before the module loads, and builds each report by joining strings, through a `postMessage` it took before
/// the module could replace it, so no function the module can reach ever sees the token.
///
/// Each report is `<kind>`, a newline, the token or nothing, a newline, then the text.
String webRunnerPage(String hubUrl, String module, String token) {
  // JSON escapes nothing HTML reads, so `<` is escaped too: a `</script>` in a name cannot end the script early.
  final names = jsonEncode({'hub': hubUrl, 'module': module})
      .replaceAll('<', r'\u003c');
  final secret = jsonEncode(token);
  return '''
<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width"></head>
<body style="font: 12px monospace; margin: 4px">
<textarea id="module-output" readonly style="width: 100%; height: 6em"></textarea>
<script type="module" id="et-run">
const run = $names;
const token = $secret;
document.getElementById("et-run").remove();
const post = $_channel.postMessage.bind($_channel);
const toText = String;
const report = (kind, text) => post(kind + "\\n\\n" + toText(text));
const conclude = (kind, text) => post(kind + "\\n" + token + "\\n" + toText(text));
// A console line styled with `%c` takes its arguments in order, one per specifier: those for `%c` are CSS, which
// means nothing as text and is left out, and the rest are written in place.
const plain = (args) => {
  if (typeof args[0] !== "string" || !args[0].includes("%c")) {
    return args.join(" ");
  }
  let next = 1;
  const text = args[0].replace(/%[sdifoOc%]/g, (specifier) => {
    if (specifier === "%%") {
      return "%";
    }
    if (next >= args.length) {
      return specifier;
    }
    const arg = args[next++];
    return specifier === "%c" ? "" : toText(arg);
  });
  return [text, ...args.slice(next)].join(" ");
};
for (const [level, kind] of [["log", "log"], ["info", "log"], ["warn", "log"], ["error", "stderr"]]) {
  const original = console[level].bind(console);
  console[level] = (...args) => {
    report(kind, plain(args));
    original(...args);
  };
}
addEventListener("error", (event) => report("stderr", event.message));
addEventListener("unhandledrejection", (event) => report("stderr", event.reason));
globalThis.__ET_WS_URL = run.hub;
// Every run's page has the hub's origin, so they share one localStorage. The browser client keeps the agent id the
// hub gave it there and takes it back on its next start, so a run could take the id another tab's run stored a moment
// before, and cut that run off. This page keeps that one key in its own memory instead, so each run is its own agent,
// and every other key still reaches the storage the origin shares.
const kept = new Map();
const storage = Storage.prototype;
for (const [name, own] of [
  ["getItem", (key) => kept.has(key) ? kept.get(key) : null],
  ["setItem", (key, value) => void kept.set(key, String(value))],
  ["removeItem", (key) => void kept.delete(key)],
]) {
  const shared = storage[name];
  storage[name] = function (key, ...rest) {
    return key === "$retainedAgentIdKey" ? own(key, ...rest) : shared.call(this, key, ...rest);
  };
}
try {
  const base = "/modules/" + run.module + "/";
  const response = await fetch(base + "package.json");
  if (!response.ok) {
    throw new Error("the hub does not serve " + run.module + ": " + response.status);
  }
  const mod = await import(base + (await response.json()).main);
  let invoked = false;
  if (typeof mod.default === "function") {
    await mod.default();
    invoked = true;
  }
  if (typeof mod.run === "function") {
    await mod.run();
    invoked = true;
  }
  if (!invoked) {
    throw new Error(run.module + " exports neither a default nor a run function");
  }
  conclude("done", "");
} catch (error) {
  // V8's stack starts with the error's message; WebKit's holds only the frames, so there the message is put first.
  const message = toText(error);
  const stack = error && error.stack ? toText(error.stack) : "";
  conclude("failed", stack.startsWith(message) ? stack : stack ? message + "\\n" + stack : message);
}
</script>
</body>
</html>
''';
}

/// Applies one report of the page to [run]: an outcome counts only when it carries the page's [token].
///
/// A message not in the page's shape, which only the module could have sent, is logged as it is.
void applyReport(ModuleRun run, String message, String token) {
  final kindEnd = message.indexOf('\n');
  final tokenEnd = kindEnd < 0 ? -1 : message.indexOf('\n', kindEnd + 1);
  if (tokenEnd < 0) {
    run.add(RunStream.log, message);
    return;
  }
  final kind = message.substring(0, kindEnd);
  final signed = message.substring(kindEnd + 1, tokenEnd);
  final text = message.substring(tokenEnd + 1);
  if ((kind == 'done' || kind == 'failed') && signed != token) {
    run.add(
      RunStream.stderr,
      'ignored a "$kind" report that did not come from the runner page',
    );
    return;
  }
  switch (kind) {
    case 'done':
      run.end();
    case 'failed':
      run.end(text.isEmpty ? 'the module failed without saying why' : text);
    case 'stderr':
      run.add(RunStream.stderr, text);
    default:
      run.add(RunStream.log, text);
  }
}

/// A WebView running [run]'s browser module, showing the module's own output area.
class WebRunView extends StatefulWidget {
  /// Runs [run] in a WebView.
  const WebRunView({required this.run, super.key});

  /// The run the view carries out and reports to.
  final ModuleRun run;

  @override
  State<WebRunView> createState() => _WebRunViewState();
}

class _WebRunViewState extends State<WebRunView> {
  late final WebViewController _controller;

  /// What the page signs its reports of the outcome with.
  final String _token = newAgentId();

  /// Whether the run was asked to stop, after which its page stays empty.
  bool _stopped = false;

  @override
  void initState() {
    super.initState();
    final run = widget.run;
    _controller = WebViewController();
    final Uri base;
    try {
      base = httpBase(run.hubUrl);
    } on FormatException catch (e) {
      // After this frame, since the run's listeners are being built now.
      WidgetsBinding.instance.addPostFrameCallback((_) => run.end('$e'));
      return;
    }
    unawaited(_load(run, base));
    // The controller keeps its WebView, and the module running in it, past the view: a stopped run's page is replaced
    // by an empty one, which ends the module and closes its connection to the hub. The controller refuses empty HTML,
    // so the empty page is a bare document.
    unawaited(
      run.stopAsked.then((_) {
        _stopped = true;
        return _controller.loadHtmlString('<!DOCTYPE html>');
      }),
    );
  }

  /// Set the page up, then load it, in order, so its channel exists before it runs; a failure ends the run.
  Future<void> _load(ModuleRun run, Uri base) async {
    try {
      await _controller.setJavaScriptMode(JavaScriptMode.unrestricted);
      await _controller.addJavaScriptChannel(
        _channel,
        onMessageReceived: (message) =>
            applyReport(run, message.message, _token),
      );
      if (_stopped) {
        return;
      }
      await _controller.loadHtmlString(
        webRunnerPage(run.hubUrl, run.module, _token),
        baseUrl: base.toString(),
      );
    } on Exception catch (e) {
      // After a frame, since a failure can come back before the run's listeners are built.
      WidgetsBinding.instance.addPostFrameCallback((_) => run.end('$e'));
    }
  }

  @override
  Widget build(BuildContext context) =>
      SizedBox(height: 120, child: WebViewWidget(controller: _controller));
}
