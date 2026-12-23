// A fakeAsync body cannot await: each future it starts is run on by flushing the fake clock.
// ignore_for_file: discarded_futures

import 'dart:async';
import 'dart:convert';

import 'package:airscope/src/hub_link.dart';
import 'package:airscope/src/live_screen.dart';
import 'package:airscope/src/scan_controller.dart';
import 'package:airscope/src/session.dart';
import 'package:edge_toolkit/edge_toolkit.dart';
import 'package:et_app_host/et_app_host.dart';
import 'package:fake_async/fake_async.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fake_hub.dart';

final DateTime _t0 = DateTime.utc(2026, 12, 18, 9);

/// A scan of two devices, the stronger one named.
ReplaySource _nearby() => ReplaySource([
  Observation(
    id: 'weak',
    radio: RadioKind.ble,
    rssi: -90,
    seenAt: _t0,
    companyIds: const [0x004c, 0x0006],
  ),
  Observation(
    id: 'strong',
    radio: RadioKind.ble,
    rssi: -40,
    seenAt: _t0,
    name: 'Headphones',
  ),
]);

/// What another agent broadcasts when it hears [devices].
HubMessage _report(String from, List<Object?> devices) => HubMessage(
  id: 'report-$from',
  from: from,
  body: cloudEvent('airscope', 'airscope', 'devices', {'devices': devices}),
  broadcast: true,
);

const Map<String, Object?> _tag = {
  'companyIds': [0x004c],
  'id': 'tag',
  'name': '',
  'radio': 'ble',
  'rssi': -70,
};

const Map<String, Object?> _phone = {
  'companyIds': <int>[],
  'id': 'phone',
  'name': 'Phone',
  'radio': 'ble',
  'rssi': -50,
};

/// The device lists in each of [session]'s broadcasts, as ids.
List<List<Object?>> _shared(FakeSession session) => [
  for (final body in session.broadcasts)
    if (body case {
      'type': devicesEventType,
      'data': {'devices': final List<Object?> devices},
    })
      [
        for (final device in devices)
          if (device case {'id': final String id}) id,
      ],
];

/// A hub, and a link to it that has joined, sharing what [controller] hears, or else a scan of [_nearby].
({FakeHub hub, HubLink link}) _joined(
  FakeAsync async, [
  ScanController? controller,
]) {
  final hub = FakeHub();
  final link = HubLink(hub, controller ?? ScanController(_nearby()))..link();
  async.flushMicrotasks();
  return (hub: hub, link: link);
}

