//! Interest management (REPL-06): spatial relevancy with hysteresis and grace, the always
//! relevant sets, teams, policies, dormancy, re-entry, the pending lists, and the send-fault
//! hook's retries.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use euc_ecs::{Component, Entity, World};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::Reflect;
use euc_replication::faults::{self, FaultKind, SendFault};
use euc_replication::{
    ClientView, ComponentNetId, NetClassDesc, NetEntity, NetOrigin, NetReplicate, NetTeam,
    RegisteredComponent, RelevancyCandidate, RelevancyMode, RelevancyPolicy, RelevancyVerdict,
    RelevancyVerdicts, Replicated, ReplicationCommandsExt, ReplicationConfig,
    ReplicationRegistryBuilder, ReplicationSink, SinkRemoval, SinkValue, ViewPoint,
};
use euc_transport::{ConnectionId, JitterModel, LinkModel, LossModel, NetCodec, NetConditioner};

/// `prop`'s radius in the shared fixtures.
const PROP_R: f64 = 50.0;
/// The grace these tests use: 0.5 s at the server's 60 Hz.
const GRACE_TICKS: u64 = 30;

/// Event-stream state only a team sees, beside the fixtures' snapshot-stream `Plan`.
#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event, condition = TeamOnly)]
pub struct Orders(pub u8);
impl Component for Orders {}

fn registrations() -> ReplicationRegistryBuilder {
    let mut b = builder();
    b.register::<Orders>().unwrap();
    b.register_class(NetClassDesc::new("mode", 1.0).with_global(true))
        .unwrap();
    b.register_class(NetClassDesc::new("loose", 50.0).with_always_relevant_to_owner(false))
        .unwrap();
    b
}

fn config(grace_s: f32) -> ReplicationConfig {
    let mut c = ReplicationConfig::default();
    c.despawn_grace_s = grace_s;
    c
}

/// A spatial session with `clients` clients, connected.
fn spatial(clients: usize, grace_s: f32) -> Session {
    spatial_with(clients, grace_s, |_| None)
}

fn spatial_with(
    clients: usize,
    grace_s: f32,
    conditioner: impl Fn(usize) -> Option<NetConditioner>,
) -> Session {
    let mut s = Session::configured_with(clients, conditioner, &config(grace_s), &registrations());
    s.server.core.set_relevancy_mode(RelevancyMode::Spatial);
    s.connect_all();
    s
}

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn look(s: &mut Session, client: usize, pos: WorldPos) {
    let conn = s.server_conn(client).unwrap();
    s.server.core.set_view(
        conn,
        Some(ViewPoint {
            position: pos,
            direction: Vec3::new(1.0, 0.0, 0.0),
        }),
    );
}

/// A replicated entity of `class` with a `Position`, placed at `pos` when given.
fn thing(s: &mut Session, class: &str, pos: Option<WorldPos>) -> Entity {
    let class = s.class(class);
    let w = &mut s.server.world;
    let e = w.spawn();
    w.insert(
        e,
        NetReplicate {
            class,
            template: None,
        },
    )
    .unwrap();
    w.insert(e, Position { x: 1.0, y: 2.0 }).unwrap();
    if let Some(p) = pos {
        w.insert(e, NetOrigin(p)).unwrap();
    }
    s.spawned.push(e);
    e
}

fn place(s: &mut Session, e: Entity, pos: WorldPos) {
    s.server.world.insert(e, NetOrigin(pos)).unwrap();
}

fn holds(s: &Session, client: usize, e: Entity) -> bool {
    s.proxy(client, e).is_some()
}

#[test]
fn a_prop_enters_at_its_radius_stays_to_the_hysteresis_and_leaves_after_the_grace() {
    let mut s = spatial(1, 0.5);
    let e = thing(&mut s, "prop", Some(at(0.0, 0.0)));
    look(&mut s, 0, at(PROP_R + 1.0, 0.0));
    s.run(3);
    assert!(!holds(&s, 0, e), "outside the radius");
    s.check_all().unwrap();

    // Enters at exactly r.
    look(&mut s, 0, at(PROP_R, 0.0));
    s.step();
    assert!(holds(&s, 0, e), "at the radius");
    s.check_all().unwrap();
    let proxy = s.proxy(0, e).unwrap();

    // Stays to 1.1 r, boundary included, with no grace started.
    look(&mut s, 0, at(PROP_R * 1.1, 0.0));
    s.run(GRACE_TICKS * 3);
    assert_eq!(s.proxy(0, e), Some(proxy));

    // Beyond 1.1 r: in grace, still held, still compared.
    look(&mut s, 0, at(PROP_R * 1.1 + 0.5, 0.0));
    s.run(GRACE_TICKS - 1);
    assert_eq!(s.proxy(0, e), Some(proxy), "held through the grace");
    s.server
        .world
        .insert(e, Position { x: 9.0, y: 2.0 })
        .unwrap();
    s.step();
    s.check_all().unwrap();
    // Back within 1.1 r: the grace ends.
    look(&mut s, 0, at(PROP_R * 1.05, 0.0));
    s.run(GRACE_TICKS * 2);
    assert_eq!(s.proxy(0, e), Some(proxy), "coming back ended the grace");

    // Out again: exactly `GRACE_TICKS` sends later, the `Despawn`.
    look(&mut s, 0, at(PROP_R * 2.0, 0.0));
    s.run(GRACE_TICKS);
    assert!(holds(&s, 0, e), "the grace runs a full {GRACE_TICKS} ticks");
    s.step();
    assert!(!holds(&s, 0, e), "despawned once the grace ran out");
    s.check_all().unwrap();
    assert_eq!(s.last_send.relevant, 0);
}

#[test]
fn hysteresis_and_grace_stop_churn_at_the_edge() {
    let mut s = spatial(1, 0.5);
    let e = thing(&mut s, "prop", Some(at(0.0, 0.0)));
    let (mut enters, mut leaves) = (0, 0);
    for k in 0..400u64 {
        // In at 0.98 r, out at 1.2 r, for fewer ticks than the grace each time.
        let x = if (k / 20) % 2 == 0 { 0.98 } else { 1.2 };
        look(&mut s, 0, at(PROP_R * x, 0.0));
        s.step();
        enters += s.last_send.relevancy_enters;
        leaves += s.last_send.relevancy_leaves;
        s.check_all().unwrap();
    }
    assert_eq!(
        (enters, leaves),
        (1, 0),
        "one spawn and no despawn at the edge"
    );
    assert!(holds(&s, 0, e));
}

