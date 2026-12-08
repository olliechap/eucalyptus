//! NARR-07's gate: the journal replicates objective state, and a client that joins late catches
//! up to the server's journal. A server and clients on one loopback network drive the
//! replication cores directly, in the default (spatial) relevancy mode.

use std::net::SocketAddr;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_narrative::net::{
    add_journal_follow, add_journal_replication, register_replication, JournalFollow,
    JournalReplication, JournalSync, NetJournal, NetObjectives, ReplicatedJournal, JOURNAL_CLASS,
    MAX_NET_OBJECTIVES,
};
use euc_narrative::quest::{
    MissionJournal, MissionState, ObjectiveState, QuestEvent, QuestGraph, QuestKey, QuestSource,
};
use euc_replication::{
    replication_channels, ReplicationChannels, ReplicationClient, ReplicationRegistry,
    ReplicationServer,
};
use euc_transport::{
    BitWriter, ChannelLayout, ClientId, ConnectToken, Endpoint, EndpointDesc, JitterModel, Key,
    LinkModel, LoopbackNet, LossModel, NetCodec, NetConditioner, NetInstant, TokenMinter,
    TokenParams, TransportEvents, USER_DATA_BYTES,
};

const HEIST: &str = include_str!("data/heist.mquest");
const MISSION: AssetId = AssetId(0x51);
const PROTOCOL: u64 = 0x4555_435f_4e41_5252;
const TICK_US: u64 = 16_667;
const START: NetInstant = NetInstant::from_secs(1_000);
const SERVER_PORT: u16 = 40_000;

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn cook(source: &str) -> Arc<QuestGraph> {
    Arc::new(
        QuestSource::from_ron(source)
            .unwrap()
            .cook(MISSION)
            .unwrap(),
    )
}

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn server_key() -> Key {
    Key::derive("euc narrative tests", b"server")
}

fn layout() -> ChannelLayout {
    replication_channels(ChannelLayout::builder())
        .build()
        .unwrap()
}

