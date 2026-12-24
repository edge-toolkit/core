import 'dart:async';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:code_assets/code_assets.dart';
import 'package:et_app/src/ble_source.dart';
import 'package:et_app/src/home.dart';
import 'package:et_app/src/hub_catalog.dart';
import 'package:et_app/src/hub_client.dart';
import 'package:et_app/src/launch_args.dart';
import 'package:et_app/src/platform_host.dart';
import 'package:et_app/src/runner_screen.dart';
import 'package:et_app/src/runs.dart';
import 'package:et_app/src/web_runner.dart';
import 'package:et_app_host/et_app_host.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:universal_ble/universal_ble.dart';

import '../hook/build.dart'
    show
        androidEnvironment,
        cargoProfile,
        depInfoFileName,
        depInfoInputs,
        rustTarget;

/// A hub no test reaches; a host only needs one named.
const String _hubUrl = 'ws://hub.test/ws';

/// A powered-on radio whose permission is refused when first asked for and granted when asked again.
///
/// Nothing else is asked of it.
final class _Radio extends UniversalBlePlatform {
  int _asked = 0;

  bool get _granted => _asked > 1;

  @override
  Future<AvailabilityState> getBluetoothAvailabilityState() async =>
      AvailabilityState.poweredOn;

  @override
  Future<bool> hasPermissions({bool withAndroidFineLocation = false}) async =>
      _granted;

  @override
  Future<void> requestPermissions({
    bool withAndroidFineLocation = false,
  }) async => _asked += 1;

  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw UnimplementedError('${invocation.memberName}');
}

/// A radio that needs no permission, whose state each subclass reports; nothing else is asked of it.
abstract base class _PermittedRadio extends UniversalBlePlatform {
  @override
  Future<bool> hasPermissions({bool withAndroidFineLocation = false}) async =>
      true;

  @override
  Future<void> requestPermissions({
    bool withAndroidFineLocation = false,
  }) async {}

  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw UnimplementedError('${invocation.memberName}');
}

/// A radio that is not found yet, as Windows has it while the app starts.
final class _UnfoundRadio extends _PermittedRadio {
  @override
  Future<AvailabilityState> getBluetoothAvailabilityState() async =>
      AvailabilityState.unknown;
}

/// A radio that is off and counts the times it is asked to switch on.
final class _OffRadio extends _PermittedRadio {
  int switchedOn = 0;

  @override
  Future<AvailabilityState> getBluetoothAvailabilityState() async =>
      AvailabilityState.poweredOff;

  @override
  Future<bool> enableBluetooth() async {
    switchedOn += 1;
    return true;
  }
}

/// A powered-on radio that can report itself resetting while a query of its state is still running.
final class _ResettingRadio extends _PermittedRadio {
  /// Whether the next query reports the radio resetting before it answers.
  bool resetDuringNextQuery = false;

  @override
  Future<AvailabilityState> getBluetoothAvailabilityState() async {
    if (resetDuringNextQuery) {
      resetDuringNextQuery = false;
      updateAvailability(AvailabilityState.resetting);
      await pumpEventQueue();
    }
    return AvailabilityState.poweredOn;
  }
}

/// A host lending a recording that never plays, as the agent it was made for.
final class _Host implements AppHost {
  _Host(this.agentId, String hubUrl) : hub = SocketHub(hubUrl, agentId);

  @override
  final String agentId;

  @override
  final Hub hub;

  @override
  String get appName => 'Edge Toolkit';

  @override
  HostPlatform get platform => HostPlatform.macos;

  @override
  final ObservationSource ble = ReplaySource(const []);

  @override
  Future<void> fixAccess(RadioKind radio, SourceAccess access) async {}
}

/// A radio that counts its starts and stops, failing the first [failStarts] starts and [failStops] stops.
final class _CountingSource extends ReplaySource {
  _CountingSource({this.failStarts = 0, this.failStops = 0}) : super(const []);

  int failStarts;
  int failStops;
  int starts = 0;
  int stops = 0;

  /// What the radio was asked to do, in order, with each stop's end.
  final List<String> steps = [];

  /// Holds every start open until it completes.
  Completer<void>? holdStarts;

  /// Holds every stop open until it completes.
  Completer<void>? holdStops;

  @override
  Future<void> start() async {
    steps.add('start');
    starts += 1;
    await holdStarts?.future;
    if (failStarts > 0) {
      failStarts -= 1;
      throw Exception('radio busy');
    }
  }

  @override
  Future<void> stop() async {
    steps.add('stop');
    await holdStops?.future;
    if (failStops > 0) {
      failStops -= 1;
      throw Exception('radio would not stop');
    }
    steps.add('stopped');
    stops += 1;
  }
}

/// An app module that shows the agent it was opened as.
final class _Module implements AppModule {
  @override
  String get id => 'probe';

  @override
  String get title => 'Probe';

  @override
  String get description => 'A module for the test.';

  @override
  IconData get icon => Icons.science;

  @override
  Widget build(BuildContext context, AppHost host) =>
      Text('probe as ${host.agentId}');
}

/// A WASI runner the test finishes by hand, keeping what it was asked to run.
final class _Wasi {
  _Wasi({this.unsupported = false});

  /// Whether every run throws at once, as on a platform the bridge is not built for.
  final bool unsupported;

  final List<String> asked = [];
  final List<Completer<void>> outcomes = [];
  final List<void Function(RunStream, String)> onLines = [];
  final List<bool> stopped = [];