#[test]
fn global_owned_and_forced_entities_are_relevant_and_unplaced_ones_are_withheld() {
    let mut s = spatial(2, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    look(&mut s, 1, at(0.0, 0.0));
    let mode = thing(&mut s, "mode", None);
    let unplaced = thing(&mut s, "pawn", None);
    let far_owned = thing(&mut s, "pawn", Some(at(5_000.0, 0.0)));
    let far_loose = thing(&mut s, "loose", Some(at(5_000.0, 0.0)));
    let far = thing(&mut s, "prop", Some(at(5_000.0, 0.0)));
    s.own(unplaced, 0);
    s.own(far_owned, 0);
    s.own(far_loose, 0);
    s.run(3);
    s.check_all().unwrap();
    // A global class reaches both; an unplaced pawn only its owner, and it is counted.
    assert!(holds(&s, 0, mode) && holds(&s, 1, mode));
    assert!(holds(&s, 0, unplaced) && !holds(&s, 1, unplaced));
    assert_eq!(s.last_send.withheld_unplaced, 1);
    // Owned and far: relevant to its owner when the class says so.
    assert!(holds(&s, 0, far_owned) && !holds(&s, 1, far_owned));
    assert!(
        !holds(&s, 0, far_loose),
        "a class not always relevant to its owner"
    );
    assert!(!holds(&s, 0, far) && !holds(&s, 1, far));

    // Forced to client 1 for 20 ticks, through walls and distance; then the grace.
    let conn = s.server_conn(1).unwrap();
    let until = s.tick + 20;
    s.server.world.force_relevant(far, conn, until);
    s.step();
    assert!(holds(&s, 1, far) && !holds(&s, 0, far));
    s.check_all().unwrap();
    while s.tick < until {
        s.step();
    }
    assert!(holds(&s, 1, far));
    s.run(GRACE_TICKS);
    assert!(
        holds(&s, 1, far),
        "a placed entity leaves through the grace"
    );
    s.step();
    assert!(!holds(&s, 1, far));
    s.check_all().unwrap();

    // Losing the owner: an unplaced pawn goes at once, with no grace.
    s.server
        .world
        .remove::<euc_replication::Owner>(unplaced)
        .unwrap();
    s.step();
    assert!(!holds(&s, 0, unplaced));
    assert_eq!(s.last_send.withheld_unplaced, 1);
    s.check_all().unwrap();
}

#[test]
fn a_client_with_no_view_sees_no_placed_entity() {
    let mut s = spatial(2, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let near = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    let mode = thing(&mut s, "mode", None);
    s.run(3);
    assert!(holds(&s, 0, near) && !holds(&s, 1, near));
    assert!(holds(&s, 1, mode), "global entities still go");
    assert_eq!(s.last_send.no_view, 1);
    s.check_all().unwrap();
    // Losing the view drops placed entities at once.
    let conn = s.server_conn(0).unwrap();
    s.server.core.set_view(conn, None);
    s.step();
    assert!(!holds(&s, 0, near));
    assert_eq!(s.last_send.no_view, 2);
    s.check_all().unwrap();
}

#[test]
fn team_only_components_reach_only_the_team_and_a_switch_sends_full_state() {
    let mut s = spatial(3, 0.5);
    for i in 0..3 {
        look(&mut s, i, at(0.0, 0.0));
    }
    let (red, blue) = (NetTeam(1), NetTeam(2));
    let conns: Vec<ConnectionId> = (0..3).map(|i| s.server_conn(i).unwrap()).collect();
    s.server.core.set_team(conns[0], Some(red));
    s.server.core.set_team(conns[1], Some(blue));
    // Client 2 has no team: it matches nothing.
    let e = thing(&mut s, "pawn", Some(at(1.0, 0.0)));
    s.server.world.insert(e, NetTeam(1)).unwrap();
    s.server.world.insert(e, Plan(7)).unwrap();
    s.server.world.insert(e, Orders(3)).unwrap();
    s.step();
    // All three spawned it in the same send, each with its own facts.
    let plan = |s: &Session, i: usize| {
        s.proxy(i, e)
            .and_then(|p| s.clients[i].world.get::<Plan>(p).cloned())
    };
    let orders = |s: &Session, i: usize| {
        s.proxy(i, e)
            .and_then(|p| s.clients[i].world.get::<Orders>(p).cloned())
    };
    assert_eq!(
        (plan(&s, 0), orders(&s, 0)),
        (Some(Plan(7)), Some(Orders(3)))
    );
    assert_eq!(
        (plan(&s, 1), orders(&s, 1)),
        (None, None),
        "two teams never share a message"
    );
    assert_eq!(
        (plan(&s, 2), orders(&s, 2)),
        (None, None),
        "no team matches nothing"
    );
    s.check_all().unwrap();

    // Client 1 joins red: full state with the plan.
    s.server.core.set_team(conns[1], Some(red));
    s.step();
    assert_eq!(
        (plan(&s, 1), orders(&s, 1)),
        (Some(Plan(7)), Some(Orders(3)))
    );
    s.check_all().unwrap();
    s.server.world.insert(e, Plan(8)).unwrap();
    s.step();
    assert_eq!((plan(&s, 0), plan(&s, 1)), (Some(Plan(8)), Some(Plan(8))));

    // The entity changes team: red loses the plan.
    s.server.world.insert(e, NetTeam(2)).unwrap();
    s.step();
    assert_eq!((plan(&s, 0), plan(&s, 1)), (None, None));
    assert_eq!((orders(&s, 0), orders(&s, 1)), (None, None));
    s.check_all().unwrap();
    s.server.core.set_team(conns[2], Some(blue));
    s.step();
    assert_eq!(plan(&s, 2), Some(Plan(8)));
    s.check_all().unwrap();
}

/// Drops the entities in its list; counts the candidates it saw.
struct Wall {
    drop: Arc<Mutex<Vec<NetEntity>>>,
    seen: Arc<Mutex<Vec<(NetEntity, bool)>>>,
}

impl RelevancyPolicy for Wall {
    type ClientState = ();

    fn name(&self) -> &'static str {
        "wall"
    }

    fn filter(
        &self,
        client: &ClientView<'_>,
        _world: &World,
        candidates: &mut [RelevancyCandidate],
        out: &mut RelevancyVerdicts,
        _state: &mut (),
    ) {
        let drop = self.drop.lock().unwrap();
        let mut seen = self.seen.lock().unwrap();
        for (i, c) in candidates.iter().enumerate() {
            seen.push((c.entity, client.is_relevant(c.entity)));
            if drop.contains(&c.entity) {
                out.set(i, RelevancyVerdict::Drop);
            }
        }
    }

    fn cadence_ticks(&self) -> u32 {
        4
    }
}

#[test]
fn a_policy_judges_a_new_candidate_on_entry_and_its_drop_acts_at_once() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let drop = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    s.server.core.add_policy(Wall {
        drop: Arc::clone(&drop),
        seen: Arc::clone(&seen),
    });
    let hidden = thing(&mut s, "prop", Some(at(1_000.0, 0.0)));
    let kept = thing(&mut s, "prop", Some(at(5.0, 0.0)));
    s.step();
    let hidden_net = s.server.core.net_entity(hidden).unwrap();
    drop.lock().unwrap().push(hidden_net);
    // Move it in on every phase of the cadence: it is never spawned.
    for _ in 0..8 {
        place(&mut s, hidden, at(1.0, 0.0));
        s.step();
        assert!(
            !holds(&s, 0, hidden),
            "a dropped candidate never reaches the client"
        );
        s.check_all().unwrap();
        place(&mut s, hidden, at(1_000.0, 0.0));
        s.step();
    }
    place(&mut s, hidden, at(1.0, 0.0));
    s.step();
    // Not dropped any more: it goes in the next send, judged as new.
    drop.lock().unwrap().clear();
    s.step();
    assert!(holds(&s, 0, hidden));
    assert!(holds(&s, 0, kept));
    // A relevant entity is re-judged on the cadence, and a drop despawns with no grace.
    let kept_net = s.server.core.net_entity(kept).unwrap();
    drop.lock().unwrap().push(kept_net);
    let mut gone = None;
    for k in 1..=4 {
        s.step();
        if !holds(&s, 0, kept) {
            gone = Some(k);
            break;
        }
    }
    assert!(gone.is_some(), "dropped within one cadence, with no grace");
    s.check_all().unwrap();
    // Every judgement of an already relevant candidate fell on the client's cadence phase.
    assert!(seen.lock().unwrap().iter().any(|(_, relevant)| *relevant));
}

#[test]
fn force_relevant_bypasses_policies() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let drop = Arc::new(Mutex::new(Vec::new()));
    s.server.core.add_policy(Wall {
        drop: Arc::clone(&drop),
        seen: Arc::default(),
    });
    let e = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    s.step();
    drop.lock()
        .unwrap()
        .push(s.server.core.net_entity(e).unwrap());
    s.run(5);
    assert!(!holds(&s, 0, e));
    let conn = s.server_conn(0).unwrap();
    let until = s.tick + 10;
    s.server.world.force_relevant(e, conn, until);
    s.step();
    assert!(holds(&s, 0, e), "a kill cam sees through the wall");
    while s.tick <= until {
        s.step();
    }
    s.step();
    assert!(
        !holds(&s, 0, e),
        "the policy's drop acts once the force ends"
    );
}

#[test]
fn dormancy_follows_changes_and_wake() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let e = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    s.step();
    let net = s.server.core.net_entity(e).unwrap();
    // The class's 2 s at 60 Hz.
    s.run(119);
    assert!(!s.server.core.is_dormant(net));
    s.run(2);
    assert!(s.server.core.is_dormant(net));
    assert_eq!(s.last_send.dormant, 1);
    // A change wakes it, and the change arrives.
    s.server
        .world
        .insert(e, Position { x: 7.0, y: 2.0 })
        .unwrap();
    s.step();
    assert!(!s.server.core.is_dormant(net));
    s.check_all().unwrap();
    s.run(125);
    assert!(s.server.core.is_dormant(net));
    s.server.world.wake(e);
    s.step();
    assert!(!s.server.core.is_dormant(net));
    assert_eq!(s.last_send.dormant, 0);
}

type Log = Arc<Mutex<Vec<(Entity, Option<i64>, Option<SinkRemoval>)>>>;

struct Recorder(Log);

impl ReplicationSink for Recorder {
    fn accepts(&self, component: &RegisteredComponent, _owned: bool) -> bool {
        component.name.ends_with("::Position")
    }

    fn receive(&mut self, _world: &mut World, entity: Entity, _tick: u64, value: SinkValue<'_>) {
        let x = value.downcast_ref::<Position>().map(|p| p.x.round() as i64);
        self.0.lock().unwrap().push((entity, x, None));
    }

    fn remove(
        &mut self,
        _world: &mut World,
        entity: Entity,
        _tick: u64,
        _component: ComponentNetId,
        why: SinkRemoval,
    ) {
        self.0.lock().unwrap().push((entity, None, Some(why)));
    }
}

#[test]
fn re_entry_is_a_fresh_spawn() {
    let mut s = spatial(0, 0.5);
    s.add_client_with(None, &registrations());
    let log: Log = Arc::default();
    s.clients[0]
        .core
        .add_sink(Box::new(Recorder(Arc::clone(&log))))
        .unwrap();
    s.connect_all();
    look(&mut s, 0, at(0.0, 0.0));
    let e = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    s.step();
    let first = s.proxy(0, e).unwrap();
    let net = s.server.core.net_entity(e).unwrap();
    look(&mut s, 0, at(1_000.0, 0.0));
    s.run(GRACE_TICKS + 1);
    assert!(!holds(&s, 0, e));
    // It changes while out of view, then comes back.
    s.server
        .world
        .insert(e, Position { x: 40.0, y: 2.0 })
        .unwrap();
    s.run(3);
    look(&mut s, 0, at(0.0, 0.0));
    s.step();
    assert_eq!(s.last_send.relevancy_enters, 1);
    let second = s.proxy(0, e).unwrap();
    assert_eq!(s.server.core.net_entity(e), Some(net), "the same NetEntity");
    let held = s.clients[0].world.get::<Position>(second).unwrap();
    assert!(
        (held.x - 40.0).abs() < 0.01 && (held.y - 2.0).abs() < 0.01,
        "a fresh spawn carries full state: {held:?}"
    );
    s.check_all().unwrap();
    let log = log.lock().unwrap();
    let despawned = log
        .iter()
        .position(|(p, _, why)| *p == first && *why == Some(SinkRemoval::Despawned))
        .expect("the sink saw the despawn");
    let fresh = log
        .iter()
        .position(|(p, x, _)| *p == second && *x == Some(40))
        .expect("a new route with the new value");
    assert!(despawned < fresh);
    assert!(
        !log.iter().any(|(p, x, _)| *p == second && *x == Some(1)),
        "no old value on the new route"
    );
}

