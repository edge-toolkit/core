/// The devices heard so far, folded from their observations.
library;

import 'package:et_app_host/et_app_host.dart';

import 'signatures.dart';

/// What is known of one device from every observation of it.
final class TrackedDevice {
  TrackedDevice._(Observation first, Iterable<Signature> matches)
    : id = first.id,
      signatures = {...matches},
      radio = first.radio,
      firstSeen = first.seenAt,
      lastSeen = first.seenAt,
      rssi = first.rssi,
      name = first.name,
      companyIds = {...first.companyIds},
      services = {...first.services};

  /// The device's identity as the platform reports it.
  final String id;

  /// The radio it was heard on.
  final RadioKind radio;

  /// When it was first heard.
  DateTime firstSeen;

  /// When it was last heard.
  DateTime lastSeen;

  /// The signal strength of the latest observation, in dBm.
  int rssi;

  /// The latest non-empty advertised name, empty if it never sent one.
  String name;

  // Observations can arrive out of order, so an older one widens the span it was heard over but never replaces the
  // latest signal strength or name.

  /// How many observations it has had.
  int sightings = 1;

  /// Every company identifier it has advertised.
  final Set<int> companyIds;

  /// Every service UUID it has advertised.
  final Set<String> services;

  /// Every signature any of its observations has matched, in the order first matched.
  final Set<Signature> signatures;

  void _update(Observation observation, Iterable<Signature> matches) {
    signatures.addAll(matches);
    sightings += 1;
    if (observation.seenAt.isBefore(firstSeen)) {
      firstSeen = observation.seenAt;
    }
    if (!observation.seenAt.isBefore(lastSeen)) {
      lastSeen = observation.seenAt;
      rssi = observation.rssi;
      if (observation.name.isNotEmpty) {
        name = observation.name;
      }
    }
    companyIds.addAll(observation.companyIds);
    services.addAll(observation.services);
  }
}

/// Folds observations into one [TrackedDevice] per radio and identity.
final class DeviceTracker {
  final Map<(RadioKind, String), TrackedDevice> _devices = {};

  /// The signatures each observation is matched against.
  SignatureSet signatures = const SignatureSet([]);

  /// Fold [observation] into the device it came from.
  void observe(Observation observation) {
    final key = (observation.radio, observation.id);
    final matches = signatures.matching(observation);
    final known = _devices[key];
    if (known == null) {
      _devices[key] = TrackedDevice._(observation, matches);
    } else {
      known._update(observation, matches);
    }
  }

  /// Forget every device not heard since [cutoff].
  void forgetBefore(DateTime cutoff) {
    _devices.removeWhere((_, device) => device.lastSeen.isBefore(cutoff));
  }

  /// Forget every device.
  void clear() => _devices.clear();

  /// Every device, strongest signal first, then by identity so equal signals keep a stable order.
  List<TrackedDevice> get devices => _devices.values.toList()
    ..sort((a, b) {
      final byRssi = b.rssi.compareTo(a.rssi);
      return byRssi != 0 ? byRssi : a.id.compareTo(b.id);
    });
}