/// A token minted at `now`, so a client can join at any point of a session.
fn token_for(client: u64, now: NetInstant) -> ConnectToken {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    TokenMinter::new(PROTOCOL, server_key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![addr(SERVER_PORT)],
            created: now.as_secs(),
            expires: now.as_secs() + 30,
            timeout_s: 0,
            user_data: [client as u8; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

/// A lossy, late, jittery link.
fn bad_link(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 80.0,
            jitter: JitterModel::Normal { sigma_ms: 20.0 },
            loss: LossModel::Random { p: 0.2 },
            ..LinkModel::default()
        },
        seed,
    )
}

struct Client {
    world: World,
    endpoint: Endpoint,
    events: TransportEvents,
    core: ReplicationClient,
}

impl Client {
    fn view(&self) -> Option<&ReplicatedJournal> {
        self.world.resource::<ReplicatedJournal>()
    }

    fn sync(&self) -> JournalSync {
        self.world.resource::<JournalFollow>().unwrap().sync
    }
}

struct Session {
    net: LoopbackNet,
    graph: Arc<QuestGraph>,
    world: World,
    endpoint: Endpoint,
    events: TransportEvents,
    core: ReplicationServer,
    clients: Vec<Client>,
    now: NetInstant,
    tick: u64,
}

impl Session {
    /// A server playing `source`, its journal started, and no clients yet.
    fn new(source: &str) -> Self {
        let net = LoopbackNet::new();
        let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        desc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        let endpoint = Endpoint::loopback(desc, &net, addr(SERVER_PORT)).unwrap();
        let mut world = World::new(WorldDesc::default());
        let mut builder = ReplicationRegistry::builder();
        register_replication(&mut builder).unwrap();
        let registry = Arc::new(builder.finish(&mut world).unwrap());
        let channels = ReplicationChannels::from_layout(endpoint.layout()).unwrap();
        let core = ReplicationServer::new(Arc::clone(&registry), channels);
        add_journal_replication(&mut world, registry.class(JOURNAL_CLASS).unwrap());
        let graph = cook(source);
        let mut journal = MissionJournal::new(&graph, 0x5eed);
        journal
            .apply_event(&graph, QuestEvent::Start, &mut Vec::new())
            .unwrap();
        world.insert_resource(journal);
        Self {
            net,
            graph,
            world,
            endpoint,
            events: TransportEvents::default(),
            core,
            clients: Vec::new(),
            now: START,
            tick: 0,
        }
    }

    /// Connects a client that resolves the mission to `graph`; returns its index.
    fn join(&mut self, graph: Option<Arc<QuestGraph>>, link: Option<NetConditioner>) -> usize {
        let i = self.clients.len();
        let mut desc = EndpointDesc::client(PROTOCOL, layout());
        desc.conditioner = link;
        let mut endpoint = Endpoint::loopback(desc, &self.net, addr(41_000 + i as u16)).unwrap();
        endpoint
            .connect(self.now, token_for(i as u64 + 1, self.now))
            .unwrap();
        let mut world = World::new(WorldDesc::default());
        let mut builder = ReplicationRegistry::builder();
        register_replication(&mut builder).unwrap();
        let registry = Arc::new(builder.finish(&mut world).unwrap());
        let channels = ReplicationChannels::from_layout(endpoint.layout()).unwrap();
        let core = ReplicationClient::new(registry, channels);
        add_journal_follow(&mut world, move |id| {
            graph.clone().filter(|g| g.mission() == id)
        });
        self.clients.push(Client {
            world,
            endpoint,
            events: TransportEvents::default(),
            core,
        });
        i
    }

    /// One tick: clients flush, the server receives, simulates and sends, clients receive and
    /// simulate.
    fn step(&mut self) {
        self.now = self.now.add_micros(TICK_US);
        self.tick += 1;
        let now = self.now;
        for c in &mut self.clients {
            c.core.set_tick(self.tick, 60);
            c.core.send(&mut c.endpoint);
            c.endpoint.flush(now).unwrap();
        }
        self.endpoint.poll(now, &mut self.events).unwrap();
        self.core
            .receive(&mut self.world, &mut self.endpoint, &self.events, self.tick)
            .unwrap();
        self.world.run_schedule();
        self.core
            .send(&mut self.world, &mut self.endpoint, self.tick)
            .unwrap();
        self.endpoint.flush(now).unwrap();
        for c in &mut self.clients {
            c.endpoint.poll(now, &mut c.events).unwrap();
            c.core
                .receive(&mut c.world, &mut c.endpoint, &c.events)
                .unwrap();
            c.world.run_schedule();
        }
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.step();
        }
    }

    fn journal(&self) -> &MissionJournal {
        self.world.resource::<MissionJournal>().unwrap()
    }

    /// Something happens on the server.
    fn event(&mut self, event: QuestEvent) {
        let graph = self.graph.clone();
        self.world
            .resource_mut::<MissionJournal>()
            .unwrap()
            .apply_event(&graph, event, &mut Vec::new())
            .unwrap();
    }

    /// What a client in step with the server holds.
    fn truth(&self) -> ReplicatedJournal {
        ReplicatedJournal::of(self.journal())
    }

    /// Steps until every client's view is the server's journal; panics after `limit` ticks.
    fn settle(&mut self, limit: u64) -> u64 {
        for n in 0..limit {
            let truth = self.truth();
            if self.clients.iter().all(|c| c.view() == Some(&truth)) {
                return n;
            }
            self.step();
        }
        panic!(
            "tick {}: clients did not reach the server's journal: {:?}",
            self.tick,
            self.clients.iter().map(Client::sync).collect::<Vec<_>>()
        );
    }
}

fn coins(count: u32) -> QuestEvent {
    QuestEvent::Item {
        item: key("coin"),
        count,
    }
}

