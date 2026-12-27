//! What a pawn stands on and in: how each surface type takes its steps (GAME-67), and the
//! volumes and pushes that carry, slow, float or launch it (GAME-68).
//!
//! Three inputs reach [`step_movement`](crate::step_movement), and each is optional. A world
//! with none of them moves its pawns bit for bit as it did before they existed.
//!
//! - [`SurfaceMovement`], a resource: a [`SurfaceResponse`] for each `euc_physics`
//!   [`SurfaceType`], so ice is slippery and mud is slow. The surface is the one of the physics
//!   material under the pawn's feet.
//! - [`MovementVolume`], a component on a sensor collider: a river, a wind tunnel, a
//!   low-gravity room, a launch pad.
//! - [`MovementPush`], a component on the pawn: what the game works out itself, such as the wind
//!   at the pawn or a knockback.
//!
//! The step works each out from where the pawn is, so an owner predicts them with nothing on the
//! wire, as long as the server and its clients hold the same surfaces and volumes: level data, as
//! ladders are. The one thing a pawn keeps is how long a sideways throw still carries it
//! (`CharacterMovement::thrown_left`). Other clients are sent the flow that carries a pawn.

use std::collections::BTreeMap;

use euc_ecs::{Component, Entity, Resource, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    serde_math, CharacterShape, OverlapHit, PhysicsMaterialId, PhysicsWorld, Ray, ShapeRef,
    SurfaceType, WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::{GameplayError, PawnStep};

/// How far above the feet the ground probe starts, and how far down it reaches.
const PROBE_UP_M: f32 = 0.1;
const PROBE_DOWN_M: f32 = 0.35;
/// How long a launch or an impulse carries a pawn unless it says otherwise.
pub(crate) const CARRY_S: f32 = 0.4;

/// How pawns move on one surface type. The default changes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SurfaceResponse {
    /// Multiplies walk, sprint and crouch speed: 0.5 in deep mud.
    pub speed: f32,
    /// The hardest the feet can change the pawn's velocity on this surface, in m/s²: starting,
    /// stopping, turning and braking a slide. `None` leaves the pawn's own `accel_time`,
    /// `stop_time` and `turn_time` in charge. The default pawn asks for 65 m/s² to start, so
    /// wet tiles are about 15 and ice about 3. It is a limit, not a factor, so it also holds a
    /// pawn whose `stop_time` is 0.
    pub grip: Option<f32>,
    /// Multiplies jump height. 0 stops jumps and vaults.
    pub jump: f32,
    /// The share of the landing speed a pawn is thrown back up with, 0 to 1. Rebounds slower
    /// than 1 m/s are not made, so a bouncing pawn comes to rest.
    pub bounce: f32,
}

impl Default for SurfaceResponse {
    fn default() -> Self {
        Self {
            speed: 1.0,
            grip: None,
            jump: 1.0,
            bounce: 0.0,
        }
    }
}

impl SurfaceResponse {
    fn validate(&self, what: &str) -> Result<(), GameplayError> {
        check(what, "speed", self.speed)?;
        check(what, "jump", self.jump)?;
        check(what, "bounce", self.bounce)?;
        check(what, "grip", self.grip.unwrap_or(0.0))?;
        if self.bounce > 1.0 {
            return Err(GameplayError::InvalidParams(format!(
                "{what}: bounce must be 1 or less"
            )));
        }
        Ok(())
    }
}

fn check(what: &str, name: &str, v: f32) -> Result<(), GameplayError> {
    if v.is_finite() && v >= 0.0 {
        return Ok(());
    }
    Err(GameplayError::InvalidParams(format!(
        "{what}: {name} must be a finite number of 0 or more"
    )))
}

fn check_vec(what: &str, name: &str, v: Vec3) -> Result<(), GameplayError> {
    if v.x.is_finite() && v.y.is_finite() && v.z.is_finite() {
        return Ok(());
    }
    Err(GameplayError::InvalidParams(format!(
        "{what}: {name} must be finite"
    )))
}

/// The response of each surface type, by `SurfaceType` number. A type with no entry moves pawns
/// as always. Held as a resource; the server and its clients must hold the same one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceMovement {
    surfaces: BTreeMap<u16, SurfaceResponse>,
}

impl Resource for SurfaceMovement {}

impl SurfaceMovement {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the response of `surface`, refusing numbers movement cannot use.
    pub fn set(
        &mut self,
        surface: SurfaceType,
        response: SurfaceResponse,
    ) -> Result<(), GameplayError> {
        response.validate(&format!("surface {}", surface.0))?;
        self.surfaces.insert(surface.0, response);
        Ok(())
    }

