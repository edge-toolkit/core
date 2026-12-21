import 'package:airscope/src/scan_controller.dart';
import 'package:airscope/src/session.dart';
import 'package:et_app_host/et_app_host.dart';
import 'package:flutter_test/flutter_test.dart';

final DateTime _t0 = DateTime.utc(2026, 12, 18, 9, 5, 7);

Observation _seen(String id, int second) => Observation(
  id: id,
  radio: RadioKind.ble,
  rssi: -50,
  seenAt: _t0.add(Duration(seconds: second)),
);

/// Runs one scan of [heard] to its stop, returning the sessions it finished.
Future<List<ScanSession>> _scan(
  List<Observation> heard, {
  int maxRecorded = 100000,
}) async {
  var now = _t0;
  final controller = ScanController(
    ReplaySource(heard),
    now: () => now,
    maxRecorded: maxRecorded,
    sessionId: () => '0123abcd',
  );
  final finished = <ScanSession>[];
  final listening = controller.finished.listen(finished.add);
  await controller.start();
  await pumpEventQueue();
  now = now.add(const Duration(minutes: 3));
  await controller.stop();
  await pumpEventQueue();
  await listening.cancel();
  controller.dispose();
  return finished;
}

void main() {
  test('a scan is recorded as a session from its start to its stop', () async {
    final finished = await _scan([_seen('a', 0), _seen('b', 1)]);

    final session = finished.single;
    expect(session.started, _t0);
    expect(session.ended, _t0.add(const Duration(minutes: 3)));
    expect(session.observations.map((heard) => heard.id), ['a', 'b']);
    expect(session.unrecorded, 0);
    expect(session.filename, 'airscope-session-20261218T090507Z-0123abcd.json');
  });

  test('two scans started in the same second are stored apart', () {
    ScanSession at(String id) =>
        ScanSession(id: id, started: _t0, ended: _t0, observations: const []);

    expect(at('00000001').filename, isNot(at('00000002').filename));
    expect(randomSessionId(), matches(RegExp(r'^[0-9a-f]{8}$')));
  });

  test('a session reads back from its stored form', () async {
    final session = (await _scan([_seen('a', 0)])).single;

    final read = ScanSession.fromJson(session.toJson());

    expect(read.toJson(), session.toJson());
    expect(() => ScanSession.fromJson({'started': 1}), throwsFormatException);
  });

  test('a session past its limit counts what it did not keep', () async {
    final finished = await _scan([
      _seen('a', 0),
      _seen('b', 1),
      _seen('c', 2),
    ], maxRecorded: 1);

    expect(finished.single.observations.map((heard) => heard.id), ['a']);
    expect(finished.single.unrecorded, 2);
  });

  test('a scan that heard nothing finishes no session', () async {
    expect(await _scan(const []), isEmpty);
  });

  test('each scan is a session of its own', () async {
    final controller = ScanController(ReplaySource([_seen('a', 0)]));
    final finished = <ScanSession>[];
    final listening = controller.finished.listen(finished.add);

    for (var scan = 0; scan < 2; scan += 1) {
      await controller.start();
      await pumpEventQueue();
      await controller.stop();
    }
    await pumpEventQueue();
    await listening.cancel();

    expect(finished.map((session) => session.observations.length), [1, 1]);
    expect(controller.lastSession, finished.last);
    controller.dispose();
  });
}
