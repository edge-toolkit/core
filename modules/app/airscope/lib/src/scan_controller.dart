/// The live scan's state, for the UI to listen to.
library;

import 'dart:async';

import 'package:et_app_host/et_app_host.dart';
import 'package:flutter/foundation.dart';

import 'session.dart';
import 'signatures.dart';
import 'tracker.dart';

/// Runs one [ObservationSource] and folds what it hears into a [DeviceTracker].
final class ScanController extends ChangeNotifier {
  /// Control [source]; devices not heard for [forgetAfter] drop off the list, checked every [expireEvery] by [now].
  ScanController(
    this.source, {
    this.forgetAfter = const Duration(minutes: 2),
    this.expireEvery = const Duration(seconds: 5),
    this.now = DateTime.now,
    this.maxRecorded = 100000,
    this.sessionId = randomSessionId,
  }) {
    _accessChanges = source.accessChanges.listen(_accessChanged);
  }

  /// Where observations come from.
  final ObservationSource source;

  /// How long a silent device stays listed.
  final Duration forgetAfter;

  /// How often a scan drops the devices it has stopped hearing, so a quiet one goes too.
  final Duration expireEvery;

  /// The clock the expiry and each session's start and end are measured by.
  final DateTime Function() now;

  /// The most observations a session keeps, so a scan left running cannot take memory without limit.
  final int maxRecorded;

  /// Gives each session its id.
  final String Function() sessionId;

  final DeviceTracker _tracker = DeviceTracker();

  /// When the session being recorded started; null while no scan is listening.
  DateTime? _recordingSince;
  final List<Observation> _recording = [];
  int _unrecorded = 0;
  // Synchronous, so the session a dispose finishes reaches each listener before the listener can be cancelled.
  final StreamController<ScanSession> _finished = StreamController.broadcast(
    sync: true,
  );

  /// Each session, as its scan stops having heard something.
  Stream<ScanSession> get finished => _finished.stream;

  /// The latest session finished, null until a scan has stopped having heard something.
  ScanSession? lastSession;
  StreamSubscription<Observation>? _subscription;
  late final StreamSubscription<SourceAccess> _accessChanges;
  Timer? _expiry;

  /// The start in flight, so a second tap waits for it rather than starting the source twice.
  Future<void>? _starting;

  /// Whether a scan is still wanted, which a stop during a start clears so the start undoes itself.
  bool _wanted = false;

  bool _disposed = false;

  /// Whether the source may scan, as last checked.
  SourceAccess access = SourceAccess.unknown;

  /// Whether the source is scanning.
  bool get scanning => _subscription != null;

  /// The most recent failure to start or stop, empty when the last attempt worked.
  String error = '';

  /// Every device still listed, strongest first.
  List<TrackedDevice> get devices => _tracker.devices;

  /// The signatures each observation from now on is matched against.
  // Nothing reads them back, so there is no getter to pair it with.
  // ignore: avoid_setters_without_getters
  set signatures(SignatureSet signatures) => _tracker.signatures = signatures;

  /// Read access without prompting, as the app opens or returns to the foreground.
  Future<void> checkAccess() async {
    access = await source.checkAccess();
    _changed();
  }

  /// Ask for access, showing the platform's prompt if it has not been answered.
  Future<void> requestAccess() async {
    access = await source.requestAccess();
    _changed();
  }

  /// Start scanning, asking for access first if need be, or report why it could not.
  Future<void> start() async {
    if (scanning || _starting != null) {
      return _starting;
    }
    final starting = _start();
    _starting = starting;
    try {
      await starting;
    } finally {
      _starting = null;
    }
  }

  Future<void> _start() async {
    _wanted = true;
    if (access != SourceAccess.granted) {
      await requestAccess();
      if (access != SourceAccess.granted || !_wanted) {
        _wanted = false;
        return;
      }
    }
    _subscription = source.observations.listen(_observe);
    _recordingSince = now();
    try {
      await source.start();
      error = '';
    } on Exception catch (e) {
      error = '$e';
      _wanted = false;
      _unsubscribe();
      _changed();
      return;
    }
    if (!_wanted) {
      // Stopped while the source was starting: the stop found nothing to stop yet, so it is stopped here.
      await _stopSource();
      return;
    }
    _expiry = Timer.periodic(expireEvery, (_) => _expire());
    _changed();
  }

  /// Stop scanning; the list stays until cleared.
  Future<void> stop() async {
    _wanted = false;
    _unsubscribe();
    final starting = _starting;
    if (starting != null) {
      return starting;
    }
    await _stopSource();
  }

  /// Forget every device heard so far.
  void clear() {
    _tracker.clear();
    _changed();
  }

  void _observe(Observation observation) {
    if (_recording.length < maxRecorded) {
      _recording.add(observation);
    } else {
      _unrecorded += 1;
    }
    _tracker
      ..observe(observation)
      ..forgetBefore(observation.seenAt.subtract(forgetAfter));
    _changed();
  }

  void _expire() {
    _tracker.forgetBefore(now().subtract(forgetAfter));
    _changed();
  }

  void _accessChanged(SourceAccess changed) {
    access = changed;
    // While a start waits on the prompt, an unknown state is the radio settling, not an answer, so the start stands.
    final pending = _wanted && changed != SourceAccess.unknown;
    if (changed != SourceAccess.granted && (scanning || pending)) {
      _wanted = false;
      _unsubscribe();
      if (_starting == null) {
        unawaited(_stopSource());
      }
    }
    _changed();
  }

  /// Stop the source, keeping a failure as [error] rather than letting it escape.
  Future<void> _stopSource() async {
    try {
      await source.stop();
      error = '';
    } on Exception catch (e) {
      error = '$e';
    }
    _changed();
  }

  /// Drop the subscription and the expiry, and finish the session being recorded.
  ///
  /// It does not wait for the cancel, which nothing here depends on.
  void _unsubscribe() {
    unawaited(_subscription?.cancel());
    _subscription = null;
    _expiry?.cancel();
    _expiry = null;
    _finish();
  }

  /// Hand on the session being recorded, if its scan heard anything, and start the next one empty.
  void _finish() {
    final started = _recordingSince;
    _recordingSince = null;
    if (started == null || (_recording.isEmpty && _unrecorded == 0)) {
      return;
    }
    final session = ScanSession(
      id: sessionId(),
      started: started,
      ended: now(),
      observations: List.of(_recording),
      unrecorded: _unrecorded,
    );
    _recording.clear();
    _unrecorded = 0;
    lastSession = session;
    _finished.add(session);
  }

  /// Tell the listeners, unless the controller is gone, as it may be when a stop finishes after [dispose].
  void _changed() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  /// Stops the radio if it is still scanning, since a disposed controller can no longer be asked to.
  @override
  void dispose() {
    final running = scanning || _wanted;
    _disposed = true;
    _wanted = false;
    _unsubscribe();
    if (running && _starting == null) {
      unawaited(_stopSource());
    }
    unawaited(_accessChanges.cancel());
    unawaited(_finished.close());
    super.dispose();
  }
}
