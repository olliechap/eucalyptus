//! One crowd of many players in one place (VER-81): two sides walk into each other in a walled
//! yard and stay there, every player turning to the nearest enemy it draws, stabbing and
//! throwing. Each player is a real client on a link of its own, so what it shows is what grows
//! with the players near each other: the client's prediction beside everybody else's body, and
//! the server's choice of what each client hears.
//!
//! [`run`] gives the counts, which are the same on every run of one build, and the wall times,
//! which are this machine's.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use euc_ecs::{Entity, World};
use euc_gameplay::harness::wp;
use euc_gameplay::{
    AttributeSet, AttributeSetDef, CombatPlugin, DamageTaker, TagRegistry, TagTable,
};
use euc_gameplay_net::harness::{intent, link, Scene, Setup};
use euc_gameplay_net::make_networked_weapon;
use euc_gameplay_weapons::{
    ActiveWeapon, ShotImpact, Weapon, WeaponDef, WeaponFired, WeaponId, WeaponLibrary,
    WeaponsPlugin,
};
use euc_math::WorldPos;
use euc_physics::PhysicsWorld;
use euc_replication::{NetEntity, NetId, ReplicationRegistry};
use euc_verify_scenes::soak::{aim, yard, YARD_X, YARD_Z};
use serde::Serialize;

/// The scene's name in every report, so its numbers are never read as a game's.
pub const SCENE: &str = "harness:crowd";

const BLADE: &str = r#"(
    name: "crowd_blade",
    fire_mode: Single,
    rpm: 60.0,
    delivery: Melee(reach_m: 2.0, radius_m: 0.25, swing_secs: 0.5, window_s: (0.1, 0.3)),
    damage: (base: 1.0, damage_type: "Damage.Stab", falloff: [], impulse: 0.0),
    mag_size: 1,
    reload_secs: 0.0,
)"#;

const DART: &str = r#"(
    name: "crowd_dart",
    fire_mode: Single,
    rpm: 120.0,
    delivery: Projectile(speed_mps: 20.0, gravity_scale: 1.0, radius_m: 0.05, lifetime_s: 2.0),
    damage: (base: 1.0, damage_type: "Damage.Stab", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
)"#;

/// More than a run takes off, so the crowd stays the size it is.
const HEALTH: &str = r#"(name: "crowd", attributes: [
    (name: "health", default: 1000000.0, min: Some(0.0), max: Some(1000000.0))])"#;

/// Ticks from one stab to the next, and in one round of stabs and throws.
const STAB_EVERY: u64 = 40;
const ROUND: u64 = 240;

/// The sides start this far apart, and a player this far from the next one.
const GAP_M: f64 = 3.0;
const SPACE_M: f64 = 1.1;

/// Player `i`'s start: even players on one side, odd ones on the other, in ranks facing across.
pub fn place(i: usize) -> (WorldPos, f32) {
    let in_rank = ((YARD_X.1 - YARD_X.0 - 2.0) / SPACE_M) as usize;
    let (rank, file) = ((i / 2) / in_rank, (i / 2) % in_rank);
    // From the middle of the yard outwards, so a small crowd is as tight as a large one.
    let mid = (YARD_X.0 + YARD_X.1) / 2.0;
    let side = if file % 2 == 0 { 1.0 } else { -1.0 };
    let x = mid + side * SPACE_M * file.div_ceil(2) as f64;
    let back = GAP_M / 2.0 + SPACE_M * rank as f64;
    let z = (YARD_Z.0 + YARD_Z.1) / 2.0;
    if i.is_multiple_of(2) {
        (wp(x, 0.0, z - back), std::f32::consts::PI)
    } else {
        (wp(x, 0.0, z + back), 0.0)
    }
}

