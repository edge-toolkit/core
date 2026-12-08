//! A model check of how a hub on a NATS backplane keeps the shared directory in step with its own registry, as its
//! connections take an agent, announce it, release it and withdraw it, in every order stateright can interleave them.
//!
//! The local steps run the real `Link` and `AgentRegistry`. The directory entry, which `et-hub-backplane` keeps in a
//! `JetStream` KV bucket, is modelled as a state, a holding hub and a revision, and the withdrawal as the steps
//! `NatsBackplane::withdraw_unless` takes: read the entry, ask whether a connection here still holds the agent, then a
//! compare-and-set at the revision read, retried from the read when another write got there first. Each of those is
//! an await, so each is a step of its own that any other connection's step may come between. A connection's own steps
//! run in order, as its task awaits them: it takes the agent, then announces it, and only a connection that is not
//! mid-announcement closes.
//!
//! The bound is one agent id, three connections, one takeover by another hub and [`MAX_STEPS`] steps in all: enough
//! for a takeover on this hub, a reclaim racing the displaced connection's withdrawal, and two announcements landing
//! in the opposite order from the takes they follow. The earlier withdrawals are kept as [`Withdrawal`] variants, so
//! the check is shown to find each of the defects review found in them. It found one more, which review had not: a
//! connection displaced while its announcement was in flight landed it after the connection that took over had closed
//! and withdrawn, leaving the directory placing here an agent no connection held; that is what [`Action::Settle`] does.
#![cfg(test)]

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr};

use edge_toolkit::ws::AgentConnectionState;
use edge_toolkit::ws_server::{AgentRecord, AgentRegistry, MessageRetention};
use et_ws_service::hub::{Link, Stamps};
use stateright::{Checker as _, Model, Path, Property};

const CLIENT_IP: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
/// The one agent id the connections take; every race here is between connections taking the same one.
const AGENT: &str = "a";
/// How many connections the model opens over its run.
const CONNECTIONS: Session = 3;
/// How many steps a run takes before the model stops it.
const MAX_STEPS: u32 = 22;
/// The property every withdrawal must keep.
const IN_STEP: &str = "at rest, the directory places the agent here exactly when a connection here holds it";

/// A connection's handle, which the registry keeps for the agent it holds: its index in [`State::connections`].
type Session = u8;

/// How a connection withdraws the agent from the directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Withdrawal {
    /// `NatsBackplane::withdraw_unless`, asking the registry whether a connection here holds the agent.
    ///
    /// It runs on a close, and after an announcement that lands once the connection is no longer the agent's current
    /// one.
    UnlessHeldHere,
    /// The withdrawal before it, on a close only: any entry placing the agent on this hub, retried on a conflict.
    HubOnly,
    /// On a close only, a compare-and-set at the revision this connection's own last announcement wrote, not retried.
    OwnAnnouncement,
}

impl Withdrawal {
    /// Whether a connection asks, once its announcement has landed, whether it is still the agent's current one.
    fn settles(self) -> bool {
        self == Self::UnlessHeldHere
    }
}

/// Where one connection's task is.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Step {
    /// Not opened yet.
    Unopened,
    /// Open and waiting for a frame, holding the agent once it has taken it.
    Idle { holds: bool },
    /// It took the agent in the registry, and its announcement has yet to reach the directory.
    Announcing,
    /// Its announcement landed, and it has yet to ask the registry whether it is still the agent's current connection.
    Settling,
    /// Its withdrawal has yet to read the entry.
    Reading { then: Then },
    /// Its withdrawal read an entry placing the agent here at `revision`, and has yet to ask the registry.
    Checking { revision: u32, then: Then },
    /// Its withdrawal's compare-and-set at `revision` has yet to reach the directory.
    Writing { revision: u32, then: Then },
    /// Closed; it takes no more steps.
    Closed,
}

