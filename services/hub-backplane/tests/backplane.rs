//! The NATS backplane against a real broker: directory, mailbox, blocklist, delivery fabric, config parsing and
//! failure reports.
#![cfg(test)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use async_nats::HeaderMap;
use bytes::Bytes;
use edge_toolkit::ws::AgentConnectionState;
use edge_toolkit::ws_server::{MessageRetention, PendingDirectMessage};
use et_hub_backplane::{Backplane, BackplaneConfig, BackplaneError, Frame, Inbound, NatsBackplane, Presence};
use et_test_nats::NatsServer;
use futures_util::{Stream, StreamExt as _};
use pretty_assertions::assert_eq;
use pretty_assertions::assert_ne;

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const NEWEST: MessageRetention = MessageRetention::LatestPerSender;

fn pending(message_id: &str, from: &str) -> PendingDirectMessage {
    PendingDirectMessage::new(
        message_id.to_owned(),
        from.to_owned(),
        "2026-10-19T00:00:00Z".to_owned(),
        serde_json::json!({"n": message_id}),
    )
}

fn ids(messages: Vec<PendingDirectMessage>) -> Vec<String> {
    messages.into_iter().map(|message| message.message_id).collect()
}

/// The next inbound frame, failing the test if none arrives within five seconds.
async fn next_inbound(stream: &mut (impl Stream<Item = Inbound> + Unpin)) -> Inbound {
    tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
}

/// A raw client and the KV bucket `bucket`, for writing records the backplane itself never would.
async fn raw_bucket(server: &NatsServer, bucket: &str) -> async_nats::jetstream::kv::Store {
    let client = async_nats::connect(server.url()).await.unwrap();
    async_nats::jetstream::new(client).get_key_value(bucket).await.unwrap()
}

