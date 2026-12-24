/// Airscope's link to the hub: what this device hears, shared with every other agent, and what they share back.
library;

import 'dart:async';
import 'dart:convert';

import 'package:edge_toolkit/edge_toolkit.dart';
import 'package:et_app_host/et_app_host.dart';
import 'package:flutter/foundation.dart';

import 'scan_controller.dart';
import 'session.dart';
import 'tracker.dart';

/// The CloudEvents type of the device list an Airscope agent broadcasts.
const String devicesEventType = 'et.airscope.devices';

/// One device as an agent shares it: the latest of what it heard, without the history.
final class SharedDevice {
  /// A device [id] heard on [radio] at [rssi] dBm, advertising [name] and [companyIds].
  const SharedDevice({
    required this.id,
    required this.radio,
    required this.rssi,
    this.name = '',
    this.companyIds = const [],
  });

  /// The shared form of [device].
  SharedDevice.of(TrackedDevice device)
    : id = device.id,
      radio = device.radio,
      rssi = device.rssi,
      name = device.name,
      companyIds = device.companyIds.toList()..sort();

  /// Read a device another agent shared, throwing [FormatException] when it is not one.
  factory SharedDevice.fromJson(Object? json) {
    if (json
        case {
          'id': final String id,
          'radio': final String radio,
          'rssi': final int rssi,
          'name': final String name,
          'companyIds': final List<Object?> companyIds,
        }
        when companyIds.every((company) => company is int)) {
      return SharedDevice(
        id: id,
        radio: RadioKind.named(radio),
        rssi: rssi,
        name: name,
        companyIds: companyIds.cast<int>(),
      );
    }
    throw FormatException('not a shared device', json);
  }

  /// The device's identity as the agent's platform reports it.
  final String id;

  /// The radio it was heard on.
  final RadioKind radio;

  /// The signal strength the agent last heard it at, in dBm.
  final int rssi;

  /// Its advertised name, empty if it sent none.
  final String name;

  /// The Bluetooth SIG company identifiers it advertised, in order.
  final List<int> companyIds;

  /// The JSON form another agent reads back with [SharedDevice.fromJson].
  Map<String, Object?> toJson() => {
    'companyIds': companyIds,
    'id': id,
    'name': name,
    'radio': radio.name,
    'rssi': rssi,
  };
}

/// What one other agent last shared.
final class PeerReport {
  /// The [devices] the agent [agentId] shared, received at [receivedAt].
  const PeerReport({
    required this.agentId,
    required this.devices,
    required this.receivedAt,
  });

  /// The agent that shared it.
  final String agentId;

  /// The devices it hears, strongest first.
  final List<SharedDevice> devices;

  /// When this device received the report.
  final DateTime receivedAt;
}

/// Shares what [controller] hears through [hub], and keeps what other Airscope agents share.
///
/// It also stores each session [controller] finishes in this agent's bucket. It stays off until [link] is called, so
/// Airscope works with no hub at all.
final class HubLink extends ChangeNotifier {
  /// Share [controller]'s devices through [hub] every [shareEvery] while it scans.
  ///
  /// A report not renewed for [forgetAfter] by [now] is dropped.
  HubLink(
    this.hub,
    this.controller, {
    this.shareEvery = const Duration(seconds: 10),
    this.forgetAfter = const Duration(minutes: 2),
    this.now = DateTime.now,
  });

  /// The hub the app lends the module.
  final Hub hub;

  /// The scan whose devices are shared.
  final ScanController controller;

  /// How often the devices are shared.
  final Duration shareEvery;

  /// How long another agent's report is kept without a newer one.
  final Duration forgetAfter;

  /// The clock reports are timed by.
  final DateTime Function() now;

  final Map<String, PeerReport> _peers = {};
  HubSession? _session;
  // `_drop` cancels it through a local, once the session is closed.
  // ignore: cancel_subscriptions
  StreamSubscription<HubMessage>? _heard;
  StreamSubscription<ScanSession>? _sessions;
  Timer? _ticker;

  /// The stores still under way, which leaving the hub waits for.
  final Set<Future<void>> _storing = {};
  bool _disposed = false;

  /// Whether a join is under way.
  bool linking = false;

  /// The file the latest session was stored as in this agent's bucket, empty until one is.
  String stored = '';

  /// Why the link last failed, empty when it has not.
  String error = '';

  /// Whether this module is on the hub.
  bool get linked => _session != null;

