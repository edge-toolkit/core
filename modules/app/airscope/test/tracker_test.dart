import 'package:airscope/src/tracker.dart';
import 'package:airscope/src/vendors.dart';
import 'package:et_app_host/et_app_host.dart';
import 'package:flutter_test/flutter_test.dart';

final DateTime _t0 = DateTime.utc(2026, 12, 18, 9);

Observation _seen(
  String id,
  int rssi,
  int second, {
  RadioKind radio = RadioKind.ble,
  String name = '',
  List<int> ids = const [],
}) => Observation(
  id: id,
  radio: radio,
  rssi: rssi,
  seenAt: _t0.add(Duration(seconds: second)),
  name: name,
  companyIds: ids,
);

void main() {
  late DeviceTracker tracker;

  setUp(() => tracker = DeviceTracker());

  test('repeated observations of one device fold into one entry', () {
    tracker
      ..observe(_seen('a', -70, 0, name: 'Watch', ids: [0x004C]))
      ..observe(_seen('a', -60, 5, ids: [0x0006]));

    final [device] = tracker.devices;
    expect(device.sightings, 2);
    expect(device.rssi, -60);
    expect(device.firstSeen, _t0);
    expect(device.lastSeen, _t0.add(const Duration(seconds: 5)));
    expect(device.name, 'Watch');
    expect(device.companyIds, {0x004C, 0x0006});
  });

  test('a late, out-of-order observation widens the span but keeps the latest reading', () {
    tracker
      ..observe(_seen('a', -70, 10, name: 'Now'))
      ..observe(_seen('a', -65, 3, name: 'Before'));

    final device = tracker.devices.single;
    expect(device.lastSeen, _t0.add(const Duration(seconds: 10)));
    expect(device.firstSeen, _t0.add(const Duration(seconds: 3)));
    expect(device.rssi, -70);
    expect(device.name, 'Now');
    expect(device.sightings, 2);
  });

  test('the same identity on another radio is another device', () {
    tracker
      ..observe(_seen('a', -70, 0))
      ..observe(_seen('a', -70, 0, radio: RadioKind.wifi));

    expect(
      tracker.devices.map((d) => d.radio),
      unorderedEquals([RadioKind.ble, RadioKind.wifi]),
    );
  });

  test('devices list strongest first, then by identity', () {
    tracker
      ..observe(_seen('c', -80, 0))
      ..observe(_seen('b', -50, 0))
      ..observe(_seen('a', -80, 0));

    expect(tracker.devices.map((d) => d.id), ['b', 'a', 'c']);
  });

  test('forgetting drops only devices not heard since the cutoff', () {
    tracker
      ..observe(_seen('old', -50, 0))
      ..observe(_seen('new', -50, 30))
      ..forgetBefore(_t0.add(const Duration(seconds: 10)));

    expect(tracker.devices.map((d) => d.id), ['new']);

    tracker.clear();
    expect(tracker.devices, isEmpty);
  });

  test('a known company is named and an unknown one shown in hex', () {
    expect(bluetoothCompanyName(0x004C), 'Apple, Inc.');
    expect(bluetoothCompanyName(0x0225), 'Nestl\u{E9} Nespresso S.A.');
    expect(bluetoothCompanyName(0xFFFF), '0xFFFF');
  });
}
