//! Hit-registration scenarios (VER-04): scripted shots and swings at moving targets, with hit,
//! miss and damage outcomes a test states exactly.
//!
//! A [`HitCase`] is one shot: a weapon (hitscan, projectile or melee, with no recoil or
//! spread), the point the shooter aims at, the tick it fires on, and a target that moves at a
//! constant velocity. [`run_case`] plays it offline in a fresh deterministic world: a bot pawn
//! standing at the origin facing +X, a floor, and the target as two kinematic boxes, a body and
//! a head zone. It fires through the player path (`PawnInput` actions into `euc_gameplay_weapons`)
//! and records every [`Damaged`] event on the target, so the outcome is what the damage pipeline
//! registered. P3b runs the same cases over the network.
//!
//! The scene is fixed so outcomes can be worked out by hand:
//! - the shooter's eye is at [`EYE`] (the runner sets its `PawnEye` once the pawn has settled on
//!   the floor, so to within 1e-6 m), or 0.7 m lower for a crouched case; aim points and target
//!   positions are world positions;
//! - the target's feet start at [`TargetPath::start`] and move by `velocity × tick / 60` at the
//!   start of each tick, before the tick runs, so a shot fired on tick `t` meets the target at
//!   `start + velocity × t / 60` (projectiles meet it where it is on the tick they reach it);
//! - the body box spans [`BODY_HALF`] about a centre [`BODY_CENTRE_Y`] above the feet, and the
//!   head box [`HEAD_HALF`] about [`HEAD_CENTRE_Y`]; the head zone takes the pipeline's default
//!   head multiplier, [`HEAD_MULTIPLIER`];
//! - damage is `base × falloff(distance from the eye to the hit point)`, times the zone's
//!   multiplier.

use euc_ecs::{Entity, World};
use euc_gameplay::harness::{wp, GreyboxBuilder, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::{
    AttributeSet, AttributeSetDef, CombatPlugin, DamageTaker, Damaged, HitZone, HitZoneCollider,
    MoveIntent, MovementParams, PawnActions, PawnEye, RespawnRules, TagRegistry, TagTable,
};
use euc_gameplay_weapons::{
    ActiveWeapon, DamageProfile, Delivery, FireMode, RecoilPattern, SpreadModel, Weapon, WeaponDef,
    WeaponLibrary, WeaponsPlugin,
};
use euc_math::{Vec3, WorldPos};
use euc_physics::{Collider, RigidBody, ShapeRef, WorldTransform};
use serde::{Deserialize, Serialize};

/// Ticks per second.
pub const TICK_HZ: f32 = 60.0;
/// Ticks the shooter stands still before a case's tick 0.
pub const SETTLE_TICKS: u32 = 4;
/// The shooter's eye: feet at the origin, eye 1.6 m up.
pub const EYE: [f64; 3] = [0.0, 1.6, 0.0];
/// The target body box's half extents and centre height above its feet.
pub const BODY_HALF: [f32; 3] = [0.3, 0.9, 0.3];
pub const BODY_CENTRE_Y: f64 = 0.9;
/// The head box's half extents and centre height above the target's feet.
pub const HEAD_HALF: [f32; 3] = [0.15, 0.15, 0.15];
pub const HEAD_CENTRE_Y: f64 = 1.95;
/// The damage pipeline's default head multiplier (`DamageTaker::default`).
pub const HEAD_MULTIPLIER: f32 = 2.0;
/// The target's health, high enough that no case kills it.
pub const TARGET_HEALTH: f32 = 10_000.0;

/// How a case's weapon delivers its hit. No recoil and no spread.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum CaseWeapon {
    Hitscan {
        range_m: f32,
    },
    /// A sphere of `radius_m` swept along its path each tick.
    Projectile {
        speed_mps: f32,
        gravity_scale: f32,
        drag: f32,
        radius_m: f32,
    },
    /// A swing whose hit window is `window_s` seconds after the press.
    Melee {
        reach_m: f32,
        radius_m: f32,
        window_s: (f32, f32),
    },
}

/// Where the target starts and how it moves.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TargetPath {
    /// The target's feet at tick 0.
    pub start: [f64; 3],
    /// Metres per second, constant.
    pub velocity: [f32; 3],
}

/// One scripted shot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HitCase {
    pub id: String,
    pub weapon: CaseWeapon,
    pub base_damage: f32,
    /// `(distance m, multiplier)` points, as [`DamageProfile::falloff`].
    #[serde(default)]
    pub falloff: Vec<(f32, f32)>,
    /// The world point the shooter aims at.
    pub aim_at: [f64; 3],
    /// The tick the trigger is pressed on (one tick only).
    pub fire_tick: u32,
    pub target: TargetPath,
    /// Ticks to run.
    pub ticks: u32,
    /// The shooter crouches from the start, so its eye is `AimRig::crouch_drop` (0.7 m) lower.
    #[serde(default)]
    pub crouched: bool,
}

