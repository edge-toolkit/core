/// The Edge Toolkit hub the app lends its modules: its websocket, and each agent's storage bucket.
library;

/// What another agent sent: to this one alone, or to every agent at once.
final class HubMessage {
  /// The message [id] from the agent [from], [broadcast] or sent to this agent alone.
  const HubMessage({
    required this.id,
    required this.from,
    required this.body,
    required this.broadcast,
  });

  /// The hub's id for it, which [HubSession.acknowledge] names.
  final String id;

  /// The agent that sent it.
  final String from;

  /// What it sent, a JSON object.
  final Map<String, Object?> body;

  /// Whether it went to every agent, rather than to this one alone.
  final bool broadcast;
}

/// The hub the user pointed the app at, which a module joins as the agent its tab is.
abstract interface class Hub {
  /// The hub's websocket URL, as the user gave it.
  String get url;

  /// Joins the hub as the module's agent.
  ///
  /// The session is the module's from then on, and it closes it once done, as it does whatever else it starts. Throws
  /// when the hub cannot be reached or refuses the agent.
  Future<HubSession> join();
}

/// A module's time on the hub as its agent, from [Hub.join] until [close].
abstract interface class HubSession {
  /// The agent the hub knows this module as.
  String get agentId;

  /// Every message sent to this agent or to all agents while the session is open; it ends when the session does.
  Stream<HubMessage> get messages;

  /// Sends [body], a JSON object, to every other agent.
  void broadcast(Map<String, Object?> body);

  /// Sends [body], a JSON object, to the agent [agentId] alone.
  void send(String agentId, Map<String, Object?> body);

  /// Tells the hub [message] is dealt with.
  ///
  /// The hub holds each message sent to this agent alone until it is acknowledged, and delivers it again on the next
  /// join until then, so a module acknowledges one only once it has acted on it. A hub keeping only the latest message
  /// from each sender, as it does by default, drops a held one when the same sender sends another, so a module never
  /// relies on an earlier one coming back. A broadcast is never held, so acknowledging one sends nothing.
  void acknowledge(HubMessage message);

  /// Writes [bytes] as [filename] in this agent's own bucket, which only it may write to.
  Future<void> store(String filename, List<int> bytes);

  /// Reads [filename] from the bucket of the agent [agentId], which may be this one.
  Future<List<int>> fetch(String agentId, String filename);

  /// Leaves the hub; [messages] ends, and nothing more is sent.
  Future<void> close();
}