#[test]
fn a_late_joiner_catches_up_to_the_server_journal() {
    let mut s = Session::new(HEIST);
    let graph = s.graph.clone();
    let first = s.join(Some(graph.clone()), None);
    s.settle(120);
    assert_eq!(s.clients[first].sync(), JournalSync::Synced);
    let view = s.clients[first].view().unwrap();
    assert_eq!(view.state, MissionState::Active);
    assert_eq!(view.objective(1).unwrap().state, ObjectiveState::Active);
    assert_eq!(view.objective(1).unwrap().count, 0);
    assert_eq!(view.checkpoint, None);

    // Progress the first client watches as it happens: each change is there within a few ticks.
    s.event(coins(2));
    assert!(s.settle(10) > 0, "the view was behind before the send");
    assert_eq!(
        s.clients[first].view().unwrap().objective(1).unwrap().count,
        2
    );
    s.event(QuestEvent::Overlap(key("vault_door")));
    s.settle(10);
    s.event(coins(3));
    s.settle(10);
    // Five quiet seconds, so the journal entity is dormant when the late client joins.
    s.run(300);

    // A sequence is running, at a tick that uses the top bit.
    s.world
        .resource_mut::<MissionJournal>()
        .unwrap()
        .sequence_tick = Some(u64::MAX - 3);

    // The server's journal now: two objectives complete, the optional one open, checkpoint 1.
    let truth = s.truth();
    assert_eq!(truth.sequence_tick, Some(u64::MAX - 3));
    assert_eq!(truth.checkpoint, Some(1));
    assert_eq!(truth.objective(1).unwrap().state, ObjectiveState::Complete);
    assert_eq!(truth.objective(1).unwrap().count, 3);
    assert_eq!(truth.objective(2).unwrap().state, ObjectiveState::Complete);
    assert_eq!(truth.objective(3).unwrap().state, ObjectiveState::Active);

    // What one change puts on the wire: this journal's whole value (three objectives).
    let mut buf = [0u8; 256];
    let mut w = BitWriter::new(&mut buf);
    NetJournal::capture(s.journal())
        .unwrap()
        .encode(&mut w)
        .unwrap();
    assert_eq!(w.finish(), 55);

    // A client joins after all of it and gets the journal as it stands.
    let late = s.join(Some(graph), None);
    assert_eq!(s.clients[late].view(), None);
    assert_eq!(s.clients[late].sync(), JournalSync::NoMission);
    s.settle(120);
    assert_eq!(s.clients[late].sync(), JournalSync::Synced);
    assert_eq!(s.clients[late].view(), Some(&truth));
    assert_eq!(s.clients[late].view(), s.clients[first].view());
    // Its text and counts come from its own graph, in the graph's order.
    let ids: Vec<u32> = truth.objectives.iter().map(|o| o.id).collect();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(truth.objective(1).unwrap().need, 3);

    // Both follow the mission to its end.
    s.event(QuestEvent::Chose {
        choice: 7,
        option: 1,
    });
    s.event(QuestEvent::Overlap(key("exit")));
    assert_eq!(s.journal().state, MissionState::Succeeded);
    s.settle(10);
    for c in &s.clients {
        assert_eq!(c.view().unwrap().state, MissionState::Succeeded);
    }

    // Clients hold no journal of their own. (That nothing a client sends reaches the server's
    // journal is structural: `net` has no message to the server.)
    for c in &s.clients {
        assert!(c.world.resource::<MissionJournal>().is_none());
        assert!(c.world.resource::<JournalReplication>().is_none());
    }
    // One journal entity, on the server and as one proxy on each client.
    assert_eq!(s.world.query::<&NetJournal>().iter(&s.world).count(), 1);
    for c in &mut s.clients {
        assert_eq!(c.world.query::<&NetJournal>().iter(&c.world).count(), 1);
    }
}

