/// The web runner: a hub's browser module, loaded in a WebView as if from the hub's own page.
///
/// The page is given the hub's origin, so the module finds the hub where a browser would, from `window.location`, and
/// fetches its files and storage from it. A WebView carries only the web APIs its platform's browser engine has, and
/// none the Deno runner shims in.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:webview_flutter/webview_flutter.dart';
import 'package:webview_win_floating/webview_win_floating.dart';

import 'runs.dart';

/// The name of the JavaScript channel the page reports through.
const String _channel = 'EtRun';

/// How many times the hub's health page is loaded for the channel to be in it, where one reload has been enough.
const int _maxLoads = 10;

/// The localStorage key under which the hub's browser client, `et-ws-wasm-agent`, keeps the agent id it was given.
const String retainedAgentIdKey = 'ws_wasm_agent.agent_id';

/// The page that runs [module] from the hub at [hubUrl] as the Deno runner does.
///
/// It imports the module's `main`, then calls its `default` and `run` exports, reporting the console and the outcome to
/// the app.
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

/// The script that replaces the document a WebView holds with [page], when that document is the one at [at].
///
/// The page keeps the origin of the document it replaces.
///
/// `document.open` keeps the window, so a JavaScript channel the WebView put there survives into [page]. The check
/// matters because a script runs in whatever document the WebView holds when it gets to it: one sent just before a
/// stop's empty page loads lands in that page instead.
String writeDocumentScript(String page, Uri at) =>
    'if(location.href===${jsonEncode('$at')}){'
    'document.open();document.write(${jsonEncode(page)});document.close();}';

/// Whether the platform's WebView gives a page loaded from a string the base URL it is loaded with.
///
/// Windows' WebView2 loads such a page with no origin of its own, so there the page is written over one the hub serves
/// instead, which gives it the hub's origin.
bool get honoursBaseUrl => defaultTargetPlatform != TargetPlatform.windows;

/// What the platform's WebView is made with, given the process's [environment].
///
/// WebView2 keeps its profile beside the executable unless told otherwise, where an installed app may not write, so on
/// Windows it is kept with the person's own application data.
PlatformWebViewControllerCreationParams webViewParams(
  Map<String, String> environment,
) {
  if (defaultTargetPlatform != TargetPlatform.windows) {
    return const PlatformWebViewControllerCreationParams();
  }
  final data = environment['LOCALAPPDATA'] ?? Directory.systemTemp.path;
  return WindowsWebViewControllerCreationParams(
    userDataFolder: '$data\\Edge Toolkit\\WebView2',
  );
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
    _controller = WebViewController.fromPlatformCreationParams(
      webViewParams(Platform.environment),
    );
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
      final page = webRunnerPage(run.hubUrl, run.module, _token);
      if (honoursBaseUrl) {
        await _controller.loadHtmlString(page, baseUrl: base.toString());
        return;
      }
      // The hub's health probe is a small page of its own that runs nothing, and the runner page replaces it once,
      // as soon as it has loaded; the empty page a stop loads is never replaced. A probe that fails, or finishes
      // anywhere but at the health page, ends the run instead: the page keeps the origin it is written over, and
      // fetches the module from there, and a redirect's errors would name a page other than the one asked for.
      final health = base.resolve('health');
      var written = false;
      void fail(String why) {
        if (written || _stopped) {
          return;
        }
        written = true;
        run.end(why);
      }

      // WebView2 is still registering the channel when the plugin says it is there, and a document it opens before then
      // never gets one, so the runner would have nothing to report through. Such a document is loaded again.
      var loads = 1;
      Future<void> write() async {
        final ready = await _controller.runJavaScriptReturningResult(
          'typeof $_channel !== "undefined"',
        );
        if (written || _stopped) {
          return;
        }
        if ('$ready' == 'true') {
          written = true;
          await _controller.runJavaScript(writeDocumentScript(page, health));
        } else if (loads < _maxLoads) {
          loads++;
          await _controller.loadRequest(health);
        } else {
          fail('the WebView gave the page no channel in $loads loads');
        }
      }

      await _controller.setNavigationDelegate(
        NavigationDelegate(
          onPageFinished: (url) {
            if (written || _stopped) {
              return;
            }
            if (Uri.tryParse(url) != health) {
              fail('the hub health page finished at $url, not at $health');
              return;
            }
            unawaited(write().catchError((Object e) => run.end('$e')));
          },
          onHttpError: (error) {
            if (error.request?.uri == health) {
              fail(
                'the hub health page answered ${error.response?.statusCode}',
              );
            }
          },
          onWebResourceError: (error) {
            if (error.url == null || Uri.tryParse(error.url!) == health) {
              fail('the hub health page did not load: ${error.description}');
            }
          },
          // Windows reports a certificate it rejects here and then finishes at the page it refused, so the probe
          // fails before that finish can write the runner over it.
          onSslAuthError: (error) {
            fail(
              'the hub health page has an untrusted certificate: '
              '${error.platform.description}',
            );
            unawaited(error.cancel());
          },
        ),
      );
      if (_stopped) {
        return;
      }
      await _controller.loadRequest(health);
    } on Exception catch (e) {
      // After a frame, since a failure can come back before the run's listeners are built.
      WidgetsBinding.instance.addPostFrameCallback((_) => run.end('$e'));
    }
  }

  /// Shows the WebView, which on Windows is moved out of the window while its tab is hidden.
  ///
  /// Windows draws the WebView over the app's window whichever tab is shown. A hidden one stays in the tree and keeps
  /// its size, since WebView2 suspends one taken out and slows the timers of one with no size. It is a pixel shorter,
  /// as the plugin moves a WebView only when its size changes.
  @override
  Widget build(BuildContext context) {
    final away =
        defaultTargetPlatform == TargetPlatform.windows &&
        !Visibility.of(context);
    return SizedBox(
      height: 120,
      child: Transform.translate(
        offset: away ? const Offset(-10000, 0) : Offset.zero,
        child: Padding(
          padding: EdgeInsets.only(bottom: away ? 1 : 0),
          child: WebViewWidget(controller: _controller),
        ),
      ),
    );
  }
}