impl Step {
    /// Whether the task is between the two halves of a step the directory must see, so the two may disagree.
    const fn in_flight(self) -> bool {
        matches!(
            self,
            Self::Announcing | Self::Settling | Self::Reading { .. } | Self::Checking { .. } | Self::Writing { .. },
        )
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

/// What the model knows of one connection.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Connection {
    step: Step,
    /// The revision its last announcement wrote, which only [`Withdrawal::OwnAnnouncement`] reads.
    ///
    /// Absent until it has announced, and a connection that never announced has no entry of its own to withdraw.
    announced: Option<u32>,
}

/// Which hub the directory entry places the agent on.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Hub {
    This,
    Another,
}

/// The directory's entry for the agent.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Entry {
    hub: Hub,
    connected: bool,
    /// Bumped by every write, as a KV bucket's revision is.
    revision: u32,
}

/// A step of one connection, or of the hub beside this one.
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Open(Session),
    /// A connect frame naming [`AGENT`]: take it in the registry, displacing whichever connection held it.
    Take(Session),
    Announce(Session),
    /// After its announcement lands, a connection no longer current for the agent starts a withdrawal.
    Settle(Session),
    /// The socket closes: release the agent, and start a withdrawal if this connection was its current one.
    Close(Session),
    Read(Session),
    Check(Session),
    Write(Session),
    /// The agent connects to another hub, which announces it there.
    TakeOver,
}

/// Something a step saw, kept so a property can ask whether any step of the run saw it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Observed {
    /// A withdrawal marked the agent disconnected.
    Withdrawn,
    /// A withdrawal found the agent held by another connection here, and left it.
    LeftHeld,
    /// A withdrawal's compare-and-set lost to another write.
    Conflicted,
}

/// The registry's records, the directory entry, and what the model tracks beside them.
#[derive(Clone, Debug)]
struct State {
    agents: BTreeMap<String, AgentRecord<Session>>,
    connections: Vec<Connection>,
    /// Absent until a hub first announces the agent, as a KV key is.
    entry: Option<Entry>,
    taken_over: bool,
    steps: u32,
    observed: BTreeSet<Observed>,
}