  /// The agent the hub knows this module as, empty while it is not linked.
  String get agentId => _session?.agentId ?? '';

  /// Every other agent's latest report, by agent.
  List<PeerReport> get peers =>
      _peers.values.toList()..sort((a, b) => a.agentId.compareTo(b.agentId));

  /// Join the hub and start sharing, or record why it could not.
  Future<void> link() async {
    if (linked || linking) {
      return;
    }
    linking = true;
    error = '';
    _changed();
    final HubSession session;
    // Any failure ends the join, an Error such as a URL with no host included, or the switch stays on joining.
    try {
      session = await hub.join();
    } on Object catch (e) {
      linking = false;
      error = '$e';
      _changed();
      return;
    }
    linking = false;
    if (_disposed) {
      await session.close();
      return;
    }
    _session = session;
    stored = '';
    _heard = session.messages.listen(
      (message) => _receive(session, message),
      onError: (Object e) {
        // A session the link has left can still fail while it closes, after a new one may have joined.
        if (!identical(_session, session)) {
          return;
        }
        error = '$e';
        _changed();
      },
      // An earlier session may end only after a later one has started, and it must not take that one down with it.
      onDone: () {
        if (identical(_session, session)) {
          unawaited(_drop());
        }
      },
    );
    _sessions = controller.finished.listen((finished) {
      final storing = _store(session, finished);
      _storing.add(storing);
      unawaited(storing.whenComplete(() => _storing.remove(storing)));
    });
    _ticker = Timer.periodic(shareEvery, (_) => _tick());
    _share();
    _changed();
  }

  /// Leave the hub; what other agents shared is forgotten.
  Future<void> unlink() => _drop();

  void _tick() {
    _peers.removeWhere(
      (_, report) => report.receivedAt.isBefore(now().subtract(forgetAfter)),
    );
    _share();
    _changed();
  }

  void _share() {
    final session = _session;
    if (session == null || !controller.scanning) {
      return;
    }
    final devices = [
      for (final device in controller.devices) SharedDevice.of(device).toJson(),
    ];
    try {
      session.broadcast(
        cloudEvent('airscope', 'airscope', 'devices', {'devices': devices}),
      );
      // A session throws this once it is closed, which the hub can do at any moment.
      // ignore: avoid_catching_errors
    } on StateError catch (e) {
      error = '$e';
    }
  }

  void _receive(HubSession session, HubMessage message) {
    // A message still queued as the link leaves is from a session it has dropped, and the peers it would add are gone.
    if (!identical(_session, session)) {
      return;
    }
    if (!message.broadcast) {
      session.acknowledge(message);
    }
    if (message.from == session.agentId) {
      return;
    }
    if (message.body case {
      'type': devicesEventType,
      'data': {'devices': final List<Object?> shared},
    }) {
      try {
        final devices = shared.map(SharedDevice.fromJson).toList()
          ..sort((a, b) => b.rssi.compareTo(a.rssi));
        _peers[message.from] = PeerReport(
          agentId: message.from,
          devices: devices,
          receivedAt: now(),
        );
      } on FormatException catch (e) {
        error = 'ignored a report from ${message.from}: ${e.message}';
      }
      _changed();
    }
  }

  /// Store [finished] in this agent's bucket through [session], recording the file or why it could not be stored.
  Future<void> _store(HubSession session, ScanSession finished) async {
    final bytes = utf8.encode(jsonEncode(finished.toJson()));
    // Any failure is kept as the error, an Error from a closed session included, since leaving the hub waits on this.
    try {
      await session.store(finished.filename, bytes);
      stored = finished.filename;
    } on Object catch (e) {
      error = 'could not store ${finished.filename}: $e';
    }
    _changed();
  }

  Future<void> _drop() async {
    final session = _session;
    _session = null;
    _ticker?.cancel();
    _ticker = null;
    unawaited(_sessions?.cancel());
    _sessions = null;
    final heard = _heard;
    _heard = null;
    _peers.clear();
    _changed();
    // A scan that finished while linked is stored before the session that stores it closes.
    await Future.wait(List.of(_storing));
    // Leaving the hub comes next, since it is what matters to the other agents, and it ends the messages anyway.
    await session?.close();
    await heard?.cancel();
  }

  void _changed() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  /// Leaves the hub, since a disposed link can no longer be asked to.
  @override
  void dispose() {
    _disposed = true;
    unawaited(_drop());
    super.dispose();
  }
}
