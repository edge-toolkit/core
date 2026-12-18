import 'dart:io';

import 'package:airscope/src/signatures.dart';
import 'package:airscope/src/tracker.dart';
import 'package:et_app_host/et_app_host.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

/// The full form of the 16-bit SIG UUID [short].
String _uuid(String short) => '0000$short-0000-1000-8000-00805f9b34fb';

Observation _heard({
  List<String> services = const [],
  Map<int, List<int>> manufacturerData = const {},
  Map<String, List<int>> serviceData = const {},
}) => Observation(
  id: 'device',
  radio: RadioKind.ble,
  rssi: -60,
  seenAt: DateTime.utc(2026, 12, 20, 9),
  services: services,
  manufacturerData: manufacturerData,
  serviceData: serviceData,
);

/// The ids of the signatures in [set] that [observation] matches.
List<String> _ids(SignatureSet set, Observation observation) => [
  for (final signature in set.matching(observation)) signature.id,
];

void main() {
  final shipped = SignatureSet.parse(
    File('assets/signatures.yaml').readAsStringSync(),
  );

  test('the shipped signatures recognise each kind of device they name', () {
    final heard = {
      'remote-id-ble': _heard(
        serviceData: {
          _uuid('fffa'): [0x0d, 0x01, 0x02],
        },
      ),
      'apple-find-my': _heard(
        manufacturerData: {
          0x004c: [0x12, 0x19, 0x10],
        },
      ),
      'google-find-my-device': _heard(
        serviceData: {
          _uuid('feaa'): [0x41, 0x00],
        },
      ),
      'samsung-smarttag': _heard(
        serviceData: {
          _uuid('fd5a'): [0x01],
        },
      ),
      'tile': _heard(services: [_uuid('feec')]),
    };

    expect(heard.keys, [for (final s in shipped.signatures) s.id]);
    for (final MapEntry(key: id, value: observation) in heard.entries) {
      expect(_ids(shipped, observation), [id]);
    }
  });

  test('advertisements that only resemble a signature match none', () {
    for (final observation in [
      _heard(),
      _heard(
        manufacturerData: {
          0x004c: [0x10, 0x05],
        },
      ),
      _heard(
        manufacturerData: {
          0x0006: [0x12],
        },
      ),
      _heard(
        serviceData: {
          _uuid('fffa'): [0x0c],
        },
      ),
      _heard(serviceData: {_uuid('fffa'): []}),
      _heard(
        serviceData: {
          _uuid('feaa'): [0x10],
        },
      ),
      _heard(services: [_uuid('fffa')]),
    ]) {
      expect(_ids(shipped, observation), isEmpty);
    }
  });

  test('a clue reads a full UUID, and a payload with no data matches any', () {
    final set = SignatureSet.parse('''
signatures:
  - id: full
    label: Full
    kind: tracker
    anyOf:
      - service: 0000FEED-0000-1000-8000-00805F9B34FB
  - id: any
    label: Any
    kind: drone
    anyOf:
      - manufacturer: 004C
''');

    expect(_ids(set, _heard(services: [_uuid('feed')])), ['full']);
    expect(_ids(set, _heard(manufacturerData: {0x004c: []})), ['any']);
    expect(set.signatures.last.kind, SignatureKind.drone);
  });

  test('signatures that are not well formed are refused', () {
    const good = '{"id": "a", "label": "A", "kind": "tracker", ';
    for (final bad in [
      '[]',
      'signatures: [',
      '{"signatures": [$good "anyOf": [{"serviceData": "fffa", "data": 12}]}]}',
      '{"signatures": [{}]}',
      '{"signatures": [$good "anyOf": []}]}',
      '{"signatures": [{"id": "a", "label": "A", "kind": "car", "anyOf": [{"service": "feed"}]}]}',
      '{"signatures": [$good "anyOf": [{"service": "fee"}]}]}',
      '{"signatures": [$good "anyOf": [{"service": "feed", "data": "00"}]}]}',
      '{"signatures": [$good "anyOf": [{"manufacturer": "4c"}]}]}',
      '{"signatures": [$good "anyOf": [{"manufacturer": "004c", "extra": "00"}]}]}',
      '{"signatures": [$good "anyOf": [{"serviceData": "fffa", "data": "0d", "mask": "ffff"}]}]}',
      '{"signatures": [$good "anyOf": [{"serviceData": "fffa", "data": "0g"}]}]}',
      '{"signatures": [$good "anyOf": [{"colour": "red"}]}]}',
      '{"signatures": [$good "anyOf": [{"service": "feed"}]}, $good "anyOf": [{"service": "feec"}]}]}',
    ]) {
      expect(() => SignatureSet.parse(bad), throwsFormatException);
    }
  });

  test('a tracked device keeps every signature it has matched', () {
    final tracker = DeviceTracker()..signatures = shipped;
    tracker
      ..observe(_heard(services: [_uuid('feed')]))
      ..observe(_heard())
      ..observe(
        _heard(
          serviceData: {
            _uuid('fffa'): [0x0d],
          },
        ),
      );

    final [device] = tracker.devices;
    expect(
      [for (final s in device.signatures) s.id],
      ['tile', 'remote-id-ble'],
    );
  });

  testWidgets('the shipped signatures load from the bundle the app builds', (
    tester,
  ) async {
    final loaded = await SignatureSet.load(rootBundle);

    expect(
      [for (final s in loaded.signatures) s.id],
      [for (final s in shipped.signatures) s.id],
    );
  });
}
