import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:et_app/src/hub_client.dart';
import 'package:et_app_host/et_app_host.dart';
import 'package:flutter_test/flutter_test.dart';

/// How a [_TestHub] answers a store.
///
/// It answers in full, not at all, with its headers and then nothing, or with its headers and then a byte at a time,
/// each well within the store's wait, never finishing.
enum _StoreAnswer { whole, none, headers, trickle }

/// A hub on the loopback.
///
/// It accepts an agent as [assign] when that is set, keeps every file stored with it, and records each frame an agent
/// sends.
final class _TestHub {
  _TestHub._(this._server, this.assign) {
    _server.listen(_serve);
  }

  /// How the hub answers a store, once it has read the file.
  _StoreAnswer storeAnswer = _StoreAnswer.whole;

  /// Completes when an agent drops a store connection whose answer the hub has only begun.
  final Completer<void> storeDropped = Completer();

  static Future<_TestHub> start({String? assign}) async => _TestHub._(
    await HttpServer.bind(InternetAddress.loopbackIPv4, 0),
    assign,
  );

  final HttpServer _server;

  /// The agent id the hub gives each agent that connects, or none, closing the connection instead.
  final String? assign;

  final StreamController<Map<String, dynamic>> _frames =
      StreamController.broadcast();
  final List<WebSocket> _agents = [];

  /// What agents stored, by path.
  final Map<String, List<int>> files = {};

  String get url => 'ws://127.0.0.1:${_server.port}/ws';

  /// The frames agents send, from now on.
  Stream<Map<String, dynamic>> get frames => _frames.stream;

  Future<void> _serve(HttpRequest request) async {
    if (request.uri.path == '/ws') {
      final socket = await WebSocketTransformer.upgrade(request);
      _agents.add(socket);
      socket.listen((frame) {
        final message = jsonDecode(frame as String) as Map<String, dynamic>;
        _frames.add(message);
        if (message['type'] == 'et-connect') {
          if (assign == null) {
            unawaited(socket.close());
            return;
          }
          socket.add(
            jsonEncode({
              'agent_id': assign,
              'status': 'assigned',
              'type': 'et-connect-ack',
            }),
          );
        }
      });
      return;
    }
    final path = request.uri.path;
    final response = request.response;
    if (request.method == 'PUT') {
      files[path] = await request.fold<List<int>>(
        [],
        (all, c) => all..addAll(c),
      );
      switch (storeAnswer) {
        case _StoreAnswer.whole:
          break;
        case _StoreAnswer.none:
          return;
        case _StoreAnswer.headers || _StoreAnswer.trickle:
          response.contentLength = 1 << 20;
          final socket = await response.detachSocket();
          socket.add([0]);
          await socket.flush();
          final trickling = storeAnswer == _StoreAnswer.trickle
              ? Timer.periodic(
                  const Duration(milliseconds: 20),
                  (_) => socket.add([0]),
                )
              : null;
          // Writing on after the agent drops the connection resets it, which is the drop being waited for.
          socket.done.ignore();
          try {
            await socket.drain<void>();
          } on SocketException {
            // The reset ends the wait the same as a clean close.
          }
          trickling?.cancel();
          storeDropped.complete();
          return;
      }
    } else if (files[path] case final stored?) {
      response.add(stored);
    } else {
      response.statusCode = HttpStatus.notFound;
    }
    await response.close();
  }

  /// Sends every connected agent [message] from [from], to it alone or [broadcast].
  void tell(
    Map<String, Object?> message, {
    String from = 'other',
    bool broadcast = false,
  }) {
    for (final agent in _agents) {
      agent.add(
        jsonEncode({
          'from_agent_id': from,
          'message': message,
          'message_id': 'm1',
          'scope': broadcast ? 'broadcast' : 'direct',
          'server_received_at': '2026-12-18T00:00:00Z',
          'type': 'et-agent-message',
        }),
      );
    }
  }

  Future<void> close() async {
    for (final agent in _agents) {
      await agent.close();
    }
    await _server.close(force: true);
    await _frames.close();
  }
}

/// A test hub, and a session joined to it as the agent it assigns, both closed when the test ends.
Future<(_TestHub, HubSession)> _joined() async {
  final hub = await _TestHub.start(assign: 'given');
  addTearDown(hub.close);
  final session = await SocketHub(hub.url, 'asked').join();
  addTearDown(session.close);
  return (hub, session);
}

/// A test hub answering stores as [answer], and a session joined to it that waits 100 ms for each.
///
/// Both are closed when the test ends.
Future<(_TestHub, HubSession)> _storingWith(_StoreAnswer answer) async {
  final hub = await _TestHub.start(assign: 'given')
    ..storeAnswer = answer;
  addTearDown(hub.close);
  final session = await SocketHub(
    hub.url,
    'asked',
    storeWithin: const Duration(milliseconds: 100),
  ).join();
  addTearDown(session.close);
  return (hub, session);
}