/// Player `i`'s buttons at script tick `t`: on towards the enemy all the time, sidestepping now
/// and then, a stab every `STAB_EVERY` ticks, and two throws a round.
pub fn script(i: usize, t: u64) -> &'static [&'static str] {
    let t = t + 7 * i as u64;
    let at = t % ROUND;
    let stab = at % STAB_EVERY < 2;
    match at {
        0..160 if stab => &["slot_0", "move_forward", "fire"],
        0..40 => &["slot_0", "move_forward"],
        40..60 => &["slot_0", "move_left"],
        60..120 => &["slot_0", "move_forward"],
        120..140 => &["slot_0", "move_right"],
        140..160 => &["slot_0", "move_forward"],
        170..172 | 205..207 => &["slot_1", "move_forward", "fire"],
        _ => &["slot_1", "move_forward"],
    }
}

fn arsenal(world: &mut World) {
    let table = TagTable {
        tags: vec!["Damage.Stab".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).expect("the tag table"));
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().expect("in").clone();
    let library = world.resource_mut::<WeaponLibrary>().expect("in");
    for def in [BLADE, DART] {
        library
            .add(WeaponDef::from_ron(def).expect("a weapon"), &tags)
            .expect("its tags");
    }
}

fn server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    yard(world);
    arsenal(world);
    let class = reg.class("weapon").expect("a weapon class");
    let library = world.resource::<WeaponLibrary>().expect("in").clone();
    let health = AttributeSetDef::from_ron(HEALTH).expect("a health set");
    for (i, &pawn) in pawns.iter().enumerate() {
        let taker = DamageTaker::default();
        world
            .insert(pawn, AttributeSet::new(&health))
            .expect("alive");
        world.insert(pawn, taker).expect("alive");
        for slot in 0..2u8 {
            let weapon = world.spawn();
            let id = WeaponId(u32::from(slot));
            let seed = 0xC0 + 2 * i as u64 + u64::from(slot);
            let w = Weapon::new(id, pawn, &library).with_seed(seed);
            world.insert(weapon, w).expect("alive");
            if slot == 0 {
                world.insert(pawn, ActiveWeapon(weapon)).expect("alive");
            }
            make_networked_weapon(world, weapon, pawn, slot, class).expect("a networked weapon");
        }
    }
}

fn client(world: &mut World) {
    yard(world);
    arsenal(world);
}

/// What to run.
#[derive(Clone, Copy, Debug)]
pub struct CrowdConfig {
    pub clients: usize,
    /// One way, and lost at random.
    pub latency_ms: f32,
    pub loss: f32,
    /// Ticks walked before anything is measured, and measured.
    pub warm: u64,
    pub ticks: u64,
    /// The server's worker threads (REPL-12). The clients have none.
    pub server_workers: usize,
    /// The tick rate of the server and the clients (NETC-64).
    pub tick_hz: u32,
}

impl CrowdConfig {
    pub fn of(clients: usize) -> Self {
        Self {
            clients,
            latency_ms: 50.0,
            loss: 0.01,
            warm: 120,
            ticks: 180,
            server_workers: 0,
            tick_hz: euc_gameplay_net::harness::HZ,
        }
    }

    /// With the workers a dedicated server starts on this machine (`kernel.workers` at 0).
    pub fn with_server_workers(self) -> Self {
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        Self {
            server_workers: threads.saturating_sub(2),
            ..self
        }
    }
}

/// A list of times, in ms.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Times {
    pub median: f64,
    pub p99: f64,
    pub max: f64,
}

impl Times {
    fn of(mut ms: Vec<f64>) -> Self {
        ms.sort_by(f64::total_cmp);
        let at = |q: f64| {
            let i = (ms.len() as f64 * q) as usize;
            ms.get(i.min(ms.len().saturating_sub(1))).copied()
        };
        Self {
            median: at(0.5).unwrap_or(0.0),
            p99: at(0.99).unwrap_or(0.0),
            max: at(1.0).unwrap_or(0.0),
        }
    }
}

