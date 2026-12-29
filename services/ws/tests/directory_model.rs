//! A model check of how hubs on a NATS backplane keep the shared directory in step with their own registries, as their
//! connections take an agent, announce it, release it and withdraw it, in every order stateright can interleave them.
//!
//! The local steps run the real `Link` and `AgentRegistry`, one registry per hub. The directory entry, which
//! `et-hub-backplane` keeps in a `JetStream` KV bucket, is modelled as a state, a holding hub and a revision. An
//! announcement and a withdrawal are each the steps `NatsBackplane::announce_if` and `NatsBackplane::withdraw_unless`
//! take: read the entry, ask the hub's registry, then a compare-and-set at the revision read, retried from the read
//! when another write got there first. Each is an await, so each is a step of its own that any other connection's step
//! may come between. A connection's own steps run in order, as its task awaits them: it takes the agent, then
//! announces it, and only a connection that is not mid-announcement closes.
//!
//! The bound is one agent id, [`LOCAL`] connections on this hub and one on another, and [`MAX_STEPS`] steps in all:
//! enough for a takeover on this hub, a reclaim racing the displaced connection's withdrawal, two announcements landing
//! in the opposite order from the takes they follow, and a displaced connection's late announcement racing a claim on
//! the other hub. The earlier protocols are kept as [`Protocol`] variants, so the check is shown to find each defect
//! review found in them, and in the one it found itself: a connection displaced while its announcement was in flight
//! landed it after the connection that took over had closed and withdrawn, placing here an agent no connection held.
#![cfg(test)]

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr};

use edge_toolkit::ws::AgentConnectionState;
use edge_toolkit::ws_server::{AgentRecord, AgentRegistry, MessageRetention};
use et_ws_service::hub::{Link, Stamps};
use pretty_assertions::assert_eq;
use stateright::{Checker as _, Model, Path, Property};

const CLIENT_IP: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
/// The one agent id the connections take; every race here is between connections taking the same one.
const AGENT: &str = "a";
/// How many connections the model opens on this hub; the one after them is on the other hub.
const LOCAL: Session = 2;
/// The connection on the other hub.
const REMOTE: Session = LOCAL;
/// How many steps a run takes before the model stops it.
const MAX_STEPS: u32 = 26;
/// The property every protocol must keep.
const IN_STEP: &str = "at rest, the directory places the agent on the hub of the latest claim still held";

/// A connection's handle, which its hub's registry keeps for the agent it holds: its index in [`State::connections`].
type Session = u8;

/// How a connection announces the agent and withdraws it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Protocol {
    /// `NatsBackplane::announce_if` while the connection is current, and `NatsBackplane::withdraw_unless` on a close.
    Fenced,
    /// The one before it: an unconditional put, then `withdraw_unless` again when the put lands after a takeover here.
    Settling,
    /// An unconditional put, and on a close a withdrawal of any entry placing the agent on this hub, retried.
    HubOnly,
    /// An unconditional put, and on a close a compare-and-set at the revision that put wrote, not retried.
    OwnAnnouncement,
}

/// What a connection's read, check and write are for.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Purpose {
    /// Placing the agent on its hub, while the connection is still its current one there.
    Announce,
    /// Marking the agent disconnected, unless a connection on its hub holds it; the task goes on as `then` says.
    Withdraw { then: Then },
}

impl Purpose {
    /// Where the task goes once this is done.
    const fn done(self) -> Step {
        match self {
            Self::Announce => Step::Idle { holds: true },
            Self::Withdraw { then } => then.step(),
        }
    }
}

/// Where a connection's task goes once its withdrawal is done.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Then {
    /// Back to waiting for a frame: the withdrawal followed an announcement that landed after a takeover here.
    Wait,
    /// Closed: the withdrawal followed the socket closing.
    Close,
}

impl Then {
    const fn step(self) -> Step {
        match self {
            Self::Wait => Step::Idle { holds: true },
            Self::Close => Step::Closed,
        }
    }
}

/// Where one connection's task is.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Step {
    /// Not opened yet.
    Unopened,
    /// Open and waiting for a frame, holding the agent once it has taken it.
    Idle { holds: bool },
    /// It took the agent, and its unconditional put has yet to reach the directory.
    Putting,
    /// Its put landed, and it has yet to ask the registry whether it is still the agent's current connection.
    Settling,
    /// It has yet to read the entry for `op`.
    Reading { op: Purpose },
    /// It read the entry at `revision`, and has yet to ask the registry whether `op` goes ahead.
    Checking { op: Purpose, revision: u32 },
    /// Its compare-and-set at `revision` for `op` has yet to reach the directory.
    Writing { op: Purpose, revision: u32 },
    /// Closed; it takes no more steps.
    Closed,
}

