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

  test('a replay source always has access', () async {
    final source = ReplaySource(const []);

    expect(await source.checkAccess(), SourceAccess.granted);
    expect(await source.requestAccess(), SourceAccess.granted);
    expect(await source.accessChanges.isEmpty, isTrue);
  });
}
