//! A model check of the hub's routing core: every order in which a few connections can open, connect, send direct
//! messages, acknowledge them and close, explored exhaustively by stateright over the real `Link` and `AgentRegistry`.
//!
//! The model holds only what an embedder would: each connection's state and the messages it has been handed. Every
//! step rebuilds a registry from the explored state, routes one frame through `Link::route` or `Link::release`, and
//! carries out the `Routing` that comes back, so what is checked is the routing code itself rather than a copy of it.
//! A `Link` keeps nothing between frames but the agent id it took, so each step rebuilds that too, by connecting a
//! fresh link to an empty registry the step then discards.
//!
//! The bound is two agent ids, three connections, three direct messages and [`MAX_FRAMES`] steps in all: enough for a
//! takeover, a reconnect that collects a queued message, a superseded message and an acknowledgement racing a close.
//! It found a connection that sent a second connect as another agent keeping the first agent's session, so that
//! agent's messages reached the second; `Link::connectable` now refuses that connect.
#![cfg(test)]

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr};

use edge_toolkit::ws::{AgentConnectionState, ClientMessage, MessageDeliveryStatus, MessageScope, ServerMessage};
use edge_toolkit::ws_server::{AgentRecord, AgentRegistry, MessageRetention};
use et_ws_service::SessionMessage;
use et_ws_service::hub::{Link, Routing, Stamps};
use serde_json::Value;
use stateright::{Checker as _, Model, Property};

const CLIENT_IP: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
/// The agent ids the connections may take.
const AGENTS: [&str; 2] = ["a", "b"];
/// How many connections the model opens over its run.
const CONNECTIONS: Session = 3;
/// How many direct messages the hub accepts over a run.
const MAX_SENDS: u32 = 3;
/// How many steps a run takes before the model stops it.
const MAX_FRAMES: u32 = 10;

/// A connection's handle, which the registry keeps for the agent it holds: its index in [`State::connections`].
type Session = u8;

/// What the model knows of one connection.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Connection {
    /// Not opened yet.
    Unopened,
    /// Open, holding `agent` once it has connected as one.
    ///
    /// `inbox` holds the direct messages it has been handed and not acknowledged.
    Open {
        agent: Option<String>,
        inbox: BTreeSet<String>,
    },
    /// Closed; nothing more reaches it.
    Closed,
}

/// The sender and recipient of a direct message the hub accepted.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Sent {
    sender: String,
    recipient: String,
}

/// One frame a connection sends the hub, or the connection opening or closing.
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Open(Session),
    /// A connect naming one of [`AGENTS`], or none.
    Connect(Session, Option<&'static str>),
    Send(Session, &'static str),
    Ack(Session, String),
    Close(Session),
}

/// Something a step saw, kept so a property can ask whether any step of the run saw it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Observed {
    /// A direct message was handed to a connection not holding its recipient.
    Misdelivered,
    /// A receipt was handed to a connection not holding the message's sender.
    ReceiptMisdelivered,
    /// A connect handed over a message that had been queued for the agent while it was away.
    QueuedMessageCollected,
}

/// The registry's records, and what the model tracks beside them.
#[derive(Clone, Debug)]
struct State {
    agents: BTreeMap<String, AgentRecord<Session>>,
    connections: Vec<Connection>,
    /// The connection the hub last acknowledged as each agent, until that connection closes.
    ///
    /// A connection it displaced can stay open holding the agent, so the open connections alone cannot say which one
    /// the registry should name.
    owners: BTreeMap<String, Session>,
    /// The counter the hub's fresh ids come from.
    next_id: u32,
    frames: u32,
    /// Every direct message the hub accepted, by id.
    sent: BTreeMap<String, Sent>,
    acknowledged: BTreeSet<String>,
    observed: BTreeSet<Observed>,
}

/// The registry's records as the model compares them: an agent's state, session and pending message ids by key.
type RecordKey = (String, bool, Option<Session>, Vec<(String, String, String)>);