#[test]
fn a_late_joiner_catches_up_over_a_bad_link() {
    for seed in 1..=8 {
        let mut s = Session::new(HEIST);
        let graph = s.graph.clone();
        s.join(Some(graph.clone()), Some(bad_link(seed)));
        s.settle(600);
        s.event(coins(1));
        s.run(3);
        s.event(coins(2));
        s.event(QuestEvent::Overlap(key("vault_door")));
        s.run(2);
        s.event(coins(3));
        let late = s.join(Some(graph), Some(bad_link(seed + 100)));
        // Progress made while the late client is still connecting.
        s.run(5);
        s.event(QuestEvent::Interact(key("safe")));
        s.settle(900);
        let truth = s.truth();
        assert_eq!(truth.checkpoint, Some(1), "seed {seed}");
        assert_eq!(
            truth.objective(3).unwrap().state,
            ObjectiveState::Complete,
            "seed {seed}"
        );
        assert_eq!(s.clients[late].view(), Some(&truth), "seed {seed}");
        // Nothing stale arrives afterwards.
        for _ in 0..120 {
            s.step();
            assert_eq!(s.clients[late].view(), Some(&truth), "seed {seed}");
        }
    }
}

#[test]
fn a_retry_and_the_end_of_the_mission_reach_clients() {
    let mut s = Session::new(HEIST);
    let graph = s.graph.clone();
    s.join(Some(graph.clone()), None);
    s.event(coins(3));
    s.event(QuestEvent::Overlap(key("vault_door")));
    s.event(QuestEvent::Chose {
        choice: 7,
        option: 0,
    });
    assert_eq!(s.journal().state, MissionState::Failed);
    s.settle(120);
    assert_eq!(s.clients[0].view().unwrap().state, MissionState::Failed);

    // The server rewinds to the checkpoint: clients see the mission active again.
    s.world
        .resource_mut::<MissionJournal>()
        .unwrap()
        .restore(&graph, 1, &mut Vec::new())
        .unwrap();
    s.settle(10);
    let view = s.clients[0].view().unwrap();
    assert_eq!(view.state, MissionState::Active);
    assert_eq!(view.checkpoint, Some(1));

    // The mission goes away: the entity is despawned and the view with it.
    let entity = s.world.resource::<JournalReplication>().unwrap().entity;
    assert!(entity.is_some());
    s.world.remove_resource::<MissionJournal>();
    s.run(10);
    assert_eq!(
        s.world.resource::<JournalReplication>().unwrap().entity,
        None
    );
    assert!(!s.world.is_alive(entity.unwrap()));
    assert_eq!(s.clients[0].view(), None);
    assert_eq!(s.clients[0].sync(), JournalSync::NoMission);
    let c = &mut s.clients[0];
    assert_eq!(c.world.query::<&NetJournal>().iter(&c.world).count(), 0);

    // A new mission starts: a new entity, and the view returns.
    let mut journal = MissionJournal::new(&graph, 2);
    journal
        .apply_event(&graph, QuestEvent::Start, &mut Vec::new())
        .unwrap();
    s.world.insert_resource(journal);
    s.settle(10);
    assert_eq!(s.clients[0].view().unwrap().checkpoint, None);
}

#[test]
fn a_client_with_another_graph_gets_no_view() {
    let mut s = Session::new(HEIST);
    // The same mission id, patched: the first objective needs four coins, not three.
    let patched = cook(&HEIST.replace("need: 3", "need: 4"));
    assert_ne!(patched.content_hash(), s.graph.content_hash());
    let other = s.join(Some(patched), None);
    let none = s.join(None, None);
    let good = s.join(Some(s.graph.clone()), None);
    s.event(coins(2));
    s.run(120);
    assert_eq!(s.clients[other].sync(), JournalSync::GraphMismatch(MISSION));
    assert_eq!(s.clients[other].view(), None);
    assert_eq!(s.clients[none].sync(), JournalSync::UnknownMission(MISSION));
    assert_eq!(s.clients[none].view(), None);
    assert_eq!(s.clients[good].sync(), JournalSync::Synced);
    assert_eq!(s.clients[good].view(), Some(&s.truth()));
}

