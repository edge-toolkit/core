/// One sighting of a broadcasting device.
library;

/// Any number of bytes, each as two hex digits.
final RegExp _hexBytes = RegExp(r'^(?:[0-9a-fA-F]{2})*$');

/// The radio a broadcast was heard on.
enum RadioKind {
  /// A Bluetooth Low Energy advertisement.
  ble,

  /// A Wi-Fi beacon or probe response.
  wifi;

  /// The radio whose [name] is [name], throwing [FormatException] when there is none.
  static RadioKind named(String name) => values.firstWhere(
    (kind) => kind.name == name,
    orElse: () => throw FormatException('not a radio', name),
  );
}

/// One broadcast heard from one device, as a scanner reports it.
final class Observation {
  /// Record a broadcast from [id] heard on [radio] at [rssi] dBm at [seenAt].
  const Observation({
    required this.id,
    required this.radio,
    required this.rssi,
    required this.seenAt,
    this.companyIds = const [],
    this.name = '',
    this.services = const [],
    this.manufacturerData = const {},
    this.serviceData = const {},
  });

  /// Read an observation recorded with [toJson], throwing [FormatException] when [json] is not one.
  factory Observation.fromJson(Object? json) {
    if (json
        case {
          'id': final String id,
          'radio': final String radio,
          'rssi': final int rssi,
          'seenAt': final String seenAt,
          'companyIds': final List<Object?> companyIds,
          'name': final String name,
          'services': final List<Object?> services,
          'manufacturerData': final Map<String, Object?> manufacturerData,
          'serviceData': final Map<String, Object?> serviceData,
        }
        when companyIds.every((company) => company is int) &&
            services.every((service) => service is String)) {
      return Observation(
        id: id,
        radio: RadioKind.named(radio),
        rssi: rssi,
        seenAt: DateTime.parse(seenAt),
        companyIds: companyIds.cast<int>(),
        name: name,
        services: services.cast<String>(),
        manufacturerData: {
          for (final MapEntry(:key, :value) in manufacturerData.entries)
            int.parse(key): bytesOfHex(value),
        },
        serviceData: {
          for (final MapEntry(:key, :value) in serviceData.entries)
            key: bytesOfHex(value),
        },
      );
    }
    throw FormatException('not an observation', json);
  }

  /// The device's identity as the platform reports it: a MAC address, or on Apple platforms a per-app UUID.
  final String id;

  /// The radio the broadcast was heard on.
  final RadioKind radio;

  /// Received signal strength, in dBm.
  final int rssi;

  /// When the broadcast was heard.
  final DateTime seenAt;

  /// The Bluetooth SIG company identifiers of the advertisement's manufacturer data.
  final List<int> companyIds;

  /// The advertised name, empty when the device sent none.
  final String name;

  /// The advertised service UUIDs, as full 128-bit lowercase strings.
  final List<String> services;

  /// The payload of each manufacturer data entry, after its company identifier, by that identifier.
  final Map<int, List<int>> manufacturerData;

  /// The payload of each service data entry, by its service UUID as a full 128-bit lowercase string.
  final Map<String, List<int>> serviceData;

  /// The JSON form a recording keeps it in, with [seenAt] in UTC and each payload in lowercase hex.
  Map<String, Object?> toJson() => {
    'companyIds': companyIds,
    'id': id,
    'manufacturerData': {
      for (final MapEntry(:key, :value) in manufacturerData.entries)
        '$key': hexOfBytes(value),
    },
    'name': name,
    'radio': radio.name,
    'rssi': rssi,
    'seenAt': seenAt.toUtc().toIso8601String(),
    'serviceData': {
      for (final MapEntry(:key, :value) in serviceData.entries)
        key: hexOfBytes(value),
    },
    'services': services,
  };
}

/// [bytes] as lowercase hex, two digits a byte, throwing [RangeError] for a value that is not a byte.
String hexOfBytes(List<int> bytes) => bytes
    .map(
      (byte) => RangeError.checkValueInInterval(
        byte,
        0,
        255,
        'byte',
      ).toRadixString(16).padLeft(2, '0'),
    )
    .join();

/// The bytes [hex] spells two digits at a time, throwing [FormatException] when it is not a string of hex digit pairs.
List<int> bytesOfHex(Object? hex) {
  if (hex is! String || !_hexBytes.hasMatch(hex)) {
    throw FormatException('not hex bytes', hex);
  }
  return [
    for (var at = 0; at < hex.length; at += 2)
      int.parse(hex.substring(at, at + 2), radix: 16),
  ];
}