#[test]
fn a_spawn_held_back_for_an_entity_that_left_is_never_sent() {
    let mut s = spatial(1, 0.0);
    look(&mut s, 0, at(0.0, 0.0));
    let conn = s.server_conn(0).unwrap();
    faults::inject(conn, FaultKind::Spawn, SendFault::Blocked, 2);
    let e = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    s.step();
    assert!(!holds(&s, 0, e), "held back");
    place(&mut s, e, at(1_000.0, 0.0));
    s.step();
    faults::clear();
    for _ in 0..5 {
        s.step();
        assert!(
            !holds(&s, 0, e),
            "a `Spawn` for an entity that left is dropped"
        );
    }
    s.check_all().unwrap();
}

#[test]
fn a_despawn_held_back_for_an_entity_that_came_back_is_never_sent() {
    let mut s = spatial(1, 0.0);
    look(&mut s, 0, at(0.0, 0.0));
    let e = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    s.step();
    let proxy = s.proxy(0, e).unwrap();
    let conn = s.server_conn(0).unwrap();
    faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 2);
    place(&mut s, e, at(1_000.0, 0.0));
    s.step();
    assert_eq!(s.proxy(0, e), Some(proxy), "held back");
    place(&mut s, e, at(2.0, 0.0));
    s.step();
    faults::clear();
    s.run(5);
    assert_eq!(s.proxy(0, e), Some(proxy), "never despawned while relevant");
    s.check_all().unwrap();
}

#[test]
fn the_oracle_sees_a_lost_spawn() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let conn = s.server_conn(0).unwrap();
    faults::inject(conn, FaultKind::Spawn, SendFault::Swallow, 1);
    let e = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    s.run(3);
    faults::clear();
    assert!(!holds(&s, 0, e));
    assert!(
        s.check_all().is_err(),
        "the view comes from relevance, not from what was sent"
    );
}

/// Each reliable retry, in `Everyone` mode: a failed send goes again and the views converge.
#[test]
fn failed_reliable_sends_are_retried() {
    for kind in [
        FaultKind::Spawn,
        FaultKind::Despawn,
        FaultKind::EventState,
        FaultKind::Ownership,
    ] {
        for fault in [SendFault::Failed, SendFault::Blocked] {
            let mut s = Session::new(1);
            s.connect_all();
            let e = s.spawn();
            s.server.world.insert(e, Label(1)).unwrap();
            s.run(2);
            let conn = s.server_conn(0).unwrap();
            faults::inject(conn, kind, fault, 1);
            match kind {
                FaultKind::Spawn => {
                    let f = s.spawn();
                    s.server.world.insert(f, Label(2)).unwrap();
                }
                FaultKind::Despawn => {
                    s.server.world.despawn(e).unwrap();
                }
                FaultKind::EventState => {
                    s.server.world.insert(e, Label(3)).unwrap();
                }
                FaultKind::Ownership => s.own(e, 0),
                FaultKind::SpawnBatch => unreachable!("a join's faults are in tests/join.rs"),
            }
            s.step();
            s.run(4);
            faults::clear();
            s.check_complete()
                .unwrap_or_else(|err| panic!("{kind:?} {fault:?}: {err}"));
        }
    }
}

#[test]
fn views_converge_under_loss_with_moving_views() {
    let lossy = |_| {
        Some(NetConditioner::symmetric(
            LinkModel {
                latency_ms: 30.0,
                jitter: JitterModel::Normal { sigma_ms: 8.0 },
                loss: LossModel::Random { p: 0.10 },
                ..LinkModel::default()
            },
            7,
        ))
    };
    let mut s = spatial_with(2, 0.25, lossy);
    let mut props = Vec::new();
    for k in 0..20 {
        props.push(thing(&mut s, "prop", Some(at(f64::from(k) * 40.0, 0.0))));
    }
    let (mut enters, mut leaves) = (0, 0);
    for t in 0..600u64 {
        let x = (t as f64) * 1.5;
        look(&mut s, 0, at(x, 0.0));
        look(&mut s, 1, at(800.0 - x, 0.0));
        s.step();
        enters += s.last_send.relevancy_enters;
        leaves += s.last_send.relevancy_leaves;
        // Every 60 ticks, hold the views until the link settles, then compare.
        if t % 60 == 59 {
            let mut settled = false;
            for _ in 0..120 {
                s.step();
                if s.check_all().is_ok() {
                    settled = true;
                    break;
                }
            }
            assert!(settled, "converged at tick {}", s.tick);
        }
    }
    assert!(
        enters >= 30 && leaves >= 20,
        "{enters} enters, {leaves} leaves"
    );
    assert_eq!(props.len(), 20);
}

/// Each tick's relevant sets on a fixed walk, hashed and pinned: the pass is deterministic, and
/// the determinism double run reruns it.
#[test]
fn every_relevant_set_on_the_walk_is_pinned() {
    /// Re-pin only for an intended change to what is relevant, and say why in the change.
    const HASH: u64 = 0x396d_e422_1a86_c92a;
    let mut s = spatial(3, 0.25);
    let mut rng = Rng(41);
    let mut nets = Vec::new();
    for k in 0..60 {
        let class = if k % 5 == 0 { "pawn" } else { "prop" };
        let x = f64::from(rng.unit()) * 300.0 + 300.0;
        let z = f64::from(rng.unit()) * 300.0 + 300.0;
        let e = thing(&mut s, class, Some(at(x, z)));
        nets.push(e);
    }
    s.step();
    let ids: Vec<NetEntity> = nets
        .iter()
        .map(|e| s.server.core.net_entity(*e).unwrap())
        .collect();
    let conns: Vec<ConnectionId> = (0..3).map(|i| s.server_conn(i).unwrap()).collect();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        for b in v.to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for t in 0..300u64 {
        for (i, c) in conns.iter().enumerate() {
            let phase = t as f64 / 300.0 * std::f64::consts::TAU + i as f64 * 2.0;
            let pos = at(300.0 + 250.0 * phase.cos(), 300.0 + 250.0 * phase.sin());
            s.server.core.set_view(
                *c,
                Some(ViewPoint {
                    position: pos,
                    direction: Vec3::new(1.0, 0.0, 0.0),
                }),
            );
        }
        // A few entities move each tick.
        for k in 0..3 {
            let e = nets[((t * 7 + k * 13) % 60) as usize];
            let x = f64::from(rng.unit()) * 300.0 + 300.0;
            let z = f64::from(rng.unit()) * 300.0 + 300.0;
            place(&mut s, e, at(x, z));
        }
        s.step();
        for c in &conns {
            mix(u64::from(c.0));
            for n in &ids {
                if s.server.core.is_relevant(*c, *n) {
                    mix(u64::from(n.to_bits()));
                }
            }
        }
        mix(u64::from(s.last_send.relevancy_enters) << 32 | u64::from(s.last_send.relevancy_leaves));
    }
    s.check_all().unwrap();
    assert_eq!(hash, HASH, "the walk's relevant sets changed");
}

/// The client's copy of `e`'s `Position.x`, if it holds `e`.
fn client_x(s: &Session, client: usize, e: Entity) -> Option<f32> {
    let proxy = s.proxy(client, e)?;
    s.clients[client].world.get::<Position>(proxy).map(|p| p.x)
}

/// The REPL-06 review's probe: a policy drops an enemy whose `Despawn` the client holds back
/// (as a client withholding acks would). Nothing about it reaches the client after the drop, in
/// either send mode; once it is back in view its state is current again.
#[test]
fn nothing_about_a_dropped_entity_reaches_a_client_holding_back_its_despawn() {
    for mode in [
        euc_replication::SendMode::Delta,
        euc_replication::SendMode::FullState,
    ] {
        let mut s = spatial(1, 0.5);
        s.server.core.set_mode(mode);
        look(&mut s, 0, at(0.0, 0.0));
        let drop = Arc::new(Mutex::new(Vec::new()));
        s.server.core.add_policy(Wall {
            drop: Arc::clone(&drop),
            seen: Arc::new(Mutex::new(Vec::new())),
        });
        let enemy = thing(&mut s, "prop", Some(at(5.0, 0.0)));
        s.run(5);
        assert!(holds(&s, 0, enemy));
        let conn = s.server_conn(0).unwrap();
        faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 1_000);
        drop.lock()
            .unwrap()
            .push(s.server.core.net_entity(enemy).unwrap());
        // Dropped within one cadence; from then on its copy is frozen.
        let mut frozen = None;
        for k in 0..40 {
            let x = 10.0 + k as f32;
            s.server
                .world
                .insert(enemy, Position { x, y: 0.0 })
                .unwrap();
            s.step();
            let conn = s.server_conn(0).unwrap();
            let relevant = s
                .server
                .core
                .is_relevant(conn, s.server.core.net_entity(enemy).unwrap());
            if !relevant && frozen.is_none() {
                frozen = Some(client_x(&s, 0, enemy).expect("held, its `Despawn` blocked"));
            }
            if let Some(f) = frozen {
                assert_eq!(client_x(&s, 0, enemy), Some(f), "{mode:?}, tick {k}");
            }
        }
        assert!(frozen.is_some(), "{mode:?}: dropped");
        // A change while out of view, then back in view before the `Despawn` went: current
        // again, with no further change to carry it.
        s.server
            .world
            .insert(enemy, Position { x: 99.0, y: 0.0 })
            .unwrap();
        s.run(3);
        drop.lock().unwrap().clear();
        s.run(10);
        faults::clear();
        s.run(10);
        assert!(
            (client_x(&s, 0, enemy).unwrap() - 99.0).abs() < 0.02,
            "{mode:?}"
        );
        s.check_all().unwrap();
    }
}

