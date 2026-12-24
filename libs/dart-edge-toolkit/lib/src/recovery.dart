/// Application lifecycle evidence for Core recovery supervision.
library;

import 'dart:convert';

import 'events.dart';

/// A lifecycle or checkpoint step a supervised process reports.
enum RecoveryAction {
  /// The process began its job; it must be reported first.
  started('started'),

  /// The process committed more useful work.
  progress('progress'),

  /// The process failed.
  failed('failed'),

  /// The process finished its job.
  completed('completed'),

  /// The process saved a checkpoint.
  checkpointSaved('checkpoint-saved'),

  /// The process restored a checkpoint.
  checkpointRestored('checkpoint-restored'),

  /// The process rebuilt its in-memory state from a restored checkpoint.
  ///
  /// That it goes on working is shown by [progress], and that it finishes by [completed].
  resumeCompleted('resume-completed');

  const RecoveryAction(this.wireName);

  /// The action as the CloudEvent type spells it, `et.recovery.<wireName>`.
  final String wireName;
}

/// The largest progress or checkpoint measurement [Lifecycle.emit] sends.
///
/// It is the largest integer a JavaScript build holds exactly, and so the same limit on every platform, well within the
/// supervisor's `u64`.
const int maxMeasurement = 9007199254740991;

/// Publishes ordered recovery evidence as direct CloudEvents over the hub's `et-send-agent-message`.
final class Lifecycle {
  /// Bind one application process to a [supervisor] agent, the module [source] and a [jobId].
  ///
  /// [send] receives each message as the JSON text frame to write to the hub's WebSocket.
  Lifecycle(this.send, this.supervisor, this.source, this.jobId) {
    if (supervisor.isEmpty ||
        !source.startsWith('/modules/') ||
        jobId.isEmpty) {
      throw ArgumentError(
        'supervisor, module source and job identity are required',
      );
    }
  }

  /// Writes one JSON text frame to the hub.
  final void Function(String frame) send;

  /// The agent that supervises this process.
  final String supervisor;

  /// The path the hub serves the module from.
  final String source;

  /// The job this process works on.
  final String jobId;

  /// This process's identity, distinct for every restart of the same job.
  final String instance = uuid4();

  int _sequence = 0;

  /// Whether [send] is running, so an [emit] from inside it can be refused.
  bool _sending = false;

  /// How many events have been sent.
  int get sequence => _sequence;

  /// Report [action]; [progress] counts committed useful work, not attempts.
  void emit(
    RecoveryAction action,
    int progress, {
    int bytesCount = 0,
    int durationMillis = 0,
  }) {
    if (progress < 0 || bytesCount < 0 || durationMillis < 0) {
      throw ArgumentError(
        'progress and checkpoint measurements must not be negative',
      );
    }
    // The supervisor drops an event whose counts its u64 fields cannot hold, after the sequence has moved past it.
    if (progress > maxMeasurement ||
        bytesCount > maxMeasurement ||
        durationMillis > maxMeasurement) {
      throw ArgumentError(
        'progress and checkpoint measurements must not exceed $maxMeasurement',
      );
    }
    if (_sequence == 0 && action != RecoveryAction.started) {
      throw StateError(
        'the process must announce started before reporting other lifecycle events',
      );
    }
    // A nested emit would read the sequence before this one commits it, and send a duplicate the supervisor rejects.
    if (_sending) {
      throw StateError('emit must not be called from within send');
    }
    final sequence = _sequence + 1;
    final event = cloudEvent(source, 'recovery', action.wireName, {
      'bytes_count': bytesCount,
      'duration_millis': durationMillis,
      'instance': instance,
      'job_id': jobId,
      'progress': progress,
      'schema_version': 1,
      'sequence': sequence,
    });
    _sending = true;
    try {
      send(
        jsonEncode({
          'message': event,
          'to_agent_id': supervisor,
          'type': 'et-send-agent-message',
        }),
      );
    } finally {
      _sending = false;
    }
    // Only once sent, so a send that throws leaves the same event to retry.
    _sequence = sequence;
  }
}
