import 'package:et_app_host/et_app_host.dart';
import 'package:flutter_test/flutter_test.dart';

Observation _seen(String id, int second) => Observation(
  id: id,
  radio: RadioKind.ble,
  rssi: -50,
  seenAt: DateTime.utc(2026, 12, 18, 9, 0, second),
);

void main() {
  test('a replay source plays its recording each time it starts', () async {
    final source = ReplaySource([_seen('a', 0), _seen('b', 1)]);
    final heard = <String>[];
    final subscription = source.observations.listen((o) => heard.add(o.id));

    await source.start();
    await source.stop();
    await source.start();
    await pumpEventQueue();
    await subscription.cancel();

    expect(heard, ['a', 'b', 'a', 'b']);
  });

  test('an observation reads back from its recorded form', () {
    final heard = Observation(
      id: 'tag',
      radio: RadioKind.wifi,
      rssi: -61,
      seenAt: DateTime.utc(2026, 12, 18, 9, 0, 7),
      companyIds: const [0x004c],
      name: 'Tag',
      services: const ['0000feaa-0000-1000-8000-00805f9b34fb'],
      manufacturerData: const {
        0x004c: [0x12, 0x19, 0xab],
      },
      serviceData: const {
        '0000fffa-0000-1000-8000-00805f9b34fb': [0x0d, 0x00],
      },
    );

    final read = Observation.fromJson(heard.toJson());

    expect(read.toJson(), heard.toJson());
    expect(read.seenAt, heard.seenAt);
    expect(read.toJson()['manufacturerData'], {'76': '1219ab'});
    expect(read.serviceData, heard.serviceData);
  });

  test('a recording that is not an observation is refused', () {
    final good = _seen('a', 0).toJson();

    for (final bad in <Object?>[
      null,
      {...good, 'radio': 'infrared'},
      {
        ...good,
        'companyIds': ['apple'],
      },
      {
        ...good,
        'services': [1],
      },
      {...good, 'manufacturerData': <Object>[]},
      {
        ...good,
        'manufacturerData': {'apple': '12'},
      },
      {
        ...good,
        'serviceData': {'fffa': '0'},
      },
      {
        ...good,
        'serviceData': {'fffa': 13},
      },
      {
        ...good,
        'serviceData': {'fffa': 'zz'},
      },
    ]) {
      expect(() => Observation.fromJson(bad), throwsFormatException);
    }
  });

  test('only bytes are written as hex', () {
    expect(hexOfBytes([0, 15, 255]), '000fff');
    expect(() => hexOfBytes([256]), throwsRangeError);
    expect(() => hexOfBytes([-1]), throwsRangeError);
  });

  test('a replay source always has access', () async {
    final source = ReplaySource(const []);

    expect(await source.checkAccess(), SourceAccess.granted);
    expect(await source.requestAccess(), SourceAccess.granted);
    expect(await source.accessChanges.isEmpty, isTrue);
  });
}