#[test]
fn nothing_about_an_entity_past_its_grace_reaches_a_client_holding_back_its_despawn() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let e = thing(&mut s, "prop", Some(at(5.0, 0.0)));
    s.run(5);
    let conn = s.server_conn(0).unwrap();
    faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 1_000);
    place(&mut s, e, at(1_000.0, 0.0));
    let mut frozen = None;
    for k in 0..(GRACE_TICKS + 40) {
        s.server
            .world
            .insert(
                e,
                Position {
                    x: k as f32,
                    y: 0.0,
                },
            )
            .unwrap();
        s.step();
        let net = s.server.core.net_entity(e).unwrap();
        if k + 2 < GRACE_TICKS {
            assert!(s.server.core.is_relevant(conn, net), "in grace, still sent");
        }
        if !s.server.core.is_relevant(conn, net) && frozen.is_none() {
            frozen = client_x(&s, 0, e);
        }
        if let Some(f) = frozen {
            assert_eq!(client_x(&s, 0, e), Some(f), "tick {k}");
        }
    }
    assert!(frozen.is_some());
    faults::clear();
    s.run(5);
    assert!(!holds(&s, 0, e));
    s.check_all().unwrap();
}

#[test]
fn a_multicast_about_an_entity_out_of_view_is_not_delivered() {
    use common::rpcs::{rpc_builder, Wave};
    let mut b = rpc_builder();
    b.register::<Orders>().unwrap();
    let mut s = Session::configured_with(1, |_| None, &config(0.5), &b);
    s.server.core.set_relevancy_mode(RelevancyMode::Spatial);
    s.connect_all();
    look(&mut s, 0, at(0.0, 0.0));
    let drop = Arc::new(Mutex::new(Vec::new()));
    s.server.core.add_policy(Wall {
        drop: Arc::clone(&drop),
        seen: Arc::new(Mutex::new(Vec::new())),
    });
    let e = thing(&mut s, "pawn", Some(at(5.0, 0.0)));
    s.run(5);
    let net = s.server.core.net_entity(e).unwrap();
    let conn = s.server_conn(0).unwrap();
    s.server.core.multicast(net, Wave { id: 1 }).unwrap();
    s.step();
    let waves = |s: &Session| {
        s.clients[0]
            .world
            .resource::<euc_replication::RpcInbox<Wave>>()
            .map_or(0, |i| i.received().len())
    };
    assert_eq!(waves(&s), 1);
    faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 1_000);
    drop.lock().unwrap().push(net);
    s.run(5);
    assert!(holds(&s, 0, e), "its `Despawn` is held back");
    assert!(!s.server.core.is_relevant(conn, net));
    s.server.core.multicast(net, Wave { id: 2 }).unwrap();
    s.step();
    assert_eq!(waves(&s), 0, "not delivered");
    faults::clear();
}

// ---------- REPL-14: the policy hook ----------

/// The (client, entity) pairs a [`Coin`] drops.
type DropSet = Arc<Mutex<std::collections::BTreeSet<(ConnectionId, NetEntity)>>>;

/// Drops what its set names for each client; the driver changes the set every tick.
struct Coin {
    name: &'static str,
    cadence: u32,
    drop: DropSet,
}

impl RelevancyPolicy for Coin {
    type ClientState = ();

    fn name(&self) -> &'static str {
        self.name
    }

    fn filter(
        &self,
        client: &ClientView<'_>,
        _world: &World,
        candidates: &mut [RelevancyCandidate],
        out: &mut RelevancyVerdicts,
        _state: &mut (),
    ) {
        let drop = self.drop.lock().unwrap();
        for (i, c) in candidates.iter().enumerate() {
            if drop.contains(&(client.connection(), c.entity)) {
                out.set(i, RelevancyVerdict::Drop);
            }
        }
    }

    fn cadence_ticks(&self) -> u32 {
        self.cadence
    }
}

/// A seeded property test of REPL-14's gate: a client never receives anything about an entity a
/// policy dropped for it. Two policies (cadence 1 and 4) drop and keep entities at random for
/// two clients over a lossy link, in both send modes, with and without the clients' `Despawn`s
/// held back. Every tick the server writes the tick into each entity's snapshot (`Position`) and
/// team-only event (`Orders`) state, multicasts about one of them, and moves the ownership of
/// those dropped for client 0. A client may only ever show a value written at a tick the entity
/// was relevant to it, take an ownership change only through a tick it was relevant, and get a
/// multicast only about an entity relevant to it then.
#[test]
fn a_policy_drop_reaches_no_send_path() {
    use common::rpcs::{rpc_builder, Wave};
    use euc_math::{Rng, StreamId};
    use std::collections::{BTreeMap, BTreeSet};
    const TICKS: u64 = 240;
    for mode in [
        euc_replication::SendMode::Delta,
        euc_replication::SendMode::FullState,
    ] {
        for hold in [false, true] {
            let label = format!("{mode:?}, despawns held: {hold}");
            let mut b = rpc_builder();
            b.register::<Orders>().unwrap();
            b.register_class(NetClassDesc::new("loose", 50.0).with_always_relevant_to_owner(false))
                .unwrap();
            let lossy = |i: usize| {
                Some(NetConditioner::symmetric(
                    LinkModel {
                        latency_ms: 30.0,
                        jitter: JitterModel::Normal { sigma_ms: 8.0 },
                        loss: LossModel::Random { p: 0.10 },
                        ..LinkModel::default()
                    },
                    11 + i as u64,
                ))
            };
            let mut s = Session::configured_with(2, lossy, &config(0.5), &b);
            s.server.core.set_relevancy_mode(RelevancyMode::Spatial);
            s.set_mode(mode);
            s.connect_all();
            let conns: Vec<ConnectionId> = (0..2).map(|i| s.server_conn(i).unwrap()).collect();
            for (i, c) in conns.iter().enumerate() {
                look(&mut s, i, at(0.0, 0.0));
                s.server.core.set_team(*c, Some(NetTeam(1)));
            }
            let sets: Vec<DropSet> = (0..2).map(|_| Arc::default()).collect();
            s.server.core.add_policy(Coin {
                name: "coin.every",
                cadence: 1,
                drop: Arc::clone(&sets[0]),
            });
            s.server.core.add_policy(Coin {
                name: "coin.fourth",
                cadence: 4,
                drop: Arc::clone(&sets[1]),
            });
            assert_eq!(
                s.server.core.policies().collect::<Vec<_>>(),
                ["coin.every", "coin.fourth"]
            );
            let entities: Vec<Entity> = (0..10)
                .map(|k| {
                    let e = thing(&mut s, "loose", Some(at(2.0 + 3.0 * f64::from(k), 0.0)));
                    s.server.world.insert(e, NetTeam(1)).unwrap();
                    s.server.world.insert(e, Orders(0)).unwrap();
                    e
                })
                .collect();
            s.run(10);
            let nets: Vec<NetEntity> = entities
                .iter()
                .map(|e| s.server.core.net_entity(*e).unwrap())
                .collect();
            if hold {
                for c in &conns {
                    faults::inject(*c, FaultKind::Despawn, SendFault::Blocked, 1_000_000);
                }
            }
            let mut rng = Rng::stream(5, StreamId(14));
            // relevant[(client, entity)] = the ticks it was relevant at.
            let mut relevant: BTreeMap<(usize, usize), BTreeSet<u64>> = BTreeMap::new();
            // The server's owner changes for each entity: (tick, owned by client 0).
            let mut owner_log: Vec<Vec<(u64, bool)>> = vec![vec![(0, false)]; entities.len()];
            let mut seen_owned = vec![false; entities.len()];
            let start = s.tick;
            let (mut drops, mut checks, mut waves) = (0u32, 0u32, 0u32);
            for _ in 0..TICKS {
                let t = s.tick + 1;
                for set in &sets {
                    let mut set = set.lock().unwrap();
                    for c in &conns {
                        for n in &nets {
                            if rng.f64() < 0.06 && !set.remove(&(*c, *n)) {
                                set.insert((*c, *n));
                            }
                        }
                    }
                }
                for (k, e) in entities.iter().enumerate() {
                    let w = &mut s.server.world;
                    w.insert(
                        *e,
                        Position {
                            x: t as f32,
                            y: 0.0,
                        },
                    )
                    .unwrap();
                    w.insert(*e, Orders(t as u8)).unwrap();
                    // An entity dropped for client 0 by the cadence-1 policy changes hands.
                    if sets[0].lock().unwrap().contains(&(conns[0], nets[k])) && t.is_multiple_of(5)
                    {
                        let owned = !owner_log[k].last().unwrap().1;
                        w.set_owner(*e, owned.then_some(conns[0]), None);
                        owner_log[k].push((t, owned));
                    }
                }
                let about = nets[(t % nets.len() as u64) as usize];
                if s.server.core.multicast(about, Wave { id: t as u8 }).is_ok() {
                    waves += 1;
                }
                s.step();
                assert_eq!(s.tick, t);
                for (i, c) in conns.iter().enumerate() {
                    for (k, n) in nets.iter().enumerate() {
                        if s.server.core.is_relevant(*c, *n) {
                            relevant.entry((i, k)).or_default().insert(t);
                        } else {
                            drops += 1;
                        }
                    }
                }
                let was = |i: usize, k: usize, from: u64, to: u64| {
                    relevant
                        .get(&(i, k))
                        .is_some_and(|r| r.range(from..=to).next().is_some())
                };
                for i in 0..conns.len() {
                    for (k, e) in entities.iter().enumerate() {
                        let Some(proxy) = s.proxy(i, *e) else {
                            continue;
                        };
                        let w = &s.clients[i].world;
                        // Snapshot state: the tick it was written at, sent while relevant.
                        if let Some(p) = w.get::<Position>(proxy)
                            && p.x >= start as f32 + 1.0
                        {
                            let at = p.x.round() as u64;
                            assert!(was(i, k, at, at), "{label}: position of tick {at}");
                            checks += 1;
                        }
                        // Event state the same way (ticks fit a u8 here).
                        if let Some(o) = w.get::<Orders>(proxy)
                            && u64::from(o.0) > start
                        {
                            let at = u64::from(o.0);
                            assert!(was(i, k, at, at), "{label}: orders of tick {at}");
                            checks += 1;
                        }
                    }
                    // Multicasts: only about an entity relevant to the client when sent.
                    if let Some(inbox) = s.clients[i]
                        .world
                        .resource::<euc_replication::RpcInbox<Wave>>()
                    {
                        for r in inbox.received() {
                            let k = nets.iter().position(|n| Some(*n) == r.about).unwrap();
                            assert!(
                                was(i, k, r.tick, t),
                                "{label}: a multicast of tick {}",
                                r.tick
                            );
                            checks += 1;
                        }
                    }
                }
                // Ownership: a change reaches client 0 only through a tick it was relevant.
                for (k, n) in nets.iter().enumerate() {
                    // A proxy that left takes its ownership record with it; that is no change.
                    let Some(owned) = s.clients[0].core.ownership(*n).map(|o| o.owned) else {
                        continue;
                    };
                    if owned != seen_owned[k] {
                        let set_at = owner_log[k]
                            .iter()
                            .rev()
                            .find(|(at, v)| *v == owned && *at <= t)
                            .map(|(at, _)| *at)
                            .unwrap();
                        assert!(
                            was(0, k, set_at, t),
                            "{label}: an ownership change of tick {set_at}"
                        );
                        seen_owned[k] = owned;
                        checks += 1;
                    }
                }
            }
            assert!(drops > 500, "{label}: {drops} client-entity ticks dropped");
            assert!(checks > 1000, "{label}: {checks} values checked");
            assert!(waves > 100, "{label}");
            assert!(
                owner_log.iter().map(Vec::len).sum::<usize>() > entities.len() + 10,
                "{label}: ownership moved"
            );
            faults::clear();
        }
    }
}

