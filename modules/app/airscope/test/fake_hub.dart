/// A hub held in memory, for testing what a module does on one.
library;

import 'dart:async';
import 'dart:convert';

import 'package:et_app_host/et_app_host.dart';

/// A hub whose sessions record what is sent and take what the test says other agents sent.
final class FakeHub implements Hub {
  /// A hub that refuses every join with [joinError], or accepts them when it is null.
  FakeHub({this.joinError});

  /// Why a join fails, if it does: an [Exception], or an [Error] as a URL with no host gives.
  final Object? joinError;

  /// Every session joined, in order.
  final List<FakeSession> sessions = [];

  @override
  String get url => 'ws://hub.test/ws';

  @override
  Future<HubSession> join() async {
    final error = joinError;
    if (error != null) {
      // Each test gives an exception or an error, whose nearest shared type is Object.
      // ignore: only_throw_errors
      throw error;
    }
    final session = FakeSession('agent-${sessions.length + 1}');
    sessions.add(session);
    return session;
  }
}

/// One agent's session on a [FakeHub].
final class FakeSession implements HubSession {
  /// A session the hub knows as [agentId].
  FakeSession(this.agentId);

  @override
  final String agentId;

  /// What other agents send this one; the test adds to it.
  final StreamController<HubMessage> incoming = StreamController();

  /// Every body broadcast, in order, as the hub would have read it when it was sent.
  final List<Map<String, Object?>> broadcasts = [];

  /// The id of every message acknowledged, in order.
  final List<String> acknowledged = [];

  /// Whether the module closed the session.
  bool closed = false;

  /// What a close waits for before its messages end, as a close over the network does.
  Future<void> closing = Future.value();

  /// Every file stored in this agent's bucket, by name.
  final Map<String, List<int>> files = {};

  /// Why a store fails, if it does: an [Exception], or an [Error] as a closed session gives.
  Object? storeError;

  @override
  Stream<HubMessage> get messages => incoming.stream;

  @override
  void broadcast(Map<String, Object?> body) {
    if (closed) {
      throw StateError('the session with the hub is closed');
    }
    broadcasts.add(
      Map<String, Object?>.from(jsonDecode(jsonEncode(body)) as Map),
    );
  }

  @override
  void send(String agentId, Map<String, Object?> body) =>
      throw UnsupportedError('Airscope sends to no one agent');

  @override
  void acknowledge(HubMessage message) => acknowledged.add(message.id);

  @override
  Future<void> store(String filename, List<int> bytes) async {
    final error = storeError;
    if (error != null) {
      // Each test gives an exception or an error, whose nearest shared type is Object.
      // ignore: only_throw_errors
      throw error;
    }
    files[filename] = List.of(bytes);
  }

  @override
  Future<List<int>> fetch(String agentId, String filename) =>
      throw UnsupportedError('Airscope fetches nothing yet');

  @override
  Future<void> close() async {
    closed = true;
    await closing;
    await incoming.close();
  }
}
