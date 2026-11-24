//! NETC-06's hit-registration scenes, and the runner behind netcode's `netcode_hitreg_scenario`
//! (NETC-19). Only with the `tools` feature.
//!
//! Pairs of players face each other 8 m apart across the course's open floor. In each pair a
//! shooter stands still with an over-the-shoulder aim rig (every networked pawn has one) and
//! fires a hitscan rifle with no spread or recoil at the chest (or the head) of its target as the
//! shooter's client draws it, while the target strafes from side to side and turns. Each pawn
//! has a head: a hit-zone collider entity, a child of the pawn, on both sides. Each shot's hit
//! claim goes to the server with the frame that fired it; the server traces the shot itself in
//! the world rewound to the shooter's view and judges the claim.
//!
//! [`HitregScenarios`] runs these scenes for an agent: each run builds its own server, clients
//! and loopback network and drops them after, so it never touches a session the host has open.

use euc_ecs::{ChildOf, Component, Entity, Resource, SystemDesc, With, Without, World};
use euc_gameplay::{
    eye_of, hit_zone_collider, look_angles_to, CombatPlugin, GameplayClock, HitZone,
    HitZoneCollider, TagRegistry, TagTable,
};
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_math::{Vec3, WorldPos};
use euc_netcode::{
    HitRejectReason, HitResolved, HitVerdict, HitregError, HitregReport, HitregRequest,
    HitregRunner, LagCompensator, Predicted, VerdictCounts, HITREG_SAMPLES,
};
use euc_physics::{drawn_transform, RigidBody, ShapeRef, WorldTransform};
use euc_replication::ReplicationRegistry;
use euc_transport::NetConditioner;

use crate::harness::{Link, Scene, Setup, SCRIPT};
use crate::{make_networked_weapon, NetPawn};

pub const RIFLE: &str = r#"(
    name: "hitreg_rifle",
    fire_mode: Auto,
    rpm: 300.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 1000,
    reload_secs: 0.5,
    recoil: (kicks: [(0.0, 0.0)], noise_deg: 0.0, recovery_deg_per_s: 10.0),
)"#;

/// The gap between a shooter and its target, metres.
pub const RANGE: f32 = 8.0;
/// Script ticks a target strafes one way.
pub const LEG: u64 = 30;
/// The rifle fires from this script tick to `FIRE_END`.
pub const FIRE_START: u64 = 30;
pub const FIRE_END: u64 = 570;
/// A head: a box above the pawn's 1.8 m capsule, clear of it so the pawn's own movement never
/// meets it.
pub const HEAD_Y: f32 = 1.95;
pub const HEAD_HALF: Vec3 = Vec3::new(0.15, 0.1, 0.15);
/// Chest height, on the capsule.
pub const CHEST_Y: f32 = 1.2;
/// Ticks between presses in the press scene: the rifle's 300 rpm.
pub const PRESS_EVERY: u64 = 12;

/// On a pawn: its head entity.
#[derive(Clone, Copy, Debug)]
struct HasHead;

impl Component for HasHead {}

/// `test.heads`, between `physics.pose_colliders` and physics' sync in, on every side: each
/// networked pawn gets a head, and each head is put on its pawn's pose, rotation and all, so
/// both bodies reach physics together.
fn heads(world: &mut World) {
    let bare: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetPawn>, Without<HasHead>)>()
        .iter(world)
        .collect();
    for pawn in bare {
        let Some(at) = world.get::<WorldTransform>(pawn).copied() else {
            continue;
        };
        let head = world.spawn();
        let _ = world.insert(head, at);
        let _ = world.insert(head, RigidBody::kinematic());
        let _ = world.insert(head, hit_zone_collider(ShapeRef::cuboid(HEAD_HALF)));
        let _ = world.insert(
            head,
            HitZoneCollider {
                owner: pawn,
                zone: HitZone::Head,
            },
        );
        let _ = world.insert(head, ChildOf(pawn));
        let _ = world.insert(pawn, HasHead);
    }
    let all: Vec<(Entity, Entity)> = world
        .query::<(Entity, &HitZoneCollider)>()
        .iter(world)
        .map(|(e, z)| (e, z.owner))
        .collect();
    for (head, pawn) in all {
        let Some(at) = world.get::<WorldTransform>(pawn).copied() else {
            continue;
        };
        let pose = WorldTransform {
            position: at
                .position
                .offset(at.rotation.rotate(Vec3::new(0.0, HEAD_Y, 0.0))),
            rotation: at.rotation,
        };
        if world.get::<WorldTransform>(head) != Some(&pose) {
            let _ = world.insert(head, pose);
        }
    }
}

