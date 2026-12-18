/// CloudEvents envelopes for the `et-client-event` message.
library;

import 'dart:math';

final Random _random = Random.secure();

/// A random version 4 UUID, in its canonical lowercase hyphenated form.
String uuid4() {
  final bytes = List<int>.generate(16, (_) => _random.nextInt(256));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  final hex = bytes.map((b) => b.toRadixString(16).padLeft(2, '0')).join();
  return '${hex.substring(0, 8)}-${hex.substring(8, 12)}-${hex.substring(12, 16)}-'
      '${hex.substring(16, 20)}-${hex.substring(20)}';
}

/// Wrap [data] as a CloudEvents 1.0 event of type `et.<capability>.<action>` from the module served at [source].
///
/// Each call gets a fresh UUID `id` and the current UTC `time`.
Map<String, Object?> cloudEvent(
  String source,
  String capability,
  String action,
  Map<String, Object?> data,
) => {
  'data': data,
  'id': uuid4(),
  'source': source,
  'specversion': '1.0',
  'time': DateTime.now().toUtc().toIso8601String(),
  'type': 'et.$capability.$action',
};

/// The `et-client-event` message the hub expects, carrying [cloudEvent] of the same arguments.
Map<String, Object?> clientEvent(
  String source,
  String capability,
  String action,
  Map<String, Object?> data,
) => {
  'event': cloudEvent(source, capability, action, data),
  'type': 'et-client-event',
};
