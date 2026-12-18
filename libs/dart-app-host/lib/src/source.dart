/// Where observations come from.
library;

import 'dart:async';

import 'observation.dart';

/// Whether a source may scan, and if not, what the person can do about it.
enum SourceAccess {
  /// Not known without asking: the app has not asked yet, or the platform only answers by prompting.
  unknown,

  /// The radio is on and the app may use it.
  granted,

  /// The person refused access; depending on the platform, the system settings or asking again can grant it now.
  denied,

  /// Access is granted but the radio is switched off.
  off,

  /// This device has no radio the source can use.
  unsupported,
}

/// A scanner, or anything else that produces observations while started.
abstract interface class ObservationSource {
  /// Every observation, delivered while the source is started.
  Stream<Observation> get observations;

  /// Access as it changes while the app runs, such as the radio being switched off or on.
  Stream<SourceAccess> get accessChanges;

  /// Report access without ever showing a permission prompt.
  Future<SourceAccess> checkAccess();

  /// Ask for access, showing the platform's prompt if it has not been answered yet.
  Future<SourceAccess> requestAccess();

  /// Begin producing observations; call only once access is [SourceAccess.granted].
  Future<void> start();

  /// Stop producing observations for this user of the source; another module's use of the same radio goes on.
  Future<void> stop();
}

/// Plays back a recorded list of observations, for tests and demonstrations.
///
/// A test's own fake source can extend it to take its access answers and stream.
base class ReplaySource implements ObservationSource {
  /// Replay [recorded] in order each time the source starts.
  ReplaySource(this.recorded);

  /// The observations to play back.
  final List<Observation> recorded;

  final StreamController<Observation> _controller =
      StreamController.broadcast();

  @override
  Stream<Observation> get observations => _controller.stream;

  @override
  Stream<SourceAccess> get accessChanges => const Stream.empty();

  @override
  Future<SourceAccess> checkAccess() async => SourceAccess.granted;

  @override
  Future<SourceAccess> requestAccess() async => SourceAccess.granted;

  @override
  Future<void> start() async {
    recorded.forEach(_controller.add);
  }

  @override
  Future<void> stop() async {}
}