fn add_heads(world: &mut World) {
    world.add_system_between(
        euc_physics::POSE_COLLIDERS,
        euc_physics::SYNC_IN,
        SystemDesc {
            name: "test.heads",
            reads: &[],
            writes: &[euc_physics::TRANSFORM_ACCESS],
        },
        heads,
    );
}

/// A client's or the server's weapons: the tag table, combat, weapons, the rifle and heads.
///
/// # Panics
///
/// When the rifle's definition does not load, which a test would catch.
pub fn arsenal(world: &mut World) {
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).expect("the tag table"));
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world
        .resource::<TagRegistry>()
        .expect("just inserted")
        .clone();
    world
        .resource_mut::<WeaponLibrary>()
        .expect("weapons installed")
        .add(WeaponDef::from_ron(RIFLE).expect("the rifle"), &tags)
        .expect("the rifle's tags");
    add_heads(world);
}

/// A rifle for every shooter (the even pawns).
///
/// # Panics
///
/// When the registry has no `weapon` class.
pub fn arm_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    arsenal(world);
    let class = reg.class("weapon").expect("a weapon class");
    let library = world
        .resource::<WeaponLibrary>()
        .expect("weapons installed")
        .clone();
    let id = euc_gameplay_weapons::WeaponId(0);
    for (p, &pawn) in pawns
        .iter()
        .enumerate()
        .filter(|(p, _)| p.is_multiple_of(2))
    {
        let weapon = world.spawn();
        let _ = world.insert(
            weapon,
            Weapon::new(id, pawn, &library).with_seed(0xA11 + p as u64),
        );
        let _ = world.insert(pawn, ActiveWeapon(weapon));
        let _ = make_networked_weapon(world, weapon, pawn, 0, class);
    }
}

/// Pair `i / 2` along x on the open floor west of the course's features: the shooter at z = 1
/// facing +Z, its target `RANGE` further on facing back.
pub fn place(i: usize) -> (WorldPos, f32) {
    let x = -18.0 + 3.5 * (i / 2) as f64;
    if i.is_multiple_of(2) {
        (euc_gameplay::harness::wp(x, 0.0, 1.0), std::f32::consts::PI)
    } else {
        (
            euc_gameplay::harness::wp(x, 0.0, 1.0 + f64::from(RANGE)),
            0.0,
        )
    }
}

/// Shooters hold the trigger; targets strafe across their shooter's line, a leg each way.
pub fn script_for(i: usize, t: u64) -> &'static [&'static str] {
    if i.is_multiple_of(2) {
        if (FIRE_START..FIRE_END).contains(&t) {
            &["fire"]
        } else {
            &[]
        }
    } else if t < FIRE_END + 20 {
        // Starting from the middle of the swing.
        if ((t + LEG / 2) / LEG).is_multiple_of(2) {
            &["move_left"]
        } else {
            &["move_right"]
        }
    } else {
        &[]
    }
}

/// A shooter's look at its target as drawn this frame, `height` above its feet; a target's
/// look turns from side to side, by up to 0.7 rad, about its start yaw.
fn aim_at(world: &mut World, i: usize, height: f32) -> Option<(f32, f32)> {
    if i % 2 == 1 {
        let t = world.resource::<GameplayClock>()?.tick as f32;
        return Some((place(i).1 + 0.7 * (t * 0.07).sin(), 0.0));
    }
    let own = world
        .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
        .iter(world)
        .next()?;
    let lane = place(i + 1).0;
    let remote: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
        .iter(world)
        .collect();
    let target = remote
        .into_iter()
        .filter_map(|e| drawn_transform(world, e))
        .min_by(|a, b| {
            a.position
                .relative_to(lane)
                .length()
                .total_cmp(&b.position.relative_to(lane).length())
        })?;
    let point = target
        .position
        .offset(target.rotation.rotate(Vec3::new(0.0, height, 0.0)));
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
}

pub fn aim_chest(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim_at(world, i, CHEST_Y)
}