    /// The response of `surface`.
    pub fn get(&self, surface: SurfaceType) -> SurfaceResponse {
        self.surfaces.get(&surface.0).copied().unwrap_or_default()
    }

    /// Parses and validates `(surfaces: {3: (grip: Some(3.0)), 4: (speed: 0.5)})`.
    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let table: Self =
            euc_reflect::from_ron(text).map_err(|e| GameplayError::InvalidParams(e.to_string()))?;
        for (id, response) in &table.surfaces {
            response.validate(&format!("surface {id}"))?;
        }
        Ok(table)
    }
}

/// A place that changes how pawns inside it move, on an entity with a sensor collider of any
/// shape. The default changes nothing. `flow` and `launch` are in the entity's own frame, so
/// turning the entity turns the river. Volumes that overlap combine: flows, launches and drags
/// add up, factors multiply, and the lowest grip wins.
///
/// They act on a pawn that walks, slides, falls or swims (a swimmer is not subject to `grip`,
/// `jump`, `gravity` and `drag`), not on one that climbs, vaults or is moved by
/// another system.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MovementVolume {
    /// How the medium moves, m/s: a river's current, a wind, a moving walkway. The pawn's own
    /// movement is relative to it, and a pawn with no input drifts with it. Level only: the
    /// `y` part is not used.
    #[serde(with = "serde_math::vec3")]
    pub flow: Vec3,
    /// Multiplies ground and air speed: 0.5 when wading.
    pub speed: f32,
    /// Limits how hard the pawn can change its velocity on the ground, as
    /// [`SurfaceResponse::grip`] does.
    pub grip: Option<f32>,
    /// Multiplies jump height. 0 stops jumps and vaults.
    pub jump: f32,
    /// Multiplies gravity: 0.2 for the moon, 0 to hang, below 0 to rise (an updraft, or water a
    /// body floats in). Below 0 also lifts a pawn off the ground.
    pub gravity: f32,
    /// How fast vertical speed dies away, per second. With gravity it sets the steady rise or
    /// sink speed, `9.81 × gravity / drag`, and it settles a floating pawn at the surface.
    pub drag: f32,
    /// A launch, m/s: the pawn leaves at least this fast this way, whatever it was doing. A
    /// bounce pad is `(0, 12, 0)`. It is not scaled by depth.
    #[serde(with = "serde_math::vec3")]
    pub launch: Vec3,
    /// Seconds a launch carries the pawn: until then it brakes and steers with no more than
    /// `MovementParams::thrown_accel`, so a sideways launch goes somewhere.
    pub carry_s: f32,
    /// Water a pawn can swim in: where it is deep enough the pawn swims, with its surface at the
    /// top of the collider's bounds. Without it a walker wades however deep it is.
    pub swim: bool,
    /// How far below the top of the volume the feet must be for everything but `launch` to act
    /// in full; between the top and there it grows evenly, so a pawn wading out is slowed and
    /// carried more with each step. 0, the default, acts in full at a touch.
    pub full_depth_m: f32,
}

impl Component for MovementVolume {}

impl Default for MovementVolume {
    fn default() -> Self {
        Self {
            flow: Vec3::ZERO,
            speed: 1.0,
            grip: None,
            jump: 1.0,
            gravity: 1.0,
            drag: 0.0,
            launch: Vec3::ZERO,
            carry_s: CARRY_S,
            swim: false,
            full_depth_m: 0.0,
        }
    }
}

impl MovementVolume {
    /// Whether movement can use every number. `gameplay.movement` skips a volume that fails.
    pub fn validate(&self) -> Result<(), GameplayError> {
        let what = "movement volume";
        check(what, "speed", self.speed)?;
        check(what, "jump", self.jump)?;
        check(what, "drag", self.drag)?;
        check(what, "carry_s", self.carry_s)?;
        check(what, "full_depth_m", self.full_depth_m)?;
        check(what, "grip", self.grip.unwrap_or(0.0))?;
        check(what, "gravity", self.gravity.abs())?;
        check_vec(what, "flow", self.flow)?;
        check_vec(what, "launch", self.launch)
    }
}

