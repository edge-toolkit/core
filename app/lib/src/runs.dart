/// Hub modules the app is running, and what each has said.
library;

import 'dart:async';
import 'dart:collection';
import 'dart:math';

import 'package:flutter/foundation.dart';

/// Which runner a hub module runs on.
enum RunnerKind {
  /// The WASI runner, `et-ws-wasi-runner` bridged from Rust, for the hub's WASI components.
  wasi('WASI'),

  /// A WebView, for the hub's browser modules.
  web('Web');

  const RunnerKind(this.label);

  /// The runner's name as the app shows it.
  final String label;
}

/// Where a line of a run came from; the order is the WASI bridge's stream numbering.
enum RunStream {
  /// The runner's log, or a web module's console.
  log,

  /// The module's standard output.
  stdout,

  /// The module's standard error, or a web module's console errors.
  stderr,
}

/// Where a run is.
enum RunState {
  /// Still running.
  running,

  /// Finished.
  finished,

  /// Stopped by an error.
  failed,
}

/// One line a run produced.
typedef RunLine = ({RunStream stream, String text});

/// One hub module the app is running, and everything it has said.
final class ModuleRun extends ChangeNotifier {
  /// A run of [module] on the [kind] runner, against the hub at [hubUrl], as the agent [agentId].
  ModuleRun({
    required this.kind,
    required this.module,
    required this.hubUrl,
    this.agentId = '',
  });

  /// The agent the module joins the hub as, or empty when the hub assigns one.
  ///
  /// The hub assigns one to every web module, which cannot be handed an id.
  final String agentId;

  /// The runner it runs on.
  final RunnerKind kind;

  /// The module's name as the hub serves it.
  final String module;

  /// The hub's websocket URL.
  final String hubUrl;

  /// The most lines a run keeps.
  ///
  /// Older ones go, so a module that never stops talking cannot take the memory the other tabs need.
  static const int maxLines = 10000;

  /// The most characters a run keeps across its lines, which bounds its memory however long the lines are.
  static const int maxChars = 2 * 1024 * 1024;

  /// The longest line kept whole: the rest of a longer one is cut, as the WASI runner already cuts its lines.
  static const int maxLineChars = 16 * 1024;

  /// How far past [maxLines] the lines may grow before the oldest go, so they go in batches rather than one a line.
  static const int _slack = 1000;

  final List<RunLine> _lines = [];

  /// The characters in [_lines].
  int _chars = 0;

  /// How many of the oldest lines have gone to keep the run under [maxLines] and [maxChars].
  int dropped = 0;

  /// The lines kept, oldest first, as a view that follows the run rather than a copy.
  List<RunLine> get lines => UnmodifiableListView(_lines);

  /// How many lines are kept.
  int get lineCount => _lines.length;

  /// The line at [index], oldest first.
  RunLine lineAt(int index) => _lines[index];

  final Completer<void> _stop = Completer();

  /// Completes once the run is asked to stop, for the runner carrying it out to hear.
  Future<void> get stopAsked => _stop.future;

  /// Ask the runner to stop the run; asking again does nothing more.
  void stop() {
    if (!_stop.isCompleted) {
      _stop.complete();
    }
  }

  /// Where the run is.
  RunState state = RunState.running;

  /// Why it failed, when it did.
  String error = '';

  bool _disposed = false;

  /// Records a line the module produced.
  void add(RunStream stream, String text) {
    final kept = text.length > maxLineChars
        ? text.substring(0, maxLineChars)
        : text;
    _lines.add((stream: stream, text: kept));
    _chars += kept.length;
    if (_lines.length > maxLines + _slack || _chars > maxChars) {
      var excess = _lines.length > maxLines ? _lines.length - maxLines : 0;
      var chars = _chars;
      for (var i = 0; i < excess; i++) {
        chars -= _lines[i].text.length;
      }
      // Lines go until the rest fit, with a tenth of the budget spare so the next ones do not each trim again.
      while (chars > maxChars - maxChars ~/ 10 && excess < _lines.length - 1) {
        chars -= _lines[excess].text.length;
        excess += 1;
      }
      _lines.removeRange(0, excess);
      _chars = chars;
      dropped += excess;
    }
    _changed();
  }

  /// Records that the run is over, failed with [why] when it is not empty. The first outcome stands.
  void end([String why = '']) {
    if (state != RunState.running) {
      return;
    }
    state = why.isEmpty ? RunState.finished : RunState.failed;
    error = why;
    _changed();
  }

  /// Tell the listeners, unless the run is disposed: its runner may still report while it hears the stop.
  void _changed() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  /// Asks the runner to stop, since nothing is left to show what it says.
  @override
  void dispose() {
    stop();
    _disposed = true;
    super.dispose();
  }
}

/// A fresh agent id: a random version 4 UUID.
String newAgentId([Random? random]) {
  final source = random ?? Random.secure();
  final bytes = List<int>.generate(16, (_) => source.nextInt(256));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  final hex = bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
  return [
    hex.substring(0, 8),
    hex.substring(8, 12),
    hex.substring(12, 16),
    hex.substring(16, 20),
    hex.substring(20),
  ].join('-');
}

/// The hub's HTTP base for its websocket URL [hubUrl]: the scheme swapped, and the `/ws` path dropped.
///
/// Throws [FormatException] for a URL that is not `ws:` or `wss:`, as the runners do.
Uri httpBase(String hubUrl) {
  final ws = Uri.parse(hubUrl);
  final scheme = switch (ws.scheme) {
    'ws' => 'http',
    'wss' => 'https',
    _ => throw FormatException('not a ws: or wss: URL', hubUrl),
  };
  return ws.replace(scheme: scheme, path: '/');
}