impl Step {
    /// Whether the task is between the two halves of a step the directory must see, so the two may disagree.
    const fn in_flight(self) -> bool {
        matches!(
            self,
            Self::Putting | Self::Settling | Self::Reading { .. } | Self::Checking { .. } | Self::Writing { .. },
        )
    }
}

/// What the model knows of one connection.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Connection {
    step: Step,
    /// The revision its last put wrote, which only [`Protocol::OwnAnnouncement`] reads.
    ///
    /// Absent until it has put, and a connection that never put has no entry of its own to withdraw.
    announced: Option<u32>,
}

/// A hub: this one, which most connections are on, and one other.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Hub {
    This,
    Another,
}

impl Hub {
    const BOTH: [Self; 2] = [Self::This, Self::Another];

    const fn of_session(session: Session) -> Self {
        if session < LOCAL { Self::This } else { Self::Another }
    }

    const fn index(self) -> usize {
        match self {
            Self::This => 0,
            Self::Another => 1,
        }
    }

    const fn other(self) -> Self {
        match self {
            Self::This => Self::Another,
            Self::Another => Self::This,
        }
    }
}

/// The directory's entry for the agent.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Entry {
    hub: Hub,
    connected: bool,
    /// Bumped by every write, as a KV bucket's revision is.
    revision: u32,
}

/// The latest take of the agent on one hub.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
struct Claim {
    /// The step it was taken at, or 0 if it never was.
    since: u32,
    /// Whether the other hub held the agent at that moment, so the two claims overlapped and either may win.
    contested: bool,
}

/// A step of one connection.
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Open(Session),
    /// A connect frame naming [`AGENT`]: take it in the hub's registry, displacing whichever connection held it.
    Take(Session),
    Put(Session),
    /// After its put lands, a connection no longer current for the agent starts a withdrawal.
    Settle(Session),
    /// The socket closes: release the agent, and start a withdrawal if this connection was its current one.
    Close(Session),
    Read(Session),
    Check(Session),
    Write(Session),
}

/// Something a step saw, kept so a property can ask whether any step of the run saw it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Observed {
    /// A withdrawal marked the agent disconnected.
    Withdrawn,
    /// A withdrawal found the agent held by another connection on its hub, and left it.
    LeftHeld,
    /// An announcement found its connection displaced, and wrote nothing.
    LeftDisplaced,
    /// A compare-and-set lost to another write.
    Conflicted,
}

/// Each hub's registry records, the directory entry, and what the model tracks beside them.
#[derive(Clone, Debug)]
struct State {
    agents: [BTreeMap<String, AgentRecord<Session>>; 2],
    claims: [Claim; 2],
    connections: Vec<Connection>,
    /// Absent until a hub first announces the agent, as a KV key is.
    entry: Option<Entry>,
    steps: u32,
    observed: BTreeSet<Observed>,
}