/// A push from outside, on the pawn it moves. A pawn without one is not pushed. It acts where a
/// [`MovementVolume`] does; an impulse that arrives in another mode is dropped.
///
/// On a networked pawn the server's push is the truth. Its impulse reaches the owner as a
/// correction, and a client ignores an impulse set on its own copy.
///
/// A `flow` that never changes predicts as it is when both sides set it. One that changes with
/// the tick or the place has to be set again for each tick prediction re-simulates, as this
/// component keeps no history: set it on both sides from a prediction system added
/// (`Prediction::add_system`) before `GameplayNetPlugin::register`, from the context's tick and
/// the pawn's `NetPawn`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MovementPush {
    /// A steady push, m/s, that acts as [`MovementVolume::flow`] until the game changes it:
    /// world space, level only.
    #[serde(with = "serde_math::vec3")]
    pub flow: Vec3,
    /// Added to the velocity once, m/s, world space, then set back to zero: a blast, a
    /// knockback. Any up throws the pawn off the ground.
    #[serde(with = "serde_math::vec3")]
    pub impulse: Vec3,
    /// Seconds an impulse carries the pawn, as [`MovementVolume::carry_s`].
    pub carry_s: f32,
    /// The world height of the surface of water the pawn is over, if it is: for a sea or a lake
    /// that is no volume, from `euc_env_water`'s `WaterQuery`, waves and all. The pawn swims
    /// where that is deep enough, as in a [`MovementVolume::swim`] volume. It changes with the
    /// tick and the place, so on a networked pawn it is set as a changing `flow` is.
    pub water: Option<f64>,
}

impl Component for MovementPush {}

impl Default for MovementPush {
    fn default() -> Self {
        Self {
            flow: Vec3::ZERO,
            impulse: Vec3::ZERO,
            carry_s: CARRY_S,
            water: None,
        }
    }
}

impl MovementPush {
    /// The push with any part that is not finite left out.
    fn sanitized(self) -> Self {
        let keep = |v: Vec3| {
            if check_vec("", "", v).is_ok() {
                v
            } else {
                Vec3::ZERO
            }
        };
        Self {
            flow: keep(self.flow),
            impulse: keep(self.impulse),
            carry_s: self.carry(),
            water: self.water.filter(|h| h.is_finite()),
        }
    }

