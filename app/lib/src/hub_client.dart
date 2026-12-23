/// The hub lent to app modules, reached over the device's own websocket and HTTP clients.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:et_app_host/et_app_host.dart';
import 'package:et_ws/ws_messages.dart';

import 'runs.dart';

/// How often a session tells the hub it is still there; the hub closes a connection quiet for longer than 15 seconds.
const Duration aliveInterval = Duration(seconds: 5);

/// How long [SocketHub.join] waits for the hub to accept the agent.
const Duration joinTimeout = Duration(seconds: 10);

/// How long a store waits for the hub to connect, and then to answer, before giving up.
const Duration storeTimeout = Duration(seconds: 30);

/// The hub at the websocket URL [url], which a module joins as the agent [agentId].
final class SocketHub implements Hub {
  /// The hub at [url], joined as [agentId].
  ///
  /// The session tells the hub every [alive] that the agent is still there, and gives up on a store the hub has not
  /// answered within [storeWithin].
  SocketHub(
    this.url,
    this.agentId, {
    this.alive = aliveInterval,
    this.storeWithin = storeTimeout,
  });

  @override
  final String url;

  /// The agent the module asks the hub to know it as.
  final String agentId;

  /// How often a session tells the hub it is still there.
  final Duration alive;

  /// How long a store waits for the hub to connect, and then to answer.
  final Duration storeWithin;

  @override
  Future<HubSession> join() async {
    final base = httpBase(url);
    if (base.host.isEmpty) {
      throw FormatException('the hub URL needs a host', url);
    }
    final connecting = WebSocket.connect(url);
    final WebSocket socket;
    try {
      socket = await connecting.timeout(joinTimeout);
    } on TimeoutException {
      // A timeout only stops the wait, so a socket that opens later is closed here, having no session to own it.
      unawaited(connecting.then((late) => late.close(), onError: (_) {}));
      rethrow;
    }
    final session = _SocketSession(socket, base, alive, storeWithin);
    socket.add(jsonEncode(WsConnect(agentId: agentId).toJson()));
    try {
      await session._accepted.future.timeout(joinTimeout);
    } on Object {
      await session.close();
      rethrow;
    }
    return session;
  }
}

final class _SocketSession implements HubSession {
  _SocketSession(this._socket, this._base, this._aliveEvery, this._storeWithin)
    : _http = HttpClient()..connectionTimeout = _storeWithin {
    _listening = _socket.listen(
      _receive,
      onError: _failed,
      onDone: () =>
          _failed(const SocketException('the hub closed the connection')),
    );
  }

  final WebSocket _socket;
  final Uri _base;
  final Duration _aliveEvery;
  final Duration _storeWithin;
  final HttpClient _http;
  final StreamController<HubMessage> _messages = StreamController.broadcast();
  final Completer<void> _accepted = Completer();
  late final StreamSubscription<dynamic> _listening;
  Timer? _alive;
  String _agentId = '';
  bool _closed = false;

  @override
  String get agentId => _agentId;

  @override
  Stream<HubMessage> get messages => _messages.stream;

  void _receive(dynamic frame) {
    if (frame is! String) {
      return;
    }
    final WsServerMessage message;
    try {
      final Object? json = jsonDecode(frame);
      if (json is! Map<String, dynamic>) {
        throw const FormatException('not a JSON object');
      }
      message = WsServerMessage.fromJson(json);
    } on Object catch (e) {
      _messages.addError(
        FormatException('the hub sent what is not a message: $e', frame),
      );
      return;
    }
    switch (message) {
      case WsConnectAck(:final agentId) when !_accepted.isCompleted:
        _agentId = agentId;
        _alive = Timer.periodic(_aliveEvery, (_) => _sendAlive());
        _accepted.complete();
      case WsAgentMessage(
        :final fromAgentId,
        :final message,
        :final messageId,
        :final scope,
      ):
        _messages.add(
          HubMessage(
            id: messageId,
            from: fromAgentId,
            body: message,
            broadcast: scope == MessageScope.broadcast,
          ),
        );
      case WsInvalid(:final detail):
        _messages.addError(StateError('the hub refused a message: $detail'));
      case _:
        break;
    }
  }

  void _failed(Object error) {
    if (!_accepted.isCompleted) {
      _accepted.completeError(error);
    }
    unawaited(close());
  }

  void _sendAlive() =>
      _send(WsAlive(timestamp: DateTime.now().toUtc().toIso8601String()));

  void _send(WsClientMessage message) {
    if (_closed) {
      throw StateError('the session with the hub is closed');
    }
    _socket.add(jsonEncode(message.toJson()));
  }

  @override
  void broadcast(Map<String, Object?> body) =>
      _send(WsBroadcastMessage(message: body));

  @override
  void send(String agentId, Map<String, Object?> body) =>
      _send(WsSendAgentMessage(message: body, toAgentId: agentId));

  @override
  void acknowledge(HubMessage message) {
    // A message delivered as the session closes can no longer be acknowledged, and the hub sends it again on rejoin.
    if (!message.broadcast && !_closed) {
      _send(WsMessageAck(messageId: message.id));
    }
  }

  Uri _file(String agentId, String filename) =>
      _base.replace(pathSegments: ['storage', agentId, filename]);

  @override
  Future<void> store(String filename, List<int> bytes) async {
    final request = await _http.putUrl(_file(_agentId, filename));
    request
      ..headers.contentType = ContentType.binary
      ..add(bytes);
    final HttpClientResponse response;
    try {
      response = await request.close().timeout(_storeWithin);
    } on TimeoutException {
      request.abort();
      rethrow;
    }
    // The whole body is read within one wait, however it trickles in. Ending the read early drops the connection rather
    // than leaving it to finish.
    final read = Completer<void>();
    final reading = response.listen(
      null,
      onError: read.completeError,
      onDone: read.complete,
      cancelOnError: true,
    );
    try {
      await read.future.timeout(_storeWithin);
    } on TimeoutException {
      await reading.cancel();
      rethrow;
    }
    _expectOk(response, 'store $filename');
  }

  @override
  Future<List<int>> fetch(String agentId, String filename) async {
    final request = await _http.getUrl(_file(agentId, filename));
    final response = await request.close();
    final bytes = await response.fold<BytesBuilder>(
      BytesBuilder(copy: false),
      (builder, chunk) => builder..add(chunk),
    );
    _expectOk(response, 'fetch $filename of $agentId');
    return bytes.takeBytes();
  }

  void _expectOk(HttpClientResponse response, String what) {
    if (response.statusCode != HttpStatus.ok) {
      throw HttpException(
        'the hub would not $what: ${response.statusCode} ${response.reasonPhrase}',
      );
    }
  }

  @override
  Future<void> close() async {
    if (_closed) {
      return;
    }
    _closed = true;
    _alive?.cancel();
    _http.close(force: true);
    await _listening.cancel();
    await _socket.close();
    await _messages.close();
  }
}