impl State {
    /// Everything that tells two states apart.
    fn key(&self) -> impl Hash + Eq + '_ {
        let records: Vec<(usize, &String, Option<Session>, bool)> = self
            .agents
            .iter()
            .enumerate()
            .flat_map(|(hub, agents)| {
                agents
                    .iter()
                    .map(move |(id, record)| (hub, id, record.session, record.state == AgentConnectionState::Connected))
            })
            .collect();
        (
            records,
            self.claims,
            &self.connections,
            self.entry,
            self.steps,
            &self.observed,
        )
    }

    fn step_mut(&mut self, session: Session) -> &mut Step {
        &mut self.connections[usize::from(session)].step
    }

    /// The entry's revision, 0 while there is none, which only a create replaces.
    fn revision(&self) -> u32 {
        self.entry.map_or(0, |entry| entry.revision)
    }

    /// Whether a connection on `hub` holds the agent.
    fn holds(&self, hub: Hub) -> bool {
        self.agents[hub.index()]
            .get(AGENT)
            .is_some_and(|record| record.session.is_some())
    }

    /// Whether every connection is at rest, so the directory has had every write the registries call for.
    fn at_rest(&self) -> bool {
        self.connections.iter().all(|connection| !connection.step.in_flight())
    }

    /// Whether the directory places the agent only on a hub holding it, and on the latest claim still held.
    ///
    /// When the two hubs' claims overlapped, either may be the one placed: each hub announces only while its own
    /// connection is current, and neither can see the other's.
    fn in_step(&self) -> bool {
        let placed = self.entry.filter(|entry| entry.connected).map(|entry| entry.hub);
        if placed.is_some_and(|hub| !self.holds(hub)) {
            return false;
        }
        Hub::BOTH.into_iter().all(|hub| {
            let claim = self.claims[hub.index()];
            let other = hub.other();
            let latest = !self.holds(other) && !claim.contested && self.claims[other.index()].since < claim.since;
            !self.holds(hub) || !latest || placed == Some(hub)
        })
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

/// Stamps for a connect that always names its id, so the fresh id it is handed goes unused.
struct Unused;

impl Stamps for Unused {
    fn new_id(&mut self) -> String {
        "unused".to_owned()
    }

    fn now(&mut self) -> String {
        "2026-12-09T00:00:00Z".to_owned()
    }
}

/// Two hubs' connections and their shared directory entry, each following `protocol`.
struct DirectoryModel {
    protocol: Protocol,
}

impl DirectoryModel {
    /// The link of connection `session`, holding [`AGENT`] when `holds`.
    fn link(session: Session, holds: bool) -> Link<Session> {
        let mut link = Link::new(CLIENT_IP, session, MessageRetention::All);
        if holds {
            let _taken = link.connect(&AgentRegistry::default(), Some(AGENT.to_owned()), &mut Unused);
        }
        link
    }

    /// Connection `session` takes the agent in its hub's registry, and starts announcing it.
    fn take(&self, state: &mut State, registry: &AgentRegistry<Session>, session: Session) {
        let hub = Hub::of_session(session);
        let mut link = Self::link(session, false);
        let _taken = link.connect(registry, Some(AGENT.to_owned()), &mut Unused);
        state.claims[hub.index()] = Claim {
            since: state.steps,
            contested: state.holds(hub.other()),
        };
        *state.step_mut(session) = if self.protocol == Protocol::Fenced {
            Step::Reading { op: Purpose::Announce }
        } else {
            Step::Putting
        };
    }

    /// Connection `session`'s unconditional put reaches the directory, placing the agent on its hub.
    fn put(&self, state: &mut State, session: Session) {
        let revision = state.revision().saturating_add(1);
        state.entry = Some(Entry {
            hub: Hub::of_session(session),
            connected: true,
            revision,
        });
        let connection = &mut state.connections[usize::from(session)];
        connection.announced = Some(revision);
        connection.step = if self.protocol == Protocol::Settling {
            Step::Settling
        } else {
            Step::Idle { holds: true }
        };
    }

    /// Connection `session`'s socket closes: it releases the agent, withdrawing it if it was the current connection.
    #[expect(
        clippy::single_call_fn,
        reason = "one action's step, named beside the other steps of a connection",
    )]
    fn close(state: &mut State, registry: &AgentRegistry<Session>, session: Session) {
        let Step::Idle { holds } = *state.step_mut(session) else {
            return;
        };
        let was_current = Self::link(session, holds).release(registry, &|current| *current == session);
        *state.step_mut(session) = if was_current {
            Step::Reading {
                op: Purpose::Withdraw { then: Then::Close },
            }
        } else {
            Step::Closed
        };
    }

    /// Connection `session` reads the entry, and goes on to the step `protocol` takes next.
    fn read(&self, state: &mut State, session: Session) {
        let Step::Reading { op } = *state.step_mut(session) else {
            return;
        };
        let revision = state.revision();
        let placed_here = state
            .entry
            .is_some_and(|entry| entry.connected && entry.hub == Hub::of_session(session));
        let announced = state.connections[usize::from(session)].announced;
        let next = match op {
            Purpose::Announce => Step::Checking { op, revision },
            Purpose::Withdraw { .. } if !placed_here => op.done(),
            Purpose::Withdraw { .. } => match self.protocol {
                Protocol::Fenced | Protocol::Settling => Step::Checking { op, revision },
                Protocol::HubOnly => Step::Writing { op, revision },
                Protocol::OwnAnnouncement => {
                    announced.map_or_else(|| op.done(), |revision| Step::Writing { op, revision })
                }
            },
        };
        *state.step_mut(session) = next;
    }

    /// Connection `session` asks its hub's registry whether its announcement or withdrawal goes ahead.
    #[expect(
        clippy::single_call_fn,
        reason = "one action's step, named beside the other steps of a connection",
    )]
    fn check(state: &mut State, registry: &AgentRegistry<Session>, session: Session) {
        let Step::Checking { op, revision } = *state.step_mut(session) else {
            return;
        };
        let holder = registry.agent_session(AGENT);
        let ahead = match op {
            Purpose::Announce => holder == Some(session),
            Purpose::Withdraw { .. } => holder.is_none(),
        };
        if !ahead {
            let seen = match op {
                Purpose::Announce => Observed::LeftDisplaced,
                Purpose::Withdraw { .. } => Observed::LeftHeld,
            };
            let _new = state.observed.insert(seen);
        }
        *state.step_mut(session) = if ahead {
            Step::Writing { op, revision }
        } else {
            op.done()
        };
    }

    /// Connection `session`'s compare-and-set reaches the directory.
    fn write(&self, state: &mut State, session: Session) {
        let Step::Writing { op, revision } = *state.step_mut(session) else {
            return;
        };
        if state.revision() == revision {
            state.entry = Some(Entry {
                hub: Hub::of_session(session),
                connected: op == Purpose::Announce,
                revision: revision.saturating_add(1),
            });
            if op != Purpose::Announce {
                let _new = state.observed.insert(Observed::Withdrawn);
            }
            *state.step_mut(session) = op.done();
        } else {
            let _new = state.observed.insert(Observed::Conflicted);
            *state.step_mut(session) = if self.protocol == Protocol::OwnAnnouncement {
                op.done()
            } else {
                Step::Reading { op }
            };
        }
    }
}