    pub(crate) fn carry(&self) -> f32 {
        if self.carry_s.is_finite() {
            self.carry_s.max(0.0)
        } else {
            0.0
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Placed {
    entity: Entity,
    /// With `flow` and `launch` turned into world space.
    volume: MovementVolume,
}

/// The world's surfaces and volumes as one tick's movement steps read them.
#[derive(Clone, Debug, Default)]
pub struct MoveEnvironment {
    /// By physics material id. Empty when the world has no [`SurfaceMovement`].
    materials: Vec<SurfaceResponse>,
    /// In entity order.
    volumes: Vec<Placed>,
}

impl MoveEnvironment {
    /// Nothing special anywhere.
    pub const NONE: Self = Self {
        materials: Vec::new(),
        volumes: Vec::new(),
    };

    /// Reads the world's [`SurfaceMovement`] and [`MovementVolume`]s. A volume with a number
    /// movement cannot use is left out.
    // `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
    #[allow(deprecated)]
    pub fn gather(world: &World) -> Self {
        let materials = match (
            world.resource::<SurfaceMovement>(),
            world.resource::<PhysicsWorld>(),
        ) {
            (Some(table), Some(physics)) if !table.surfaces.is_empty() => {
                let materials = &physics.desc().materials;
                (0..materials.len())
                    .map(|i| table.get(materials.get(PhysicsMaterialId(i as u16)).surface))
                    .collect()
            }
            _ => Vec::new(),
        };
        let mut volumes: Vec<Placed> = world
            .entities_with::<MovementVolume>()
            .into_iter()
            .filter_map(|entity| {
                let mut volume = *world.get::<MovementVolume>(entity)?;
                volume.validate().ok()?;
                let turn = world
                    .get::<WorldTransform>(entity)
                    .map_or(Quat::IDENTITY, |t| t.rotation);
                volume.flow = turn.rotate(volume.flow);
                volume.launch = turn.rotate(volume.launch);
                Some(Placed { entity, volume })
            })
            .collect();
        volumes.sort_unstable_by_key(|p| p.entity.to_bits());
        Self { materials, volumes }
    }

    pub(crate) fn surface(&self, material: PhysicsMaterialId) -> SurfaceResponse {
        self.materials
            .get(usize::from(material.0))
            .copied()
            .unwrap_or_default()
    }
}

/// Everything that acts on one pawn this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Felt {
    /// Level, m/s.
    pub flow: Vec3,
    pub speed: f32,
    pub grip: Option<f32>,
    pub jump: f32,
    pub gravity: f32,
    pub drag: f32,
    /// The launches of the volumes the pawn is in, summed.
    pub launch: Vec3,
    /// The longest `carry_s` of those launches.
    pub carry_s: f32,
    /// The push's impulse.
    pub impulse: Vec3,
    /// How far the feet are below the surface of the highest water to swim in.
    pub water: Option<f32>,
}

impl Felt {
    pub(crate) const NOTHING: Self = Self {
        flow: Vec3::ZERO,
        speed: 1.0,
        grip: None,
        jump: 1.0,
        gravity: 1.0,
        drag: 0.0,
        launch: Vec3::ZERO,
        carry_s: 0.0,
        impulse: Vec3::ZERO,
        water: None,
    };

    /// What acts on the pawn of `s` with its feet at `feet`. `grounded` pawns feel the surface.
    pub(crate) fn at(s: &PawnStep, shape: &CharacterShape, feet: WorldPos, grounded: bool) -> Self {
        let mut felt = Self::NOTHING;
        if grounded && !s.env.materials.is_empty() {
            let surface = ground_surface(s, shape, feet);
            felt.speed = surface.speed;
            felt.grip = surface.grip;
            felt.jump = surface.jump;
        }
        if !s.env.volumes.is_empty() {
            felt.enter_volumes(s, shape, feet);
        }
        let push = s.push.sanitized();
        felt.flow += Vec3::new(push.flow.x, 0.0, push.flow.z);
        felt.impulse = push.impulse;
        if let Some(surface) = push.water {
            felt.in_water((surface - feet.0.y) as f32);
        }
        felt
    }

    fn enter_volumes(&mut self, s: &PawnStep, shape: &CharacterShape, feet: WorldPos) {
        let mut hits: Vec<OverlapHit> = Vec::new();
        s.query.overlap(
            &ShapeRef::capsule(shape.half_height, shape.radius),
            feet.offset(Vec3::UP * shape.center_height()),
            Quat::IDENTITY,
            &s.filter.sensors_only(),
            &mut hits,
        );
        // Volumes combine in entity order, whatever order the query found them in. One entity
        // counts once however many of its colliders the pawn touches, at its deepest.
        for placed in &s.env.volumes {
            let v = &placed.volume;
            let depth = hits
                .iter()
                .filter(|h| h.entity == Some(placed.entity))
                .filter_map(|h| s.query.collider_info(h.collider))
                .map(|info| (info.max.0.y - feet.0.y) as f32)
                .reduce(f32::max);
            let Some(depth) = depth else {
                continue;
            };
            let share = if v.full_depth_m > 0.0 {
                (depth / v.full_depth_m).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let toward = |full: f32| 1.0 + (full - 1.0) * share;
            self.flow += Vec3::new(v.flow.x, 0.0, v.flow.z) * share;
            self.speed *= toward(v.speed);
            self.jump *= toward(v.jump);
            self.gravity *= toward(v.gravity);
            self.drag += v.drag * share;
            if share > 0.0 {
                self.grip = match (self.grip, v.grip) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
            }
            self.launch += v.launch;
            if v.launch != Vec3::ZERO {
                self.carry_s = self.carry_s.max(v.carry_s);
            }
            if v.swim {
                self.in_water(depth);
            }
        }
    }

    fn in_water(&mut self, depth: f32) {
        self.water = Some(self.water.map_or(depth, |w| w.max(depth)));
    }

    /// Whether any of it can move the pawn faster than its own movement would.
    pub(crate) fn adds_speed(&self) -> bool {
        self.flow != Vec3::ZERO
            || self.launch != Vec3::ZERO
            || self.impulse != Vec3::ZERO
            || self.speed > 1.0
            || self.jump > 1.0
            || self.gravity < 0.0
    }

    /// `rate`, within what the ground lets the feet do.
    pub(crate) fn gripped(&self, rate: f32) -> f32 {
        self.grip.map_or(rate, |grip| rate.min(grip))
    }
}

/// The response of the surface under a grounded pawn: straight down from its feet, or, on an
/// edge the ray misses, what its capsule rests on. Read from the position rather than kept as
/// state, so a networked pawn's server and owner find the same one.
fn ground_surface(s: &PawnStep, shape: &CharacterShape, feet: WorldPos) -> SurfaceResponse {
    let down = Vec3::UP * -1.0;
    let ray = Ray::new(feet.offset(Vec3::UP * PROBE_UP_M), down, PROBE_DOWN_M);
    let material = s.query.raycast(&ray, &s.filter).map(|h| h.material);
    let material = material.or_else(|| {
        let slim = ShapeRef::capsule(shape.half_height, shape.radius - shape.skin);
        let from = feet.offset(Vec3::UP * (shape.center_height() + shape.skin));
        s.query
            .sweep(&slim, from, Quat::IDENTITY, down, PROBE_DOWN_M, &s.filter)
            .map(|h| h.material)
    });
    material.map_or_else(SurfaceResponse::default, |m| s.env.surface(m))
}
