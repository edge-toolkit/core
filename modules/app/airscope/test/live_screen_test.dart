import 'dart:async';
import 'dart:io';

import 'package:airscope/airscope.dart';
import 'package:airscope/src/access_help.dart';
import 'package:airscope/src/live_screen.dart';
import 'package:airscope/src/scan_controller.dart';
import 'package:et_app_host/et_app_host.dart';
import 'package:fake_async/fake_async.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_hub.dart';

/// A source whose access answers are set by the test, recording what was asked of it.
final class _FakeSource implements ObservationSource {
  _FakeSource({
    this.checked = SourceAccess.unknown,
    this.requested = SourceAccess.granted,
    this.startError,
    this.stopError,
    this.answer,
    this.starting,
  });

  SourceAccess checked;
  SourceAccess requested;
  final Exception? startError;
  final Exception? stopError;

  /// When set, a request for access waits for this answer instead of [requested].
  final Completer<SourceAccess>? answer;

  /// When set, a start waits for this before it finishes.
  final Completer<void>? starting;
  int requests = 0;
  int starts = 0;
  int stops = 0;
  final StreamController<SourceAccess> changes = StreamController.broadcast();
  final StreamController<Observation> heard = StreamController.broadcast();

  @override
  Stream<SourceAccess> get accessChanges => changes.stream;

  @override
  Stream<Observation> get observations => heard.stream;

  @override
  Future<SourceAccess> checkAccess() async => checked;

  @override
  Future<SourceAccess> requestAccess() async {
    requests += 1;
    return answer?.future ?? requested;
  }

  @override
  Future<void> start() async {
    starts += 1;
    await starting?.future;
    if (startError != null) {
      throw startError!;
    }
  }

  @override
  Future<void> stop() async {
    stops += 1;
    if (stopError != null) {
      throw stopError!;
    }
  }
}

/// A host lending [ble], recording every access it was asked to fix.
final class _FakeHost implements AppHost {
  _FakeHost(this.ble);

  @override
  final ObservationSource ble;

  final List<SourceAccess> fixed = [];

  @override
  String get appName => 'Edge Toolkit';

  @override
  String get agentId => 'airscope-test';

  @override
  HostPlatform get platform => HostPlatform.macos;

  @override
  final Hub hub = FakeHub();

  @override
  Future<void> fixAccess(RadioKind radio, SourceAccess access) async =>
      fixed.add(access);
}

/// Airscope's assets read from this package under the names the app bundles them by.
///
/// Each is answered at once, since a widget test's clock never lets a real read finish.
final class _FileBundle extends AssetBundle {
  @override
  Future<ByteData> load(String key) => SynchronousFuture(
    ByteData.sublistView(File(_path(key)).readAsBytesSync()),
  );

  @override
  Future<String> loadString(String key, {bool cache = true}) =>
      SynchronousFuture(File(_path(key)).readAsStringSync());

  static String _path(String key) => key.replaceFirst('packages/airscope/', '');
}

Future<List<SourceAccess>> _pump(
  WidgetTester tester,
  ObservationSource source, {
  HostPlatform platform = HostPlatform.macos,
}) async {
  final opened = <SourceAccess>[];
  final controller = ScanController(source);
  addTearDown(controller.dispose);
  await tester.pumpWidget(
    MaterialApp(
      home: LiveScreen(
        controller: controller,
        platform: platform,
        appName: 'Edge Toolkit',
        fixAccess: (access) async => opened.add(access),
      ),
    ),
  );
  await controller.checkAccess();
  await tester.pumpAndSettle();
  return opened;
}