void main() {
  test('a module joins as its agent, and sends and hears messages', () async {
    final hub = await _TestHub.start(assign: 'given');
    addTearDown(hub.close);
    final sent = hub.frames.take(4).toList();

    final session = await SocketHub(hub.url, 'asked').join();
    expect(session.agentId, 'given');
    final heard = session.messages.take(2).toList();
    session
      ..broadcast({'n': 1})
      ..send('peer', {'n': 2});
    hub
      ..tell({'n': 3}, from: 'peer')
      ..tell({'n': 4}, broadcast: true);
    final [direct, everyone] = await heard;
    session
      ..acknowledge(direct)
      ..acknowledge(everyone);

    expect(await sent, [
      {'agent_id': 'asked', 'type': 'et-connect'},
      {
        'message': {'n': 1},
        'type': 'et-broadcast-message',
      },
      {
        'message': {'n': 2},
        'to_agent_id': 'peer',
        'type': 'et-send-agent-message',
      },
      {'message_id': 'm1', 'type': 'et-message-ack'},
    ]);
    expect(direct.id, 'm1');
    expect(direct.from, 'peer');
    expect(direct.body, {'n': 3});
    expect(direct.broadcast, isFalse);
    expect(everyone.from, 'other');
    expect(everyone.body, {'n': 4});
    expect(everyone.broadcast, isTrue);

    final ended = session.messages.toList();
    await session.close();
    expect(await ended, isEmpty);
    expect(() => session.broadcast({}), throwsStateError);
    session.acknowledge(direct);
    await session.close();
  });

  test("a module stores in its own bucket and reads any agent's", () async {
    final (hub, session) = await _joined();

    await session.store('scan.json', utf8.encode('{}'));
    expect(hub.files.keys, ['/storage/given/scan.json']);
    expect(utf8.decode(await session.fetch('given', 'scan.json')), '{}');
    await expectLater(
      session.fetch('other', 'scan.json'),
      throwsA(isA<HttpException>()),
    );
  });

  test('a store the hub never answers gives up', () async {
    final (_, session) = await _storingWith(_StoreAnswer.none);

    await expectLater(
      session.store('scan.json', utf8.encode('{}')),
      throwsA(isA<TimeoutException>()),
    );
  });

  test(
    'a store whose answer stalls or trickles gives up and drops its connection',
    () async {
      for (final answer in [_StoreAnswer.headers, _StoreAnswer.trickle]) {
        final (hub, session) = await _storingWith(answer);

        await expectLater(
          session
              .store('scan.json', utf8.encode('{}'))
              .timeout(const Duration(seconds: 5), onTimeout: () {}),
          throwsA(isA<TimeoutException>()),
        );
        await expectLater(
          hub.storeDropped.future.timeout(const Duration(seconds: 5)),
          completes,
        );
      }
    },
  );

  test('a hub URL with no host fails the join at once', () async {
    for (final url in ['ws://', 'ws://:8080/ws']) {
      await expectLater(SocketHub(url, 'asked').join(), throwsFormatException);
    }
  });

  test('a hub that never accepts the agent fails the join', () async {
    final hub = await _TestHub.start();
    addTearDown(hub.close);

    await expectLater(
      SocketHub(hub.url, 'asked').join(),
      throwsA(isA<SocketException>()),
    );
  });

  test('a hub URL that is not a websocket fails the join at once', () async {
    await expectLater(
      SocketHub('http://hub/ws', 'asked').join(),
      throwsFormatException,
    );
  });

  test('a module hears when the hub sends what it cannot read', () async {
    final (hub, session) = await _joined();
    final errors = <Object>[];
    final heard = Completer<void>();
    final listening = session.messages.listen(
      null,
      onError: (Object error) {
        errors.add(error);
        if (errors.length == 3) {
          heard.complete();
        }
      },
    );
    addTearDown(listening.cancel);

    hub._agents.single
      ..add('not json')
      ..add('["not an object"]')
      ..add(jsonEncode({'detail': 'bad', 'type': 'et-invalid'}))
      ..add(<int>[1, 2]);
    await heard.future.timeout(const Duration(seconds: 10));

    expect(errors, [
      isA<FormatException>(),
      isA<FormatException>().having(
        (error) => error.message,
        'message',
        contains('not a JSON object'),
      ),
      isA<StateError>(),
    ]);
  });

  test('a session tells the hub it is still there', () async {
    final hub = await _TestHub.start(assign: 'given');
    addTearDown(hub.close);
    final alive = hub.frames.where((f) => f['type'] == 'et-alive').first;

    final Hub lent = SocketHub(
      hub.url,
      'asked',
      alive: const Duration(milliseconds: 10),
    );
    final session = await lent.join();
    addTearDown(session.close);

    expect(DateTime.parse((await alive)['timestamp'] as String).isUtc, isTrue);
    expect(aliveInterval, lessThan(const Duration(seconds: 15)));
  });
}