impl State {
    /// Everything that tells two states apart; the pending messages' bodies are all `null`, so they are left out.
    fn key(&self) -> impl Hash + Eq + '_ {
        let records: Vec<RecordKey> = self
            .agents
            .iter()
            .map(|(id, record)| {
                let pending = record
                    .pending_direct_messages
                    .iter()
                    .map(|(key, pending)| (key.clone(), pending.message_id.clone(), pending.from_agent_id.clone()))
                    .collect();
                let connected = record.state == AgentConnectionState::Connected;
                (id.clone(), connected, record.session, pending)
            })
            .collect();
        (
            records,
            &self.connections,
            &self.owners,
            self.next_id,
            self.frames,
            &self.sent,
            &self.acknowledged,
            &self.observed,
        )
    }

    /// The agent connection `session` holds, if it is open and has connected.
    fn agent_of(&self, session: Session) -> Option<&str> {
        match self.connections.get(usize::from(session)) {
            Some(Connection::Open { agent, .. }) => agent.as_deref(),
            _ => None,
        }
    }

    /// Whether the registry names, for each agent, the connection last acknowledged as it.
    fn owners_named(&self) -> bool {
        self.owners
            .iter()
            .all(|(id, owner)| self.agents.get(id).is_some_and(|record| record.session == Some(*owner)))
    }

    /// Hand `message` to connection `session`, noting whether it reached the agent it was meant for.
    fn hand(&mut self, session: Session, message: &ServerMessage) {
        match message {
            ServerMessage::AgentMessage {
                message_id,
                scope: MessageScope::Direct,
                ..
            } => {
                let recipient = self.sent.get(message_id).map(|sent| sent.recipient.clone());
                if recipient.as_deref() != self.agent_of(session) {
                    let _new = self.observed.insert(Observed::Misdelivered);
                }
                if let Some(Connection::Open { inbox, .. }) = self.connections.get_mut(usize::from(session)) {
                    let _new = inbox.insert(message_id.clone());
                }
            }
            ServerMessage::MessageStatus {
                message_id: Some(message_id),
                status: MessageDeliveryStatus::Acknowledged,
                ..
            } => {
                let sender = self.sent.get(message_id).map(|sent| sent.sender.clone());
                if sender.as_deref() != self.agent_of(session) {
                    let _new = self.observed.insert(Observed::ReceiptMisdelivered);
                }
            }
            ServerMessage::ConnectAck { .. }
            | ServerMessage::ListAgentsResponse { .. }
            | ServerMessage::AgentMessage { .. }
            | ServerMessage::MessageStatus { .. }
            | ServerMessage::Invalid { .. }
            | ServerMessage::Response { .. }
            | ServerMessage::RelayText { .. }
            | ServerMessage::RelayBinary { .. } => {}
        }
    }

    /// Hand out `routing`'s deliveries to the connections they name, as an embedder would.
    fn deliver(&mut self, routing: &Routing<Session>) {
        for (recipient, message) in &routing.deliveries {
            if let SessionMessage::Json(message) = message {
                self.hand(*recipient, message);
            }
        }
    }
}

impl Hash for State {
    fn hash<H>(&self, state: &mut H)
    where
        H: Hasher,
    {
        self.key().hash(state);
    }
}

impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

/// The hub's fresh ids, `m01`, `m02`, ... from the explored state's counter, so they sort in the order issued.
struct Ids<'state>(&'state mut u32);

impl Stamps for Ids<'_> {
    fn new_id(&mut self) -> String {
        *self.0 = self.0.saturating_add(1);
        format!("m{:02}", self.0)
    }

    fn now(&mut self) -> String {
        "2026-12-08T00:00:00Z".to_owned()
    }
}

/// The hub, with its agents' direct messages kept as `retention` says.
struct HubModel {
    retention: MessageRetention,
}

impl HubModel {
    /// The link of connection `session`, holding `agent` when it has connected as one.
    fn link(&self, session: Session, agent: Option<&str>) -> Link<Session> {
        let mut link = Link::new(CLIENT_IP, session, self.retention);
        if let Some(agent) = agent {
            let mut unused = 0;
            let _taken = link.connect(&AgentRegistry::default(), Some(agent.to_owned()), &mut Ids(&mut unused));
        }
        link
    }

    /// Whether message `message_id`, unacknowledged, has been replaced by a later one, so the hub has dropped it.
    ///
    /// Only a later message from the same sender to the same recipient replaces it, and only under `LatestPerSender`.
    fn superseded(&self, state: &State, message_id: &str, sent: &Sent) -> bool {
        self.retention == MessageRetention::LatestPerSender
            && state
                .sent
                .iter()
                .any(|(later, other)| later.as_str() > message_id && other == sent)
    }