impl State {
    /// Everything that tells two states apart.
    fn key(&self) -> impl Hash + Eq + '_ {
        let records: Vec<(&String, Option<Session>, bool)> = self
            .agents
            .iter()
            .map(|(id, record)| (id, record.session, record.state == AgentConnectionState::Connected))
            .collect();
        (
            records,
            &self.connections,
            self.entry,
            self.taken_over,
            self.steps,
            &self.observed,
        )
    }

    fn step_mut(&mut self, session: Session) -> &mut Step {
        &mut self.connections[usize::from(session)].step
    }

    /// The next revision of the entry, as the bucket numbers every write.
    fn next_revision(&self) -> u32 {
        self.entry.map_or(1, |entry| entry.revision.saturating_add(1))
    }

    /// Whether every connection is at rest, so the directory has had every write the registry's state calls for.
    fn at_rest(&self) -> bool {
        self.connections.iter().all(|connection| !connection.step.in_flight())
    }

    /// Whether the directory places the agent here exactly when the registry gives it a session.
    fn in_step(&self) -> bool {
        let held = self.agents.get(AGENT).is_some_and(|record| record.session.is_some());
        match self.entry {
            None => !held,
            Some(Entry {
                hub: Hub::This,
                connected,
                ..
            }) => connected == held,
            Some(Entry { hub: Hub::Another, .. }) => true,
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

/// One hub's connections and its directory entry, withdrawing as `withdrawal` says.
struct DirectoryModel {
    withdrawal: Withdrawal,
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

    /// Connection `session`'s announcement reaches the directory, placing the agent here.
    fn announce(&self, state: &mut State, session: Session) {
        let revision = state.next_revision();
        state.entry = Some(Entry {
            hub: Hub::This,
            connected: true,
            revision,
        });
        let connection = &mut state.connections[usize::from(session)];
        connection.announced = Some(revision);
        connection.step = if self.withdrawal.settles() {
            Step::Settling
        } else {
            Step::Idle { holds: true }
        };
    }

    /// Connection `session`'s socket closes: it releases the agent, withdrawing it if it was the current connection.
    #[expect(
        clippy::single_call_fn,
        reason = "one action's step, named beside the other steps of a connection"
    )]
    fn close(state: &mut State, registry: &AgentRegistry<Session>, session: Session) {
        let Step::Idle { holds } = *state.step_mut(session) else {
            return;
        };
        let was_current = Self::link(session, holds).release(registry, &|current| *current == session);
        *state.step_mut(session) = if was_current {
            Step::Reading { then: Then::Close }
        } else {
            Step::Closed
        };
    }

    /// Connection `session`'s withdrawal asks the registry whether a connection here holds the agent.
    #[expect(
        clippy::single_call_fn,
        reason = "one action's step, named beside the other steps of a connection"
    )]
    fn check(state: &mut State, registry: &AgentRegistry<Session>, session: Session) {
        let Step::Checking { revision, then } = *state.step_mut(session) else {
            return;
        };
        if registry.agent_session(AGENT).is_some() {
            let _new = state.observed.insert(Observed::LeftHeld);
            *state.step_mut(session) = then.step();
        } else {
            *state.step_mut(session) = Step::Writing { revision, then };
        }
    }

    /// Connection `session`'s withdrawal reads the entry, and goes on to the step `withdrawal` takes next.
    fn read(&self, state: &mut State, session: Session) {
        let Step::Reading { then } = *state.step_mut(session) else {
            return;
        };
        let announced = state.connections[usize::from(session)].announced;
        let next = match (self.withdrawal, state.entry) {
            (_, None | Some(Entry { hub: Hub::Another, .. } | Entry { connected: false, .. })) => then.step(),
            (Withdrawal::UnlessHeldHere, Some(entry)) => Step::Checking {
                revision: entry.revision,
                then,
            },
            (Withdrawal::HubOnly, Some(entry)) => Step::Writing {
                revision: entry.revision,
                then,
            },
            (Withdrawal::OwnAnnouncement, Some(_)) => {
                announced.map_or_else(|| then.step(), |revision| Step::Writing { revision, then })
            }
        };
        *state.step_mut(session) = next;
    }

    /// Connection `session`'s withdrawal's compare-and-set reaches the directory.
    fn write(&self, state: &mut State, session: Session) {
        let Step::Writing { revision, then } = *state.step_mut(session) else {
            return;
        };
        let next_revision = state.next_revision();
        match &mut state.entry {
            Some(entry) if entry.revision == revision => {
                entry.connected = false;
                entry.revision = next_revision;
                let _new = state.observed.insert(Observed::Withdrawn);
                *state.step_mut(session) = then.step();
            }
            Some(_) | None => {
                let _new = state.observed.insert(Observed::Conflicted);
                *state.step_mut(session) = match self.withdrawal {
                    Withdrawal::UnlessHeldHere | Withdrawal::HubOnly => Step::Reading { then },
                    Withdrawal::OwnAnnouncement => then.step(),
                };
            }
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
            agents: BTreeMap::new(),
            connections: vec![connection; usize::from(CONNECTIONS)],
            entry: None,
            taken_over: false,
            steps: 0,
            observed: BTreeSet::new(),
        }]
    }

    fn actions(&self, state: &State, actions: &mut Vec<Action>) {
        if state.steps >= MAX_STEPS {
            return;
        }
        if !state.taken_over {
            actions.push(Action::TakeOver);
        }
        for (session, connection) in (0..CONNECTIONS).zip(&state.connections) {
            actions.extend(match connection.step {
                Step::Unopened => vec![Action::Open(session)],
                Step::Idle { .. } => vec![Action::Take(session), Action::Close(session)],
                Step::Announcing => vec![Action::Announce(session)],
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
        let registry = AgentRegistry::from_agents(state.agents.clone());
        match action {
            Action::Open(session) => *state.step_mut(session) = Step::Idle { holds: false },
            Action::Take(session) => {
                let mut link = Self::link(session, false);
                let _taken = link.connect(&registry, Some(AGENT.to_owned()), &mut Unused);
                *state.step_mut(session) = Step::Announcing;
            }
            Action::Announce(session) => self.announce(&mut state, session),
            Action::Settle(session) => {
                let current = registry.agent_session(AGENT) == Some(session);
                *state.step_mut(session) = if current {
                    Step::Idle { holds: true }
                } else {
                    Step::Reading { then: Then::Wait }
                };
            }
            Action::Close(session) => Self::close(&mut state, &registry, session),
            Action::Read(session) => self.read(&mut state, session),
            Action::Check(session) => Self::check(&mut state, &registry, session),
            Action::Write(session) => self.write(&mut state, session),
            Action::TakeOver => {
                state.entry = Some(Entry {
                    hub: Hub::Another,
                    connected: true,
                    revision: state.next_revision(),
                });
                state.taken_over = true;
            }
        }
        state.agents.clone_from(&registry.agents.lock().unwrap());
        Some(state)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(IN_STEP, |_, state: &State| !state.at_rest() || state.in_step()),
            Property::sometimes("a withdrawal marks the agent disconnected", |_, state: &State| {
                state.observed.contains(&Observed::Withdrawn)
            }),
            Property::sometimes("a withdrawal leaves an agent held here", |_, state: &State| {
                state.observed.contains(&Observed::LeftHeld)
            }),
            Property::sometimes("a withdrawal loses its compare-and-set", |_, state: &State| {
                state.observed.contains(&Observed::Conflicted)
            }),
        ]
    }
}

#[test]
fn the_directory_stays_in_step_with_the_registry() {
    DirectoryModel {
        withdrawal: Withdrawal::UnlessHeldHere,
    }
    .checker()
    .spawn_bfs()
    .join()
    .assert_properties();
}

/// A connection displaced while its announcement is in flight lands it after the one that took over has withdrawn.
///
/// Without [`Action::Settle`] this run ends with the directory placing on this hub an agent no connection here holds.
#[test]
fn a_late_announcement_from_a_displaced_connection_is_withdrawn() {
    let model = DirectoryModel {
        withdrawal: Withdrawal::UnlessHeldHere,
    };
    let actions = [
        Action::Open(0),
        Action::Open(1),
        Action::Take(1),
        Action::Take(0),
        Action::Announce(0),
        Action::Settle(0),
        Action::Close(0),
        Action::Read(0),
        Action::Check(0),
        Action::Write(0),
        Action::Announce(1),
        Action::Settle(1),
        Action::Read(1),
        Action::Check(1),
        Action::Write(1),
    ];
    let init = model.init_states().remove(0);
    let path = Path::from_actions(&model, init, &actions).unwrap();
    let last = path.last_state();
    assert!(last.at_rest());
    assert!(last.in_step());
    assert!(last.observed.contains(&Observed::Withdrawn));
}

/// A displaced connection whose withdrawal is in flight when the agent is reclaimed here marks the reclaim gone.
#[test]
fn withdrawing_whatever_this_hub_holds_marks_a_reclaimed_agent_gone() {
    let checker = DirectoryModel {
        withdrawal: Withdrawal::HubOnly,
    }
    .checker()
    .spawn_bfs()
    .join();
    let path = vec![
        Action::Open(0),
        Action::Open(1),
        Action::Take(0),
        Action::Announce(0),
        Action::Take(1),
        Action::Announce(1),
        Action::Close(1),
        Action::Read(1),
        Action::Take(0),
        Action::Announce(0),
        Action::Write(1),
        Action::Read(1),
        Action::Write(1),
    ];
    checker.assert_discovery(IN_STEP, path);
}

/// Two takes whose announcements land in the other order leave the last close withdrawing a revision since replaced.
#[test]
fn withdrawing_only_a_connections_own_announcement_leaves_a_gone_agent_connected() {
    let checker = DirectoryModel {
        withdrawal: Withdrawal::OwnAnnouncement,
    }
    .checker()
    .spawn_bfs()
    .join();
    let path = vec![
        Action::Open(0),
        Action::Open(1),
        Action::Take(0),
        Action::Take(1),
        Action::Announce(1),
        Action::Announce(0),
        Action::Close(0),
        Action::Close(1),
        Action::Read(1),
        Action::Write(1),
    ];
    checker.assert_discovery(IN_STEP, path);
}