/// A policy a plugin queues through the world, and one added on the server's handle mid-session,
/// each drop an entity already relevant at their very next send, whatever their cadence.
#[test]
fn a_policy_added_mid_session_drops_at_the_next_send() {
    for queued in [false, true] {
        let mut s = spatial(1, 0.5);
        look(&mut s, 0, at(0.0, 0.0));
        let e = thing(&mut s, "prop", Some(at(5.0, 0.0)));
        let other = thing(&mut s, "prop", Some(at(8.0, 0.0)));
        s.run(5);
        assert!(holds(&s, 0, e));
        let conn = s.server_conn(0).unwrap();
        let net = s.server.core.net_entity(e).unwrap();
        // Pick a tick at which a cadence-64 policy would not be due for this client.
        while (s.tick + 1 + u64::from(conn.0)).is_multiple_of(64) {
            s.step();
        }
        let wall = Coin {
            name: "late",
            cadence: 64,
            drop: Arc::new(Mutex::new([(conn, net)].into_iter().collect())),
        };
        if queued {
            s.server.world.add_relevancy_policy(wall);
        } else {
            s.server.core.add_policy(wall);
        }
        s.step();
        assert!(!s.server.core.is_relevant(conn, net), "queued: {queued}");
        assert!(!holds(&s, 0, e), "despawned at that send, queued: {queued}");
        assert!(holds(&s, 0, other), "the policy dropped only its entity");
        assert_eq!(s.server.core.policies().collect::<Vec<_>>(), ["late"]);
        s.check_all().unwrap();
    }
}