/// What a crowd did.
#[derive(Clone, Serialize)]
pub struct CrowdReport {
    pub scene: &'static str,
    pub clients: usize,
    pub ticks: u64,
    /// The server's worker threads, which its times depend on.
    pub server_workers: usize,
    pub tick_hz: u32,
    /// Clients still connected at the end.
    pub connected: usize,
    /// The server's frame, and a client's, each over every frame measured.
    pub server_ms: Times,
    pub client_ms: Times,
    /// Server frames over the time a tick has.
    pub over_tick: usize,
    /// Payload bytes a second to a client and from one, on average.
    pub down_bps: f64,
    pub up_bps: f64,
    /// Updates the send budget put off, over every client and tick.
    pub budget_deferred: u64,
    /// Over every client: ticks predicted, and simulated again.
    pub predicted: u64,
    pub resimulated: u64,
    /// Times the clients' physics built the tree of the bodies that move, for each tick they
    /// simulated.
    pub body_trees_per_tick: f64,
    /// On the server: swings and throws begun, and the times one hit a player.
    pub swings: u64,
    pub throws: u64,
    pub hits: u64,
    /// Hits by swings that the attacker's client showed (GAME-86); how many of them the server
    /// gave too; and how many it gave that were not shown.
    pub swing_hits_shown: u64,
    pub swing_hits_agreed: u64,
    pub swing_hits_unseen: u64,
    /// Every frame behind `server_ms` and `client_ms`, in the order run.
    #[serde(skip)]
    pub server_frames: Vec<f64>,
    #[serde(skip)]
    pub client_frames: Vec<f64>,
}

/// The report without its frames.
impl std::fmt::Debug for CrowdReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let json = serde_json::to_string_pretty(self).map_err(|_| std::fmt::Error)?;
        f.write_str(&json)
    }
}

/// Whom each swing hit, by its weapon and shot number, with the frame it was first seen on.
type SwingHits = BTreeMap<(NetEntity, u32), (u64, BTreeSet<NetEntity>)>;

fn note_swings(world: &World, frame: u64, server: bool, into: &mut SwingHits) {
    let id = |e: Entity| world.get::<NetId>(e).map(|n| n.0);
    for s in world.events::<ShotImpact>() {
        if world.get::<Weapon>(s.weapon).is_none_or(|w| w.def.0 != 0) {
            continue;
        }
        let who = if server { s.target } else { s.hit.entity };
        let (Some(weapon), Some(who)) = (id(s.weapon), who.and_then(id)) else {
            continue;
        };
        let swing = into.entry((weapon, s.shot_seq));
        swing.or_insert((frame, BTreeSet::new())).1.insert(who);
    }
}

/// Hits shown on a client, given by the server too, and given without being shown: of the swings
/// far enough from both ends of the run that the other side has had its turn.
fn agreement(shown: &SwingHits, given: &SwingHits, ticks: u64) -> (u64, u64, u64) {
    const MARGIN: u64 = 30;
    let inside = |frame: u64| frame >= MARGIN && frame + MARGIN < ticks;
    let none = BTreeSet::new();
    let (mut all, mut agreed, mut unseen) = (0, 0, 0);
    for (swing, (_, hits)) in shown.iter().filter(|(_, (at, _))| inside(*at)) {
        let given = given.get(swing).map_or(&none, |(_, hits)| hits);
        all += hits.len() as u64;
        agreed += hits.intersection(given).count() as u64;
    }
    for (swing, (_, hits)) in given.iter().filter(|(_, (at, _))| inside(*at)) {
        let shown = shown.get(swing).map_or(&none, |(_, hits)| hits);
        unseen += hits.difference(shown).count() as u64;
    }
    (all, agreed, unseen)
}

#[derive(Clone, Copy, Default)]
struct Totals {
    down: u64,
    up: u64,
    predicted: u64,
    resimulated: u64,
    trees: u64,
    deferred: u64,
}

fn totals(scene: &Scene) -> Totals {
    let mut t = Totals {
        deferred: scene
            .replication
            .lock()
            .expect("lock")
            .budget_deferred_total(),
        ..Totals::default()
    };
    for c in scene.server_endpoint.lock().expect("lock").connections() {
        t.down += c.stats().bytes_sent;
    }
    for c in &scene.clients {
        for conn in c._endpoint.lock().expect("lock").connections() {
            t.up += conn.stats().bytes_sent;
        }
        if let Some((p, r)) = c
            .netcode
            .inspect(|p, _, _| (p.stats().predicted_ticks, p.stats().ticks_resimulated))
        {
            t.predicted += p;
            t.resimulated += r;
        }
        let world = c.world.lock().expect("lock");
        t.trees += world
            .resource::<PhysicsWorld>()
            .map_or(0, PhysicsWorld::body_tree_builds);
    }
    t
}