#[test]
fn a_graph_that_loads_after_the_journal_arrives_is_picked_up() {
    use std::sync::Mutex;
    let mut s = Session::new(HEIST);
    s.event(coins(2));
    let right = s.graph.clone();
    let patched = cook(&HEIST.replace("need: 3", "need: 4"));
    // What the client has for the mission: nothing, then a stale copy, then the server's.
    let held: Arc<Mutex<Option<Arc<QuestGraph>>>> = Arc::new(Mutex::new(None));
    let late = s.join(None, None);
    let slot = held.clone();
    add_journal_follow(&mut s.clients[late].world, move |_| {
        slot.lock().unwrap().clone()
    });
    s.run(120);
    assert_eq!(s.clients[late].sync(), JournalSync::UnknownMission(MISSION));
    assert_eq!(s.clients[late].view(), None);
    *held.lock().unwrap() = Some(patched);
    s.run(2);
    assert_eq!(s.clients[late].sync(), JournalSync::GraphMismatch(MISSION));
    assert_eq!(s.clients[late].view(), None);
    // The server's journal does not change again; the view still arrives.
    *held.lock().unwrap() = Some(right);
    s.run(2);
    assert_eq!(s.clients[late].sync(), JournalSync::Synced);
    assert_eq!(s.clients[late].view(), Some(&s.truth()));
}

#[test]
fn adding_replication_twice_keeps_one_journal_entity() {
    let mut s = Session::new(HEIST);
    s.join(Some(s.graph.clone()), None);
    s.settle(120);
    let before = s.world.resource::<JournalReplication>().unwrap().clone();
    add_journal_replication(&mut s.world, before.class);
    assert_eq!(s.world.resource::<JournalReplication>().unwrap(), &before);
    s.event(coins(1));
    s.settle(10);
    assert_eq!(s.world.query::<&NetJournal>().iter(&s.world).count(), 1);
    let c = &mut s.clients[0];
    assert_eq!(c.world.query::<&NetJournal>().iter(&c.world).count(), 1);
}

/// A mission with `n` one-shot objectives off the start node.
fn wide(n: usize) -> String {
    let objectives: String = (1..=n)
        .map(|i| format!("(id: {i}, text: {}),", 2000 + i))
        .collect();
    let nodes: String = (1..=n)
        .map(|i| {
            format!(
                "(id: {}, kind: Objective(objective: {i}, on: Event({i}))),",
                100 + i
            )
        })
        .collect();
    let edges: String = (1..=n).map(|i| format!("(10, {}),", 100 + i)).collect();
    format!(
        "(version: 1, title: 1, failure: Abandon, objectives: [{objectives}], \
         nodes: [(id: 10, kind: Start), {nodes}], edges: [{edges}])"
    )
}

#[test]
fn the_objective_cap_is_exact() {
    // 64 objectives replicate, the last one included.
    let mut s = Session::new(&wide(MAX_NET_OBJECTIVES));
    s.join(Some(s.graph.clone()), None);
    s.event(QuestEvent::Event(QuestKey(MAX_NET_OBJECTIVES as u64)));
    s.settle(120);
    let view = s.clients[0].view().unwrap();
    assert_eq!(view.objectives.len(), MAX_NET_OBJECTIVES);
    assert_eq!(
        view.objective(MAX_NET_OBJECTIVES as u32).unwrap().state,
        ObjectiveState::Complete
    );
    assert_eq!(view.objective(1).unwrap().state, ObjectiveState::Active);

    assert_eq!(s.world.resource::<JournalReplication>().unwrap().refused, 0);

    // 65 do not: the server says why, once, and sends nothing, rather than a cut-off journal.
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    let mut s = Session::new(&wide(MAX_NET_OBJECTIVES + 1));
    s.join(Some(s.graph.clone()), None);
    s.run(120);
    let rep = s.world.resource::<JournalReplication>().unwrap();
    assert_eq!(rep.entity, None);
    assert!(rep
        .error
        .as_ref()
        .unwrap()
        .to_string()
        .contains("at most 64"));
    assert_eq!(rep.refused, 1, "counted once, not every tick");
    assert_eq!(s.world.query::<&NetJournal>().iter(&s.world).count(), 0);
    assert_eq!(s.clients[0].view(), None);
    assert_eq!(s.clients[0].sync(), JournalSync::NoMission);
    let logged = warnings.0.lock().unwrap().clone();
    assert_eq!(logged.len(), 1, "logged once, not every tick: {logged:?}");
    assert!(logged[0].contains("too many objectives"), "{logged:?}");
    assert!(logged[0].contains("objectives=65"), "{logged:?}");
    assert!(
        logged[0].contains("mission=0x00000000000000000000000000000051"),
        "{logged:?}"
    );

    // The same mission started again is a new refusal; a mission that fits clears the error.
    let again = MissionJournal::new(&s.graph, 9);
    s.world.remove_resource::<MissionJournal>();
    s.run(2);
    assert_eq!(
        s.world.resource::<JournalReplication>().unwrap().error,
        None
    );
    s.world.insert_resource(again);
    s.run(2);
    assert_eq!(s.world.resource::<JournalReplication>().unwrap().refused, 2);
    assert_eq!(warnings.0.lock().unwrap().len(), 2);
    let small = cook(HEIST);
    s.world.insert_resource(MissionJournal::new(&small, 9));
    s.run(2);
    let rep = s.world.resource::<JournalReplication>().unwrap();
    assert!(rep.entity.is_some());
    assert_eq!((rep.error.clone(), rep.refused), (None, 2));
}

