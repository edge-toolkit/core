/// Bluetooth LE observations from the platform's radio, through universal_ble.
library;

import 'dart:async';

import 'package:et_app_host/et_app_host.dart';
import 'package:universal_ble/universal_ble.dart';

/// Scans for BLE advertisements and reports each one as an [Observation].
///
/// On Apple platforms the permission prompt appears the first time CoreBluetooth's manager is created, and every
/// universal_ble call but `hasPermissions` creates it, the availability stream included. So [checkAccess] reads only
/// `hasPermissions` until access is granted, [accessChanges] starts watching only once access is granted or asked
/// for, and only [requestAccess] or [start] can show the prompt.
final class BleSource implements ObservationSource {
  /// The platform's radio, whose state a read waits up to [settleWithin] for.
  BleSource({this.settleWithin = const Duration(seconds: 5)});

  /// How long a read of the access waits for a radio the platform has not found yet.
  final Duration settleWithin;

  final StreamController<Observation> _controller =
      StreamController.broadcast();
  final StreamController<SourceAccess> _access = StreamController.broadcast();
  StreamSubscription<BleDevice>? _scan;
  // The app has one of these sources, which follows the radio for as long as the app runs.
  // ignore: cancel_subscriptions
  StreamSubscription<AvailabilityState>? _availability;

  @override
  Stream<Observation> get observations => _controller.stream;

  @override
  Stream<SourceAccess> get accessChanges => _access.stream;

  /// Whether the person has answered the permission prompt in this run of the app.
  ///
  /// Once they have, a missing permission is a refusal rather than a question not yet asked.
  bool _answered = false;

  @override
  Future<SourceAccess> checkAccess() async {
    if (!_answered && !await UniversalBle.hasPermissions()) {
      return SourceAccess.unknown;
    }
    _watch();
    return _currentAccess();
  }

  @override
  Future<SourceAccess> requestAccess() async {
    try {
      await UniversalBle.requestPermissions();
    } on Exception {
      // A refusal or a missing radio surfaces as an exception; the reads below say which.
    }
    _answered = true;
    _watch();
    final access = await _currentAccess();
    // A permission answer leaves the radio's state as it was, so the availability stream says nothing of it: every tab
    // hears it here, including one whose host asked on its behalf.
    _access.add(access);
    return access;
  }

  /// The access the radio's [state] gives, once the permission is read on its own.
  ///
  /// On Android the state says only whether the radio is on, so a refused permission, such as Location on Android 11
  /// and earlier, would otherwise read as granted. A device with no radio is unsupported whatever the permission says.
  Future<SourceAccess> _accessWith(AvailabilityState state) async {
    if (state != AvailabilityState.unsupported &&
        !await UniversalBle.hasPermissions()) {
      return SourceAccess.denied;
    }
    return accessOf(state);
  }

  /// The access the radio gives once the platform knows its state, or unknown if it does not within [settleWithin].
  ///
  /// Apple platforms answer only once they know. Windows looks the radio up as the app starts and answers unknown until
  /// it has found it, which would turn a scan started early into one that silently never runs. A resetting radio is
  /// waited for in the same way.
  Future<SourceAccess> _currentAccess() async {
    var settled = Completer<void>();
    AvailabilityState? latest;
    final heard = UniversalBle.availabilityStream.listen((state) {
      latest = state;
      if (accessOf(state) != SourceAccess.unknown && !settled.isCompleted) {
        settled.complete();
      }
    });
    try {
      var state = await UniversalBle.getBluetoothAvailabilityState();
      // An event heard while the query ran cannot be ordered against its reply, so the query is asked again until none
      // is. Events heard after it are newer than its reply, and the reads below take them over it.
      while (latest != null) {
        latest = null;
        settled = Completer<void>();
        state = await UniversalBle.getBluetoothAvailabilityState();
      }
      if (accessOf(state) == SourceAccess.unknown) {
        await settled.future.timeout(settleWithin, onTimeout: () {});
      }
      // The radio can change again while the permission is read, which would leave the answer already out of date.
      while (true) {
        state = latest ?? state;
        final access = await _accessWith(state);
        if (latest == null || latest == state) {
          return access;
        }
      }
    } finally {
      await heard.cancel();
    }
  }

  /// Follow the radio's availability, from the first moment doing so can no longer prompt before the person asks.
  void _watch() {
    _availability ??= UniversalBle.availabilityStream.listen(
      (state) async => _access.add(await _accessWith(state)),
    );
  }

  @override
  Future<void> start() async {
    _watch();
    _scan ??= UniversalBle.scanStream.listen(
      (device) => _controller.add(observationOf(device, DateTime.now())),
    );
    try {
      await UniversalBle.startScan();
    } on Exception {
      // A start that failed leaves nothing to stop, so nothing else would cancel the listener it set up.
      await _scan?.cancel();
      _scan = null;
      rethrow;
    }
  }

  @override
  Future<void> stop() async {
    await UniversalBle.stopScan();
    await _scan?.cancel();
    _scan = null;
  }
}

/// The access a universal_ble availability [state] means.
SourceAccess accessOf(AvailabilityState state) => switch (state) {
  AvailabilityState.poweredOn => SourceAccess.granted,
  AvailabilityState.poweredOff => SourceAccess.off,
  AvailabilityState.unauthorized => SourceAccess.denied,
  AvailabilityState.unsupported => SourceAccess.unsupported,
  AvailabilityState.unknown ||
  AvailabilityState.resetting => SourceAccess.unknown,
};

/// The observation a scan result of [device] at [now] makes.
Observation observationOf(BleDevice device, DateTime now) => Observation(
  id: device.deviceId,
  radio: RadioKind.ble,
  rssi: device.rssi ?? -127,
  seenAt: now,
  companyIds: [for (final data in device.manufacturerDataList) data.companyId],
  name: device.name ?? '',
  services: device.services,
  manufacturerData: {
    for (final data in device.manufacturerDataList)
      data.companyId: data.payload,
  },
  serviceData: device.serviceData,
);