/// Policies queued through the world go after the server's own, in the order queued; on a
/// client the queue does nothing.
#[test]
fn queued_policies_follow_the_servers_in_order_and_do_nothing_on_a_client() {
    let mut s = spatial(1, 0.5);
    let none = || Arc::new(Mutex::new(std::collections::BTreeSet::new()));
    s.server.core.add_policy(Coin {
        name: "first",
        cadence: 4,
        drop: none(),
    });
    s.server.world.add_relevancy_policy(Coin {
        name: "second",
        cadence: 4,
        drop: none(),
    });
    s.server.world.add_relevancy_policy(Coin {
        name: "third",
        cadence: 4,
        drop: none(),
    });
    s.step();
    assert_eq!(
        s.server.core.policies().collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
    s.clients[0].world.add_relevancy_policy(Coin {
        name: "client",
        cadence: 4,
        drop: none(),
    });
    s.run(3);
    assert_eq!(s.server.core.policies().count(), 3);
    s.check_all().unwrap();
}

static STATES_LIVE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// One client's state for [`Hysteresis`]: the passes it has seen, and a live count.
struct Passes(u32);

impl Default for Passes {
    fn default() -> Self {
        STATES_LIVE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Passes(0)
    }
}

impl Drop for Passes {
    fn drop(&mut self) {
        STATES_LIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Counts its passes per client in its state, and logs `(policy, client, count)`.
struct Hysteresis {
    name: &'static str,
    log: PassLog,
}

/// `(policy, client, count)` for each pass.
type PassLog = Arc<Mutex<Vec<(&'static str, ConnectionId, u32)>>>;

impl RelevancyPolicy for Hysteresis {
    type ClientState = Passes;

    fn name(&self) -> &'static str {
        self.name
    }

    fn filter(
        &self,
        client: &ClientView<'_>,
        _world: &World,
        _candidates: &mut [RelevancyCandidate],
        _out: &mut RelevancyVerdicts,
        state: &mut Passes,
    ) {
        state.0 += 1;
        self.log
            .lock()
            .unwrap()
            .push((self.name, client.connection(), state.0));
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }
}

/// A policy's state is its own for each client: two policies and two clients count apart; a
/// state is made on a client's first pass, never for a connection id that is not connected, and
/// dropped with the client.
#[test]
fn policy_state_is_per_client_and_per_policy_and_goes_with_the_client() {
    use euc_transport::DisconnectReason;
    let mut s = spatial(2, 0.5);
    let log = Arc::new(Mutex::new(Vec::new()));
    for name in ["a", "b"] {
        s.server.core.add_policy(Hysteresis {
            name,
            log: Arc::clone(&log),
        });
    }
    for i in 0..2 {
        look(&mut s, i, at(0.0, 0.0));
    }
    thing(&mut s, "prop", Some(at(5.0, 0.0)));
    // A view for an id nobody holds: the next send's reconcile drops it before any pass.
    s.server.core.set_view(
        ConnectionId(0xdead),
        Some(ViewPoint {
            position: at(0.0, 0.0),
            direction: Vec3::new(1.0, 0.0, 0.0),
        }),
    );
    s.run(10);
    let conns: Vec<ConnectionId> = (0..2).map(|i| s.server_conn(i).unwrap()).collect();
    {
        let log = log.lock().unwrap();
        for name in ["a", "b"] {
            for c in &conns {
                let counts: Vec<u32> = log
                    .iter()
                    .filter(|(n, cc, _)| *n == name && cc == c)
                    .map(|(_, _, k)| *k)
                    .collect();
                assert!(counts.len() >= 9, "{name} {c:?}: {counts:?}");
                assert_eq!(
                    counts,
                    (1..=counts.len() as u32).collect::<Vec<_>>(),
                    "{name} {c:?}: counted alone"
                );
            }
        }
        assert!(log.iter().all(|(_, c, _)| conns.contains(c)));
    }
    assert_eq!(STATES_LIVE.load(std::sync::atomic::Ordering::SeqCst), 4);
    s.server
        .endpoint
        .disconnect(conns[1], DisconnectReason::Kicked);
    s.run(5);
    assert_eq!(
        STATES_LIVE.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the leaving client's states went with it"
    );
}

/// REPL-07 review, R5: with the byte budget saturated, an entity held back that leaves
/// relevance is never written, and the client's queue and backlog keep only relevant entities.
#[test]
fn a_held_entity_that_leaves_is_never_written_and_leaves_the_backlog() {
    let mut s = spatial(1, 0.0);
    s.server.core.set_budget_kbps(8, 16);
    look(&mut s, 0, at(0.0, 0.0));
    let conn = s.server_conn(0).unwrap();
    let near: Vec<Entity> = (0..200)
        .map(|k| {
            thing(
                &mut s,
                "prop",
                Some(at(f64::from(k % 20), f64::from(k / 20))),
            )
        })
        .collect();
    let mut rng = Rng(5);
    let churn = |s: &mut Session, list: &[Entity], rng: &mut Rng| {
        for &e in list {
            let p = Position {
                x: rng.unit() * 100.0,
                y: rng.unit() * 100.0,
            };
            s.server.world.insert(e, p).unwrap();
        }
    };
    // Every entity changes every tick: the budget holds most of them back.
    let mut deferred = 0;
    for _ in 0..40 {
        churn(&mut s, &near, &mut rng);
        s.step();
        deferred += s.last_send.budget_deferred;
    }
    assert!(deferred > 0, "the budget is saturated");
    let (_, waiting) = s.server.core.sent_at(conn, s.tick);
    assert!(waiting.len() > 50, "a backlog: {}", waiting.len());
    // Half leave; every entity keeps changing.
    let (gone, stay) = near.split_at(100);
    for &e in gone {
        place(&mut s, e, at(5_000.0, 0.0));
    }
    let gone_nets: Vec<NetEntity> = gone
        .iter()
        .map(|&e| s.server.core.net_entity(e).unwrap())
        .collect();
    for _ in 0..60 {
        churn(&mut s, &near, &mut rng);
        s.step();
        let (sent, waiting) = s.server.core.sent_at(conn, s.tick);
        assert!(
            sent.iter().all(|n| !gone_nets.contains(n)),
            "an entity that left was written"
        );
        assert!(
            waiting.iter().all(|n| !gone_nets.contains(n)),
            "an entity that left is still held"
        );
        assert!(waiting.len() <= stay.len());
    }
    for &e in gone {
        assert!(!holds(&s, 0, e));
    }
}

// REPL-26: an entity with a `NetRelevancyParent` is relevant exactly when its root is.

use euc_replication::NetRelevancyParent;

/// A `prop` parent at `parent_at` and a `prop` child carried by it, placed at `child_at`.
fn carried(s: &mut Session, parent_at: WorldPos, child_at: WorldPos) -> (Entity, Entity) {
    let parent = thing(s, "prop", Some(parent_at));
    let child = thing(s, "prop", Some(child_at));
    s.server
        .world
        .insert(child, NetRelevancyParent(parent))
        .unwrap();
    (parent, child)
}

/// Steps once and checks that client `client` holds `child` exactly when it holds `parent`.
fn step_together(s: &mut Session, client: usize, parent: Entity, child: Entity) -> bool {
    s.step();
    let (p, c) = (holds(s, client, parent), holds(s, client, child));
    assert_eq!(p, c, "tick {}: parent held {p}, child held {c}", s.tick);
    s.check_all().unwrap();
    p
}

#[test]
fn a_child_is_relevant_exactly_when_its_parent_is_through_grace() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    // The child stands by the view, the parent out of range: neither is held.
    let (parent, child) = carried(&mut s, at(1_000.0, 0.0), at(1.0, 0.0));
    for _ in 0..3 {
        assert!(!step_together(&mut s, 0, parent, child));
    }
    // The parent comes in: both, in the same send.
    place(&mut s, parent, at(10.0, 0.0));
    assert!(step_together(&mut s, 0, parent, child));
    // The parent leaves: both stay through its grace and go in the same send.
    place(&mut s, parent, at(1_000.0, 0.0));
    let mut left = None;
    for k in 0..GRACE_TICKS + 5 {
        if !step_together(&mut s, 0, parent, child) {
            left = Some(k);
            break;
        }
    }
    assert!(left.is_some_and(|k| k >= GRACE_TICKS - 2), "{left:?}");
    // Back within range from a far child: both again.
    place(&mut s, child, at(5_000.0, 0.0));
    place(&mut s, parent, at(5.0, 0.0));
    assert!(step_together(&mut s, 0, parent, child));
    // The parent despawns: the child falls back to the ordinary rules at its own place, far
    // away, and leaves after the spatial grace.
    s.server.world.despawn(parent).unwrap();
    s.run(GRACE_TICKS + 3);
    assert!(!holds(&s, 0, child));
    s.check_all().unwrap();
}

#[test]
fn a_policy_that_drops_the_parent_drops_the_child_and_never_judges_it() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let drop = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    s.server.core.add_policy(Wall {
        drop: Arc::clone(&drop),
        seen: Arc::clone(&seen),
    });
    let (parent, child) = carried(&mut s, at(5.0, 0.0), at(6.0, 0.0));
    assert!(step_together(&mut s, 0, parent, child));
    let (pn, cn) = (
        s.server.core.net_entity(parent).unwrap(),
        s.server.core.net_entity(child).unwrap(),
    );
    drop.lock().unwrap().push(pn);
    let mut gone = false;
    for _ in 0..6 {
        gone |= !step_together(&mut s, 0, parent, child);
    }
    assert!(gone, "the drop took both");
    assert!(
        seen.lock().unwrap().iter().all(|(e, _)| *e != cn),
        "the policy was asked about the child"
    );
    drop.lock().unwrap().clear();
    s.run(2);
    assert!(holds(&s, 0, parent) && holds(&s, 0, child));
}

#[test]
fn the_owner_and_forced_clients_hold_a_child_whose_parent_is_hidden() {
    let mut s = spatial(2, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    look(&mut s, 1, at(0.0, 0.0));
    let (parent, child) = carried(&mut s, at(1_000.0, 0.0), at(1.0, 0.0));
    s.own(child, 0);
    s.run(3);
    assert!(holds(&s, 0, child), "the owner holds its own carried child");
    assert!(!holds(&s, 1, child));
    assert!(!holds(&s, 0, parent) && !holds(&s, 1, parent));
    let conn = s.server_conn(1).unwrap();
    let until = s.tick + 10;
    s.server.world.force_relevant(child, conn, until);
    s.run(2);
    assert!(holds(&s, 1, child), "a forced child is held");
    s.check_all().unwrap();
}

#[test]
fn a_parent_beats_a_global_class_and_a_chain_follows_its_root() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let root = thing(&mut s, "prop", Some(at(1_000.0, 0.0)));
    let middle = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    let global = thing(&mut s, "mode", None);
    let w = &mut s.server.world;
    w.insert(middle, NetRelevancyParent(root)).unwrap();
    w.insert(global, NetRelevancyParent(middle)).unwrap();
    s.run(3);
    assert!(!holds(&s, 0, middle) && !holds(&s, 0, global));
    let explained = s
        .server
        .core
        .explain_relevancy(
            s.server_conn(0).unwrap(),
            s.server.core.net_entity(global).unwrap(),
        )
        .unwrap();
    assert_eq!(explained.root, s.server.core.net_entity(root));
    assert!(explained.policies.is_empty());
    place(&mut s, root, at(3.0, 0.0));
    s.run(2);
    assert!(holds(&s, 0, root) && holds(&s, 0, middle) && holds(&s, 0, global));
    s.check_all().unwrap();
}

#[test]
fn a_missing_parent_or_a_cycle_falls_back_to_the_ordinary_rules() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    // A parent that is not replicated.
    let loose = s.server.world.spawn();
    let orphan = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    s.server
        .world
        .insert(orphan, NetRelevancyParent(loose))
        .unwrap();
    // Two entities parented on each other.
    let a = thing(&mut s, "prop", Some(at(2.0, 0.0)));
    let b = thing(&mut s, "prop", Some(at(3.0, 0.0)));
    s.server.world.insert(a, NetRelevancyParent(b)).unwrap();
    s.server.world.insert(b, NetRelevancyParent(a)).unwrap();
    s.run(3);
    assert!(holds(&s, 0, orphan), "a missing parent fails open");
    assert!(holds(&s, 0, a) && holds(&s, 0, b), "a cycle is cut");
    s.check_all().unwrap();
}

