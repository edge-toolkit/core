/// One sighting of a broadcasting device.
library;

/// The radio a broadcast was heard on.
enum RadioKind {
  /// A Bluetooth Low Energy advertisement.
  ble,

  /// A Wi-Fi beacon or probe response.
  wifi,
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
  });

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
}