void main() {
  test('a link stays off until it is turned on', () {
    final hub = FakeHub();
    final link = HubLink(hub, ScanController(_nearby()));

    expect(link.linked, isFalse);
    expect(link.agentId, isEmpty);
    expect(hub.sessions, isEmpty);
    link.dispose();
  });

  test(
    'a link shares what the scan hears every interval, and only while it scans',
    () {
      fakeAsync((async) {
        final controller = ScanController(_nearby());
        controller.start();
        async.flushMicrotasks();
        final (:hub, :link) = _joined(async, controller);
        final session = hub.sessions.single;

        expect(link.agentId, 'agent-1');
        expect(_shared(session), [
          ['strong', 'weak'],
        ]);
        async.elapse(const Duration(seconds: 10));
        expect(_shared(session), hasLength(2));

        controller.stop();
        async.elapse(const Duration(seconds: 20));
        expect(_shared(session), hasLength(2));
        link.dispose();
        controller.dispose();
        async.flushMicrotasks();
      });
    },
  );

  test('a shared device carries what it was last heard as', () {
    final shared = SharedDevice.fromJson(
      const SharedDevice(
        id: 'tag',
        radio: RadioKind.ble,
        rssi: -70,
        name: 'Tag',
        companyIds: [0x004c],
      ).toJson(),
    );

    expect(
      [shared.id, shared.radio, shared.rssi, shared.name, shared.companyIds],
      [
        'tag',
        RadioKind.ble,
        -70,
        'Tag',
        [0x004c],
      ],
    );
    expect(
      () => SharedDevice.fromJson({..._tag, 'radio': 'infrared'}),
      throwsFormatException,
    );
    expect(
      () => SharedDevice.fromJson({
        ..._tag,
        'companyIds': ['apple'],
      }),
      throwsFormatException,
    );
  });

  test('a hub that cannot be joined says why and stays unlinked', () async {
    final link = HubLink(
      FakeHub(joinError: Exception('no hub there')),
      ScanController(_nearby()),
    );

    await link.link();

    expect(link.linked, isFalse);
    expect(link.linking, isFalse);
    expect(link.error, contains('no hub there'));
    link.dispose();
  });

  test('a join that fails with an error still ends, saying why', () async {
    final link = HubLink(
      FakeHub(joinError: ArgumentError('No host specified in URI ws:')),
      ScanController(_nearby()),
    );

    await link.link();

    expect(link.linking, isFalse);
    expect(link.error, contains('No host specified'));
    link.dispose();
  });

  test(
    "other agents' devices are kept, strongest first, until they go stale",
    () {
      fakeAsync((async) {
        final hub = FakeHub();
        var now = _t0;
        final link = HubLink(hub, ScanController(_nearby()), now: () => now);
        link.link();
        async.flushMicrotasks();
        final session = hub.sessions.single;

        session.incoming
          ..add(_report('agent-9', [_tag, _phone]))
          ..add(_report(session.agentId, [_tag]))
          ..add(
            const HubMessage(
              id: 'other',
              from: 'agent-8',
              body: {'type': 'et.other.thing'},
              broadcast: true,
            ),
          )
          ..add(
            const HubMessage(
              id: 'direct',
              from: 'agent-8',
              body: {'type': 'et.other.thing'},
              broadcast: false,
            ),
          );
        async.flushMicrotasks();

        expect(session.acknowledged, ['direct']);
        expect(link.peers.map((peer) => peer.agentId), ['agent-9']);
        expect(link.peers.single.devices.map((device) => device.id), [
          'phone',
          'tag',
        ]);

        now = now.add(const Duration(minutes: 2, seconds: 1));
        async.elapse(const Duration(seconds: 10));
        expect(link.peers, isEmpty);
        link.dispose();
        async.flushMicrotasks();
      });
    },
  );

  test('a report that is not a device list is ignored, and said to be', () {
    fakeAsync((async) {
      final (:hub, :link) = _joined(async);

      hub.sessions.single.incoming.add(
        _report('agent-9', [
          {'id': 1},
        ]),
      );
      async.flushMicrotasks();

      expect(link.peers, isEmpty);
      expect(link.error, startsWith('ignored a report from agent-9'));
      link.dispose();
      async.flushMicrotasks();
    });
  });

  test('a failure the hub reports is shown', () {
    fakeAsync((async) {
      final (:hub, :link) = _joined(async);

      hub.sessions.single.incoming.addError(StateError('refused'));
      async.flushMicrotasks();

      expect(link.error, contains('refused'));
      expect(link.linked, isTrue);
      link.dispose();
      async.flushMicrotasks();
    });
  });

  test('a share the session refuses is shown', () {
    fakeAsync((async) {
      final controller = ScanController(_nearby());
      controller.start();
      final (:hub, :link) = _joined(async, controller);

      hub.sessions.single.closed = true;
      async.elapse(const Duration(seconds: 10));

      expect(link.error, contains('closed'));
      link.dispose();
      controller.dispose();
      async.flushMicrotasks();
    });
  });

  test('a linked scan stores each session it finishes in its bucket', () {
    fakeAsync((async) {
      final controller = ScanController(
        _nearby(),
        now: () => _t0,
        sessionId: () => '0123abcd',
      );
      final (:hub, :link) = _joined(async, controller);
      controller.start();
      async.flushMicrotasks();

      controller.stop();
      async.flushMicrotasks();

      const name = 'airscope-session-20261218T090000Z-0123abcd.json';
      final stored = hub.sessions.single.files[name]!;
      final session = ScanSession.fromJson(jsonDecode(utf8.decode(stored)));
      expect(session.observations.map((heard) => heard.id), ['weak', 'strong']);
      expect(link.stored, name);
      link.dispose();
      controller.dispose();
      async.flushMicrotasks();
    });
  });

  test('a scan running as the module closes is stored before it leaves', () {
    fakeAsync((async) {
      final controller = ScanController(_nearby());
      final (:hub, :link) = _joined(async, controller);
      controller.start();
      async.flushMicrotasks();

      controller.dispose();
      link.dispose();
      async.flushMicrotasks();

      final session = hub.sessions.single;
      expect(session.files, hasLength(1));
      expect(session.closed, isTrue);
    });
  });

  test('a session ending late does not end the one after it', () {
    fakeAsync((async) {
      final (:hub, :link) = _joined(async);
      final released = Completer<void>();
      final first = hub.sessions.single..closing = released.future;
      link.unlink();
      link.link();
      async.flushMicrotasks();
      released.complete();
      async.flushMicrotasks();

      expect(first.closed, isTrue);
      expect(hub.sessions, hasLength(2));
      expect(link.linked, isTrue);
      link.dispose();
      async.flushMicrotasks();
    });
  });

  test('a session the hub will not store is said, and no other is', () {
    fakeAsync((async) {
      final controller = ScanController(_nearby());
      final (:hub, :link) = _joined(async, controller);
      hub.sessions.single.storeError = Exception('bucket full');
      controller.start();
      async.flushMicrotasks();

      controller.stop();
      async.flushMicrotasks();

      expect(link.error, startsWith('could not store airscope-session-'));
      expect(link.error, contains('bucket full'));
      expect(link.stored, isEmpty);
      link.dispose();
      controller.dispose();
      async.flushMicrotasks();
    });
  });

  test('a store failing with an error still lets the link leave', () {
    fakeAsync((async) {
      final controller = ScanController(_nearby());
      final (:hub, :link) = _joined(async, controller);
      final session = hub.sessions.single
        ..storeError = StateError('Client is closed');
      controller.start();
      async.flushMicrotasks();

      controller.stop();
      link.unlink();
      async.flushMicrotasks();

      expect(link.error, contains('Client is closed'));
      expect(session.closed, isTrue);
      link.dispose();
      controller.dispose();
      async.flushMicrotasks();
    });
  });

  test('a message still queued as the link leaves is ignored', () {
    fakeAsync((async) {
      final (:hub, :link) = _joined(async);
      final released = Completer<void>();
      final session = hub.sessions.single..closing = released.future;

      link.unlink();
      session.incoming
        ..add(_report('agent-9', [_tag]))
        ..add(_report(session.agentId, [_tag]))
        ..add(
          const HubMessage(
            id: 'direct',
            from: 'agent-8',
            body: {'type': 'et.other.thing'},
            broadcast: false,
          ),
        );
      async.flushMicrotasks();
      released.complete();
      async.flushMicrotasks();

      expect(link.peers, isEmpty);
      expect(session.acknowledged, isEmpty);
      link.dispose();
    });
  });

  test(
    'a session left behind failing as it closes does not touch the next',
    () {
      fakeAsync((async) {
        final (:hub, :link) = _joined(async);
        final released = Completer<void>();
        final left = hub.sessions.single..closing = released.future;
        link.unlink();
        async.flushMicrotasks();
        link.link();
        async.flushMicrotasks();

        left.incoming.addError(StateError('connection reset'));
        async.flushMicrotasks();
        released.complete();
        async.flushMicrotasks();

        expect(hub.sessions, hasLength(2));
        expect(link.linked, isTrue);
        expect(link.error, '');
        link.dispose();
      });
    },
  );

  test('a scan finished while unlinked is not stored', () {
    fakeAsync((async) {
      final controller = ScanController(_nearby());
      final (:hub, :link) = _joined(async, controller);
      link.unlink();
      async.flushMicrotasks();
      controller.start();
      async.flushMicrotasks();

      controller.stop();
      async.flushMicrotasks();

      expect(hub.sessions.single.files, isEmpty);
      expect(controller.lastSession, isNotNull);
      link.dispose();
      controller.dispose();
      async.flushMicrotasks();
    });
  });

  test('unlinking leaves the hub and forgets the other agents', () {
    fakeAsync((async) {
      final (:hub, :link) = _joined(async);
      final session = hub.sessions.single..incoming.add(_report('b', [_tag]));
      async.flushMicrotasks();
      expect(link.peers, hasLength(1));

      link.unlink();
      async.flushMicrotasks();

      expect(session.closed, isTrue);
      expect(link.linked, isFalse);
      expect(link.peers, isEmpty);
      link.dispose();
    });
  });

  test('the hub ending the session unlinks', () {
    fakeAsync((async) {
      final (:hub, :link) = _joined(async);

      hub.sessions.single.incoming.close();
      async.flushMicrotasks();

      expect(link.linked, isFalse);
      link.dispose();
    });
  });

  test('a link disposed while it joins leaves the hub once joined', () {
    fakeAsync((async) {
      final hub = FakeHub();
      final link = HubLink(hub, ScanController(_nearby()));

      link.link();
      link.link();
      link.dispose();
      async.flushMicrotasks();

      expect(hub.sessions.single.closed, isTrue);
    });
  });

  testWidgets('the screen turns the link on, shows other agents, and off', (
    tester,
  ) async {
    final hub = FakeHub();
    final controller = ScanController(_nearby());
    final link = HubLink(hub, controller);
    addTearDown(controller.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: LiveScreen(
          controller: controller,
          platform: HostPlatform.macos,
          appName: 'Edge Toolkit',
          fixAccess: (_) async {},
          link: link,
        ),
      ),
    );
    expect(find.text('Off: nothing heard leaves this device.'), findsOneWidget);

    await tester.tap(find.byType(Switch));
    await tester.pumpAndSettle();
    expect(
      find.text('Shared as agent-1 through ws://hub.test/ws'),
      findsOneWidget,
    );

    hub.sessions.single.incoming
      ..add(_report('agent-9', [_tag]))
      ..add(_report('agent-7', [_phone, _tag]));
    await tester.pumpAndSettle();
    expect(find.text('Heard by other agents'), findsOneWidget);
    expect(
      find.text('1 device, strongest Apple, Inc. at -70 dBm'),
      findsOneWidget,
    );
    expect(find.text('2 devices, strongest Phone at -50 dBm'), findsOneWidget);

    await tester.runAsync(() async {
      await controller.start();
      await pumpEventQueue();
      await controller.stop();
      await pumpEventQueue();
    });
    await tester.pumpAndSettle();
    expect(
      find.textContaining('; last scan stored as airscope-session-'),
      findsOneWidget,
    );

    await tester.tap(find.byType(Switch));
    await tester.pumpAndSettle();
    expect(find.text('Off: nothing heard leaves this device.'), findsOneWidget);
    expect(find.text('Heard by other agents'), findsNothing);
    link.dispose();
  });
}