/// Collects each warning as `message field=value ...`.
#[derive(Clone, Default)]
struct Warnings(Arc<std::sync::Mutex<Vec<String>>>);

impl tracing::Subscriber for Warnings {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        struct Line(String, String);
        impl tracing::field::Visit for Line {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                } else {
                    self.1 += &format!(" {}={value:?}", field.name());
                }
            }
        }
        let mut line = Line(String::new(), String::new());
        event.record(&mut line);
        self.0.lock().unwrap().push(line.0 + &line.1);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// NARR-14 (N1): a client that writes its proxy `NetJournal` changes nothing on the server, and
/// one that sends a raw `EventState` for the journal entity is refused and dropped. The other
/// client keeps following the server's journal throughout.
#[test]
fn a_client_cannot_write_the_servers_journal() {
    let mut s = Session::new(HEIST);
    let graph = s.graph.clone();
    let liar = s.join(Some(graph.clone()), None);
    let honest = s.join(Some(graph), None);
    s.settle(120);
    s.event(coins(1));
    s.settle(10);
    let truth = s.truth();
    let before = NetJournal::capture(s.journal()).unwrap();

    // The liar writes its proxy: the mission succeeded, at checkpoint 9, every count maxed.
    {
        let c = &mut s.clients[liar];
        let mut proxies = c.world.query::<&mut NetJournal>();
        let mut written = 0;
        for j in proxies.iter_mut(&mut c.world) {
            j.state = 2;
            j.has_checkpoint = true;
            j.checkpoint = 9;
            j.objectives = NetObjectives::default();
            for _ in 0..3 {
                assert!(j.objectives.push(ObjectiveState::Complete, u16::MAX));
            }
            written += 1;
        }
        assert_eq!(written, 1);
    }
    s.run(30);
    assert_eq!(s.truth(), truth);
    let on_server: Vec<NetJournal> = s
        .world
        .query::<&NetJournal>()
        .iter(&s.world)
        .cloned()
        .collect();
    assert_eq!(on_server, [before]);
    assert_eq!(s.clients[honest].view(), Some(&truth));

    // A raw `EventState` (kind 4 on `events`) from the liar: a server message kind from a client.
    {
        let c = &mut s.clients[liar];
        let events = ReplicationChannels::from_layout(c.endpoint.layout())
            .unwrap()
            .events;
        let conn = c.endpoint.connections_mut().next().unwrap();
        conn.send(events, &[4, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    }
    s.run(10);
    assert_eq!(s.core.clients().count(), 1, "the liar was dropped");
    assert_eq!(s.truth(), truth);

    // The honest client still follows the server.
    s.event(coins(2));
    for _ in 0..10 {
        if s.clients[honest].view() == Some(&s.truth()) {
            break;
        }
        s.step();
    }
    assert_eq!(s.clients[honest].view(), Some(&s.truth()));
    assert_eq!(
        s.clients[honest]
            .view()
            .unwrap()
            .objective(1)
            .unwrap()
            .count,
        2
    );
}