void main() {
  final now = DateTime.utc(2026, 12, 18, 9);

  testWidgets(
    'a replayed scan lists its devices, strongest first, with their vendors',
    (tester) async {
      final source = ReplaySource([
        Observation(
          id: 'weak',
          radio: RadioKind.ble,
          rssi: -90,
          seenAt: now,
          companyIds: const [0x0006],
        ),
        Observation(
          id: 'strong',
          radio: RadioKind.ble,
          rssi: -40,
          seenAt: now,
          name: 'Headphones',
          companyIds: const [0x004C],
        ),
      ]);
      await _pump(tester, source);
      expect(
        find.text('Press Start scanning to listen for nearby devices.'),
        findsOneWidget,
      );
      expect(
        find.text('Bluetooth is on and Airscope may use it.'),
        findsOneWidget,
      );

      await tester.tap(find.text('Start scanning'));
      await tester.pumpAndSettle();

      expect(find.text('2 nearby'), findsOneWidget);
      expect(find.text('Headphones'), findsOneWidget);
      expect(find.text('Apple, Inc. -- strong'), findsOneWidget);
      expect(find.text('Microsoft'), findsOneWidget);
      final strong = tester.getTopLeft(find.text('Headphones'));
      final weak = tester.getTopLeft(find.text('Microsoft'));
      expect(strong.dy, lessThan(weak.dy));

      await tester.tap(find.text('Stop scanning'));
      await tester.pumpAndSettle();
      expect(find.text('Start scanning'), findsOneWidget);

      await tester.tap(find.text('Clear'));
      await tester.pumpAndSettle();
      expect(find.text('0 nearby'), findsOneWidget);
    },
  );

  testWidgets('access not yet asked for is requested by Allow Bluetooth', (
    tester,
  ) async {
    final source = _FakeSource();
    await _pump(tester, source);
    expect(find.text('Allow Bluetooth'), findsOneWidget);

    await tester.tap(find.text('Allow Bluetooth'));
    await tester.pumpAndSettle();

    expect(source.requests, 1);
    expect(
      find.text('Bluetooth is on and Airscope may use it.'),
      findsOneWidget,
    );
    expect(find.text('Allow Bluetooth'), findsNothing);
  });

  testWidgets('starting without access asks first, then scans', (tester) async {
    final source = _FakeSource();
    await _pump(tester, source);

    await tester.tap(find.text('Start scanning'));
    await tester.pumpAndSettle();

    expect(source.requests, 1);
    expect(source.starts, 1);
    expect(find.text('Stop scanning'), findsOneWidget);
  });

  testWidgets('a refusal offers the privacy settings and does not scan', (
    tester,
  ) async {
    final source = _FakeSource(requested: SourceAccess.denied);
    final opened = await _pump(tester, source);

    await tester.tap(find.text('Start scanning'));
    await tester.pumpAndSettle();
    expect(source.starts, 0);

    await tester.tap(find.text('Open Privacy settings'));
    await tester.pumpAndSettle();
    expect(opened, [SourceAccess.denied]);
    final start = tester.widget<FilledButton>(find.byType(FilledButton));
    expect(start.onPressed, isNull);
  });

  testWidgets(
    'switching the radio off stops the scan and offers its settings',
    (tester) async {
      final source = _FakeSource(checked: SourceAccess.granted);
      final opened = await _pump(tester, source);
      await tester.tap(find.text('Start scanning'));
      await tester.pumpAndSettle();

      source.changes.add(SourceAccess.off);
      await tester.pumpAndSettle();

      expect(find.text('Bluetooth is switched off.'), findsOneWidget);
      expect(find.text('Start scanning'), findsOneWidget);
      await tester.tap(find.text('Open Bluetooth settings'));
      await tester.pumpAndSettle();
      expect(opened, [SourceAccess.off]);
    },
  );

  testWidgets('a device with no radio says so and offers nothing to press', (
    tester,
  ) async {
    await _pump(tester, _FakeSource(checked: SourceAccess.unsupported));

    expect(
      find.text('This device has no Bluetooth LE radio Airscope can use.'),
      findsOneWidget,
    );
    expect(find.byType(OutlinedButton), findsNothing);
  });

  testWidgets('a source that cannot start shows why and stays stopped', (
    tester,
  ) async {
    await _pump(
      tester,
      _FakeSource(
        checked: SourceAccess.granted,
        startError: Exception('radio busy'),
      ),
    );

    await tester.tap(find.text('Start scanning'));
    await tester.pumpAndSettle();

    expect(find.text('Exception: radio busy'), findsOneWidget);
    expect(find.byType(MaterialBanner), findsOneWidget);
    expect(find.text('Start scanning'), findsOneWidget);
  });

  testWidgets('on Android a refusal offers to ask again', (tester) async {
    final source = _FakeSource(requested: SourceAccess.denied);
    final opened = await _pump(tester, source, platform: HostPlatform.android);
    expect(find.textContaining('Nearby devices, or Location'), findsOneWidget);

    await tester.tap(find.text('Allow Bluetooth'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Ask again'));
    await tester.pumpAndSettle();

    expect(opened, [SourceAccess.denied]);
  });

  testWidgets('on Android a switched-off radio offers to turn it on', (
    tester,
  ) async {
    final opened = await _pump(
      tester,
      _FakeSource(checked: SourceAccess.off),
      platform: HostPlatform.android,
    );

    await tester.tap(find.text('Turn on Bluetooth'));
    await tester.pumpAndSettle();

    expect(opened, [SourceAccess.off]);
  });

  testWidgets('on iOS a switched-off radio points to Control Centre only', (
    tester,
  ) async {
    await _pump(
      tester,
      _FakeSource(checked: SourceAccess.off),
      platform: HostPlatform.ios,
    );

    expect(find.textContaining('Control Centre'), findsOneWidget);
    expect(find.byType(OutlinedButton), findsNothing);
  });

  test('every platform says something about every access state', () {
    for (final platform in HostPlatform.values) {
      for (final access in SourceAccess.values) {
        expect(accessHelp(platform, access, app: 'X').message, isNotEmpty);
      }
    }
    expect(
      accessHelp(HostPlatform.ios, SourceAccess.unknown, app: 'X').message,
      contains('iOS asks once'),
    );
    expect(
      accessHelp(HostPlatform.macos, SourceAccess.unknown, app: 'X').message,
      contains('macOS asks once'),
    );
    expect(
      accessHelp(HostPlatform.other, SourceAccess.unknown, app: 'X').message,
      isNot(contains('asks once')),
    );
    expect(
      accessHelp(HostPlatform.macos, SourceAccess.denied, app: 'X').message,
      contains('Turn on X'),
    );
    expect(
      accessHelp(HostPlatform.other, SourceAccess.denied, app: 'X').action,
      isEmpty,
    );
    expect(
      accessHelp(HostPlatform.other, SourceAccess.off, app: 'X').action,
      isEmpty,
    );
    expect(
      accessHelp(HostPlatform.windows, SourceAccess.unknown, app: 'X').message,
      isNot(contains('asks once')),
    );
    expect(
      accessHelp(HostPlatform.windows, SourceAccess.denied, app: 'X').message,
      contains('Radios'),
    );
    expect(
      accessHelp(HostPlatform.windows, SourceAccess.off, app: 'X').action,
      'Open Bluetooth settings',
    );
    expect(
      accessHelp(HostPlatform.linux, SourceAccess.unknown, app: 'X').message,
      isNot(contains('asks once')),
    );
    expect(
      accessHelp(HostPlatform.linux, SourceAccess.denied, app: 'X').action,
      isEmpty,
    );
    final linuxOff = accessHelp(HostPlatform.linux, SourceAccess.off, app: 'X');
    expect(linuxOff.action, 'Turn on Bluetooth');
    expect(linuxOff.message, contains('Bluetooth settings'));
  });

  testWidgets('the module scans the host radio and stops it when left', (
    tester,
  ) async {
    final source = _FakeSource(checked: SourceAccess.granted);
    final host = _FakeHost(source);
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) => const AirscopeModule().build(context, host),
        ),
      ),
    );
    expect(const AirscopeModule().id, 'airscope');

    await tester.tap(find.text('Start scanning'));
    await tester.pumpAndSettle();
    expect(source.starts, 1);
    source.changes.add(SourceAccess.denied);
    await tester.pumpAndSettle();
    expect(source.stops, 1);
    await tester.tap(find.text('Open Privacy settings'));
    await tester.pumpAndSettle();
    expect(host.fixed, [SourceAccess.denied]);

    source.changes.add(SourceAccess.granted);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Start scanning'));
    await tester.pumpAndSettle();
    await tester.pumpWidget(const SizedBox());
    expect(source.stops, 2);
  });

  testWidgets('the module names a device its signatures recognise', (
    tester,
  ) async {
    final source = _FakeSource(checked: SourceAccess.granted);
    await tester.pumpWidget(
      MaterialApp(
        home: DefaultAssetBundle(
          bundle: _FileBundle(),
          child: Builder(
            builder: (context) =>
                const AirscopeModule().build(context, _FakeHost(source)),
          ),
        ),
      ),
    );
    await tester.tap(find.text('Start scanning'));
    await tester.pumpAndSettle();

    source.heard.add(
      Observation(
        id: 'keys',
        radio: RadioKind.ble,
        rssi: -55,
        seenAt: now,
        name: 'Keys',
        services: const ['0000feed-0000-1000-8000-00805f9b34fb'],
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text('Tile -- keys'), findsOneWidget);
    expect(find.byIcon(Icons.location_searching), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  test('a second start while the first waits on access starts once', () async {
    final asked = Completer<SourceAccess>();
    final source = _FakeSource(answer: asked);
    final controller = ScanController(source);
    addTearDown(controller.dispose);

    final first = controller.start();
    final second = controller.start();
    asked.complete(SourceAccess.granted);
    await Future.wait([first, second]);

    expect(source.requests, 1);
    expect(source.starts, 1);
    expect(controller.scanning, isTrue);
  });

  /// Start a scan, report [changed] while it waits on the access prompt, then grant access.
  Future<(_FakeSource, ScanController)> startThrough(
    SourceAccess changed,
  ) async {
    final asked = Completer<SourceAccess>();
    final source = _FakeSource(answer: asked);
    final controller = ScanController(source);
    addTearDown(controller.dispose);

    final start = controller.start();
    await Future<void>.delayed(Duration.zero);
    source.changes.add(changed);
    await Future<void>.delayed(Duration.zero);
    asked.complete(SourceAccess.granted);
    await start;
    return (source, controller);
  }

  test('the radio settling while access is asked keeps the start', () async {
    final (source, controller) = await startThrough(SourceAccess.unknown);

    expect(source.starts, 1);
    expect(controller.scanning, isTrue);
  });

  test('a refusal while access is asked ends the start', () async {
    final (source, controller) = await startThrough(SourceAccess.denied);

    expect(source.starts, 0);
    expect(controller.scanning, isFalse);
  });

  test('a stop while the source starts leaves it stopped', () async {
    final started = Completer<void>();
    final source = _FakeSource(
      checked: SourceAccess.granted,
      starting: started,
    );
    final controller = ScanController(source);
    addTearDown(controller.dispose);
    await controller.checkAccess();

    final start = controller.start();
    final stop = controller.stop();
    started.complete();
    await Future.wait([start, stop]);

    expect(source.starts, 1);
    expect(source.stops, 1);
    expect(controller.scanning, isFalse);
  });

  test(
    'a quiet device expires while scanning, without another observation',
    () {
      fakeAsync((async) {
        final clock = DateTime.utc(2026, 12, 18, 9);
        var elapsed = Duration.zero;
        final source = _FakeSource(checked: SourceAccess.granted);
        final controller = ScanController(
          source,
          forgetAfter: const Duration(seconds: 30),
          now: () => clock.add(elapsed),
        );
        unawaited(controller.checkAccess());
        unawaited(controller.start());
        async.flushMicrotasks();
        source.heard.add(
          Observation(
            id: 'quiet',
            radio: RadioKind.ble,
            rssi: -50,
            seenAt: clock,
          ),
        );
        async.flushMicrotasks();
        expect(controller.devices, hasLength(1));

        elapsed = const Duration(seconds: 40);
        async.elapse(const Duration(seconds: 5));
        expect(controller.devices, isEmpty);

        unawaited(controller.stop());
        async.flushMicrotasks();
        controller.dispose();
      });
    },
  );

  test('a failed stop as the controller is disposed is kept, not thrown', () {
    fakeAsync((async) {
      final source = _FakeSource(
        checked: SourceAccess.granted,
        stopError: Exception('radio gone'),
      );
      final controller = ScanController(source);
      unawaited(controller.checkAccess());
      unawaited(controller.start());
      async.flushMicrotasks();

      controller.dispose();
      async.flushMicrotasks();

      expect(source.stops, 1);
      expect(controller.error, 'Exception: radio gone');
    });
  });
}