impl Model for DirectoryModel {
    type Action = Action;
    type State = State;

    fn init_states(&self) -> Vec<State> {
        let connection = Connection {
            step: Step::Unopened,
            announced: None,
        };
        vec![State {
            agents: [BTreeMap::new(), BTreeMap::new()],
            claims: [Claim::default(); 2],
            connections: vec![connection; usize::from(REMOTE) + 1],
            entry: None,
            steps: 0,
            observed: BTreeSet::new(),
        }]
    }

    fn actions(&self, state: &State, actions: &mut Vec<Action>) {
        if state.steps >= MAX_STEPS {
            return;
        }
        for (session, connection) in (0..=REMOTE).zip(&state.connections) {
            actions.extend(match connection.step {
                Step::Unopened => vec![Action::Open(session)],
                Step::Idle { .. } => vec![Action::Take(session), Action::Close(session)],
                Step::Putting => vec![Action::Put(session)],
                Step::Settling => vec![Action::Settle(session)],
                Step::Reading { .. } => vec![Action::Read(session)],
                Step::Checking { .. } => vec![Action::Check(session)],
                Step::Writing { .. } => vec![Action::Write(session)],
                Step::Closed => vec![],
            });
        }
    }

    fn next_state(&self, last_state: &State, action: Action) -> Option<State> {
        let mut state = last_state.clone();
        state.steps = state.steps.saturating_add(1);
        let (Action::Open(session)
        | Action::Take(session)
        | Action::Put(session)
        | Action::Settle(session)
        | Action::Close(session)
        | Action::Read(session)
        | Action::Check(session)
        | Action::Write(session)) = action;
        let hub = Hub::of_session(session).index();
        let registry = AgentRegistry::from_agents(state.agents[hub].clone());
        match action {
            Action::Open(_) => *state.step_mut(session) = Step::Idle { holds: false },
            Action::Take(_) => self.take(&mut state, &registry, session),
            Action::Put(_) => self.put(&mut state, session),
            Action::Settle(_) => {
                *state.step_mut(session) = if registry.agent_session(AGENT) == Some(session) {
                    Step::Idle { holds: true }
                } else {
                    Step::Reading {
                        op: Purpose::Withdraw { then: Then::Wait },
                    }
                };
            }
            Action::Close(_) => Self::close(&mut state, &registry, session),
            Action::Read(_) => self.read(&mut state, session),
            Action::Check(_) => Self::check(&mut state, &registry, session),
            Action::Write(_) => self.write(&mut state, session),
        }
        state.agents[hub].clone_from(&registry.agents.lock().unwrap());
        Some(state)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(IN_STEP, |_, state: &State| !state.at_rest() || state.in_step()),
            Property::sometimes("a withdrawal marks the agent disconnected", |_, state: &State| {
                state.observed.contains(&Observed::Withdrawn)
            }),
            Property::sometimes("a withdrawal leaves an agent held on its hub", |_, state: &State| {
                state.observed.contains(&Observed::LeftHeld)
            }),
            Property::sometimes("a compare-and-set loses to another write", |_, state: &State| {
                state.observed.contains(&Observed::Conflicted)
            }),
            Property::sometimes("the other hub's claim is placed", |_, state: &State| {
                state
                    .entry
                    .is_some_and(|entry| entry.connected && entry.hub == Hub::Another)
            }),
        ]
    }
}