    /// Connection `session` connects as `agent`, or as none, taking the agent the hub acknowledges.
    fn connect(&self, state: &mut State, registry: &AgentRegistry<Session>, session: Session, agent: Option<&str>) {
        let held = state.agent_of(session).map(str::to_owned);
        let mut link = self.link(session, held.as_deref());
        // The agent the connect would take, when it is one the registry may already know.
        let known = agent.map(str::to_owned).or(held);
        let away = known
            .as_deref()
            .is_some_and(|known| registry.agent_session(known).is_none());
        let queued: BTreeSet<String> = known
            .as_deref()
            .filter(|_| away)
            .map_or_default(|known| registry.pending_messages_for(known))
            .into_iter()
            .map(|pending| pending.message_id)
            .collect();
        let connect = ClientMessage::Connect {
            agent_id: agent.map(str::to_owned),
        };
        let routing = link.route(registry, connect, &mut Ids(&mut state.next_id));
        let acked = routing.replies.iter().find_map(|reply| match reply {
            ServerMessage::ConnectAck { agent_id, .. } => Some(agent_id.clone()),
            ServerMessage::ListAgentsResponse { .. }
            | ServerMessage::AgentMessage { .. }
            | ServerMessage::MessageStatus { .. }
            | ServerMessage::Invalid { .. }
            | ServerMessage::Response { .. }
            | ServerMessage::RelayText { .. }
            | ServerMessage::RelayBinary { .. } => None,
        });
        if let Some(Connection::Open { agent: held, .. }) = state.connections.get_mut(usize::from(session))
            && let Some(acked) = acked
        {
            let _previous = state.owners.insert(acked.clone(), session);
            *held = Some(acked);
        }
        for reply in &routing.replies {
            state.hand(session, reply);
            if let ServerMessage::AgentMessage {
                message_id,
                scope: MessageScope::Direct,
                ..
            } = reply
                && queued.contains(message_id)
            {
                let _new = state.observed.insert(Observed::QueuedMessageCollected);
            }
        }
        state.deliver(&routing);
    }

    /// Connection `session`, holding `sender`, sends `recipient` a direct message, recorded once the hub accepts it.
    fn send(
        &self,
        state: &mut State,
        registry: &AgentRegistry<Session>,
        session: Session,
        sender: &str,
        recipient: &str,
    ) {
        let mut link = self.link(session, Some(sender));
        let frame = ClientMessage::SendAgentMessage {
            to_agent_id: recipient.to_owned(),
            message: Value::Null,
        };
        let routing = link.route(registry, frame, &mut Ids(&mut state.next_id));
        for reply in &routing.replies {
            if let ServerMessage::MessageStatus {
                message_id: Some(message_id),
                status: MessageDeliveryStatus::Delivered | MessageDeliveryStatus::Queued,
                ..
            } = reply
            {
                let sent = Sent {
                    sender: sender.to_owned(),
                    recipient: recipient.to_owned(),
                };
                let _previous = state.sent.insert(message_id.clone(), sent);
            }
        }
        state.deliver(&routing);
    }

    /// Connection `session` acknowledges `message_id`, which leaves its inbox whatever the hub answers.
    fn acknowledge(&self, state: &mut State, registry: &AgentRegistry<Session>, session: Session, message_id: String) {
        let mut link = self.link(session, state.agent_of(session));
        if let Some(Connection::Open { inbox, .. }) = state.connections.get_mut(usize::from(session)) {
            let _held = inbox.remove(&message_id);
        }
        let ack = ClientMessage::MessageAck {
            message_id: message_id.clone(),
        };
        let routing = link.route(registry, ack, &mut Ids(&mut state.next_id));
        if routing.replies.iter().any(|reply| {
            matches!(
                reply,
                ServerMessage::MessageStatus {
                    status: MessageDeliveryStatus::Acknowledged,
                    ..
                }
            )
        }) {
            let _new = state.acknowledged.insert(message_id);
        }
        state.deliver(&routing);
    }
}

impl Model for HubModel {
    type Action = Action;
    type State = State;

    fn init_states(&self) -> Vec<State> {
        vec![State {
            agents: BTreeMap::new(),
            connections: vec![Connection::Unopened; usize::from(CONNECTIONS)],
            owners: BTreeMap::new(),
            next_id: 0,
            frames: 0,
            sent: BTreeMap::new(),
            acknowledged: BTreeSet::new(),
            observed: BTreeSet::new(),
        }]
    }