pub fn aim_head(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim_at(world, i, HEAD_Y)
}

/// The hit-registration scene's setup: shooters and strafing targets, aimed at the chest.
pub fn setup() -> Setup {
    Setup {
        script: |_| &[],
        server: arm_server,
        client: arsenal,
        place: Some(place),
        script_for: Some(script_for),
        aim: Some(aim_chest),
        ..Setup::pawn()
    }
}

/// A client that draws remote players at least 80 ms back, so a strafing target is drawn
/// about 0.3 m from where it is simulated: a trace at the simulated pose would miss its head.
pub fn late_drawing() -> euc_netcode::NetcodeConfig {
    let mut config = euc_netcode::NetcodeConfig::default();
    config.interpolation.delay_min_ms = 80.0;
    config
}

/// The shooter taps fire (down one tick, up the next) every `PRESS_EVERY` ticks; the target
/// strafes as in `script_for`.
pub fn press_script(i: usize, t: u64) -> &'static [&'static str] {
    if i.is_multiple_of(2) {
        if (FIRE_START..FIRE_END).contains(&t) && (t - FIRE_START).is_multiple_of(PRESS_EVERY) {
            &["fire"]
        } else {
            &[]
        }
    } else {
        script_for(i, t)
    }
}

/// The shooter aims at the trailing side of its target's drawn head, 3 cm inside its edge: a
/// trace a fraction of a tick later than the frame on screen misses it. The target keeps its
/// start yaw.
pub fn aim_trailing_head(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim_head_edge(world, i, -1.0)
}

/// The shooter aims at the leading side of its target's drawn head, 3 cm inside its edge: a
/// server whose rewound head is a tick behind the frame on screen (5 cm or more at strafe
/// speed) misses it. With [`aim_trailing_head`] it bounds the server's view on both sides
/// (NETC-20).
pub fn aim_leading_head(world: &mut World, i: usize) -> Option<(f32, f32)> {
    aim_head_edge(world, i, 1.0)
}

/// The aim at the drawn head's edge on `toward` times its direction of travel (1 leading, -1
/// trailing), 3 cm inside it.
fn aim_head_edge(world: &mut World, i: usize, toward: f32) -> Option<(f32, f32)> {
    if i % 2 == 1 {
        return Some((place(i).1, 0.0));
    }
    let own = world
        .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
        .iter(world)
        .next()?;
    let lane = place(i + 1).0;
    let remote: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
        .iter(world)
        .collect();
    let target = remote.into_iter().min_by(|&a, &b| {
        let d = |e| {
            drawn_transform(world, e)
                .map_or(f64::MAX, |t| t.position.relative_to(lane).length() as f64)
        };
        d(a).total_cmp(&d(b))
    })?;
    let drawn = drawn_transform(world, target)?;
    // Its drawn velocity along the lane, from its buffer at render time.
    let rt = world
        .resource::<euc_netcode::InterpolationClock>()?
        .render_tick()?;
    let vx = world
        .get::<euc_netcode::InterpolationBuffer<NetPawn>>(target)?
        .sample(rt, 0.1)?
        .value()
        .vx;
    let side = if vx > 0.5 {
        toward
    } else if vx < -0.5 {
        -toward
    } else {
        0.0
    };
    let point = drawn
        .position
        .offset(Vec3::new(side * (HEAD_HALF.x - 0.03), HEAD_Y, 0.0));
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
}

/// NETC-18's press scene: four frames a tick, a tap of fire every `PRESS_EVERY` ticks aimed at
/// the trailing edge of the drawn head. With `ignored`, netcode is not told the fire button.
pub fn press_setup(ignored: bool) -> Setup {
    Setup {
        script_for: Some(press_script),
        aim: Some(aim_trailing_head),
        frames_per_tick: 4,
        press_views: true,
        press_ignored: ignored,
        ..setup()
    }
}

/// [`press_setup`] with the presses aimed at the leading edge of the drawn head.
pub fn leading_press_setup() -> Setup {
    Setup {
        aim: Some(aim_leading_head),
        ..press_setup(false)
    }
}

/// A scene of `players` (shooter and target pairs) over `link`, with [`setup`].
pub fn hitreg(players: usize, link: Link) -> Scene {
    Scene::with(players, link, false, setup())
}