#[test]
fn a_child_waits_for_a_pending_parent_then_falls_back() {
    let mut s = spatial(2, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    look(&mut s, 1, at(0.0, 0.0));
    // A parent whose class this server's registry does not hold: replicated, never assigned.
    let mut other = registrations();
    other
        .register_class(NetClassDesc::new("unknown", 10.0))
        .unwrap();
    let unknown = other
        .finish(&mut World::new(euc_ecs::WorldDesc::default()))
        .unwrap()
        .class("unknown")
        .unwrap();
    let parent = s.server.world.spawn();
    s.server
        .world
        .insert(
            parent,
            NetReplicate {
                class: unknown,
                template: None,
            },
        )
        .unwrap();
    let child = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    s.server
        .world
        .insert(child, NetRelevancyParent(parent))
        .unwrap();
    s.own(child, 0);
    for _ in 0..GRACE_TICKS {
        s.step();
        assert!(!holds(&s, 1, child), "tick {}: sent while pending", s.tick);
    }
    assert!(holds(&s, 0, child), "the owner holds it while pending");
    s.run(4);
    assert!(
        holds(&s, 1, child),
        "a parent that never resolves is missing"
    );
    s.check_all().unwrap();
}

#[test]
fn a_parent_and_child_spawned_together_reach_a_client_together() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let drop = Arc::new(Mutex::new(Vec::new()));
    s.server.core.add_policy(Wall {
        drop: Arc::clone(&drop),
        seen: Arc::default(),
    });
    // Spawned in the same tick, the child first, so its NetEntity is the lower.
    let child = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    let parent = thing(&mut s, "prop", Some(at(2.0, 0.0)));
    s.server
        .world
        .insert(child, NetRelevancyParent(parent))
        .unwrap();
    assert!(step_together(&mut s, 0, parent, child));
    // A pair the policy then hides goes together.
    let child2 = thing(&mut s, "prop", Some(at(1.0, 0.0)));
    let parent2 = thing(&mut s, "prop", Some(at(2.0, 0.0)));
    s.server
        .world
        .insert(child2, NetRelevancyParent(parent2))
        .unwrap();
    // The parent's NetEntity is only known once assigned; the policy drops it from then on.
    s.step();
    let pn = s.server.core.net_entity(parent2).unwrap();
    drop.lock().unwrap().push(pn);
    for _ in 0..8 {
        step_together(&mut s, 0, parent2, child2);
    }
    assert!(!holds(&s, 0, child2));
}

/// REPL-32: what a client can be left holding when a send is lost, for each kind of change. A
/// `Despawn`, an ownership note and a relevance leave go on `events`, which transport resends;
/// snapshot-stream values and removals, and the owner-only, skip-owner and team-only components
/// that an ownership or team change adds and removes, go in snapshots, where a loss is a guess
/// that a late datagram proves wrong. Twelve entities over a link with 30% loss change value
/// and lose and regain components, with values from small sets so that a state often returns
/// to the one a client acked, and take the routes in `routes`. After a clean second every
/// client holds exactly its view. 48 seeds each.
fn heavy_loss(routes: u32) {
    let only: Option<u64> = std::env::var("SEED").ok().map(|v| v.parse().unwrap());
    let cases: Vec<u64> = only.map_or((0..48).collect(), |o| vec![o]);
    std::thread::scope(|scope| {
        for chunk in cases.chunks(12) {
            scope.spawn(move || {
                for &seed in chunk {
                    heavy_loss_run(seed, routes);
                }
            });
        }
    });
}

/// Entities die, and their indices are reused.
const DIE: u32 = 1;
/// Ownership moves between the two clients and nobody.
const OWN: u32 = 1 << 1;
/// Entities leave both clients' range and come back.
const LEAVE: u32 = 1 << 2;
/// Entities change team, and with it who sees their team-only state.
const TEAM: u32 = 1 << 3;

#[test]
fn values_and_removals_converge_under_heavy_loss() {
    heavy_loss(0);
}

#[test]
fn despawns_converge_under_heavy_loss() {
    heavy_loss(DIE);
}

#[test]
fn ownership_changes_converge_under_heavy_loss() {
    heavy_loss(OWN);
}

#[test]
fn leaves_and_re_enters_converge_under_heavy_loss() {
    heavy_loss(LEAVE);
}

#[test]
fn team_changes_converge_under_heavy_loss() {
    heavy_loss(TEAM);
}

#[test]
fn every_route_at_once_converges_under_heavy_loss() {
    heavy_loss(DIE | OWN | LEAVE | TEAM);
}

fn heavy_loss_run(seed: u64, routes: u32) {
    use euc_replication::Owner;
    let mut rng = Rng(seed + 1);
    let link = |i: usize| {
        Some(NetConditioner::symmetric(
            LinkModel {
                latency_ms: 30.0,
                jitter: JitterModel::Normal { sigma_ms: 8.0 },
                loss: LossModel::Random { p: 0.30 },
                duplicate_p: 0.02,
                reorder_p: 0.05,
                ..LinkModel::default()
            },
            seed * 10 + i as u64,
        ))
    };
    let mut s = spatial_with(2, 0.2, link);
    let conns: Vec<ConnectionId> = (0..2).map(|i| s.server_conn(i).unwrap()).collect();
    for (i, c) in conns.iter().enumerate() {
        look(&mut s, i, at(0.0, 0.0));
        s.server.core.set_team(*c, Some(NetTeam(1 + i as u16)));
    }
    let (near, far) = (at(5.0, 0.0), at(PROP_R * 4.0, 0.0));
    let mut live: Vec<Entity> = Vec::new();
    for _ in 0..180 {
        while live.len() < 12 {
            let e = thing(&mut s, "loose", Some(near));
            live.push(e);
        }
        for _ in 0..4 {
            let e = live[rng.below(live.len() as u64) as usize];
            let v = rng.below(2) as u8;
            let w = &mut s.server.world;
            let pick = rng.below(14);
            let off = match pick {
                0 | 1 => routes & LEAVE == 0,
                4 | 5 => routes & OWN == 0,
                6 | 7 => routes & TEAM == 0,
                _ => false,
            };
            if off {
                continue;
            }
            match pick {
                0 => w.insert(e, NetOrigin(near)).unwrap(),
                1 => w.insert(e, NetOrigin(far)).unwrap(),
                2 | 3 => w
                    .insert(
                        e,
                        Position {
                            x: f32::from(v),
                            y: 2.0,
                        },
                    )
                    .unwrap(),
                4 => w.insert(e, Owner(conns[usize::from(v)])).unwrap(),
                5 => w.remove::<Owner>(e).unwrap(),
                6 => w.insert(e, NetTeam(1 + u16::from(v))).unwrap(),
                7 => w.remove::<NetTeam>(e).unwrap(),
                8 => w.insert(e, Plan(v)).unwrap(),
                9 => w.remove::<Plan>(e).unwrap(),
                10 => w
                    .insert(
                        e,
                        Ammo {
                            rounds: u16::from(v),
                        },
                    )
                    .unwrap(),
                11 => w.remove::<Ammo>(e).unwrap(),
                12 => w.insert(e, Pose { lean: f32::from(v) }).unwrap(),
                _ => w.remove::<Pose>(e).unwrap(),
            }
        }
        if routes & DIE != 0 && rng.below(100) < 6 {
            let at = rng.below(live.len() as u64) as usize;
            let e = live.swap_remove(at);
            s.server.world.despawn(e).unwrap();
        }
        s.step();
    }
    for (i, c) in s.clients.iter_mut().enumerate() {
        assert!(c.endpoint.set_conditioner(&NetConditioner::symmetric(
            LinkModel::default(),
            seed * 10 + 5 + i as u64
        )));
    }
    s.run(90);
    s.check_all()
        .unwrap_or_else(|e| panic!("routes {routes:#06b}, seed {seed}: {e}"));
}

/// The REPL-32 review's N2: a snapshot flight from before a `Despawn`, acked after the entity
/// re-entered with the same `NetEntity`, makes no baseline for the new stay. Deterministic: no
/// loss, 100 ms each way, so the flight is still out when the entity leaves and comes back.
#[test]
fn a_flight_from_before_a_despawn_makes_no_baseline_after_re_entry() {
    let link = |i: usize| {
        Some(NetConditioner::symmetric(
            LinkModel {
                latency_ms: 100.0,
                ..LinkModel::default()
            },
            90 + i as u64,
        ))
    };
    let mut s = spatial_with(1, 0.0, link);
    look(&mut s, 0, at(0.0, 0.0));
    let (near, far) = (at(5.0, 0.0), at(PROP_R * 4.0, 0.0));
    let e = thing(&mut s, "loose", Some(near));
    s.run(60);
    s.check_complete().unwrap();
    let (mut missing, mut nacks, mut despawned, mut spawned) = (0, 0, 0, 0);
    let mut step = |s: &mut Session| {
        s.step();
        let r = s.clients[0].last.as_ref().unwrap();
        missing += r.missing_baseline;
        nacks += r.nacks_sent;
        despawned += r.despawned;
        spawned += r.spawned;
    };
    // A state in flight, then a leave and a re-entry inside its round trip.
    s.server
        .world
        .insert(e, Position { x: 5.0, y: 2.0 })
        .unwrap();
    step(&mut s);
    s.server.world.insert(e, NetOrigin(far)).unwrap();
    step(&mut s);
    s.server.world.insert(e, NetOrigin(near)).unwrap();
    for _ in 0..120 {
        step(&mut s);
    }
    assert_eq!((despawned, spawned), (1, 1), "one leave and one re-entry");
    assert_eq!(
        (missing, nacks),
        (0, 0),
        "no delta against the old stay's state"
    );
    s.check_complete().unwrap();
    let p = s.proxy(0, e).unwrap();
    let x = s.clients[0].world.get::<Position>(p).unwrap().x;
    assert!((x - 5.0).abs() < 0.01, "the client is at {x}");
}