    fn actions(&self, state: &State, actions: &mut Vec<Action>) {
        if state.frames >= MAX_FRAMES {
            return;
        }
        for (session, connection) in (0..CONNECTIONS).zip(&state.connections) {
            match connection {
                Connection::Unopened => actions.push(Action::Open(session)),
                Connection::Open { agent, inbox } => {
                    actions.extend(AGENTS.map(|agent| Action::Connect(session, Some(agent))));
                    actions.push(Action::Connect(session, None));
                    if let Some(agent) = agent
                        && u32::try_from(state.sent.len()).is_ok_and(|sends| sends < MAX_SENDS)
                    {
                        let others = AGENTS.into_iter().filter(|other| other != agent);
                        actions.extend(others.map(|other| Action::Send(session, other)));
                    }
                    actions.extend(inbox.iter().map(|message_id| Action::Ack(session, message_id.clone())));
                    actions.push(Action::Close(session));
                }
                Connection::Closed => {}
            }
        }
    }

    fn next_state(&self, last_state: &State, action: Action) -> Option<State> {
        let mut state = last_state.clone();
        state.frames = state.frames.saturating_add(1);
        let registry = AgentRegistry::from_agents(state.agents.clone());
        match action {
            Action::Open(session) => {
                *state.connections.get_mut(usize::from(session))? = Connection::Open {
                    agent: None,
                    inbox: BTreeSet::new(),
                };
            }
            Action::Connect(session, agent) => self.connect(&mut state, &registry, session, agent),
            Action::Send(session, recipient) => {
                let sender = state.agent_of(session)?.to_owned();
                self.send(&mut state, &registry, session, &sender, recipient);
            }
            Action::Ack(session, message_id) => self.acknowledge(&mut state, &registry, session, message_id),
            Action::Close(session) => {
                let link = self.link(session, state.agent_of(session));
                let _released = link.release(&registry, &|current| *current == session);
                *state.connections.get_mut(usize::from(session))? = Connection::Closed;
                state.owners.retain(|_, owner| *owner != session);
            }
        }
        state.agents.clone_from(&registry.agents.lock().unwrap());
        Some(state)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always("a direct message reaches only its recipient", |_, state: &State| {
                !state.observed.contains(&Observed::Misdelivered)
            }),
            Property::always("a receipt reaches only the message's sender", |_, state: &State| {
                !state.observed.contains(&Observed::ReceiptMisdelivered)
            }),
            Property::always(
                "the registry's session for an agent is a connection holding it",
                |_, state: &State| {
                    state.agents.iter().all(|(id, record)| {
                        record
                            .session
                            .is_none_or(|session| state.agent_of(session) == Some(id.as_str()))
                    })
                },
            ),
            Property::always(
                "the registry names the connection last acknowledged as an agent while it is open",
                |_, state: &State| state.owners_named(),
            ),
            Property::always(
                "an accepted message stays queued until acknowledged",
                |model: &Self, state: &State| {
                    state
                        .sent
                        .iter()
                        .filter(|(message_id, _)| !state.acknowledged.contains(*message_id))
                        .filter(|(message_id, sent)| !model.superseded(state, message_id, sent))
                        .all(|(message_id, sent)| {
                            state.agents.get(&sent.recipient).is_some_and(|record| {
                                record
                                    .pending_direct_messages
                                    .values()
                                    .any(|pending| &pending.message_id == message_id)
                            })
                        })
                },
            ),
            Property::always("an acknowledged message is queued nowhere", |_, state: &State| {
                state.agents.values().all(|record| {
                    record
                        .pending_direct_messages
                        .values()
                        .all(|pending| !state.acknowledged.contains(&pending.message_id))
                })
            }),
            Property::sometimes("a message is acknowledged", |_, state: &State| {
                !state.acknowledged.is_empty()
            }),
            Property::sometimes(
                "a reconnecting agent collects a message queued while it was away",
                |_, state: &State| state.observed.contains(&Observed::QueuedMessageCollected),
            ),
        ]
    }
}

/// Check every property over every run of the model, under `retention`.
fn check(retention: MessageRetention) {
    HubModel { retention }.checker().spawn_bfs().join().assert_properties();
}

#[test]
fn routing_holds_every_property_keeping_the_latest_message_per_sender() {
    check(MessageRetention::LatestPerSender);
}

#[test]
fn routing_holds_every_property_keeping_every_message() {
    check(MessageRetention::All);
}
