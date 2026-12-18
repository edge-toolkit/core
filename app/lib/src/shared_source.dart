/// One radio lent to every tab at once.
library;

import 'package:et_app_host/et_app_host.dart';

/// A [source] every tab scans through, which keeps scanning while any tab's lease is started.
///
/// The device has one radio, so a tab stopping its scan must not stop the scan another tab still runs: the radio
/// starts with the first lease to start and stops with the last one to stop.
final class SharedSource {
  /// Share [source] between the tabs' leases.
  SharedSource(this.source);

  /// The radio itself.
  final ObservationSource source;

  int _scanners = 0;

  /// The radio's latest start, which every lease starting while it runs waits on, sharing its failure.
  Future<void> _started = Future.value();

  /// The radio's latest stop, which the next start waits out, so the stop cannot undo what that start sets up.
  Future<void> _stopped = Future.value();

  /// A tab's own view of the radio, whose start and stop count only for that tab.
  ObservationSource lease() => _Lease(this);

  Future<void> _acquire() async {
    _scanners += 1;
    if (_scanners == 1) {
      _started = _startAfter(_stopped);
    }
    try {
      await _started;
    } on Exception {
      _scanners -= 1;
      rethrow;
    }
  }

  /// Start the radio once [stopping] is over, whether or not it failed: its failure is the stopping lease's to hear.
  Future<void> _startAfter(Future<void> stopping) async {
    try {
      await stopping;
    } on Exception {
      // Reported to the lease that stopped.
    }
    await source.start();
  }

  Future<void> _release() async {
    _scanners -= 1;
    if (_scanners == 0) {
      _stopped = source.stop();
      await _stopped;
    }
  }
}

/// One tab's use of a [SharedSource].
final class _Lease implements ObservationSource {
  _Lease(this._shared);

  final SharedSource _shared;
  bool _started = false;

  @override
  Stream<Observation> get observations => _shared.source.observations;

  @override
  Stream<SourceAccess> get accessChanges => _shared.source.accessChanges;

  @override
  Future<SourceAccess> checkAccess() => _shared.source.checkAccess();

  @override
  Future<SourceAccess> requestAccess() => _shared.source.requestAccess();

  @override
  Future<void> start() async {
    if (_started) {
      return;
    }
    _started = true;
    try {
      await _shared._acquire();
    } on Exception {
      _started = false;
      rethrow;
    }
  }

  @override
  Future<void> stop() async {
    if (!_started) {
      return;
    }
    _started = false;
    await _shared._release();
  }
}