/// One hit the damage pipeline registered on the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegisteredHit {
    pub tick: u32,
    pub zone: HitZone,
    pub amount: f32,
}

/// What a case did.
#[derive(Clone, Debug, PartialEq)]
pub struct CaseRun {
    pub hits: Vec<RegisteredHit>,
    /// The target's health at the end.
    pub health: f32,
    /// The shooter's eye the case looked from (`euc_gameplay::eye_of` after settling).
    pub eye: [f64; 3],
}

/// A failure to build a case's world.
#[derive(Debug, thiserror::Error)]
#[error("hit case {id}: {message}")]
pub struct HitCaseError {
    pub id: String,
    pub message: String,
}

fn weapon_def(case: &HitCase) -> WeaponDef {
    let delivery = match case.weapon {
        CaseWeapon::Hitscan { range_m } => Delivery::Hitscan { range_m },
        CaseWeapon::Projectile {
            speed_mps,
            gravity_scale,
            drag,
            radius_m,
        } => Delivery::Projectile {
            speed_mps,
            gravity_scale,
            drag,
            radius_m,
            lifetime_s: 5.0,
            inherits: 0.0,
        },
        CaseWeapon::Melee {
            reach_m,
            radius_m,
            window_s,
        } => Delivery::Melee {
            reach_m,
            radius_m,
            swing_secs: window_s.1 + 0.1,
            window_s,
            max_targets: 4,
        },
    };
    WeaponDef {
        name: format!("hitreg_{}", case.id),
        fire_mode: FireMode::Single,
        rpm: 60.0,
        delivery,
        damage: DamageProfile {
            base: case.base_damage,
            damage_type: "Damage.Test".into(),
            falloff: case.falloff.clone(),
            impulse: 0.0,
        },
        mag_size: 30,
        reload_secs: 1.0,
        ammo_item: None,
        recoil: RecoilPattern::default(),
        spread: SpreadModel::default(),
        pellets: 1,
        noise: euc_gameplay_weapons::ShotNoise::default(),
    }
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn at(a: [f64; 3]) -> WorldPos {
    wp(a[0], a[1], a[2])
}

/// The yaw and pitch that look from [`EYE`] at `point`.
pub fn aim_angles(point: [f64; 3]) -> (f32, f32) {
    aim_angles_from(EYE, point)
}

/// The yaw and pitch that look from `eye` at `point`.
pub fn aim_angles_from(eye: [f64; 3], point: [f64; 3]) -> (f32, f32) {
    let d = [point[0] - eye[0], point[1] - eye[1], point[2] - eye[2]];
    let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
    // `look_dir(yaw, pitch)` is (-sin yaw cos pitch, sin pitch, -cos yaw cos pitch).
    let yaw = (-d[0]).atan2(-d[2]);
    let pitch = d[1].atan2(flat);
    (yaw as f32, pitch as f32)
}

struct Scene {
    h: TraversalHarness,
    body: Entity,
    head: Entity,
}

fn target_box(world: &mut World, half: [f32; 3], centre: WorldPos) -> Entity {
    let e = world.spawn();
    let _ = world.insert(e, WorldTransform::at(centre));
    let _ = world.insert(e, RigidBody::kinematic());
    let _ = world.insert(e, Collider::new(ShapeRef::cuboid(v3(half))));
    e
}

fn scene(case: &HitCase) -> Result<Scene, String> {
    let floor = GreyboxBuilder::new().block(wp(-10.0, -1.0, -20.0), wp(60.0, 0.0, 20.0), 0);
    let mut h = TraversalHarness::new(
        0,
        MovementParams::default(),
        &floor,
        RespawnRules { kill_height: -50.0 },
        wp(0.0, 0.0, 0.0),
        FACE_PLUS_X,
    )
    .map_err(|e| e.to_string())?;
    let table = TagTable {
        tags: vec!["Damage.Test".into()],
        redirects: Vec::new(),
    };
    let tags = TagRegistry::from_table(&table).map_err(|e| e.to_string())?;
    h.world.insert_resource(tags.clone());
    CombatPlugin.install(&mut h.world);
    WeaponsPlugin.install(&mut h.world);
    let id = h
        .world
        .resource_mut::<WeaponLibrary>()
        .ok_or("no weapon library")?
        .add(weapon_def(case), &tags)
        .map_err(|e| e.to_string())?;
    let library = h
        .world
        .resource::<WeaponLibrary>()
        .ok_or("no weapon library")?
        .clone();
    let weapon = h.world.spawn();
    h.world
        .insert(weapon, Weapon::new(id, h.pawn, &library))
        .map_err(|e| e.to_string())?;
    h.world
        .insert(h.pawn, ActiveWeapon(weapon))
        .map_err(|e| e.to_string())?;

    // Let the pawn come to rest on the floor (its capsule settles a skin's width above it),
    // crouched if the case says so, then set its standing eye height so the standing eye is at
    // `EYE`.
    for _ in 0..SETTLE_TICKS {
        h.step(intent(case, FACE_PLUS_X, 0.0, false));
    }
    let rest = h.position();
    h.world
        .insert(
            h.pawn,
            PawnEye {
                eye_height_m: (EYE[1] - rest.0.y) as f32,
            },
        )
        .map_err(|e| e.to_string())?;

    let feet = at(case.target.start);
    let body = target_box(
        &mut h.world,
        BODY_HALF,
        feet.offset(Vec3::new(0.0, BODY_CENTRE_Y as f32, 0.0)),
    );
    let set = AttributeSetDef::from_ron(&format!(
        "(name: \"hitreg_target\", attributes: [(name: \"health\", default: {TARGET_HEALTH:?}, \
         min: Some(0.0), max: Some({TARGET_HEALTH:?}))])"
    ))
    .map_err(|e| e.to_string())?;
    h.world
        .insert(body, AttributeSet::new(&set))
        .map_err(|e| e.to_string())?;
    h.world
        .insert(body, DamageTaker::default())
        .map_err(|e| e.to_string())?;
    let head = target_box(
        &mut h.world,
        HEAD_HALF,
        feet.offset(Vec3::new(0.0, HEAD_CENTRE_Y as f32, 0.0)),
    );
    h.world
        .insert(
            head,
            HitZoneCollider {
                owner: body,
                zone: HitZone::Head,
            },
        )
        .map_err(|e| e.to_string())?;
    Ok(Scene { h, body, head })
}

fn intent(case: &HitCase, yaw: f32, pitch: f32, fire: bool) -> MoveIntent {
    let intent = MoveIntent {
        look_yaw: yaw,
        look_pitch: pitch,
        actions: PawnActions {
            fire,
            ..PawnActions::default()
        },
        ..MoveIntent::default()
    };
    if case.crouched {
        intent.with_crouch()
    } else {
        intent
    }
}

/// The target's feet at `tick`.
pub fn target_feet(path: &TargetPath, tick: u32) -> [f64; 3] {
    let t = f64::from(tick) / f64::from(TICK_HZ);
    [
        path.start[0] + f64::from(path.velocity[0]) * t,
        path.start[1] + f64::from(path.velocity[1]) * t,
        path.start[2] + f64::from(path.velocity[2]) * t,
    ]
}

/// Plays `case` offline and returns what the damage pipeline registered.
pub fn run_case(case: &HitCase) -> Result<CaseRun, HitCaseError> {
    let err = |message: String| HitCaseError {
        id: case.id.clone(),
        message,
    };
    let Scene { mut h, body, head } = scene(case).map_err(err)?;
    // Look from the pawn's own eye, standing or crouched (GAME-26).
    let eye = euc_gameplay::eye_of(&h.world, h.pawn)
        .ok_or_else(|| err("the shooter has no transform".into()))?;
    let (yaw, pitch) = aim_angles_from([eye.0.x, eye.0.y, eye.0.z], case.aim_at);
    let mut hits = Vec::new();
    for tick in 0..case.ticks {
        let feet = at(target_feet(&case.target, tick));
        for (e, y) in [(body, BODY_CENTRE_Y), (head, HEAD_CENTRE_Y)] {
            let _ = h.world.insert(
                e,
                WorldTransform::at(feet.offset(Vec3::new(0.0, y as f32, 0.0))),
            );
        }
        h.step(intent(case, yaw, pitch, tick == case.fire_tick));
        hits.extend(
            h.world
                .read_events::<Damaged>()
                .iter()
                .filter(|d| d.target == body)
                .map(|d| RegisteredHit {
                    tick,
                    zone: d.hit_zone,
                    amount: d.amount,
                }),
        );
    }
    let health = h
        .world
        .get::<AttributeSet>(body)
        .and_then(|a| a.current("health"))
        .unwrap_or(f32::NAN);
    Ok(CaseRun {
        hits,
        health,
        eye: [eye.0.x, eye.0.y, eye.0.z],
    })
}