/// The run's last state after `actions`, under `protocol`.
fn replay(protocol: Protocol, actions: &[Action]) -> State {
    let model = DirectoryModel { protocol };
    let init = model.init_states().remove(0);
    Path::from_actions(&model, init, actions).unwrap().last_state().clone()
}

/// Assert that `actions` under `protocol` come to rest with the directory out of step, which [`IN_STEP`] forbids.
fn breaks_the_property(protocol: Protocol, actions: &[Action]) {
    let last = replay(protocol, actions);
    assert!(last.at_rest());
    assert!(!last.in_step());
}

#[test]
fn the_directory_follows_the_latest_claim() {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    DirectoryModel {
        protocol: Protocol::Fenced,
    }
    .checker()
    .threads(threads)
    .spawn_bfs()
    .join()
    .assert_properties();
}

/// A connection displaced before its announcement is written writes nothing, whoever has the agent by then.
#[test]
fn a_displaced_connection_announces_nothing() {
    use Action::{Check, Close, Open, Read, Take, Write};

    // The connection that took over has closed and withdrawn it.
    let actions = [
        Open(0),
        Open(1),
        Take(1),
        Take(0),
        Read(0),
        Check(0),
        Write(0),
        Close(0),
        Read(0),
        Check(0),
        Write(0),
        Read(1),
        Check(1),
    ];
    let last = replay(Protocol::Fenced, &actions);
    assert!(last.at_rest());
    assert!(last.in_step());
    assert!(last.observed.contains(&Observed::LeftDisplaced));

    // The agent has since connected to the other hub, which keeps it.
    let actions = [
        Open(0),
        Open(1),
        Take(0),
        Take(1),
        Read(1),
        Check(1),
        Write(1),
        Close(1),
        Read(1),
        Check(1),
        Write(1),
        Open(REMOTE),
        Take(REMOTE),
        Read(REMOTE),
        Check(REMOTE),
        Write(REMOTE),
        Read(0),
        Check(0),
    ];
    let last = replay(Protocol::Fenced, &actions);
    assert!(last.at_rest());
    assert!(last.in_step());
    assert_eq!(last.entry.map(|entry| entry.hub), Some(Hub::Another));
}

/// A displaced connection's late put replaces the other hub's claim, and settling it then marks that agent gone.
#[test]
fn settling_a_late_put_marks_the_other_hubs_agent_gone() {
    use Action::{Check, Close, Open, Put, Read, Settle, Take, Write};

    let actions = [
        Open(0),
        Open(1),
        Take(0),
        Take(1),
        Put(1),
        Settle(1),
        Close(1),
        Read(1),
        Check(1),
        Write(1),
        Open(REMOTE),
        Take(REMOTE),
        Put(REMOTE),
        Settle(REMOTE),
        Put(0),
        Settle(0),
        Read(0),
        Check(0),
        Write(0),
    ];
    breaks_the_property(Protocol::Settling, &actions);
}

/// A displaced connection whose withdrawal is in flight when the agent is reclaimed here marks the reclaim gone.
#[test]
fn withdrawing_whatever_this_hub_holds_marks_a_reclaimed_agent_gone() {
    use Action::{Close, Open, Put, Read, Take, Write};

    let actions = [
        Open(0),
        Open(1),
        Take(0),
        Put(0),
        Take(1),
        Put(1),
        Close(1),
        Read(1),
        Take(0),
        Put(0),
        Write(1),
        Read(1),
        Write(1),
    ];
    breaks_the_property(Protocol::HubOnly, &actions);
}

/// Two takes whose puts land in the other order leave the last close withdrawing a revision since replaced.
#[test]
fn withdrawing_only_a_connections_own_announcement_leaves_a_gone_agent_connected() {
    use Action::{Close, Open, Put, Read, Take, Write};

    let actions = [
        Open(0),
        Open(1),
        Take(0),
        Take(1),
        Put(1),
        Put(0),
        Close(0),
        Close(1),
        Read(1),
        Write(1),
    ];
    breaks_the_property(Protocol::OwnAnnouncement, &actions);
}
