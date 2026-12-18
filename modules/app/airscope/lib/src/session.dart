/// One scan as recorded, from its start to its stop.
library;

import 'dart:math';

import 'package:et_app_host/et_app_host.dart';

/// A fresh session id: eight random hex digits.
String randomSessionId() =>
    Random.secure().nextInt(1 << 32).toRadixString(16).padLeft(8, '0');

/// Every observation one scan heard, in the order heard, which a [ReplaySource] can play back.
final class ScanSession {
  /// The scan [id] from [started] to [ended] that heard [observations], and [unrecorded] more past what it could keep.
  ScanSession({
    required this.id,
    required this.started,
    required this.ended,
    required this.observations,
    this.unrecorded = 0,
  });

  /// Read a session stored with [toJson], throwing [FormatException] when [json] is not one.
  factory ScanSession.fromJson(Object? json) {
    if (json case {
      'id': final String id,
      'started': final String started,
      'ended': final String ended,
      'observations': final List<Object?> observations,
      'unrecorded': final int unrecorded,
    }) {
      return ScanSession(
        id: id,
        started: DateTime.parse(started),
        ended: DateTime.parse(ended),
        observations: observations.map(Observation.fromJson).toList(),
        unrecorded: unrecorded,
      );
    }
    throw FormatException('not a scan session', json);
  }

  /// What tells this scan from any other, even one started in the same second.
  final String id;

  /// When the scan started.
  final DateTime started;

  /// When the scan stopped.
  final DateTime ended;

  /// What it heard, in order.
  final List<Observation> observations;

  /// How many observations it heard but did not keep, once it held as many as a session may.
  final int unrecorded;

  /// The file it is stored as: `airscope-session-`, its start in UTC to the second, and its [id].
  String get filename {
    final utc = started.toUtc();
    String two(int value) => value.toString().padLeft(2, '0');
    final date = '${utc.year}${two(utc.month)}${two(utc.day)}';
    final time = '${two(utc.hour)}${two(utc.minute)}${two(utc.second)}';
    return 'airscope-session-${date}T${time}Z-$id.json';
  }

  /// The JSON form it is stored in, with its times in UTC.
  Map<String, Object?> toJson() => {
    'ended': ended.toUtc().toIso8601String(),
    'id': id,
    'observations': [for (final heard in observations) heard.toJson()],
    'started': started.toUtc().toIso8601String(),
    'unrecorded': unrecorded,
  };
}
