import 'dart:convert';

import 'package:edge_toolkit/edge_toolkit.dart';
import 'package:et_ws/ws_messages.dart';
import 'package:test/test.dart';

void main() {
  late List<String> frames;
  late Lifecycle lifecycle;

  setUp(() {
    frames = [];
    lifecycle = Lifecycle(frames.add, 'supervisor-1', '/modules/test', 'job-1');
  });

  WsSendAgentMessage frame(int index) =>
      WsClientMessage.fromJson(
            jsonDecode(frames[index]) as Map<String, dynamic>,
          )
          as WsSendAgentMessage;

  test('events go to the supervisor in sequence as recovery CloudEvents', () {
    lifecycle
      ..emit(RecoveryAction.started, 0)
      ..emit(
        RecoveryAction.checkpointSaved,
        5,
        bytesCount: 1024,
        durationMillis: 7,
      );

    expect(frames, hasLength(2));
    expect(lifecycle.sequence, 2);
    final saved = frame(1);
    expect(saved.toAgentId, 'supervisor-1');
    expect(saved.message['type'], 'et.recovery.checkpoint-saved');
    expect(saved.message['source'], '/modules/test');
    expect(saved.message['data'], {
      'bytes_count': 1024,
      'duration_millis': 7,
      'instance': lifecycle.instance,
      'job_id': 'job-1',
      'progress': 5,
      'schema_version': 1,
      'sequence': 2,
    });
    expect(frame(0).message['data']['sequence'], 1);
  });

  test('every action has the wire name the recovery supervisor reads', () {
    expect(RecoveryAction.values.map((a) => a.wireName), [
      'started',
      'progress',
      'failed',
      'completed',
      'checkpoint-saved',
      'checkpoint-restored',
      'resume-completed',
    ]);
  });

  test('anything before started is refused and nothing is sent', () {
    expect(() => lifecycle.emit(RecoveryAction.progress, 1), throwsStateError);
    expect(frames, isEmpty);
    expect(lifecycle.sequence, 0);
  });

  test('negative counts are refused', () {
    lifecycle.emit(RecoveryAction.started, 0);

    expect(
      () => lifecycle.emit(RecoveryAction.progress, -1),
      throwsArgumentError,
    );
    expect(
      () => lifecycle.emit(RecoveryAction.progress, 1, bytesCount: -1),
      throwsArgumentError,
    );
    expect(
      () => lifecycle.emit(RecoveryAction.progress, 1, durationMillis: -1),
      throwsArgumentError,
    );
    expect(frames, hasLength(1));
  });

  test('counts past the largest measurement are refused', () {
    lifecycle
      ..emit(RecoveryAction.started, 0)
      ..emit(
        RecoveryAction.checkpointSaved,
        maxMeasurement,
        bytesCount: maxMeasurement,
        durationMillis: maxMeasurement,
      );

    expect(
      () => lifecycle.emit(RecoveryAction.progress, maxMeasurement + 1),
      throwsArgumentError,
    );
    expect(
      () => lifecycle.emit(
        RecoveryAction.progress,
        1,
        bytesCount: maxMeasurement + 1,
      ),
      throwsArgumentError,
    );
    expect(
      () => lifecycle.emit(
        RecoveryAction.progress,
        1,
        durationMillis: maxMeasurement + 1,
      ),
      throwsArgumentError,
    );
    expect(frames, hasLength(2));
    expect(lifecycle.sequence, 2);
  });

  test('a failed send leaves the sequence where it was', () {
    final failing = Lifecycle(
      (_) => throw StateError('closed'),
      'supervisor-1',
      '/modules/test',
      'job-1',
    );

    expect(() => failing.emit(RecoveryAction.started, 0), throwsStateError);
    expect(failing.sequence, 0);
  });

  test('an emit from within send is refused, and the next one still sends', () {
    late Lifecycle nested;
    Object? refused;
    final sent = <String>[];
    nested = Lifecycle(
      (frame) {
        sent.add(frame);
        if (sent.length == 2) {
          try {
            nested.emit(RecoveryAction.progress, 2);
          } on StateError catch (e) {
            refused = e;
          }
        }
      },
      'supervisor-1',
      '/modules/test',
      'job-1',
    );

    nested
      ..emit(RecoveryAction.started, 0)
      ..emit(RecoveryAction.progress, 1)
      ..emit(RecoveryAction.progress, 3);

    expect(refused, isStateError);
    expect(sent, hasLength(3));
    expect(nested.sequence, 3);
  });

  test('a lifecycle needs a supervisor, a module source and a job', () {
    expect(
      () => Lifecycle(frames.add, '', '/modules/test', 'job-1'),
      throwsArgumentError,
    );
    expect(
      () => Lifecycle(frames.add, 'supervisor-1', '/elsewhere', 'job-1'),
      throwsArgumentError,
    );
    expect(
      () => Lifecycle(frames.add, 'supervisor-1', '/modules/test', ''),
      throwsArgumentError,
    );
  });

  test('each process gets its own instance', () {
    final other = Lifecycle(
      frames.add,
      'supervisor-1',
      '/modules/test',
      'job-1',
    );

    expect(other.instance, isNot(lifecycle.instance));
  });
}