/// Runs the script, gathering every verdict the server sent.
///
/// # Panics
///
/// When the clients do not connect.
pub fn run(scene: &mut Scene) -> Vec<HitResolved> {
    scene.connect_and_own();
    let mut resolved = Vec::new();
    for _ in 0..SCRIPT + 60 {
        scene.frame();
        resolved.extend(server_verdicts(scene));
    }
    resolved
}

fn server_verdicts(scene: &Scene) -> Vec<HitResolved> {
    let w = scene
        .server_world
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut out = Vec::new();
    out.extend(w.read_events::<HitResolved>());
    out
}

/// Each shooter's verdicts (the even clients').
pub fn verdicts(scene: &Scene) -> Vec<VerdictCounts> {
    let w = scene
        .server_world
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(lc) = w.resource::<LagCompensator>() else {
        return Vec::new();
    };
    (0..scene.clients.len())
        .step_by(2)
        .map(|i| {
            scene
                .conn(i)
                .and_then(|c| lc.connection_stats(c))
                .map(|s| s.verdicts)
                .unwrap_or_default()
        })
        .collect()
}

/// The server's rewound-view cost per client shot, in nanoseconds (NETC-19): a fixed ring the
/// runner inserts in the server world, which the server's hitscan view feeds when it is there.
/// Wall time, read only by the report: nothing in the simulation reads it.
#[derive(Debug)]
pub struct RewindTimings {
    samples: Vec<u64>,
    next: usize,
    full: bool,
}

impl Resource for RewindTimings {}

impl RewindTimings {
    /// Room for `capacity` samples, allocated once.
    pub fn new(capacity: usize) -> Self {
        Self {
            samples: vec![0; capacity.max(1)],
            next: 0,
            full: false,
        }
    }

    pub(crate) fn push(&mut self, nanos: u64) {
        self.samples[self.next] = nanos;
        self.next = (self.next + 1) % self.samples.len();
        self.full |= self.next == 0;
    }

    /// The samples kept, oldest first not guaranteed.
    pub fn samples(&self) -> &[u64] {
        if self.full {
            &self.samples
        } else {
            &self.samples[..self.next]
        }
    }

    /// The 99th percentile, in µs.
    pub fn p99_us(&self) -> Option<f64> {
        let mut s = self.samples().to_vec();
        if s.is_empty() {
            return None;
        }
        s.sort_unstable();
        let k = ((s.len() as f64 * 0.99).ceil() as usize).clamp(1, s.len()) - 1;
        Some(s[k] as f64 / 1000.0)
    }
}

/// The scenarios [`HitregScenarios`] runs.
pub const SCENARIOS: [&str; 3] = ["strafe_chest", "strafe_head", "press_between_frames"];

/// The most players a scenario runs: eight pairs, the suite's size.
pub const MAX_PLAYERS: u32 = 16;

/// Whether a verdict disagrees with its claim (agreement's denominator, less its numerator).
fn disagrees(v: &HitVerdict) -> bool {
    matches!(
        v,
        HitVerdict::ServerOnly { .. }
            | HitVerdict::Rejected(HitRejectReason::NoHit | HitRejectReason::OriginMismatch)
    )
}

/// What one bounded run gathered.
pub struct Run {
    pub resolved: Vec<HitResolved>,
    pub ticks: u64,
    pub truncated: bool,
}

/// Runs a connected scene's script for at most `max_ticks` server ticks, stopping early once
/// `out_of_time` says so; the script and the idle after it are `SCRIPT + 60` ticks.
pub fn run_bounded(
    scene: &mut Scene,
    max_ticks: u64,
    mut out_of_time: impl FnMut() -> bool,
) -> Run {
    let want = SCRIPT + 60;
    let mut resolved = Vec::new();
    let mut ticks = 0;
    let mut truncated = false;
    while ticks < want {
        if ticks >= max_ticks || out_of_time() {
            truncated = true;
            break;
        }
        scene.frame();
        resolved.extend(server_verdicts(scene));
        ticks += 1;
    }
    Run {
        resolved,
        ticks,
        truncated,
    }
}

/// netcode's hit-registration runner: each call builds a scene of its own on a loopback
/// network, runs the scenario, and drops it.
#[derive(Debug, Default)]
pub struct HitregScenarios {
    /// Off for a run whose verdicts are compared with an untimed one.
    pub untimed: bool,
}