/// Runs the crowd.
///
/// # Errors
///
/// When a client does not connect or predict its pawn in time.
pub fn run(config: &CrowdConfig) -> Result<CrowdReport, String> {
    let CrowdConfig {
        clients,
        latency_ms,
        loss,
        ..
    } = *config;
    let setup = Setup {
        script: |_| &[],
        server,
        client,
        place: Some(place),
        script_for: Some(script),
        aim: Some(aim),
        // They all come from one address, and would wait for each other.
        joins_at_once: Some(1000),
        server_workers: Some(config.server_workers),
        tick_hz: config.tick_hz,
        ..Setup::pawn()
    };
    debug_assert!(intent().slots.len() >= 2);
    let links = |i: usize| link(i as u64 + 11, latency_ms, loss);
    let mut scene = Scene::with_conditioners(clients, links, false, setup);
    scene.try_connect_and_own()?;
    scene.frames(config.warm);
    let before = totals(&scene);
    let (mut server_ms, mut client_ms) = (Vec::new(), Vec::new());
    let (mut swings, mut throws, mut hits) = (0, 0, 0);
    let (mut shown, mut given) = (SwingHits::new(), SwingHits::new());
    let step = |app: &mut euc_kernel::App| {
        // A measurement; it never steers the simulation.
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        app.step_frames(1, 1.0 / f64::from(config.tick_hz));
        #[allow(clippy::disallowed_methods)]
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        ms
    };
    for frame in 0..config.ticks {
        server_ms.push(step(&mut scene.server));
        for c in &mut scene.clients {
            client_ms.push(step(&mut c.app));
            note_swings(&c.world.lock().expect("lock"), frame, false, &mut shown);
        }
        scene.frames_run += 1;
        let world = scene.server_world.lock().expect("lock");
        for f in world.events::<WeaponFired>() {
            match world.get::<Weapon>(f.weapon).map(|w| w.def.0) {
                Some(0) => swings += 1,
                _ => throws += 1,
            }
        }
        hits += world
            .events::<ShotImpact>()
            .filter(|i| i.target.is_some())
            .count() as u64;
        note_swings(&world, frame, true, &mut given);
    }
    let after = totals(&scene);
    let seconds = config.ticks as f64 / f64::from(config.tick_hz);
    let each = |bytes: u64| bytes as f64 / seconds / clients.max(1) as f64;
    let (predicted, resimulated) = (
        after.predicted - before.predicted,
        after.resimulated - before.resimulated,
    );
    let simulated = (predicted + resimulated).max(1) as f64;
    let (swing_hits_shown, swing_hits_agreed, swing_hits_unseen) =
        agreement(&shown, &given, config.ticks);
    Ok(CrowdReport {
        scene: SCENE,
        clients,
        ticks: config.ticks,
        server_workers: config.server_workers,
        tick_hz: config.tick_hz,
        connected: (0..clients).filter(|&i| scene.conn(i).is_some()).count(),
        over_tick: server_ms
            .iter()
            .filter(|ms| **ms > 1000.0 / f64::from(config.tick_hz))
            .count(),
        server_ms: Times::of(server_ms.clone()),
        client_ms: Times::of(client_ms.clone()),
        down_bps: each(after.down - before.down),
        up_bps: each(after.up - before.up),
        budget_deferred: after.deferred - before.deferred,
        predicted,
        resimulated,
        body_trees_per_tick: (after.trees - before.trees) as f64 / simulated,
        swings,
        throws,
        hits,
        swing_hits_shown,
        swing_hits_agreed,
        swing_hits_unseen,
        server_frames: server_ms,
        client_frames: client_ms,
    })
}