#[test]
fn config_names_local_or_a_nats_url() {
    assert_eq!("local".parse::<BackplaneConfig>().unwrap(), BackplaneConfig::Local);
    assert_eq!(
        "nats://h:4222".parse::<BackplaneConfig>().unwrap(),
        BackplaneConfig::Nats("nats://h:4222".to_owned()),
    );
    assert_eq!(
        "tls://h:4222".parse::<BackplaneConfig>().unwrap(),
        BackplaneConfig::Nats("tls://h:4222".to_owned()),
    );
    assert!(matches!(
        "redis://h".parse::<BackplaneConfig>(),
        Err(BackplaneError::UnrecognisedConfig(value)) if value == "redis://h",
    ));
    assert_eq!(BackplaneConfig::default(), BackplaneConfig::Local);

    let parsed: BackplaneConfig = serde_json::from_str(r#""nats://h:1""#).unwrap();
    assert_eq!(parsed, BackplaneConfig::Nats("nats://h:1".to_owned()));
    let error = serde_json::from_str::<BackplaneConfig>(r#""bogus""#).unwrap_err();
    assert!(error.to_string().contains("bogus"));
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_local_backplane_knows_nobody() {
    let backplane = Backplane::connect(&BackplaneConfig::Local).await.unwrap();
    assert!(matches!(backplane, Backplane::Local));
    assert_eq!(backplane.presence("anyone").await.unwrap(), Presence::Unknown);
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn an_unreachable_broker_fails_to_connect_naming_its_url() {
    let url = format!("nats://127.0.0.1:{}", et_test_helpers::reserve_port());
    let error = Backplane::connect(&BackplaneConfig::Nats(url.clone()))
        .await
        .unwrap_err();
    assert!(matches!(&error, BackplaneError::Connect { url: named, .. } if *named == url));
    assert!(error.to_string().contains(&url));
}

#[test]
fn credentials_never_reach_debug_output_or_error_text() {
    // A server list, as NATS takes one; joined here so the link checker sees each URL whole rather than one unparsable.
    let servers = ["nats://hub:s3cret@a:4222", "tls://b:4223/path"].join(",");
    let shown = ["nats://***@a:4222", "tls://b:4223/path"].join(",");
    let config = BackplaneConfig::Nats(servers);
    assert_eq!(format!("{config:?}"), format!("Nats({shown:?})"));
    assert_eq!(format!("{:?}", BackplaneConfig::Local), "Local");

    let error = "redis://hub:s3cret@a".parse::<BackplaneConfig>().unwrap_err();
    assert_eq!(
        error.to_string(),
        r#"backplane "redis://***@a" is neither `local` nor a nats:// or tls:// URL"#,
    );
    let schemeless = "hub:s3cret@a".parse::<BackplaneConfig>().unwrap_err();
    assert_eq!(
        schemeless.to_string(),
        r#"backplane "***@a" is neither `local` nor a nats:// or tls:// URL"#,
    );
    let plain = "redis://a".parse::<BackplaneConfig>().unwrap_err();
    assert_eq!(
        plain.to_string(),
        r#"backplane "redis://a" is neither `local` nor a nats:// or tls:// URL"#,
    );
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_failed_connection_names_the_server_but_not_its_credentials() {
    let port = et_test_helpers::reserve_port();
    let url = format!("nats://hub:s3cret@127.0.0.1:{port}");
    let error = Backplane::connect(&BackplaneConfig::Nats(url)).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("failed to connect to NATS at nats://***@127.0.0.1:{port}"),
    );
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn the_directory_follows_an_agent_across_hubs() {
    let server = NatsServer::start();
    let first = NatsBackplane::connect(&server.url()).await.unwrap();
    let second = NatsBackplane::connect(&server.url()).await.unwrap();
    assert_ne!(first.hub_id(), second.hub_id());

    assert_eq!(first.presence("a.b").await.unwrap(), Presence::Unknown);
    first.announce("a.b", LOOPBACK).await.unwrap();
    let on_first = Presence::Connected {
        hub_id: first.hub_id().to_owned(),
        last_known_ip: LOOPBACK,
    };
    assert_eq!(second.presence("a.b").await.unwrap(), on_first);

    // The agent reconnects to the second hub; the first hub's late close must leave it there.
    second.announce("a.b", LOOPBACK).await.unwrap();
    first.withdraw("a.b").await.unwrap();
    let on_second = Presence::Connected {
        hub_id: second.hub_id().to_owned(),
        last_known_ip: LOOPBACK,
    };
    assert_eq!(first.presence("a.b").await.unwrap(), on_second);

    second.withdraw("a.b").await.unwrap();
    assert_eq!(first.presence("a.b").await.unwrap(), Presence::Disconnected);
    // Withdrawing again, or withdrawing an agent nobody registered, changes nothing.
    second.withdraw("a.b").await.unwrap();
    second.withdraw("ghost").await.unwrap();
    assert_eq!(first.presence("ghost").await.unwrap(), Presence::Unknown);

    first.announce("z", LOOPBACK).await.unwrap();
    let listed = second.list_agents().await.unwrap();
    let ids = listed.iter().map(|agent| agent.agent_id.as_str()).collect::<Vec<_>>();
    assert_eq!(ids, ["a.b", "z"]);
    assert_eq!(listed[0].state, AgentConnectionState::Disconnected);
    assert_eq!(listed[1].state, AgentConnectionState::Connected);

    let z_on_first = Presence::Connected {
        hub_id: first.hub_id().to_owned(),
        last_known_ip: LOOPBACK,
    };
    let backplane = Backplane::Nats(Box::new(first));
    assert_eq!(backplane.presence("z").await.unwrap(), z_on_first);
    assert_eq!(backplane.presence("ghost").await.unwrap(), Presence::Unknown);
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_withdrawal_leaves_an_agent_another_connection_on_the_hub_holds() {
    let server = NatsServer::start();
    let hub = NatsBackplane::connect(&server.url()).await.unwrap();
    let other = NatsBackplane::connect(&server.url()).await.unwrap();
    let on_hub = Presence::Connected {
        hub_id: hub.hub_id().to_owned(),
        last_known_ip: LOOPBACK,
    };

    // Two sockets here took `a`, announcing in either order; one closing while the other holds it changes nothing.
    hub.announce("a", LOOPBACK).await.unwrap();
    hub.announce("a", LOOPBACK).await.unwrap();
    hub.withdraw_unless("a", || true).await.unwrap();
    assert_eq!(hub.presence("a").await.unwrap(), on_hub);
    // The last of them closing withdraws it, whichever announcement the entry holds.
    hub.withdraw_unless("a", || false).await.unwrap();
    assert_eq!(hub.presence("a").await.unwrap(), Presence::Disconnected);

    // Another hub taking the agent between the read and the write fails the write, and the retry leaves it there.
    hub.announce("a", LOOPBACK).await.unwrap();
    let take_over = || {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current()
                .block_on(other.announce("a", LOOPBACK))
                .unwrap();
        });
        false
    };
    hub.withdraw_unless("a", take_over).await.unwrap();
    let on_other = Presence::Connected {
        hub_id: other.hub_id().to_owned(),
        last_known_ip: LOOPBACK,
    };
    assert_eq!(hub.presence("a").await.unwrap(), on_other);

    // A socket here reclaims the agent and announces after the read, though the first look found it held by none: the
    // write fails, and the retry, reading the reclaim, leaves it. Asked before the read, the write would succeed.
    hub.announce("b", LOOPBACK).await.unwrap();
    let asked = Cell::new(0_u8);
    let reclaim_after_the_read = || {
        asked.set(asked.get().saturating_add(1));
        if asked.get() > 1 {
            return true;
        }
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current()
                .block_on(hub.announce("b", LOOPBACK))
                .unwrap();
        });
        false
    };
    hub.withdraw_unless("b", reclaim_after_the_read).await.unwrap();
    assert_eq!(asked.get(), 2);
    assert_eq!(hub.presence("b").await.unwrap(), on_hub);
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn an_announcement_lands_only_while_its_connection_is_current() {
    let server = NatsServer::start();
    let hub = NatsBackplane::connect(&server.url()).await.unwrap();
    let other = NatsBackplane::connect(&server.url()).await.unwrap();
    let on_hub = Presence::Connected {
        hub_id: hub.hub_id().to_owned(),
        last_known_ip: LOOPBACK,
    };
    let on_other = Presence::Connected {
        hub_id: other.hub_id().to_owned(),
        last_known_ip: LOOPBACK,
    };

    // A connection displaced before it announces writes nothing.
    hub.announce_if("a", LOOPBACK, || false).await.unwrap();
    assert_eq!(hub.presence("a").await.unwrap(), Presence::Unknown);

    // For a new entry and a stored one alike, a claim landing between the read and the write fails the write; the
    // retry asks again, and a connection displaced meanwhile leaves the newer claim, while a current one replaces it.
    for agent_id in ["new", "stored"] {
        if agent_id == "stored" {
            hub.announce(agent_id, LOOPBACK).await.unwrap();
        }
        for still_current in [false, true] {
            let asked = Cell::new(0_u8);
            let claimed_after_the_read = || {
                asked.set(asked.get().saturating_add(1));
                if asked.get() > 1 {
                    return still_current;
                }
                tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current()
                        .block_on(other.announce(agent_id, LOOPBACK))
                        .unwrap();
                });
                true
            };
            hub.announce_if(agent_id, LOOPBACK, claimed_after_the_read)
                .await
                .unwrap();
            assert_eq!(asked.get(), 2);
            let expected = if still_current { &on_hub } else { &on_other };
            assert_eq!(&hub.presence(agent_id).await.unwrap(), expected);
            if agent_id == "new" {
                raw_bucket(&server, "et-agents")
                    .await
                    .purge(const_hex::encode(agent_id))
                    .await
                    .unwrap();
            }
        }
    }
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_deleted_directory_entry_reads_as_unknown() {
    let server = NatsServer::start();
    let hub = NatsBackplane::connect(&server.url()).await.unwrap();
    hub.announce("gone", LOOPBACK).await.unwrap();
    raw_bucket(&server, "et-agents")
        .await
        .delete(const_hex::encode("gone"))
        .await
        .unwrap();
    assert_eq!(hub.presence("gone").await.unwrap(), Presence::Unknown);
    assert_eq!(hub.list_agents().await.unwrap(), []);
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn corrupt_records_are_reported_not_ignored() {
    let server = NatsServer::start();
    let hub = NatsBackplane::connect(&server.url()).await.unwrap();
    let agents = raw_bucket(&server, "et-agents").await;
    let _revision = agents
        .put(const_hex::encode("bad"), Bytes::from_static(b"{"))
        .await
        .unwrap();
    assert!(matches!(hub.presence("bad").await, Err(BackplaneError::Codec(_))));
    assert!(matches!(hub.list_agents().await, Err(BackplaneError::Codec(_))));
    agents.delete(const_hex::encode("bad")).await.unwrap();

    let _revision = agents.put("zz", Bytes::from_static(b"{}")).await.unwrap();
    assert!(matches!(hub.list_agents().await, Err(BackplaneError::Key(_))));
    agents.delete("zz").await.unwrap();
    let _revision = agents
        .put(const_hex::encode([0xff]), Bytes::from_static(b"{}"))
        .await
        .unwrap();
    assert!(matches!(hub.list_agents().await, Err(BackplaneError::InvalidText(_))));

    let mailboxes = raw_bucket(&server, "et-pending").await;
    let _revision = mailboxes
        .put(const_hex::encode("bad"), Bytes::from_static(b"["))
        .await
        .unwrap();
    assert!(matches!(hub.pending_for("bad").await, Err(BackplaneError::Codec(_))));
    assert!(matches!(
        hub.queue("bad", pending("m", "x"), NEWEST).await,
        Err(BackplaneError::Codec(_)),
    ));
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn the_mailbox_keeps_the_newest_message_per_sender_until_acknowledged() {
    let server = NatsServer::start();
    let first = NatsBackplane::connect(&server.url()).await.unwrap();
    let second = NatsBackplane::connect(&server.url()).await.unwrap();

    assert!(first.pending_for("r").await.unwrap().is_empty());
    first.queue("r", pending("m1", "alice"), NEWEST).await.unwrap();
    first.queue("r", pending("m2", "alice"), NEWEST).await.unwrap();
    second.queue("r", pending("m3", "bob"), NEWEST).await.unwrap();
    assert_eq!(ids(second.pending_for("r").await.unwrap()), ["m2", "m3"]);

    assert_eq!(second.acknowledge("r", "m2").await.unwrap(), "alice");
    assert!(matches!(
        first.acknowledge("r", "m2").await,
        Err(BackplaneError::NoPendingMessage(id)) if id == "m2",
    ));
    assert_eq!(ids(first.pending_for("r").await.unwrap()), ["m3"]);

    // A mailbox someone deleted outright starts again from empty.
    raw_bucket(&server, "et-pending")
        .await
        .delete(const_hex::encode("r"))
        .await
        .unwrap();
    assert!(first.pending_for("r").await.unwrap().is_empty());
    first.queue("r", pending("m4", "carol"), NEWEST).await.unwrap();
    assert_eq!(ids(first.pending_for("r").await.unwrap()), ["m4"]);
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn the_mailbox_keeps_every_message_under_all_retention() {
    let server = NatsServer::start();
    let hub = NatsBackplane::connect(&server.url()).await.unwrap();

    hub.queue("r", pending("m1", "alice"), MessageRetention::All)
        .await
        .unwrap();
    hub.queue("r", pending("m2", "alice"), MessageRetention::All)
        .await
        .unwrap();
    assert_eq!(ids(hub.pending_for("r").await.unwrap()), ["m1", "m2"]);

    assert_eq!(hub.acknowledge("r", "m1").await.unwrap(), "alice");
    assert_eq!(ids(hub.pending_for("r").await.unwrap()), ["m2"]);
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn forgetting_a_sender_empties_its_messages_from_every_mailbox() {
    let server = NatsServer::start();
    let hub = NatsBackplane::connect(&server.url()).await.unwrap();
    let all = MessageRetention::All;

    assert_eq!(hub.forget_messages_from("alice").await.unwrap(), 0);
    hub.queue("r", pending("m1", "alice"), all).await.unwrap();
    hub.queue("r", pending("m2", "bob"), all).await.unwrap();
    hub.queue("s", pending("m3", "alice"), all).await.unwrap();
    hub.queue("t", pending("m4", "bob"), all).await.unwrap();

    assert_eq!(hub.forget_messages_from("alice").await.unwrap(), 2);
    assert_eq!(ids(hub.pending_for("r").await.unwrap()), ["m2"]);
    assert!(hub.pending_for("s").await.unwrap().is_empty());
    assert_eq!(ids(hub.pending_for("t").await.unwrap()), ["m4"]);
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn concurrent_senders_all_land_in_one_mailbox() {
    let server = NatsServer::start();
    let hubs = [
        NatsBackplane::connect(&server.url()).await.unwrap(),
        NatsBackplane::connect(&server.url()).await.unwrap(),
    ];
    // Every writer is spawned before any is awaited, so all forty race for the same mailbox revision.
    let mut writers = Vec::with_capacity(40);
    for (index, hub) in (0..40_u32).zip(hubs.iter().cycle()) {
        let hub = hub.clone();
        writers.push(tokio::spawn(async move {
            hub.queue(
                "busy",
                pending(&format!("m{index:02}"), &format!("s{index:02}")),
                NEWEST,
            )
            .await
        }));
    }
    for writer in writers {
        writer.await.unwrap().unwrap();
    }
    assert_eq!(hubs[0].pending_for("busy").await.unwrap().len(), 40);
}

// Fixed in `NatsBackplane::subscribe`, which now returns only once the server has registered its subscriptions.
// Before that, on slow runners (the `override (mingw)` lane of test.yaml) this timed out in `next_inbound` with
//
//     panicked at services\hub-backplane\tests\backplane.rs:30:10:
//     called `Result::unwrap()` on an `Err` value: Elapsed(())
//
// on commit https://github.com/edge-toolkit/core/commit/c91d332c72d0c94f9fd4aa915c1d485fee251fd0 at
// https://github.com/edge-toolkit/core/actions/runs/39857810014/job/120100468951.
#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn frames_reach_the_named_hub_and_broadcasts_reach_the_others() {
    let server = NatsServer::start();
    let first = NatsBackplane::connect(&server.url()).await.unwrap();
    let second = NatsBackplane::connect(&server.url()).await.unwrap();
    let mut first_inbox = Box::pin(first.subscribe().await.unwrap());
    let mut second_inbox = Box::pin(second.subscribe().await.unwrap());

    let text = Frame::Text("hello".to_owned());
    first.send_to_hub(second.hub_id(), "b", text.clone()).await.unwrap();
    assert_eq!(
        next_inbound(&mut second_inbox).await,
        Inbound::Direct {
            to_agent_id: "b".to_owned(),
            frame: text,
        },
    );

    let binary = Frame::Binary(Bytes::from_static(&[0, 159, 255]));
    first.broadcast("a", binary.clone()).await.unwrap();
    second.broadcast("b", Frame::Text("from b".to_owned())).await.unwrap();
    assert_eq!(
        next_inbound(&mut second_inbox).await,
        Inbound::Broadcast {
            from_agent_id: "a".to_owned(),
            frame: binary,
        },
    );
    // The first hub hears the second's broadcast, and never its own.
    assert_eq!(
        next_inbound(&mut first_inbox).await,
        Inbound::Broadcast {
            from_agent_id: "b".to_owned(),
            frame: Frame::Text("from b".to_owned()),
        },
    );
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn undecodable_messages_are_skipped_and_the_stream_carries_on() {
    let server = NatsServer::start();
    let hub = NatsBackplane::connect(&server.url()).await.unwrap();
    let mut inbox = Box::pin(hub.subscribe().await.unwrap());
    let raw = async_nats::connect(server.url()).await.unwrap();
    let subject = format!("et.hub.{}", hub.hub_id());

    let malformed = [
        (vec![("Et-Kind", "text")], Bytes::from_static(b"no target")),
        (vec![("Et-To", "b")], Bytes::from_static(b"no kind")),
        (
            vec![("Et-To", "b"), ("Et-Kind", "morse")],
            Bytes::from_static(b"unknown kind"),
        ),
        (
            vec![("Et-To", "b"), ("Et-Kind", "text")],
            Bytes::from_static(&[0xff, 0xfe]),
        ),
    ];
    for (pairs, body) in malformed {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(name, value);
        }
        raw.publish_with_headers(subject.clone(), headers, body).await.unwrap();
    }
    raw.publish("et.broadcast", Bytes::from_static(b"headerless"))
        .await
        .unwrap();
    hub.send_to_hub(hub.hub_id(), "b", Frame::Text("valid".to_owned()))
        .await
        .unwrap();

    assert_eq!(
        next_inbound(&mut inbox).await,
        Inbound::Direct {
            to_agent_id: "b".to_owned(),
            frame: Frame::Text("valid".to_owned()),
        },
    );
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_lost_broker_surfaces_as_an_error_naming_the_action() {
    for registered in [false, true] {
        let server = RefCell::new(Some(NatsServer::start()));
        let url = server.borrow().as_ref().unwrap().url();
        let hub = NatsBackplane::connect(&url).await.unwrap();
        if registered {
            hub.announce("a", LOOPBACK).await.unwrap();
        }
        // The broker goes between the read of the entry and the write: a create when it was new, else an update.
        let lose_the_broker = || {
            drop(server.borrow_mut().take());
            true
        };

        let error = hub.announce_if("a", LOOPBACK, lose_the_broker).await.unwrap_err();
        assert!(matches!(
            &error,
            BackplaneError::Nats {
                action: "announce an agent",
                ..
            }
        ));
        assert_eq!(error.to_string(), "NATS failed to announce an agent");
        let error = hub.announce("a", LOOPBACK).await.unwrap_err();
        assert_eq!(error.to_string(), "NATS failed to read the agent directory");
    }
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_block_on_one_hub_reaches_every_hub() {
    let server = NatsServer::start();
    let first = NatsBackplane::connect(&server.url()).await.unwrap();
    let second = NatsBackplane::connect(&server.url()).await.unwrap();
    let mut second_inbox = Box::pin(second.subscribe().await.unwrap());
    let ipv6 = IpAddr::V6(Ipv6Addr::LOCALHOST);

    first.announce("a", LOOPBACK).await.unwrap();
    let ip = second.agent_ip("a").await.unwrap();
    first.block_ip(ip).await.unwrap();
    first.block_ip(ipv6).await.unwrap();

    assert_eq!(next_inbound(&mut second_inbox).await, Inbound::Blocked { ip: LOOPBACK });
    assert_eq!(next_inbound(&mut second_inbox).await, Inbound::Blocked { ip: ipv6 });
    assert_eq!(second.blocked_ips().await.unwrap(), BTreeSet::from([LOOPBACK, ipv6]));
    assert!(matches!(
        second.agent_ip("ghost").await,
        Err(BackplaneError::UnknownAgent(agent_id)) if agent_id == "ghost",
    ));
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn corrupt_blocklist_keys_are_skipped_by_the_watch_and_the_listing() {
    let server = NatsServer::start();
    let hub = NatsBackplane::connect(&server.url()).await.unwrap();
    let mut inbox = Box::pin(hub.subscribe().await.unwrap());
    let raw = raw_bucket(&server, "et-blocked").await;

    for corrupt in [const_hex::encode("not-an-ip"), "ff".to_owned(), "not-hex".to_owned()] {
        let _revision = raw.put(corrupt, Bytes::new()).await.unwrap();
    }
    // Removing a key is not an unblock, so the watch passes over it.
    raw.delete(const_hex::encode("not-an-ip")).await.unwrap();
    hub.block_ip(LOOPBACK).await.unwrap();
    assert_eq!(next_inbound(&mut inbox).await, Inbound::Blocked { ip: LOOPBACK });

    // One key of each corrupt kind -- not hex, not UTF-8, not an address -- and the listing keeps only the address.
    let _revision = raw
        .put(const_hex::encode("still-not-an-ip"), Bytes::new())
        .await
        .unwrap();
    assert_eq!(hub.blocked_ips().await.unwrap(), BTreeSet::from([LOOPBACK]));
}

#[test_log::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_lost_broker_fails_a_block_naming_the_action() {
    let server = NatsServer::start();
    let hub = NatsBackplane::connect(&server.url()).await.unwrap();
    drop(server);

    let error = hub.block_ip(LOOPBACK).await.unwrap_err();
    assert!(matches!(
        &error,
        BackplaneError::Nats {
            action: "block an address",
            ..
        }
    ));
    let error = hub.blocked_ips().await.unwrap_err();
    assert!(matches!(
        &error,
        BackplaneError::Nats {
            action: "list the blocklist",
            ..
        }
    ));
}
