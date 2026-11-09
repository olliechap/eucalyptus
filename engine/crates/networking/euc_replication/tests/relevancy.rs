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
    fn name(&self) -> &'static str {
        "wall"
    }

    fn filter(
        &self,
        client: &ClientView<'_>,
        _world: &World,
        candidates: &mut [RelevancyCandidate],
        out: &mut RelevancyVerdicts,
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
