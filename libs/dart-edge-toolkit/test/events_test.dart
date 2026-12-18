import 'dart:convert';

import 'package:edge_toolkit/edge_toolkit.dart';
import 'package:et_ws/ws_messages.dart';
import 'package:test/test.dart';

/// Round-trip [message] through JSON text, as the hub receives it.
Map<String, dynamic> _wire(Map<String, Object?> message) =>
    jsonDecode(jsonEncode(message)) as Map<String, dynamic>;

void main() {
  test(
    'a client event wraps its data in a CloudEvent the wire models parse',
    () {
      final parsed = WsClientMessage.fromJson(
        _wire(clientEvent('/modules/test', 'app', 'loaded', {'build': 'test'})),
      );

      expect(parsed, isA<WsClientEvent>());
      final event = (parsed as WsClientEvent).event;
      expect(event.specversion.toJson(), '1.0');
      expect(event.type, 'et.app.loaded');
      expect(event.source, '/modules/test');
      expect(event.data, {'build': 'test'});
      expect(event.time, endsWith('Z'));
      expect(DateTime.parse(event.time).isUtc, isTrue);
    },
  );

  test('each client event gets its own id', () {
    final first = cloudEvent('/modules/test', 'app', 'loaded', {});
    final second = cloudEvent('/modules/test', 'app', 'loaded', {});

    expect(first['id'], isNot(second['id']));
  });

  test('an id is a version 4 UUID', () {
    final pattern = RegExp(
      r'^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$',
    );

    for (var i = 0; i < 64; i++) {
      expect(uuid4(), matches(pattern));
    }
  });
}