  Future<void> call(
    String hubUrl,
    String module,
    String agentId,
    void Function(RunStream, String) onLine,
    Future<void> stop,
  ) {
    if (unsupported) {
      throw UnsupportedError('not built here');
    }
    asked.add('$hubUrl $module $agentId');
    onLines.add(onLine);
    outcomes.add(Completer());
    final index = stopped.length;
    stopped.add(false);
    unawaited(stop.then((_) => stopped[index] = true));
    return outcomes.last.future;
  }
}

/// Agent ids `agent-1`, `agent-2`, ... in the order tabs ask for them.
String Function() _counting() {
  var next = 0;
  return () => 'agent-${next += 1}';
}

/// The modules a test hub offers: the suggested one of each runner, and one more.
const ModuleCatalog _offered = {
  RunnerKind.wasi: [
    '@edge-toolkit/et-ws-wasi-math1-sender',
    '@edge-toolkit/et-ws-wasi-data1',
  ],
  RunnerKind.web: ['@edge-toolkit/et-ws-math1', '@edge-toolkit/et-ws-js-data1'],
};

Future<ModuleCatalog> _offering(String _) async => _offered;

Future<List<ModuleRun>> _pump(
  WidgetTester tester,
  _Wasi wasi, {
  CatalogLoader loadModules = _offering,
  String hubUrl = defaultHubUrl,
  List<AutoStart> autoStart = const [],
}) async {
  final webRuns = <ModuleRun>[];
  await tester.pumpWidget(
    MaterialApp(
      home: HomeScreen(
        appName: 'Edge Toolkit',
        modules: [_Module()],
        hostFor: _Host.new,
        runWasi: wasi.call,
        webRun: (run) {
          webRuns.add(run);
          return const Text('web view');
        },
        agentIds: _counting(),
        loadModules: loadModules,
        hubUrl: hubUrl,
        autoStart: autoStart,
      ),
    ),
  );
  await tester.pump();
  return webRuns;
}

/// Switches the Home tab's form to the web runner, which offers its suggested module.
Future<void> _showWebSuggested(WidgetTester tester) async {
  await tester.tap(find.text('Web'));
  await tester.pump();
  expect(find.text('@edge-toolkit/et-ws-math1'), findsOneWidget);
}

/// The app with one WASI run started on [wasi] from the Home tab, whose tab is then shown.
Future<void> _running(WidgetTester tester, _Wasi wasi) async {
  await _pump(tester, wasi);
  await tester.tap(find.text('Run'));
  await tester.pump();
}