impl HitregScenarios {
    pub fn new() -> Self {
        Self::default()
    }

    /// The scene for `request`, or why it cannot run.
    fn scene(request: &HitregRequest) -> Result<Scene, HitregError> {
        let setup = match request.scenario.as_str() {
            "strafe_chest" => setup(),
            "strafe_head" => Setup {
                aim: Some(aim_head),
                client_netcode: Some(late_drawing),
                ..setup()
            },
            "press_between_frames" => press_setup(false),
            _ => {
                return Err(HitregError::UnknownScenario {
                    scenarios: SCENARIOS.map(String::from).to_vec(),
                })
            }
        };
        if request.tick_hz != 60 {
            return Err(HitregError::Unsupported(format!(
                "the scenarios run at 60 Hz; {} Hz waits for the tick-rate handshake",
                request.tick_hz
            )));
        }
        let players = request.players;
        if !(2..=MAX_PLAYERS).contains(&players) || !players.is_multiple_of(2) {
            return Err(HitregError::Invalid {
                field: "/players".into(),
                message: format!("an even count from 2 to {MAX_PLAYERS}"),
            });
        }
        let profile =
            NetConditioner::profile(&request.profile).ok_or_else(|| HitregError::Invalid {
                field: "/profile".into(),
                message: "not a transport profile".into(),
            })?;
        Ok(Scene::with_conditioners(
            players as usize,
            |i| NetConditioner {
                seed: i as u64 + 11,
                ..profile.clone()
            },
            false,
            setup,
        ))
    }
}

impl HitregRunner for HitregScenarios {
    fn scenarios(&self) -> Vec<&'static str> {
        SCENARIOS.to_vec()
    }

    // The budget is wall time: it only decides when to stop and report, never what the
    // simulation does.
    #[allow(clippy::disallowed_methods)]
    fn run(&mut self, request: &HitregRequest) -> Result<HitregReport, HitregError> {
        let started = std::time::Instant::now();
        let budget = std::time::Duration::from_secs_f64(request.budget_s.clamp(0.0, 3_600.0));
        let mut scene = Self::scene(request)?;
        scene
            .try_connect_and_own()
            .map_err(|why| HitregError::Failed(format!("the scene did not connect: {why}")))?;
        if !self.untimed {
            let cap = (request.players as usize) * (SCRIPT as usize + 60);
            scene
                .server_world
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert_resource(RewindTimings::new(cap));
        }
        let run = run_bounded(&mut scene, request.max_ticks, || {
            started.elapsed() >= budget
        });
        let shooters = verdicts(&scene);
        let mut total = VerdictCounts::default();
        for v in &shooters {
            total.confirmed += v.confirmed;
            total.adjusted += v.adjusted;
            total.misses += v.misses;
            total.server_only += v.server_only;
            total.no_hit += v.no_hit;
            total.origin_mismatch += v.origin_mismatch;
            total.too_old += v.too_old;
            total.in_cover += v.in_cover;
            total.fire_rate += v.fire_rate;
            total.warmup += v.warmup;
            total.unclaimed += v.unclaimed;
            total.unmatched += v.unmatched;
            total.projectile_hits += v.projectile_hits;
            total.projectile_in_cover += v.projectile_in_cover;
        }
        let p99_rewind_us = scene
            .server_world
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .resource::<RewindTimings>()
            .and_then(RewindTimings::p99_us);
        let disagreements = run
            .resolved
            .iter()
            .filter(|r| disagrees(&r.verdict))
            .take(HITREG_SAMPLES)
            .copied()
            .collect();
        Ok(HitregReport {
            ticks: run.ticks,
            truncated: run.truncated,
            verdicts: total,
            shooters,
            p99_rewind_us,
            disagreements,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The soaks' arsenal is this rifle alone, and NETC-32 confirms hitscan fire only: a soak's
    /// missing-confirm gate counts every shot it tracks, so a projectile or melee weapon here
    /// would read as unconfirmed until NETC-49 (NETC-32 review M5).
    #[test]
    fn the_soak_arsenal_is_hitscan_only() {
        let rifle = WeaponDef::from_ron(RIFLE).expect("the rifle");
        assert!(matches!(
            rifle.delivery,
            euc_gameplay_weapons::Delivery::Hitscan { .. }
        ));
    }
}
