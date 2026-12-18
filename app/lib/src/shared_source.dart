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

  /// The leases started now, which is what the radio is brought in line with.
  int _scanners = 0;

  /// Whether the radio was last left scanning, or null once a stop of it has begun and not succeeded.
  ///
  /// A failed stop leaves the radio in no known state, and null matches no lease's wish, so the next start or stop
  /// tries the radio again. A failed start leaves it stopped, as a source's start must.
  bool? _scanning = false;

  /// The latest change to the radio, settled either way, which the next one waits out so that no two overlap.
  Future<void> _settled = Future.value();

  /// A tab's own view of the radio, whose start and stop count only for that tab.
  ObservationSource lease() => _Lease(this);

  /// Bring the radio in line with the leases started once every earlier change is over, failing as that change does.
  Future<void> _sync() {
    final change = _settled.then((_) => _apply());
    _settled = change.then((_) {}, onError: (Object _) {});
    return change;
  }

  Future<void> _apply() async {
    final wanted = _scanners > 0;
    if (wanted == _scanning) {
      return;
    }
    if (wanted) {
      await source.start();
    } else {
      _scanning = null;
      await source.stop();
    }
    _scanning = wanted;
  }
}

/// One tab's use of a [SharedSource].
final class _Lease implements ObservationSource {
  _Lease(this._shared);

  final SharedSource _shared;

  /// This lease's start while it holds the radio, which a second start shares, failure and all.
  Future<void>? _start;

  /// The radio change the latest start waits on, by which a failing start knows whether it still holds the radio.
  Future<void>? _change;

  @override
  Stream<Observation> get observations => _shared.source.observations;

  @override
  Stream<SourceAccess> get accessChanges => _shared.source.accessChanges;

  @override
  Future<SourceAccess> checkAccess() => _shared.source.checkAccess();

  @override
  Future<SourceAccess> requestAccess() => _shared.source.requestAccess();

  @override
  Future<void> start() => _start ??= _hold();

  Future<void> _hold() async {
    _shared._scanners += 1;
    final change = _shared._sync();
    _change = change;
    try {
      await change;
    } on Exception {
      // Unless a stop has already given the hold back, the failed start gives it back itself.
      if (identical(_change, change)) {
        _release();
      }
      rethrow;
    }
  }

  /// Give up this lease's hold on the radio, then stop the radio if no lease holds it.
  ///
  /// The hold goes even when the stop fails, so a closed tab never keeps the radio, and the radio is left in no known
  /// state, so this or any other lease stopping or starting again retries it.
  @override
  Future<void> stop() {
    if (_start != null) {
      _release();
    }
    return _shared._sync();
  }

  void _release() {
    _start = null;
    _change = null;
    _shared._scanners -= 1;
  }
}