void main() {
  testWidgets('each app module opens in a tab of its own, as its own agent', (
    tester,
  ) async {
    await _pump(tester, _Wasi());

    await tester.tap(find.text('Probe'));
    await tester.pump();
    expect(find.text('probe as agent-1'), findsOneWidget);

    await tester.tap(find.text('Home'));
    await tester.pump();
    await tester.tap(find.widgetWithText(ListTile, 'Probe'));
    await tester.pump();
    expect(find.text('probe as agent-2'), findsOneWidget);
    expect(find.byType(InputChip), findsNWidgets(2));

    await tester.tap(find.byTooltip('Close').last);
    await tester.pump();
    expect(find.byType(InputChip), findsOneWidget);
    expect(find.text('probe as agent-2'), findsNothing);
    expect(find.text('probe as agent-1'), findsOneWidget);

    await tester.tap(find.byTooltip('Close'));
    await tester.pump();
    expect(find.byType(InputChip), findsNothing);
    expect(find.text('Hub modules'), findsOneWidget);
  });

  testWidgets(
    'modules named at launch start in tabs of their own, on the hub named',
    (tester) async {
      final wasi = _Wasi();
      final hubs = <String>[];
      final webRuns = await _pump(
        tester,
        wasi,
        hubUrl: 'ws://hub:9/ws',
        loadModules: (hub) async {
          hubs.add(hub);
          return _offered;
        },
        autoStart: const [
          (kind: RunnerKind.web, module: 'web-one'),
          (kind: RunnerKind.wasi, module: 'wasi-one'),
        ],
      );

      expect(wasi.asked, ['ws://hub:9/ws wasi-one agent-1']);
      expect(webRuns.single.module, 'web-one');
      expect(webRuns.single.hubUrl, 'ws://hub:9/ws');
      expect(find.byType(InputChip), findsNWidgets(2));
      // The last one started is the tab shown.
      expect(find.text('WASI: wasi-one'), findsOneWidget);
      await tester.tap(find.text('Home'));
      await tester.pump();
      expect(find.text('ws://hub:9/ws'), findsOneWidget);
      expect(hubs, ['ws://hub:9/ws']);
    },
  );

  testWidgets('WASI runs run side by side, each as its own agent', (
    tester,
  ) async {
    final wasi = _Wasi();
    await _pump(tester, wasi);

    await tester.tap(find.text('Run'));
    await tester.pump();
    await tester.tap(find.text('Home'));
    await tester.pump();
    await tester.tap(find.text('Run'));
    await tester.pump();

    expect(wasi.asked, [
      'ws://127.0.0.1:8080/ws @edge-toolkit/et-ws-wasi-math1-sender agent-1',
      'ws://127.0.0.1:8080/ws @edge-toolkit/et-ws-wasi-math1-sender agent-2',
    ]);
    expect(find.text('Agent: agent-2'), findsOneWidget);

    wasi.onLines[1](RunStream.log, 'second says hello');
    wasi.onLines[1](RunStream.stderr, 'a warning');
    wasi.outcomes[1].completeError(Exception('hub went away'));
    wasi.outcomes[0].complete();
    await tester.pumpAndSettle();
    expect(find.text('second says hello'), findsOneWidget);
    expect(find.text('a warning'), findsOneWidget);
    expect(find.text('Failed'), findsOneWidget);
    expect(find.text('Exception: hub went away'), findsOneWidget);

    await tester.tap(find.byType(InputChip).first);
    await tester.pump();
    expect(find.text('Agent: agent-1'), findsOneWidget);
    expect(find.text('Finished'), findsOneWidget);
  });

  testWidgets('a long log shows its newest line without scrolling', (
    tester,
  ) async {
    final wasi = _Wasi();
    await _pump(tester, wasi);
    await tester.tap(find.text('Run'));
    await tester.pump();

    for (var line = 0; line < 200; line += 1) {
      wasi.onLines.single(RunStream.log, 'line $line');
    }
    await tester.pumpAndSettle();

    expect(find.text('line 199'), findsOneWidget);
    expect(find.text('line 0'), findsNothing);
  });

  testWidgets(
    'a reader scrolled into a log keeps their place as lines arrive',
    (tester) async {
      final wasi = _Wasi();
      await _pump(tester, wasi);
      await tester.tap(find.text('Run'));
      await tester.pump();
      for (var line = 0; line < 200; line += 1) {
        wasi.onLines.single(RunStream.log, 'line $line');
      }
      await tester.pumpAndSettle();

      await tester.drag(find.text('line 195'), const Offset(0, -100));
      await tester.pumpAndSettle();
      final before = tester.getTopLeft(find.text('line 185'));
      wasi.onLines.single(RunStream.log, 'line 200');
      await tester.pumpAndSettle();

      expect(tester.getTopLeft(find.text('line 185')), before);
    },
  );

  testWidgets(
    'a reader scrolled into a log still sees it once the lines they held are trimmed',
    (tester) async {
      final wasi = _Wasi();
      await _pump(tester, wasi);
      await tester.tap(find.text('Run'));
      await tester.pump();
      for (var line = 0; line < 200; line += 1) {
        wasi.onLines.single(RunStream.log, 'line $line');
      }
      await tester.pumpAndSettle();
      await tester.drag(find.text('line 195'), const Offset(0, -100));
      await tester.pumpAndSettle();

      for (var line = 0; line <= ModuleRun.maxLines + 1000; line += 1) {
        wasi.onLines.single(RunStream.log, 'more $line');
      }
      await tester.pumpAndSettle();

      expect(find.textContaining('more '), findsWidgets);
    },
  );

  testWidgets('closing a running WASI tab stops its run', (tester) async {
    final wasi = _Wasi();
    await _running(tester, wasi);
    expect(wasi.stopped, [false]);

    await tester.tap(find.byTooltip('Close'));
    await tester.pumpAndSettle();
    expect(wasi.stopped, [true]);

    // What the runner still reports as it stops reaches nothing, and throws nothing.
    wasi.onLines.single(RunStream.log, 'stopping');
    wasi.outcomes.single.completeError(Exception('the run was stopped'));
    await tester.pumpAndSettle();
    expect(find.text('Hub modules'), findsOneWidget);
  });

  testWidgets('a hub URL that is not a websocket one runs nothing', (
    tester,
  ) async {
    final wasi = _Wasi();
    await _pump(tester, wasi);

    await tester.enterText(find.byType(TextField).first, 'http://hub/ws');
    await tester.tap(find.text('Run'));
    await tester.pump();
    expect(
      find.text('The hub URL must start with ws:// or wss://.'),
      findsOneWidget,
    );

    await tester.enterText(find.byType(TextField).first, 'ws:///ws');
    await tester.tap(find.text('Run'));
    await tester.pump();
    expect(find.text('The hub URL needs a host.'), findsOneWidget);
    expect(wasi.asked, isEmpty);

    await tester.enterText(find.byType(TextField).first, 'wss://hub/ws');
    await tester.tap(find.text('Run'));
    await tester.pump();
    expect(wasi.asked.single, startsWith('wss://hub/ws '));
  });

  testWidgets('a WASI runner that throws at once fails its run', (
    tester,
  ) async {
    await _pump(tester, _Wasi(unsupported: true));

    await tester.tap(find.text('Run'));
    await tester.pumpAndSettle();

    expect(find.text('Failed'), findsOneWidget);
    expect(find.textContaining('not built here'), findsOneWidget);
  });

  testWidgets('a web run is left to the hub for its agent', (tester) async {
    final wasi = _Wasi();
    final webRuns = await _pump(tester, wasi);

    await _showWebSuggested(tester);
    await tester.enterText(find.byType(TextField).last, 'my-module');
    await tester.tap(find.text('WASI'));
    await tester.pump();
    expect(find.text('my-module'), findsOneWidget);
    await tester.tap(find.text('Web'));
    await tester.pump();
    await tester.tap(find.text('Run'));
    await tester.pump();

    expect(wasi.asked, isEmpty);
    expect(find.text('web view'), findsOneWidget);
    expect(find.text('Web: my-module'), findsOneWidget);
    expect(find.text('Agent: assigned by the hub'), findsOneWidget);

    final run = webRuns.last;
    applyReport(run, 'log\n\nconnected', 't');
    applyReport(run, 'stderr\n\noops', 't');
    applyReport(run, 'done\nt\n', 't');
    await tester.pump();
    expect(find.text('connected'), findsOneWidget);
    expect(find.text('oops'), findsOneWidget);
    expect(find.text('Finished'), findsOneWidget);
  });

  testWidgets("the module is picked from the hub's list for the runner", (
    tester,
  ) async {
    final wasi = _Wasi();
    await _pump(tester, wasi);
    expect(
      find.text('The hub offers 2 WASI and 2 Web modules.'),
      findsOneWidget,
    );

    await tester.tap(find.byType(DropdownMenu<String>));
    await tester.pumpAndSettle();
    expect(
      find.widgetWithText(MenuItemButton, '@edge-toolkit/et-ws-js-data1'),
      findsNothing,
    );
    await tester.tap(
      find.widgetWithText(MenuItemButton, '@edge-toolkit/et-ws-wasi-data1'),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Run'));
    await tester.pump();
    expect(wasi.asked.single, contains(' @edge-toolkit/et-ws-wasi-data1 '));

    await tester.tap(find.text('Home'));
    await tester.pump();
    await tester.tap(find.text('Web'));
    await tester.pumpAndSettle();
    // A module the hub offers only the WASI runner gives way to the Web runner's default.
    expect(find.text('@edge-toolkit/et-ws-wasi-data1'), findsNothing);
    expect(find.text('@edge-toolkit/et-ws-math1'), findsOneWidget);
    await tester.tap(find.byType(DropdownMenu<String>));
    await tester.pumpAndSettle();
    expect(
      find.widgetWithText(MenuItemButton, '@edge-toolkit/et-ws-js-data1'),
      findsOneWidget,
    );
    expect(
      find.widgetWithText(MenuItemButton, '@edge-toolkit/et-ws-wasi-data1'),
      findsNothing,
    );
  });

  testWidgets(
    'a hub without the suggested module offers its first, and one that cannot be read says why',
    (tester) async {
      final hubs = <String>[];
      await _pump(
        tester,
        _Wasi(),
        loadModules: (hub) async {
          hubs.add(hub);
          if (hub.contains('down')) {
            throw const SocketException('refused');
          }
          return {
            RunnerKind.wasi: ['@edge-toolkit/et-ws-wasi-data1'],
            RunnerKind.web: [],
          };
        },
      );
      expect(find.text('@edge-toolkit/et-ws-wasi-data1'), findsOneWidget);
      await _showWebSuggested(tester);

      await tester.enterText(find.byType(TextField).first, 'ws://down/ws');
      await tester.tap(find.byTooltip("Read the hub's modules again"));
      await tester.pump();
      expect(
        find.textContaining("Could not read the hub's modules"),
        findsOneWidget,
      );
      expect(hubs, ['ws://127.0.0.1:8080/ws', 'ws://down/ws']);
    },
  );

  testWidgets('only the latest read of the hub is kept', (tester) async {
    final answers = <Completer<ModuleCatalog>>[];
    await _pump(
      tester,
      _Wasi(),
      loadModules: (_) {
        final answer = Completer<ModuleCatalog>();
        answers.add(answer);
        return answer.future;
      },
    );
    expect(find.textContaining('Reading the modules'), findsOneWidget);
    await tester.showKeyboard(find.byType(TextField).first);
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pump();
    expect(answers, hasLength(2));

    answers.last.complete(_offered);
    await tester.pump();
    answers.first.completeError(const SocketException('late'));
    await tester.pump();
    expect(find.textContaining('The hub offers 2 WASI'), findsOneWidget);
  });

  testWidgets(
    "editing the hub drops the last hub's list and any read of it still going",
    (tester) async {
      final answer = Completer<ModuleCatalog>();
      await _pump(tester, _Wasi(), loadModules: (_) => answer.future);
      await tester.enterText(
        find.byType(TextField).first,
        'ws://other:8080/ws',
      );
      await tester.pump();
      answer.complete({
        RunnerKind.wasi: ['@edge-toolkit/et-ws-wasi-data1'],
        RunnerKind.web: [],
      });
      await tester.pump();
      expect(find.textContaining('Press Enter or refresh'), findsOneWidget);
      expect(
        find.text('@edge-toolkit/et-ws-wasi-math1-sender'),
        findsOneWidget,
      );
      expect(find.text('@edge-toolkit/et-ws-wasi-data1'), findsNothing);
    },
  );

  testWidgets(
    'a module picked from the list stays picked when the list changes',
    (tester) async {
      final lists = [
        ['@edge-toolkit/et-ws-wasi-data1', '@edge-toolkit/et-ws-wasi-x'],
        ['@edge-toolkit/et-ws-wasi-x'],
      ];
      var reads = 0;
      final wasi = _Wasi();
      await _pump(
        tester,
        wasi,
        loadModules: (_) async => {
          RunnerKind.wasi: lists[reads++],
          RunnerKind.web: ['@edge-toolkit/et-ws-math1'],
        },
      );
      // The first listed module is also the default, so only the pick says it was chosen.
      await tester.tap(find.byType(DropdownMenu<String>));
      await tester.pumpAndSettle();
      await tester.tap(
        find.widgetWithText(MenuItemButton, '@edge-toolkit/et-ws-wasi-data1'),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byTooltip("Read the hub's modules again"));
      await tester.pump();
      await tester.tap(find.text('Web'));
      await tester.pump();
      await tester.tap(find.text('WASI'));
      await tester.pump();
      await tester.tap(find.text('Run'));
      await tester.pump();
      expect(wasi.asked.single, contains(' @edge-toolkit/et-ws-wasi-data1 '));
    },
  );

  testWidgets('moving the caret in the module field chooses no module', (
    tester,
  ) async {
    await _pump(
      tester,
      _Wasi(),
      loadModules: (_) async => {
        RunnerKind.wasi: ['@edge-toolkit/et-ws-wasi-data1'],
        RunnerKind.web: ['@edge-toolkit/et-ws-math1'],
      },
    );
    final field = find.descendant(
      of: find.byType(DropdownMenu<String>),
      matching: find.byType(TextField),
    );
    tester.widget<TextField>(field).controller!.selection =
        const TextSelection.collapsed(offset: 3);
    await tester.tap(find.text('Web'));
    await tester.pump();
    expect(
      tester.widget<TextField>(field).controller!.text,
      '@edge-toolkit/et-ws-math1',
    );
  });

  test('a web run that fails records why', () {
    final run = ModuleRun(
      kind: RunnerKind.web,
      module: 'm',
      hubUrl: 'ws://hub/ws',
    );
    applyReport(run, 'failed\nt\nno such module\nat line 1', 't');
    expect(run.state, RunState.failed);
    expect(run.error, 'no such module\nat line 1');

    applyReport(run, 'done\nt\n', 't');
    expect(run.state, RunState.failed);
  });

  test('a web run that fails without a reason still fails', () {
    final run = ModuleRun(
      kind: RunnerKind.web,
      module: 'm',
      hubUrl: 'ws://hub/ws',
    );
    applyReport(run, 'failed\nt\n', 't');
    expect(run.state, RunState.failed);
    expect(run.error, 'the module failed without saying why');
  });

  test('an outcome the page did not sign is only logged', () {
    final run = ModuleRun(
      kind: RunnerKind.web,
      module: 'm',
      hubUrl: 'ws://hub/ws',
    );
    applyReport(run, 'done\n\n', 't');
    applyReport(run, 'failed\nu\nx', 't');
    applyReport(run, 'done', 't');
    expect(run.state, RunState.running);
    expect(run.lines.map((line) => line.stream), [
      RunStream.stderr,
      RunStream.stderr,
      RunStream.log,
    ]);
  });

  test('a run keeps only its latest lines', () {
    final run = ModuleRun(
      kind: RunnerKind.wasi,
      module: 'm',
      hubUrl: 'ws://hub/ws',
    );
    for (var i = 0; i <= ModuleRun.maxLines + 1000; i++) {
      run.add(RunStream.log, '$i');
    }
    expect(run.lineCount, ModuleRun.maxLines);
    expect(run.dropped, 1001);
    expect(run.lineAt(0).text, '1001');
    expect(run.lines.last.text, '${ModuleRun.maxLines + 1000}');
  });

  test('a run keeps a bounded number of characters, and cuts long lines', () {
    final run = ModuleRun(
      kind: RunnerKind.web,
      module: 'm',
      hubUrl: 'ws://hub/ws',
    );
    final long = 'x' * (ModuleRun.maxLineChars * 2);
    for (var i = 0; i < 200; i++) {
      run.add(RunStream.log, long);
    }
    final kept = run.lines.fold(0, (sum, line) => sum + line.text.length);

    expect(run.lines.last.text.length, ModuleRun.maxLineChars);
    expect(kept, lessThanOrEqualTo(ModuleRun.maxChars));
    expect(run.dropped + run.lineCount, 200);
    expect(run.dropped, greaterThan(0));
  });

  test('a scan result keeps every part of the advertisement', () {
    final seenAt = DateTime.utc(2026, 12, 20, 9);
    final heard = observationOf(
      BleDevice(
        deviceId: 'tag',
        name: 'Tag',
        rssi: -48,
        services: const ['feed'],
        manufacturerDataList: [
          ManufacturerData(0x004c, Uint8List.fromList([0x12, 0x19])),
        ],
        serviceData: {
          'fffa': Uint8List.fromList([0x0d]),
        },
      ),
      seenAt,
    );

    expect(heard.toJson(), {
      'companyIds': [0x004c],
      'id': 'tag',
      'manufacturerData': {'76': '1219'},
      'name': 'Tag',
      'radio': 'ble',
      'rssi': -48,
      'seenAt': '2026-12-20T09:00:00.000Z',
      'serviceData': {'0000fffa-0000-1000-8000-00805f9b34fb': '0d'},
      'services': ['0000feed-0000-1000-8000-00805f9b34fb'],
    });
  });

  test('agent ids are version 4 UUIDs, and differ', () {
    final uuid = RegExp(
      r'^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$',
    );
    expect(newAgentId(Random(1)), matches(uuid));
    expect(newAgentId(), isNot(newAgentId()));
  });

  test('every tab host is its own agent, with its own lease on the radio', () {
    final hostFor = PlatformHost.forTabs();
    final first = hostFor('a', _hubUrl);
    final second = hostFor('b', _hubUrl);
    expect(first.agentId, 'a');
    expect(second.agentId, 'b');
    expect(first.hub.url, _hubUrl);
    expect(identical(first.ble, second.ble), isFalse);
    expect(first.appName, 'Edge Toolkit');
    expect(first.platform, currentPlatform);
  });

  test(
    'the radio scans while any tab scans, and stops with the last',
    () async {
      final radio = _CountingSource();
      final hostFor = PlatformHost.forTabsOf(radio);
      final first = hostFor('a', _hubUrl).ble;
      final second = hostFor('b', _hubUrl).ble;

      await first.start();
      await second.start();
      await first.start();
      expect(radio.starts, 1);

      await first.stop();
      await first.stop();
      expect(radio.stops, 0);

      await second.stop();
      expect(radio.stops, 1);
    },
  );

  test(
    'a lease whose start fails leaves the radio free to start again',
    () async {
      final radio = _CountingSource(failStarts: 1);
      final lease = PlatformHost.forTabsOf(radio)('a', _hubUrl).ble;

      await expectLater(lease.start(), throwsException);
      await lease.stop();
      expect(radio.stops, 0);

      await lease.start();
      expect(radio.starts, 2);
    },
  );

  test('a tab starting while the last one stops waits for the stop', () async {
    final radio = _CountingSource()..holdStops = Completer();
    final hostFor = PlatformHost.forTabsOf(radio);
    final first = hostFor('a', _hubUrl).ble;
    final second = hostFor('b', _hubUrl).ble;

    await first.start();
    final stopping = first.stop();
    await Future<void>.delayed(Duration.zero);
    final starting = second.start();
    await Future<void>.delayed(Duration.zero);
    expect(radio.steps, ['start', 'stop']);

    radio.holdStops!.complete();
    await stopping;
    await starting;
    expect(radio.steps, ['start', 'stop', 'stopped', 'start']);
  });

  test('every tab hears a permission granted when asked again', () async {
    UniversalBle.setInstance(_Radio());
    final hostFor = PlatformHost.forTabsOf(BleSource());
    final first = hostFor('agent-1', _hubUrl).ble;
    final second = hostFor('agent-2', _hubUrl).ble;
    final heardFirst = <SourceAccess>[];
    final heardSecond = <SourceAccess>[];
    first.accessChanges.listen(heardFirst.add);
    second.accessChanges.listen(heardSecond.add);

    expect(await first.requestAccess(), SourceAccess.denied);
    await pumpEventQueue();
    expect(
      [heardFirst.last, heardSecond.last],
      [SourceAccess.denied, SourceAccess.denied],
    );
    expect(await first.requestAccess(), SourceAccess.granted);
    await pumpEventQueue();

    expect(
      [heardFirst.last, heardSecond.last],
      [SourceAccess.granted, SourceAccess.granted],
    );
  });

  test('access waits for a radio the platform is still looking up', () async {
    final radio = _UnfoundRadio();
    UniversalBle.setInstance(radio);
    final source = BleSource();

    final asked = source.requestAccess();
    await pumpEventQueue();
    radio
      ..updateAvailability(AvailabilityState.unknown)
      ..updateAvailability(AvailabilityState.resetting);
    await pumpEventQueue();
    radio.updateAvailability(AvailabilityState.poweredOn);
    expect(await asked, SourceAccess.granted);

    final askedAgain = source.requestAccess();
    await pumpEventQueue();
    radio
      ..updateAvailability(AvailabilityState.poweredOn)
      ..updateAvailability(AvailabilityState.poweredOff);
    expect(await askedAgain, SourceAccess.off);

    final checked = source.checkAccess();
    await pumpEventQueue();
    radio.updateAvailability(AvailabilityState.unsupported);
    expect(await checked, SourceAccess.unsupported);
  });

  test('an event heard during the query does not override it', () async {
    final radio = _ResettingRadio();
    UniversalBle.setInstance(radio);
    // The stream queries the radio itself when its first listener arrives. That query finishes here, so the event
    // below fires during the one the access read makes, which is already listening.
    final listening = UniversalBle.availabilityStream.listen((_) {});
    await pumpEventQueue();
    radio.resetDuringNextQuery = true;

    expect(await BleSource().requestAccess(), SourceAccess.granted);
    await listening.cancel();
  });

  test('only Android and Linux switch a radio that is off on themselves', () {
    expect(
      [for (final platform in HostPlatform.values) switchesRadioOn(platform)],
      [
        for (final platform in HostPlatform.values)
          platform == HostPlatform.android || platform == HostPlatform.linux,
      ],
    );
  });

  test(
    'fixing a radio that is off switches it on on Linux and Android',
    () async {
      final radio = _OffRadio();
      UniversalBle.setInstance(radio);
      for (final platform in [HostPlatform.linux, HostPlatform.android]) {
        final host = PlatformHost.on(
          platform,
          agentId: 'a',
          ble: BleSource(),
          hubUrl: _hubUrl,
        );
        expect(host.platform, platform);
        await host.fixAccess(RadioKind.ble, SourceAccess.off);
      }
      expect(radio.switchedOn, 2);
    },
  );

  test('a refusal on Android asks again, and on Linux does nothing', () async {
    final radio = _Radio();
    UniversalBle.setInstance(radio);
    final ble = BleSource();
    Future<void> fix(HostPlatform platform) => PlatformHost.on(
      platform,
      agentId: 'a',
      ble: ble,
      hubUrl: _hubUrl,
    ).fixAccess(RadioKind.ble, SourceAccess.denied);

    expect(await ble.requestAccess(), SourceAccess.denied);
    await fix(HostPlatform.linux);
    expect(radio._asked, 1);
    await fix(HostPlatform.android);
    expect(radio._asked, 2);
    expect(radio._granted, isTrue);
  });

  test('access is unknown when the radio is never found', () async {
    UniversalBle.setInstance(_UnfoundRadio());
    final source = BleSource(settleWithin: const Duration(milliseconds: 10));
    expect(await source.requestAccess(), SourceAccess.unknown);
  });

  test('a tab whose stop fails can stop the radio again', () async {
    final radio = _CountingSource(failStops: 1);
    final lease = PlatformHost.forTabsOf(radio)('agent-1', _hubUrl).ble;
    await lease.start();

    await expectLater(lease.stop(), throwsException);
    await lease.stop();

    expect(radio.steps, ['start', 'stop', 'stop', 'stopped']);
  });

  test(
    'a tab closed while its stop fails leaves the radio to the next tab',
    () async {
      final radio = _CountingSource(failStops: 1);
      final hostFor = PlatformHost.forTabsOf(radio);
      final closed = hostFor('agent-1', _hubUrl).ble;
      final next = hostFor('agent-2', _hubUrl).ble;
      await closed.start();
      await expectLater(closed.stop(), throwsException);

      await next.start();
      await next.stop();

      expect(radio.steps, ['start', 'stop', 'start', 'stop', 'stopped']);
    },
  );

  test('a tab stopping and starting at once leaves the radio alone', () async {
    final radio = _CountingSource();
    final lease = PlatformHost.forTabsOf(radio)('agent-1', _hubUrl).ble;

    await Future.wait([lease.start(), lease.stop()]);

    expect(radio.steps, isEmpty);
  });

  test('the last tab to stop waits for a start still under way', () async {
    final radio = _CountingSource()..holdStarts = Completer();
    final lease = PlatformHost.forTabsOf(radio)('agent-1', _hubUrl).ble;

    final starting = lease.start();
    await Future<void>.delayed(Duration.zero);
    final stopping = lease.stop();
    await Future<void>.delayed(Duration.zero);
    expect(radio.steps, ['start']);
    radio.holdStarts!.complete();
    await starting;
    await stopping;

    expect(radio.steps, ['start', 'stop', 'stopped']);
  });

  test("a second start of one tab shares the first one's failure", () async {
    final radio = _CountingSource(failStarts: 1);
    final lease = PlatformHost.forTabsOf(radio)('agent-1', _hubUrl).ble;

    final starts = [lease.start(), lease.start()];
    for (final start in starts) {
      await expectLater(start, throwsException);
    }

    expect(radio.starts, 1);
  });

  test('a tab starting beside a failing start tries the radio again', () async {
    final radio = _CountingSource(failStarts: 1);
    final hostFor = PlatformHost.forTabsOf(radio);
    final first = hostFor('a', _hubUrl).ble;
    final second = hostFor('b', _hubUrl).ble;

    final failing = first.start();
    final retrying = second.start();
    await expectLater(failing, throwsException);
    await retrying;
    expect(radio.starts, 2);

    await second.stop();
    expect(radio.stops, 1);
  });

  test('the web page runs the named module from the hub', () {
    final page = webRunnerPage(
      'ws://hub:8080/ws',
      '@edge-toolkit/et-ws-math1',
      'secret',
    );
    expect(page, contains('"module":"@edge-toolkit/et-ws-math1"'));
    expect(page, contains('"hub":"ws://hub:8080/ws"'));
    expect(page, contains('const token = "secret";'));
    expect('secret'.allMatches(page), hasLength(1));
    expect(page, contains('id="module-output"'));
    expect(
      page.indexOf('getElementById("et-run").remove()'),
      lessThan(page.indexOf('await import(')),
    );
    expect(page, isNot(contains('JSON.stringify')));
    expect(page, contains('key === "$retainedAgentIdKey" ? own('));
    expect(
      page.indexOf(retainedAgentIdKey),
      lessThan(page.indexOf('await import(')),
    );
  });

  test("a module name cannot end the web page's script", () {
    final page = webRunnerPage('ws://hub:8080/ws', '</script><b>', 'secret');

    expect('</script>'.allMatches(page), hasLength(1));
    expect(page, contains(r'"module":"\u003c/script>\u003cb>"'));
  });

  test('a run keeps its lines, and its stop is asked for once', () async {
    final run = ModuleRun(
      kind: RunnerKind.wasi,
      module: 'm',
      hubUrl: 'ws://hub/ws',
    )..add(RunStream.stdout, 'one');
    final lines = run.lines;
    run.add(RunStream.stderr, 'two');
    expect(lines, hasLength(2));
    expect(run.lineCount, 2);
    expect(run.lineAt(1).text, 'two');

    var heard = 0;
    unawaited(run.stopAsked.then((_) => heard += 1));
    run
      ..stop()
      ..dispose();
    await Future<void>.delayed(Duration.zero);
    expect(heard, 1);
    run
      ..add(RunStream.log, 'after')
      ..end('stopped');
    expect(run.state, RunState.failed);
  });

  test('the bridge builds for release unless the pubspec asks for dev', () {
    expect(cargoProfile(null), (profile: 'release', directory: 'release'));
    expect(cargoProfile('release'), (profile: 'release', directory: 'release'));
    expect(cargoProfile('dev'), (profile: 'dev', directory: 'debug'));
    expect(() => cargoProfile('fast'), throwsFormatException);
  });

  test('the bridge is built for each platform it runs on', () {
    expect(rustTarget(OS.macOS, Architecture.arm64), 'aarch64-apple-darwin');
    expect(rustTarget(OS.macOS, Architecture.x64), 'x86_64-apple-darwin');
    expect(
      rustTarget(OS.iOS, Architecture.arm64, iosSdk: IOSSdk.iPhoneOS),
      'aarch64-apple-ios',
    );
    expect(
      rustTarget(OS.iOS, Architecture.arm64, iosSdk: IOSSdk.iPhoneSimulator),
      'aarch64-apple-ios-sim',
    );
    expect(
      rustTarget(OS.iOS, Architecture.x64, iosSdk: IOSSdk.iPhoneSimulator),
      'x86_64-apple-ios',
    );
    expect(rustTarget(OS.android, Architecture.arm64), 'aarch64-linux-android');
    expect(rustTarget(OS.android, Architecture.arm), 'armv7-linux-androideabi');
    expect(rustTarget(OS.android, Architecture.x64), 'x86_64-linux-android');
    expect(rustTarget(OS.android, Architecture.ia32), isNull);
    expect(
      rustTarget(OS.windows, Architecture.x64),
      'x86_64-pc-windows-gnullvm',
    );
    expect(rustTarget(OS.windows, Architecture.arm64), isNull);
    expect(rustTarget(OS.linux, Architecture.x64), 'x86_64-unknown-linux-gnu');
    expect(
      rustTarget(OS.linux, Architecture.arm64),
      'aarch64-unknown-linux-gnu',
    );
    expect(rustTarget(OS.linux, Architecture.riscv64), isNull);
  });

  test("cargo's dep-info sits beside the bridge, named after it", () {
    expect(
      depInfoFileName(Uri.file('/t/libet_int_app_native.dylib')),
      'libet_int_app_native.d',
    );
    expect(
      depInfoFileName(Uri.file('/t/libet_int_app_native.so')),
      'libet_int_app_native.d',
    );
    expect(
      depInfoFileName(Uri.file('/t/et_int_app_native.dll')),
      'et_int_app_native.d',
    );
  });

  test("an Android build links with the NDK's clang for its API level", () {
    final clang = Uri.file('/ndk/bin/clang');
    // As the host writes the path, so with backslashes on Windows.
    String bin(String name) => Uri.file('/ndk/bin/$name').toFilePath();
    expect(androidEnvironment(clang, 'aarch64-linux-android', 24), {
      'CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER': bin(
        'aarch64-linux-android24-clang',
      ),
      'CC_aarch64_linux_android': bin('aarch64-linux-android24-clang'),
      'AR_aarch64_linux_android': bin('llvm-ar'),
    });
    expect(
      androidEnvironment(clang, 'armv7-linux-androideabi', 21),
      containsPair(
        'CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER',
        bin('armv7a-linux-androideabi21-clang'),
      ),
    );
  });

  test("on Windows an Android build links with the NDK's clang script", () {
    final clang = Uri.file('/ndk/bin/clang.exe');
    final environment = androidEnvironment(clang, 'x86_64-linux-android', 24);
    expect(
      environment['CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER'],
      endsWith('x86_64-linux-android24-clang.cmd'),
    );
    expect(
      environment['CC_x86_64_linux_android'],
      endsWith('x86_64-linux-android24-clang.cmd'),
    );
    expect(environment['AR_x86_64_linux_android'], endsWith('llvm-ar.exe'));
  });

  test("cargo's dep-info gives every input of the bridge", () {
    const depInfo =
        '/t/lib.dylib /t/lib.rlib: /r/app/native/src/lib.rs '
        r'/r/libs/edge-toolkit/src/a\ b.rs /reg/tokio/src/lib.rs'
        '\n\n/r/app/native/src/lib.rs:\n';
    expect(depInfoInputs(depInfo), [
      Uri.file('/r/app/native/src/lib.rs'),
      Uri.file('/r/libs/edge-toolkit/src/a b.rs'),
      Uri.file('/reg/tokio/src/lib.rs'),
    ]);
  });

  test('a hub websocket URL gives its HTTP base', () {
    expect(httpBase('ws://hub:8080/ws').toString(), 'http://hub:8080/');
    expect(httpBase('wss://hub/ws').toString(), 'https://hub/');
    expect(() => httpBase('http://hub/ws'), throwsFormatException);
  });

  test('settings pages exist only where a page can help', () {
    expect(
      settingsPage(HostPlatform.macos, SourceAccess.denied).toString(),
      contains('Privacy_Bluetooth'),
    );
    expect(
      settingsPage(HostPlatform.macos, SourceAccess.off).toString(),
      contains('BluetoothSettings'),
    );
    expect(
      settingsPage(HostPlatform.ios, SourceAccess.denied),
      Uri.parse('app-settings:'),
    );
    expect(settingsPage(HostPlatform.ios, SourceAccess.off), isNull);
    expect(settingsPage(HostPlatform.android, SourceAccess.denied), isNull);
    expect(
      settingsPage(HostPlatform.windows, SourceAccess.denied),
      Uri.parse('ms-settings:privacy-radios'),
    );
    expect(
      settingsPage(HostPlatform.windows, SourceAccess.off),
      Uri.parse('ms-settings:bluetooth'),
    );
    expect(settingsPage(HostPlatform.windows, SourceAccess.unknown), isNull);
    for (final access in SourceAccess.values) {
      expect(settingsPage(HostPlatform.linux, access), isNull);
    }
    for (final access in [
      SourceAccess.unknown,
      SourceAccess.granted,
      SourceAccess.unsupported,
    ]) {
      expect(settingsPage(HostPlatform.macos, access), isNull);
    }
  });
}