/// About 216 bytes on the wire, to hold `events` up behind a path's datagram limit (REPL-33).
#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event)]
pub struct HeldNote {
    pub a: i64,
    pub b: i64,
    pub c: i64,
    pub d: i64,
    pub e: i64,
    pub f: i64,
    pub g: i64,
    pub h: i64,
    pub i: i64,
    pub j: i64,
    pub k: i64,
    pub l: i64,
    pub m: i64,
    pub n: i64,
    pub o: i64,
    pub p: i64,
    pub q: i64,
    pub r: i64,
    pub s: i64,
    pub t: i64,
    pub u: i64,
    pub v: i64,
    pub w: i64,
    pub x: i64,
}
impl Component for HeldNote {}

/// REPL-33: an entity spawns, leaves and re-enters while `events` is held, so its second
/// `Spawn` is still undelivered when the first one is; the client ends on the server's state.
#[test]
fn a_re_entry_while_events_is_held_converges() {
    let link = |max_datagram: Option<u16>| NetConditioner {
        upstream: LinkModel {
            latency_ms: 20.0,
            ..LinkModel::default()
        },
        downstream: LinkModel {
            latency_ms: 20.0,
            max_datagram,
            ..LinkModel::default()
        },
        seed: 3,
    };
    let mut b = registrations();
    b.register::<HeldNote>().unwrap();
    let mut s = Session::configured_with(1, |_| Some(link(None)), &config(0.0), &b);
    s.server.core.set_relevancy_mode(RelevancyMode::Spatial);
    s.connect_all();
    look(&mut s, 0, at(0.0, 0.0));
    let (near, far) = (at(5.0, 0.0), at(PROP_R * 4.0, 0.0));
    let blocker = thing(&mut s, "mode", None);
    s.run(30);
    // Hold `events`: the blocker's big `EventState` cannot pass the path.
    s.clients[0].endpoint.set_conditioner(&link(Some(200)));
    let v = i64::MAX / 3;
    s.server
        .world
        .insert(
            blocker,
            HeldNote {
                a: v,
                b: v,
                c: v,
                d: v,
                e: v,
                f: v,
                g: v,
                h: v,
                i: v,
                j: v,
                k: v,
                l: v,
                m: v,
                n: v,
                o: v,
                p: v,
                q: v,
                r: v,
                s: v,
                t: v,
                u: v,
                v,
                w: v,
                x: v,
            },
        )
        .unwrap();
    s.step();
    let e = thing(&mut s, "loose", Some(near));
    s.run(5);
    s.server.world.insert(e, NetOrigin(far)).unwrap();
    s.run(5);
    s.server.world.insert(e, NetOrigin(near)).unwrap();
    for t in 0..20 {
        let x = 3.0 + t as f32 * 0.5;
        s.server.world.insert(e, Position { x, y: 2.0 }).unwrap();
        // The blocker moves too, so snapshots reach the client and its buffer ages.
        s.server
            .world
            .insert(
                blocker,
                Position {
                    x: t as f32,
                    y: 0.0,
                },
            )
            .unwrap();
        s.step();
    }
    for t in 0..70 {
        s.server
            .world
            .insert(
                blocker,
                Position {
                    x: 20.0 + t as f32,
                    y: 0.0,
                },
            )
            .unwrap();
        s.step();
    }
    assert!(s.proxy(0, e).is_none(), "every `Spawn` is still held");
    s.clients[0].endpoint.set_conditioner(&link(None));
    s.run(180);
    s.check_complete().unwrap();
    let p = s.proxy(0, e).unwrap();
    let x = s.clients[0].world.get::<Position>(p).unwrap().x;
    assert!((x - 12.5).abs() < 0.01, "the client is at {x}");
}

/// VOX-08d (the VOX-08 ruling's V4): `multicast_reaches` read between two sends is exactly
/// whether a multicast queued for the send before it was delivered, across a `Spawn` and a
/// `Despawn` that are held back. While the spawn is held the entity is relevant but not reached;
/// while the despawn is held the client still holds it, but it is neither relevant nor reached.
#[test]
fn multicast_reaches_is_what_multicast_uses() {
    use common::rpcs::{rpc_builder, Wave};
    let mut b = rpc_builder();
    b.register::<Orders>().unwrap();
    let mut s = Session::configured_with(1, |_| None, &config(0.0), &b);
    s.server.core.set_relevancy_mode(RelevancyMode::Spatial);
    s.connect_all();
    look(&mut s, 0, at(0.0, 0.0));
    let conn = s.server_conn(0).unwrap();
    let waves = |s: &Session| {
        s.clients[0]
            .world
            .resource::<euc_replication::RpcInbox<Wave>>()
            .map_or(0, |i| i.received().len())
    };
    faults::inject(conn, FaultKind::Spawn, SendFault::Blocked, 4);
    let e = thing(&mut s, "pawn", Some(at(5.0, 0.0)));
    s.step();
    let net = s.server.core.net_entity(e).unwrap();
    let (mut held_spawn, mut held_despawn, mut delivered) = (0, 0, 0);
    for k in 0..40u8 {
        if k == 12 {
            faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 1_000);
            place(&mut s, e, at(1_000.0, 0.0));
        }
        if k == 24 {
            faults::clear();
        }
        if k == 30 {
            place(&mut s, e, at(5.0, 0.0));
        }
        s.server.core.multicast(net, Wave { id: k }).unwrap();
        s.step();
        let reaches = s.server.core.multicast_reaches(conn, net);
        assert_eq!(waves(&s) == 1, reaches, "tick {k}");
        let relevant = s.server.core.is_relevant(conn, net);
        held_spawn += usize::from(relevant && !holds(&s, 0, e));
        held_despawn += usize::from(!relevant && holds(&s, 0, e));
        delivered += usize::from(reaches);
        assert!(!reaches || (relevant && holds(&s, 0, e)), "tick {k}");
    }
    assert!(held_spawn > 0, "a spawn was held back");
    assert!(held_despawn > 0, "a despawn was held back");
    assert!(delivered > 0 && delivered < 40);
    assert!(holds(&s, 0, e) && s.server.core.multicast_reaches(conn, net));
    assert!(!s.server.core.multicast_reaches(ConnectionId(u32::MAX), net));
}

/// VOX-12: `multicast_reached` is exactly the set `multicast_reaches` is true for, in strictly
/// ascending order, across entities entering and leaving, the despawn grace, a held `Spawn` and
/// a held `Despawn`; `None` for a connection that is not a client.
#[test]
fn multicast_reached_is_the_set_multicast_reaches_is_true_for() {
    let mut s = spatial(1, 0.5);
    look(&mut s, 0, at(0.0, 0.0));
    let conn = s.server_conn(0).unwrap();
    let mut things: Vec<Entity> = (0..12)
        .map(|i| thing(&mut s, "pawn", Some(at(f64::from(i) * 4.0, 0.0))))
        .collect();
    s.step();
    let (mut grace, mut held_spawn, mut held_despawn, mut empty) = (0, 0, 0, 0);
    for k in 0..200u32 {
        match k {
            15 => things.push(thing(&mut s, "pawn", Some(at(3.0, 0.0)))),
            // A third come back in at 40: their spawns are held back for a while.
            38 => faults::inject(conn, FaultKind::Spawn, SendFault::Blocked, 1_000),
            46 => faults::clear(),
            50 => faults::inject(conn, FaultKind::Despawn, SendFault::Blocked, 1_000),
            130 => faults::clear(),
            _ => {}
        }
        // Every 40 ticks a third move out of range, past the grace, and the rest back in.
        for (i, &e) in things.iter().enumerate() {
            let far = (k as usize / 40 + i).is_multiple_of(3);
            let x = if far {
                1_000.0 + i as f64
            } else {
                i as f64 * 4.0
            };
            place(&mut s, e, at(x, 0.0));
        }
        s.step();
        let core = &s.server.core;
        let reached: Vec<NetEntity> = core.multicast_reached(conn).unwrap().collect();
        assert!(
            reached.windows(2).all(|w| w[0] < w[1]),
            "tick {k}: not strictly ascending"
        );
        let nets: Vec<NetEntity> = things.iter().filter_map(|&e| core.net_entity(e)).collect();
        let mut expected: Vec<NetEntity> = nets
            .iter()
            .copied()
            .filter(|&n| core.multicast_reaches(conn, n))
            .collect();
        expected.sort();
        let ours: Vec<NetEntity> = reached
            .iter()
            .copied()
            .filter(|n| nets.contains(n))
            .collect();
        assert_eq!(ours, expected, "tick {k}");
        // Nothing reached that `multicast_reaches` denies.
        assert!(
            reached.iter().all(|&n| core.multicast_reaches(conn, n)),
            "tick {k}"
        );
        for (i, &e) in things.iter().enumerate() {
            let Some(n) = core.net_entity(e) else {
                continue;
            };
            let relevant = core.is_relevant(conn, n);
            let far = (k as usize / 40 + i).is_multiple_of(3);
            grace += usize::from(far && relevant && holds(&s, 0, e));
            held_spawn += usize::from(relevant && !holds(&s, 0, e));
            held_despawn += usize::from(!relevant && holds(&s, 0, e));
        }
        empty += usize::from(reached.is_empty());
    }
    assert!(grace > 0, "an entity was reached in its grace");
    assert!(held_spawn > 0, "a spawn was held back");
    assert!(held_despawn > 0, "a despawn was held back");
    assert!(empty < 200);
    assert!(s
        .server
        .core
        .multicast_reached(ConnectionId(u32::MAX))
        .is_none());
}
