//! Character movement: a kinematic controller over `euc_physics` scene queries.
//!
//! [`step_movement`] is pure: it reads a [`SceneQuery`], the params and the intent, and returns
//! the new feet position. The movement system runs it for every pawn through the job system and
//! writes the results back in entity order, so replays match on any worker count.

use euc_ecs::{Component, Entity, World};
use euc_gameplay_stamina::{Stamina, StaminaParams};
use euc_math::{det, Quat, Transform, Vec3, WorldPos};
use euc_physics::{
    move_and_slide, serde_math, BodyHandle, CharacterShape, Collider, MoveResult, MoveSettings,
    OverlapHit, PhysicsWorld, QueryFilter, Ray, SceneQuery, ShapeRef, WorldTransform,
};
use serde::{Deserialize, Serialize};

use crate::surroundings::Felt;
use crate::{MoveEnvironment, MoveIntent, MovementParams, MovementPush};

const UP: Vec3 = Vec3::UP;
const DOWN: Vec3 = Vec3::new(0.0, -1.0, 0.0);
/// Steepest surface normal (as `|n.y|`) that still counts as a wall to climb or vault.
const WALL_NORMAL_Y: f32 = 0.35;
/// How close below a ladder's exit height a climber may stop and still step off the top. Above a
/// millimetre, so a pawn whose position is quantised (a networked pawn's position grid is about a
/// millimetre, GAME-13) still reaches it.
const LADDER_EXIT_SLACK: f64 = 2e-3;
/// The slowest rebound a bouncy surface makes, m/s.
const MIN_BOUNCE_MPS: f32 = 1.0;

/// The share of the depth swimming starts at below which it ends.
const SWIM_LEAVE: f32 = 0.9;
/// A diver this close to its floating depth is at the surface.
const SWIM_SURFACE_M: f32 = 0.05;
/// A swimmer this close to its floating depth can climb out.
const SWIM_OUT_M: f32 = 0.3;
/// How soon a swimmer reaches its floating depth.
const SWIM_FLOAT_S: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MovementMode {
    Walking,
    Sprinting,
    Crouching,
    Sliding,
    Falling,
    /// Following a vault or mantle path.
    Mantling,
    Climbing,
    Ladder,
    /// Another system moves the pawn this tick, such as a game's own fall model or a lift the
    /// pawn rides. Movement leaves the feet where they are and changes nothing else, but forgets
    /// the ground body so a hand-back does not carry the pawn twice; the owner writes the pawn's
    /// transform and sets the next mode when it hands the pawn back.
    External,
    /// At the surface of deep water, floating at [`MovementParams::swim_float`].
    Swimming,
    /// Under water: the pawn goes where it looks.
    Diving,
}

impl MovementMode {
    /// Swimming or diving.
    pub fn is_in_water(self) -> bool {
        matches!(self, Self::Swimming | Self::Diving)
    }

    pub fn is_grounded(self) -> bool {
        matches!(
            self,
            Self::Walking | Self::Sprinting | Self::Crouching | Self::Sliding
        )
    }
}

/// A vault or mantle path: up from `from` to `mid`, then across to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mantle {
    #[serde(with = "serde_math::world_pos")]
    pub from: WorldPos,
    #[serde(with = "serde_math::world_pos")]
    pub mid: WorldPos,
    #[serde(with = "serde_math::world_pos")]
    pub to: WorldPos,
    pub duration: f32,
    pub elapsed: f32,
    /// Velocity when the path ends: forward after a vault, zero after a mantle.
    #[serde(with = "serde_math::vec3")]
    pub exit_velocity: Vec3,
    pub vault: bool,
}

impl Mantle {
    /// The point at `t` in 0..=1, at constant speed along both legs.
    pub fn at(&self, t: f32) -> WorldPos {
        let a = self.mid.relative_to(self.from);
        let b = self.to.relative_to(self.mid);
        let (la, lb) = (a.length(), b.length());
        let s = t.clamp(0.0, 1.0) * (la + lb);
        if s <= la && la > 0.0 {
            self.from.offset(a * (s / la))
        } else if lb > 0.0 {
            self.mid.offset(b * ((s - la) / lb))
        } else {
            self.to
        }
    }
}

/// The wall a climbing pawn holds. `normal` is horizontal and points out of the wall.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallGrip {
    #[serde(with = "serde_math::vec3")]
    pub normal: Vec3,
}

/// The ladder a pawn is on. `out` is horizontal and points from the ladder to the climber.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LadderGrip {
    #[serde(with = "serde_math::vec3")]
    pub out: Vec3,
    pub anchor_x: f64,
    pub anchor_z: f64,
    pub bottom: f64,
    pub top: f64,
    pub snap_left: f32,
}

/// Per-pawn movement state. Positions are the feet, on the pawn's `WorldTransform`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterMovement {
    pub mode: MovementMode,
    #[serde(with = "serde_math::vec3")]
    pub velocity: Vec3,
    pub grounded: bool,
    #[serde(with = "serde_math::vec3")]
    pub ground_normal: Vec3,
    /// The body under the feet after the last grounded move. When it is a kinematic body that
    /// moved, the next tick carries the pawn with it. A handle belongs to one physics world, so
    /// saves leave it out.
    #[serde(default)]
    pub ground_body: Option<BodyHandle>,
    /// Seconds in the current mode.
    pub mode_time: f32,
    pub stamina: f32,
    /// On a climb wall with no stamina: holding on, not moving, not falling.
    pub hanging: bool,
    pub crouched: bool,
    pub facing_yaw: f32,
    pub coyote_left: f32,
    pub jump_buffer_left: f32,
    pub wall: Option<WallGrip>,
    pub ladder: Option<LadderGrip>,
    pub mantle: Option<Mantle>,
    pub prev_jump: bool,
    pub prev_crouch: bool,
    /// How far the last [`step_movement`] pushed the pawn out of other characters it
    /// overlapped before its own moves (the character controller's
    /// [`MoveResult::character_push`], summed over the step's moves): another pawn walked into
    /// it, or the two are soft to each other and met (PHYS-37). An output of the step, not state; saves leave it out. The server's motion record
    /// subtracts it, so anti-cheat judges the pawn's own motion (ACHT-11). A push out of level
    /// geometry is not in it: that is the pawn's own move. Pressed into a wall by another pawn,
    /// it is what the pawn kept of the push after the wall pushed back (ACHT-12).
    #[serde(skip)]
    pub pushed_out: Vec3,
    /// The last step's report of what moved the pawn besides its own wish (PHYS-25's R140),
    /// summed over its moves: the push out of other characters before the credit rule
    /// ([`MoveResult::raw_character_push`]) and the pushes out of walkable and steep static
    /// bodies ([`MoveResult::static_push`], [`MoveResult::steep_static_push`]). A report: no
    /// system reads it to move anything; saves leave it out.
    #[serde(skip)]
    pub raw_pushed_out: Vec3,
    #[serde(skip)]
    pub static_pushed_out: Vec3,
    #[serde(skip)]
    pub steep_pushed_out: Vec3,
    /// The last step pushed the pawn out of a kinematic body that is not a character (a door, a
    /// platform the server moves): the server's motion record stamps a discontinuity, as for a
    /// carry. A dynamic prop's push is the pawn's own motion.
    #[serde(skip)]
    pub pushed_by_mover: bool,
    /// Something besides the pawn's own movement could have added to its speed on the last step:
    /// a bounce, a [`MovementVolume`](crate::MovementVolume) or a
    /// [`MovementPush`](crate::MovementPush), or the fall one of them threw it into. Ground and
    /// volumes that only hold it back do not count. A report, which the server's motion record
    /// reads as a discontinuity; saves leave it out.
    #[serde(skip)]
    pub moved_by_surroundings: bool,
    /// Seconds left of the last throw ([`MovementVolume::carry_s`](crate::MovementVolume),
    /// [`MovementPush::carry_s`](crate::MovementPush)): until then the pawn changes its velocity
    /// by no more than [`MovementParams::thrown_accel`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub thrown_left: f32,
    /// The part of `velocity` that is the flow the pawn is in, less what a wall stops. What it does itself is
    /// [`Self::own_velocity`], which animation and footsteps read. A report; saves leave it out.
    #[serde(skip)]
    pub carried: Vec3,
    /// How far the feet are below the surface of water a pawn can swim in, metres; 0 out of it.
    /// A report; saves leave it out, an `External` pawn has 0, and so has one a client does not
    /// own, since nothing sends it.
    #[serde(skip)]
    pub water_depth: f32,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

impl Component for CharacterMovement {}

/// Sprint stamina for a 3D pawn (GAME-51): the shared [`Stamina`] meter, the type
/// `euc_gameplay_topdown`'s walker uses. A pawn without it sprints for as long as sprint is
/// held, as before, so movement is unchanged for every pawn that has none. With it,
/// `gameplay.movement` steps the meter each tick through [`SprintStamina::gate`]: holding sprint
/// while the pawn would sprint drains it, and once it is empty the pawn walks until the meter has
/// refilled to its recovery fraction. Climb stamina ([`CharacterMovement::stamina`]) is a
/// separate meter. Not registered for snapshots, like [`ExternalStep`]: a game that wants it
/// saved registers it. On a networked pawn prediction steps it too (GAME-53): `euc_gameplay_net`
/// carries the meter and its params in the pawn's predicted mirrors and gates the owner's sprint
/// through [`SprintStamina::gate`] at the same point, on the server and the owner's client.
///
/// While a pawn is predicted, its meter follows the server's `NetSprint` mirror: the pawn step
/// overwrites `meter` from it every tick, on both sides, so writing `meter` directly has no
/// effect on a predicted pawn. To set the meter (a pickup's refill, say), insert
/// [`SetSprintMeter`] on the server: it works on every pawn, predicted or not. The params
/// follow this component live.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SprintStamina {
    pub params: StaminaParams,
    pub meter: Stamina,
}

impl Component for SprintStamina {}

impl SprintStamina {
    /// A full meter with `params`.
    pub fn full(params: StaminaParams) -> Self {
        Self {
            meter: Stamina::full(&params),
            params,
        }
    }

    /// One fixed tick for a pawn in state `m` with `intent`: the meter is used while the intent
    /// would sprint (sprint held, moving, and walking or sprinting upright, or in the water), and
    /// the returned intent keeps `sprint` only when the meter granted it.
    pub fn gate(&mut self, m: &CharacterMovement, intent: &MoveIntent, dt: f32) -> MoveIntent {
        let mut intent = *intent;
        let sprinting = intent.sprint
            && intent.move_axis.length() > 1e-3
            && !m.crouched
            && matches!(
                m.mode,
                MovementMode::Walking
                    | MovementMode::Sprinting
                    | MovementMode::Swimming
                    | MovementMode::Diving
            );
        let granted = self.meter.step(&self.params, sprinting, dt);
        if sprinting && !granted {
            intent.sprint = false;
        }
        intent
    }
}

/// Sets a pawn's sprint meter before its next step (GAME-55): a pickup's refill, say. Insert it
/// on the server, or offline; whatever steps the pawn reads it once, puts the meter in the
/// pawn's [`SprintStamina`] before the step gates the intent, and removes it. `gameplay.movement`
/// reads it for a pawn it steps, and `euc_gameplay_net`'s pawn step reads it for a predicted
/// pawn, writing the meter into the pawn's `NetSprint` so the owner gets it as a correction like
/// any other server state. A pawn without [`SprintStamina`] drops it. On a client it does
/// nothing: the server's meter is the owner's source, and `euc_gameplay_net` removes it unread
/// on the client's next tick. The params are set on [`SprintStamina`] itself.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetSprintMeter(pub Stamina);

impl Component for SetSprintMeter {}

/// On a pawn that something other than `gameplay.movement` steps, such as networked prediction
/// (`euc_gameplay_net`, GAME-13): `gameplay.movement` leaves it alone, and `gameplay.controllers`
/// writes neither its `PawnInput` nor its [`AimStance`](crate::AimStance). That stepper calls
/// [`step_movement`] and [`AimStance::advance`](crate::AimStance::advance) itself. It is not
/// registered for snapshots, so a saved world loads with every pawn stepped offline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalStep;

impl Component for ExternalStep {}

impl CharacterMovement {
    pub fn new(params: &MovementParams, facing_yaw: f32) -> Self {
        Self {
            mode: MovementMode::Falling,
            velocity: Vec3::ZERO,
            grounded: false,
            ground_normal: UP,
            ground_body: None,
            mode_time: 0.0,
            stamina: params.stamina_max,
            hanging: false,
            crouched: false,
            facing_yaw,
            coyote_left: 0.0,
            jump_buffer_left: 0.0,
            wall: None,
            ladder: None,
            mantle: None,
            prev_jump: false,
            prev_crouch: false,
            pushed_out: Vec3::ZERO,
            raw_pushed_out: Vec3::ZERO,
            static_pushed_out: Vec3::ZERO,
            steep_pushed_out: Vec3::ZERO,
            pushed_by_mover: false,
            moved_by_surroundings: false,
            thrown_left: 0.0,
            carried: Vec3::ZERO,
            water_depth: 0.0,
        }
    }

    /// The pawn's velocity relative to what carries it: zero for one that stands in a river.
    pub fn own_velocity(&self) -> Vec3 {
        in_flow(self.velocity, self.carried)
    }

    /// Adds one move's pushes out of characters and movers.
    fn add_pushes(&mut self, r: &MoveResult) {
        self.pushed_out += r.character_push;
        self.raw_pushed_out += r.raw_character_push;
        self.static_pushed_out += r.static_push;
        self.steep_pushed_out += r.steep_static_push;
        self.pushed_by_mover |= r.mover_push != Vec3::ZERO;
    }

    /// Clears motion and holds for a respawn at a new place.
    pub fn reset(&mut self, params: &MovementParams, facing_yaw: f32) {
        *self = Self {
            prev_jump: self.prev_jump,
            prev_crouch: self.prev_crouch,
            ..Self::new(params, facing_yaw)
        };
    }
}

/// Animation-driven motion for one tick. Movement adds `displacement` (metres) to this tick's
/// move (collision-checked) in every mode except a vault or mantle path, turns the pawn by
/// `yaw` (radians about +Y) after the move outside a mantle, then zeroes both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RootMotion {
    #[serde(with = "serde_math::vec3")]
    pub displacement: Vec3,
    #[serde(default)]
    pub yaw: f32,
}

impl Component for RootMotion {}

/// The capsule collider a pawn carries for its kinematic body. It is hit-relevant, so physics
/// records its pose for lag-compensated hit checks (NETC-06).
pub fn pawn_capsule(params: &MovementParams, crouched: bool) -> Collider {
    let shape = params.shape(crouched);
    Collider {
        local: Transform {
            translation: Vec3::new(0.0, shape.center_height(), 0.0),
            ..Transform::IDENTITY
        },
        hit_relevant: true,
        character: true,
        contacts: params.contacts(),
        ..Collider::new(ShapeRef::capsule(shape.half_height, shape.radius))
    }
}

/// Soft pawns stop pushing each other when they overlap by a millimetre: [`contact_clear`] overlooks twice that.
const SOFT_REST_M: f32 = 2e-3;

/// Whether no other character's capsule overlaps `pawn`'s where they stand. Before pawns that were soft to each other, or
/// walked through each other, are made solid again (`MovementParams::contact_same` and `contact_other`), wait for this:
/// solid pawns inside each other are pushed apart by up to 0.39 m a tick, which anti-cheat may put up for review.
/// Every character counts, one that `pawn` will go on walking through too.
/// Make them soft first, and they part by themselves.
pub fn contact_clear(world: &World, pawn: Entity) -> bool {
    let (Some(physics), Some(at)) = (
        world.resource::<PhysicsWorld>(),
        world.get::<WorldTransform>(pawn),
    ) else {
        return true;
    };
    let crouched = world
        .get::<CharacterMovement>(pawn)
        .is_some_and(|m| m.crouched);
    let shape = world
        .get::<MovementParams>(pawn)
        .cloned()
        .unwrap_or_default()
        .shape(crouched);
    let mut filter = QueryFilter::default();
    if let Some(body) = physics.body_of(pawn) {
        filter = filter.exclude_body(body);
    }
    let mut hits = Vec::new();
    physics.query().overlap(
        &ShapeRef::capsule(shape.half_height, shape.radius - SOFT_REST_M),
        center_of(at.position, &shape),
        Quat::IDENTITY,
        &filter,
        &mut hits,
    );
    !hits.iter().any(|hit| {
        hit.entity
            .and_then(|e| world.get::<Collider>(e))
            .is_some_and(|c| c.character)
    })
}

/// What one pawn's movement step reads besides its own state.
pub struct PawnStep<'a> {
    pub query: &'a SceneQuery,
    pub params: &'a MovementParams,
    /// Solids to collide with, from [`MovementParams::pawn_filter`]; excludes the pawn's own body.
    pub filter: QueryFilter,
    pub dt: f32,
    /// The world's surfaces and volumes ([`MoveEnvironment::gather`]), or
    /// [`MoveEnvironment::NONE`].
    pub env: &'a MoveEnvironment,
    /// The pawn's push from outside; the default for none. The caller zeroes the impulse on the
    /// pawn after the step.
    pub push: MovementPush,
}

/// A step with what the pawn's surroundings do to it this tick.
struct Step<'a> {
    pawn: &'a PawnStep<'a>,
    felt: Felt,
}

impl<'a> std::ops::Deref for Step<'a> {
    type Target = PawnStep<'a>;

    fn deref(&self) -> &PawnStep<'a> {
        self.pawn
    }
}

/// Advances one pawn by one tick and returns its new feet position.
pub fn step_movement(
    s: &PawnStep,
    m: &mut CharacterMovement,
    feet: WorldPos,
    intent: &MoveIntent,
    root_motion: Vec3,
) -> WorldPos {
    let intent = intent.sanitized();
    m.pushed_out = Vec3::ZERO;
    m.raw_pushed_out = Vec3::ZERO;
    m.static_pushed_out = Vec3::ZERO;
    m.steep_pushed_out = Vec3::ZERO;
    m.pushed_by_mover = false;
    let rm = if finite(root_motion) {
        root_motion
    } else {
        Vec3::ZERO
    };
    let edges = Edges {
        jump: intent.jump && !m.prev_jump,
        crouch: intent.crouch && !m.prev_crouch,
    };
    m.prev_jump = intent.jump;
    m.prev_crouch = intent.crouch;
    if edges.jump {
        m.jump_buffer_left = s.params.jump_buffer.max(s.dt * 0.5);
    }
    let before = m.mode;
    let feet = if m.mode.is_grounded() {
        ride(s, m, feet)
    } else {
        feet
    };
    // The surface and volumes act where the pawn stands once the ground has carried it.
    let felt = if m.mode.is_grounded() || m.mode == MovementMode::Falling || m.mode.is_in_water() {
        Felt::at(s, &s.params.shape(m.crouched), feet, m.mode.is_grounded())
    } else if m.mode == MovementMode::External {
        Felt::NOTHING
    } else {
        // Nothing moves a pawn on a wall, a ladder or a ledge, but it can still be under water.
        Felt {
            water: Felt::at(s, &s.params.shape(m.crouched), feet, false).water,
            ..Felt::NOTHING
        }
    };
    let flying_on =
        m.moved_by_surroundings && (m.mode == MovementMode::Falling || m.thrown_left > 0.0);
    m.moved_by_surroundings = felt.adds_speed() || flying_on;
    let s = &Step { pawn: s, felt };
    if felt.jump <= 0.0 && !m.mode.is_in_water() {
        m.jump_buffer_left = 0.0;
    }
    throw(s, m, feet);
    m.carried = felt.flow;
    m.water_depth = felt.water.unwrap_or(0.0).max(0.0);
    enter_or_leave_water(s, m, feet, &intent);
    let pos = match m.mode {
        MovementMode::Walking | MovementMode::Sprinting | MovementMode::Crouching => {
            ground_tick(s, m, feet, &intent, edges, rm)
        }
        MovementMode::Sliding => slide_tick(s, m, feet, &intent, rm),
        MovementMode::Falling => air_tick(s, m, feet, &intent, rm),
        MovementMode::Mantling => mantle_tick(s, m, feet),
        MovementMode::Climbing => climb_tick(s, m, feet, &intent, edges, rm),
        MovementMode::Ladder => ladder_tick(s, m, feet, &intent, edges, rm),
        MovementMode::External => {
            m.ground_body = None;
            feet
        }
        MovementMode::Swimming | MovementMode::Diving => swim_tick(s, m, feet, &intent, rm),
    };
    m.thrown_left = (m.thrown_left - s.dt).max(0.0);
    if m.mode == before {
        m.mode_time += s.dt;
    } else {
        m.mode_time = 0.0;
    }
    m.jump_buffer_left = (m.jump_buffer_left - s.dt).max(0.0);
    if !m.grounded {
        m.ground_body = None;
    }
    pos
}

/// Applies the launch and impulse the pawn feels, and takes a grounded pawn they or a medium
/// that lifts it carry upward off the ground.
fn throw(s: &Step, m: &mut CharacterMovement, feet: WorldPos) {
    let felt = &s.felt;
    let speed = felt.launch.length();
    if felt.impulse == Vec3::ZERO && speed <= 0.0 && felt.gravity >= 0.0 {
        return;
    }
    let mut v = m.velocity + felt.impulse;
    // One straight up leaves air control as it was.
    if flat(felt.impulse) != Vec3::ZERO {
        m.thrown_left = m.thrown_left.max(s.push.carry());
    }
    if speed > 0.0 {
        // At least the launch speed along the launch, so a pad throws every pawn as far however
        // it came in, and the ticks a pawn takes to leave the pad add nothing.
        let along = felt.launch * (1.0 / speed);
        v += along * (speed - v.dot(along)).max(0.0);
        if flat(felt.launch) != Vec3::ZERO {
            m.thrown_left = m.thrown_left.max(felt.carry_s);
        }
    }
    if m.mode.is_grounded() && (v.y > 0.0 || felt.gravity < 0.0) {
        v += body_velocity(s, m.ground_body, feet);
        m.mode = MovementMode::Falling;
        m.grounded = false;
        m.ground_body = None;
        m.coyote_left = 0.0;
        m.jump_buffer_left = 0.0;
    }
    m.velocity = v;
}

/// Moves a grounded pawn with the kinematic body it stood on, by how that body moved in the
/// last physics step, and turns its facing with the body. The move is swept against everything
/// but that body, so a wall stops the pawn and the body slides on under it.
fn ride(s: &PawnStep, m: &mut CharacterMovement, feet: WorldPos) -> WorldPos {
    let Some((body, moved)) = m
        .ground_body
        .and_then(|body| Some((body, s.query.body_move(body)?)))
    else {
        return feet;
    };
    m.facing_yaw = wrap_angle(m.facing_yaw + moved.yaw());
    let r = move_and_slide(
        s.query,
        &s.params.shape(m.crouched),
        feet,
        moved.carry(feet).relative_to(feet),
        &s.params.free_settings(),
        &s.filter.exclude_body(body),
    );
    m.add_pushes(&r);
    r.position
}

/// How fast the point `at` on `body` moved in the last physics step: zero for a body that kept
/// still or is not kinematic.
fn body_velocity(s: &PawnStep, body: Option<BodyHandle>, at: WorldPos) -> Vec3 {
    match body.and_then(|body| s.query.body_move(body)) {
        Some(moved) if s.dt > 0.0 => moved.carry(at).relative_to(at) * (1.0 / s.dt),
        _ => Vec3::ZERO,
    }
}

/// `a` in (-pi, pi].
pub(crate) fn wrap_angle(a: f32) -> f32 {
    let wrapped =
        (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    if wrapped <= -std::f32::consts::PI {
        wrapped + std::f32::consts::TAU
    } else {
        wrapped
    }
}

#[derive(Clone, Copy)]
struct Edges {
    jump: bool,
    crouch: bool,
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// `rate`, within what a pawn still in a throw can do.
fn after_throw(s: &Step, m: &CharacterMovement, rate: f32) -> f32 {
    if m.thrown_left > 0.0 {
        rate.min(s.params.thrown_accel)
    } else {
        rate
    }
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

fn approach(cur: Vec3, target: Vec3, max_delta: f32) -> Vec3 {
    let d = target - cur;
    let len = d.length();
    if len <= max_delta || len < 1e-9 {
        target
    } else {
        cur + d * (max_delta / len)
    }
}

/// `v` as seen from a medium moving at `flow`; `v` itself, bit for bit, when it does not move.
fn in_flow(v: Vec3, flow: Vec3) -> Vec3 {
    if flow == Vec3::ZERO {
        v
    } else {
        v - flow
    }
}

/// [`in_flow`], undone.
fn with_flow(v: Vec3, flow: Vec3) -> Vec3 {
    if flow == Vec3::ZERO {
        v
    } else {
        v + flow
    }
}

/// Rate that covers `amount` in `time`; instant when `time` is 0.
fn rate(amount: f32, time: f32) -> f32 {
    if time > 0.0 {
        amount / time
    } else {
        f32::INFINITY
    }
}

fn yaw_of(dir: Vec3) -> f32 {
    det::atan2(-dir.x, -dir.z)
}

fn with_y(p: WorldPos, y: f64) -> WorldPos {
    let mut p = p;
    p.0.y = y;
    p
}

fn center_of(feet: WorldPos, shape: &CharacterShape) -> WorldPos {
    feet.offset(UP * shape.center_height())
}

/// True when a capsule a skin thinner than `shape` overlaps no solid at `feet`.
fn clear_at(s: &PawnStep, shape: &CharacterShape, feet: WorldPos) -> bool {
    let probe = ShapeRef::capsule(shape.half_height, shape.radius - shape.skin);
    let mut out: Vec<OverlapHit> = Vec::new();
    s.query.overlap(
        &probe,
        center_of(feet, shape),
        Quat::IDENTITY,
        &s.filter,
        &mut out,
    );
    out.is_empty()
}

fn path_clear(s: &PawnStep, shape: &CharacterShape, from: WorldPos, to: WorldPos) -> bool {
    let d = to.relative_to(from);
    let steps = ((d.length() / (shape.radius * 0.5)).ceil() as usize).clamp(1, 64);
    (0..=steps).all(|i| clear_at(s, shape, from.offset(d * (i as f32 / steps as f32))))
}

fn headroom(s: &PawnStep, feet: WorldPos) -> bool {
    clear_at(s, &s.params.shape(false), feet.offset(UP * s.params.skin))
}

/// The move's end position, set down onto the ground it found so the gap is one skin.
fn landed(r: &MoveResult, skin: f32) -> WorldPos {
    match &r.grounded {
        Some(g) if g.distance > skin => r.position.offset(DOWN * (g.distance - skin)),
        _ => r.position,
    }
}

/// The most a pawn is pushed out of the soft pawns it is in, all of them together, m/s (PHYS-37): below crouch speed, so
/// however many there are they cannot hold a pawn that walks.
const SOFT_PUSH_MPS: f32 = 1.5;

/// The filter of a tick's one main move, in which soft pawns push: the tick's other moves do not add to it.
fn main_filter(s: &PawnStep) -> QueryFilter {
    let mut filter = s.filter;
    if let Some(own) = &mut filter.character {
        own.soft_push_m = SOFT_PUSH_MPS * s.dt;
    }
    filter
}

/// Takes the part of `v` that moves into any hit surface away.
fn clip_velocity(v: Vec3, r: &MoveResult) -> Vec3 {
    let mut v = v;
    // A move ends with the step it climbs, whose edge did not stop the pawn.
    let stopped_by = r.hits.len() - usize::from(r.stepped_up);
    for hit in r.hits.iter().take(stopped_by) {
        let d = v.dot(hit.normal);
        if d < 0.0 {
            v -= hit.normal * d;
        }
    }
    v
}

fn ground_mode(m: &CharacterMovement, intent: &MoveIntent) -> MovementMode {
    if m.crouched {
        MovementMode::Crouching
    } else if intent.sprint && intent.move_axis.length() > 1e-3 {
        MovementMode::Sprinting
    } else {
        MovementMode::Walking
    }
}

fn ground_tick(
    s: &Step,
    m: &mut CharacterMovement,
    feet: WorldPos,
    intent: &MoveIntent,
    edges: Edges,
    rm: Vec3,
) -> WorldPos {
    let p = s.params;
    let dt = s.dt;
    m.crouched = intent.crouch || (m.crouched && !headroom(s, feet));
    let h = flat(m.velocity);
    let speed = h.length();
    if edges.crouch && m.mode == MovementMode::Sprinting && speed >= p.slide_min_speed {
        m.velocity = h * ((speed + p.slide_boost) / speed);
        m.crouched = true;
        m.mode = MovementMode::Sliding;
        m.mode_time = 0.0;
        return slide_tick(s, m, feet, intent, rm);
    }
    if m.jump_buffer_left > 0.0 {
        if !m.crouched {
            let wish = intent.wish();
            let dir = if wish.length() > 1e-3 {
                wish
            } else {
                intent.forward()
            };
            if let Some(plan) = plan_ledge(s, feet, dir, Ledge::Vault) {
                return start_mantle(s, m, plan, dir);
            }
        }
        return jump(s, m, feet, intent, rm);
    }
    m.mode = ground_mode(m, intent);
    let max_speed = match m.mode {
        MovementMode::Crouching => p.crouch_speed,
        MovementMode::Sprinting => p.sprint_speed,
        _ => p.walk_speed,
    } * s.felt.speed;
    let target = intent.wish() * max_speed;
    // The pawn moves relative to whatever flows round it.
    let own = in_flow(h, s.felt.flow);
    let step = s.felt.gripped(if target.length() < 1e-6 {
        rate(p.sprint_speed, p.stop_time)
    } else if own.dot(target) < 0.0 {
        rate(2.0 * p.sprint_speed, p.turn_time)
    } else {
        rate(p.sprint_speed, p.accel_time)
    });
    let step = after_throw(s, m, step) * dt;
    m.velocity = with_flow(approach(own, target, step), s.felt.flow);
    if intent.wish().length() > 1e-3 {
        m.facing_yaw = yaw_of(intent.wish());
    }
    let r = move_and_slide(
        s.query,
        &p.shape(m.crouched),
        feet,
        m.velocity * dt + rm,
        &p.ground_settings(),
        &main_filter(s),
    );
    m.add_pushes(&r);
    m.velocity = flat(clip_velocity(m.velocity, &r));
    m.carried = flat(clip_velocity(m.carried, &r));
    after_ground_move(s, m, &r, intent)
}

/// Shared by walking and sliding: grab a wall or ladder, keep ground contact or start falling.
fn after_ground_move(
    s: &Step,
    m: &mut CharacterMovement,
    r: &MoveResult,
    intent: &MoveIntent,
) -> WorldPos {
    let p = s.params;
    if try_grab(s, m, r, intent) {
        return r.position;
    }
    match r.grounded {
        Some(g) => {
            m.grounded = true;
            m.ground_normal = g.normal;
            m.ground_body = Some(g.body);
            m.coyote_left = p.coyote_time;
            m.hanging = false;
            m.stamina = (m.stamina + p.stamina_ground_regen * s.dt).min(p.stamina_max);
        }
        None => {
            // Walking off a moving body keeps its velocity.
            m.velocity.y = 0.0;
            m.velocity += body_velocity(s, m.ground_body, r.position);
            m.grounded = false;
            m.mode = MovementMode::Falling;
            m.coyote_left = p.coyote_time;
        }
    }
    r.position
}

fn jump(
    s: &Step,
    m: &mut CharacterMovement,
    feet: WorldPos,
    intent: &MoveIntent,
    rm: Vec3,
) -> WorldPos {
    let p = s.params;
    m.jump_buffer_left = 0.0;
    m.coyote_left = 0.0;
    if m.crouched && headroom(s, feet) {
        m.crouched = false;
    }
    // A jump from a moving body keeps its velocity; from the air (coyote time) there is none.
    m.velocity = flat(m.velocity)
        + UP * (2.0 * p.gravity * (p.jump_height * s.felt.jump)).sqrt()
        + body_velocity(s, m.ground_body, feet);
    m.mode = MovementMode::Falling;
    m.grounded = false;
    m.ground_body = None;
    air_move(s, m, feet, intent, rm)
}

fn air_tick(
    s: &Step,
    m: &mut CharacterMovement,
    feet: WorldPos,
    intent: &MoveIntent,
    rm: Vec3,
) -> WorldPos {
    if m.jump_buffer_left > 0.0 && m.coyote_left > 0.0 {
        return jump(s, m, feet, intent, rm);
    }
    m.coyote_left = (m.coyote_left - s.dt).max(0.0);
    air_move(s, m, feet, intent, rm)
}

fn air_move(
    s: &Step,
    m: &mut CharacterMovement,
    feet: WorldPos,
    intent: &MoveIntent,
    rm: Vec3,
) -> WorldPos {
    let p = s.params;
    let dt = s.dt;
    let h = flat(m.velocity);
    let wish = intent.wish();
    let air_rate = after_throw(s, m, p.air_control * rate(p.sprint_speed, p.accel_time));
    let own = in_flow(h, s.felt.flow);
    // A thick medium holds the pawn to its speed; otherwise a fast pawn keeps its own.
    let top = p.walk_speed * s.felt.speed;
    let top = if s.felt.speed < 1.0 {
        top
    } else {
        top.max(own.length())
    };
    let own = if wish.length() > 1e-3 {
        approach(own, wish * top, air_rate * dt)
    } else {
        approach(own, Vec3::ZERO, air_rate * dt)
    };
    let h = with_flow(own, s.felt.flow);
    if wish.length() > 1e-3 {
        m.facing_yaw = yaw_of(wish);
    }
    let vy0 = m.velocity.y;
    let vy1 = (vy0 - p.gravity * s.felt.gravity * dt) / (1.0 + s.felt.drag * dt);
    let vy1 = vy1.max(-p.max_fall_speed);
    m.velocity = Vec3::new(h.x, vy1, h.z);
    // Average of the old and new vertical speed, so the apex matches the jump height.
    let desired = Vec3::new(h.x * dt, (vy0 + vy1) * 0.5 * dt, h.z * dt) + rm;
    let r = move_and_slide(
        s.query,
        &p.shape(m.crouched),
        feet,
        desired,
        &p.free_settings(),
        &main_filter(s),
    );
    m.add_pushes(&r);
    m.velocity = clip_velocity(m.velocity, &r);
    m.carried = flat(clip_velocity(m.carried, &r));
    if try_grab(s, m, &r, intent) {
        return r.position;
    }
    if m.velocity.y <= 0.0
        && let Some(g) = r.grounded
    {
        let pos = landed(&r, p.skin);
        let bounce = s.env.surface(g.material).bounce;
        if bounce > 0.0 {
            // The speed at the moment of contact, part of the way through the tick: the end of
            // tick's would throw the pawn back a little higher than it fell from.
            let reached = if desired.y < 0.0 {
                (r.displacement.y / desired.y).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let up = -(vy0 + (vy1 - vy0) * reached) * bounce;
            if up >= MIN_BOUNCE_MPS {
                m.velocity = Vec3::new(m.velocity.x, up, m.velocity.z);
                m.grounded = false;
                m.moved_by_surroundings = true;
                return pos;
            }
        }
        // Velocity on the ground is relative to what the pawn stands on.
        m.velocity = flat(m.velocity - body_velocity(s, Some(g.body), pos));
        m.grounded = true;
        m.ground_normal = g.normal;
        m.ground_body = Some(g.body);
        m.coyote_left = p.coyote_time;
        m.crouched = intent.crouch || (m.crouched && !headroom(s, pos));
        m.mode = ground_mode(m, intent);
        return pos;
    }
    m.grounded = false;
    r.position
}

fn slide_tick(
    s: &Step,
    m: &mut CharacterMovement,
    feet: WorldPos,
    intent: &MoveIntent,
    rm: Vec3,
) -> WorldPos {
    let p = s.params;
    let h = in_flow(flat(m.velocity), s.felt.flow);
    let speed = h.length();
    if m.jump_buffer_left > 0.0 {
        return jump(s, m, feet, intent, rm);
    }
    if !intent.crouch || speed <= p.slide_end_speed || m.mode_time >= p.slide_max_time {
        m.mode = MovementMode::Crouching;
        return ground_tick(
            s,
            m,
            feet,
            intent,
            Edges {
                jump: false,
                crouch: false,
            },
            rm,
        );
    }
    m.crouched = true;
    let brake = s.felt.gripped(p.slide_friction);
    let own = h * ((speed - brake * s.dt).max(0.0) / speed.max(1e-6));
    m.velocity = with_flow(own, s.felt.flow);
    let r = move_and_slide(
        s.query,
        &p.shape(true),
        feet,
        m.velocity * s.dt + rm,
        &p.ground_settings(),
        &main_filter(s),
    );
    m.add_pushes(&r);
    m.velocity = flat(clip_velocity(m.velocity, &r));
    m.carried = flat(clip_velocity(m.carried, &r));
    after_ground_move(s, m, &r, intent)
}

/// Starts swimming where the water is deep enough, and stands or falls where it no longer is.
/// The depth to leave at is a little less than the depth to start at, so a pawn at the edge does
/// not flicker between the two.
fn enter_or_leave_water(s: &Step, m: &mut CharacterMovement, feet: WorldPos, intent: &MoveIntent) {
    let p = s.params;
    let deep = p.standing_height() * p.swim_depth;
    let depth = s.felt.water.unwrap_or(f32::NEG_INFINITY);
    if m.mode.is_in_water() {
        if depth >= deep * SWIM_LEAVE {
            return;
        }
        m.mode = MovementMode::Falling;
        // On a beach the pawn stands up at once, with no tick of falling.
        let r = move_and_slide(
            s.query,
            &p.shape(m.crouched),
            feet,
            Vec3::ZERO,
            &p.ground_settings(),
            &s.filter,
        );
        if m.velocity.y <= p.swim_speed
            && let Some(g) = r.grounded
        {
            m.velocity = flat(m.velocity);
            m.grounded = true;
            m.ground_normal = g.normal;
            m.ground_body = Some(g.body);
            m.mode = ground_mode(m, intent);
        }
        return;
    }
    let grounded = m.mode.is_grounded();
    // A pawn on its way up, from a jump or a geyser, finishes the flight first.
    let falls_in = m.mode == MovementMode::Falling && m.velocity.y <= p.swim_speed;
    if depth < deep || !(grounded || falls_in) {
        return;
    }
    if grounded {
        m.velocity += body_velocity(s, m.ground_body, feet);
    }
    m.mode = MovementMode::Swimming;
    m.grounded = false;
    m.ground_body = None;
    m.coyote_left = 0.0;
    m.jump_buffer_left = 0.0;
}

/// Swimming and diving. At the surface the pawn swims level and floats up or down to its
/// floating depth. Crouch dives; under water it swims the way it looks, jump rises, crouch
/// sinks, and with no input it stays where it is.
fn swim_tick(
    s: &Step,
    m: &mut CharacterMovement,
    feet: WorldPos,
    intent: &MoveIntent,
    rm: Vec3,
) -> WorldPos {
    let p = s.params;
    let dt = s.dt;
    let depth = s.felt.water.unwrap_or(0.0);
    // How far the pawn is below where it floats.
    let under = depth - p.standing_height() * p.swim_float;
    if m.crouched && headroom(s, feet) {
        m.crouched = false;
    }
    if m.jump_buffer_left > 0.0 && under < SWIM_OUT_M && !m.crouched {
        let dir = if intent.wish().length() > 1e-3 {
            intent.wish()
        } else {
            intent.forward()
        };
        // A bank or a hull is met at the water line; a dock's edge hangs above it.
        let plan = [-0.1, 0.15].into_iter().find_map(|above| {
            let low = (depth + above).max(0.05);
            plan_ledge(s, feet, dir, Ledge::OutOfWater { low })
        });
        if let Some(plan) = plan {
            return start_mantle(s, m, plan, dir);
        }
    }
    let diving = intent.crouch || (m.mode == MovementMode::Diving && under > SWIM_SURFACE_M);
    m.mode = if diving {
        MovementMode::Diving
    } else {
        MovementMode::Swimming
    };
    let moving = intent.move_axis.length() > 1e-3;
    let speed = if intent.sprint && moving {
        p.swim_sprint_speed
    } else {
        p.swim_speed
    } * s.felt.speed;
    let to_float = under / SWIM_FLOAT_S;
    let target = if diving {
        let ahead = intent.move_axis.y;
        let (sin, cos) = (det::sin(intent.look_pitch), det::cos(intent.look_pitch));
        let lift = f32::from(u8::from(intent.jump)) - f32::from(u8::from(intent.crouch));
        let w =
            intent.wish() + intent.forward() * (ahead * (cos - 1.0)) + UP * (sin * ahead + lift);
        let w = w * (1.0 / w.length().max(1.0)) * speed;
        // Never up past where it floats.
        Vec3::new(w.x, w.y.min(to_float.max(0.0)), w.z)
    } else {
        let w = intent.wish() * speed;
        Vec3::new(w.x, to_float.clamp(-p.swim_speed, p.swim_speed), w.z)
    };
    let own = in_flow(m.velocity, s.felt.flow);
    // Water resists harder the faster the pawn moves through it, so a plunge from high up ends
    // within a few metres.
    let hard = (own - target).length() / p.swim_sprint_speed.max(0.1);
    let own = approach(
        own,
        target,
        after_throw(s, m, p.swim_accel * hard.max(1.0)) * dt,
    );
    m.velocity = with_flow(own, s.felt.flow);
    if moving {
        m.facing_yaw = yaw_of(intent.wish());
    }
    let r = move_and_slide(
        s.query,
        &p.shape(m.crouched),
        feet,
        m.velocity * dt + rm,
        &p.free_settings(),
        &main_filter(s),
    );
    if !diving && let Some(up) = step_out(s, feet, flat(m.velocity * dt), &r) {
        // Further in one tick than a swimmer moves, so its motion record is stamped.
        m.moved_by_surroundings = true;
        return up;
    }
    m.add_pushes(&r);
    m.velocity = clip_velocity(m.velocity, &r);
    m.carried = flat(clip_velocity(m.carried, &r));
    m.grounded = false;
    try_grab(s, m, &r, intent);
    r.position
}

/// The step under water that stopped a swimmer at the surface, climbed as a walker would climb
/// it, so stairs and rocks lead out of the water. The controller itself steps only from ground.
fn step_out(s: &Step, feet: WorldPos, along: Vec3, r: &MoveResult) -> Option<WorldPos> {
    let p = s.params;
    let len = along.length();
    let dir = along.normalize_or_zero();
    let gone = |to: WorldPos| to.relative_to(feet).dot(dir);
    if len < 1e-4 || gone(r.position) > len * 0.5 {
        return None;
    }
    let shape = p.shape(false);
    // Down in one straight move, so the capsule's round foot rests on the edge it meets and does
    // not slide back off it.
    let slide = |from: WorldPos, delta: Vec3, max_iterations: u8| {
        let settings = MoveSettings {
            max_iterations,
            ..p.free_settings()
        };
        move_and_slide(s.query, &shape, from, delta, &settings, &s.filter)
    };
    let raised = feet.offset(UP * p.step_height_m);
    if !path_clear(s, &shape, feet, raised) {
        return None;
    }
    // Far enough over the edge for the foot to stand on it.
    let over = slide(raised, dir * len.max(p.radius * 0.5), 4);
    if gone(over.position) <= len * 0.5 {
        return None;
    }
    let down = slide(over.position, DOWN * p.step_height_m, 1);
    down.grounded.map(|_| down.position)
}

/// Starts climbing or a ladder if this move touched one and the input points at it.
fn try_grab(s: &PawnStep, m: &mut CharacterMovement, r: &MoveResult, intent: &MoveIntent) -> bool {
    let p = s.params;
    let wish = intent.wish();
    if m.crouched || wish.length() < 0.5 {
        return false;
    }
    let wish = wish.normalize_or_zero();
    if p.climbable_tag != 0 && m.stamina > 0.0 {
        for hit in r.hits.iter() {
            let nh = flat(hit.normal).normalize_or_zero();
            if hit.user_tag & p.climbable_tag == 0
                || hit.normal.y.abs() > WALL_NORMAL_Y
                || wish.dot(nh) > -0.5
            {
                continue;
            }
            m.mode = MovementMode::Climbing;
            m.wall = Some(WallGrip { normal: nh });
            m.velocity = Vec3::ZERO;
            m.grounded = false;
            m.hanging = false;
            m.facing_yaw = yaw_of(nh * -1.0);
            return true;
        }
    }
    if let Some(grip) = find_ladder(s, r.position, wish) {
        m.mode = MovementMode::Ladder;
        m.ladder = Some(grip);
        m.velocity = Vec3::ZERO;
        m.grounded = false;
        m.facing_yaw = yaw_of(grip.out * -1.0);
        return true;
    }
    false
}

fn find_ladder(s: &PawnStep, feet: WorldPos, wish: Vec3) -> Option<LadderGrip> {
    let p = s.params;
    if p.ladder_tag == 0 {
        return None;
    }
    let shape = p.shape(false);
    let probe = ShapeRef::capsule(shape.half_height, shape.radius + 2.0 * shape.skin);
    let filter = s.filter.sensors_only().any_tags(p.ladder_tag);
    let mut hits = Vec::new();
    s.query.overlap(
        &probe,
        center_of(feet, &shape),
        Quat::IDENTITY,
        &filter,
        &mut hits,
    );
    hits.iter().find_map(|hit| {
        let info = s.query.collider_info(hit.collider)?;
        let out = flat(info.rotation.rotate(Vec3::Z)).normalize_or_zero();
        if out.length() < 0.5 || wish.dot(out) > -0.5 {
            return None;
        }
        let half_x = ((info.max.0.x - info.min.0.x) * 0.5) as f32;
        let half_z = ((info.max.0.z - info.min.0.z) * 0.5) as f32;
        let off = out.x.abs() * half_x + out.z.abs() * half_z + p.radius + p.skin;
        let anchor = info.position.offset(out * off);
        Some(LadderGrip {
            out,
            anchor_x: anchor.0.x,
            anchor_z: anchor.0.z,
            bottom: info.min.0.y,
            top: info.max.0.y,
            snap_left: p.ladder_snap_time,
        })
    })
}

fn let_go(m: &mut CharacterMovement, velocity: Vec3) {
    m.mode = MovementMode::Falling;
    m.wall = None;
    m.ladder = None;
    m.hanging = false;
    m.coyote_left = 0.0;
    m.jump_buffer_left = 0.0;
    m.velocity = velocity;
}

fn climb_tick(
    s: &Step,
    m: &mut CharacterMovement,
    feet: WorldPos,
    intent: &MoveIntent,
    edges: Edges,
    rm: Vec3,
) -> WorldPos {
    let p = s.params;
    let dt = s.dt;
    let Some(wall) = m.wall else {
        let_go(m, Vec3::ZERO);
        return air_move(s, m, feet, intent, rm);
    };
    let n = wall.normal;
    let into = n * -1.0;
    if edges.crouch {
        let_go(m, Vec3::ZERO);
        return air_move(s, m, feet, intent, rm);
    }
    if edges.jump {
        let_go(m, n * 2.5 + UP * 3.0);
        return air_move(s, m, feet, intent, rm);
    }
    // Stamina: drains while holding on, hang when it runs out, climb again after a rest.
    let moving = intent.move_axis.length() > 1e-3;
    if m.hanging {
        m.stamina = (m.stamina + p.hang_regen * dt).min(p.stamina_max);
        if m.stamina >= p.stamina_resume.min(p.stamina_max) && p.hang_regen > 0.0 {
            m.hanging = false;
        }
    } else {
        let drain = if moving {
            p.stamina_drain_moving
        } else {
            p.stamina_drain_idle
        };
        m.stamina = (m.stamina - drain * dt).max(0.0);
        if m.stamina <= 0.0 {
            m.hanging = true;
        }
    }
    let (mut up_in, side_in) = if m.hanging {
        (0.0, 0.0)
    } else {
        (intent.move_axis.y, intent.move_axis.x)
    };
    let shape = p.shape(false);
    let reach = p.radius + p.skin + 0.4;
    let climbable = |hit: &euc_physics::RayHit| {
        hit.user_tag & p.climbable_tag != 0 && hit.normal.y.abs() <= WALL_NORMAL_Y
    };
    let chest = s
        .query
        .raycast(&Ray::new(center_of(feet, &shape), into, reach), &s.filter)
        .filter(climbable);
    let Some(chest) = chest else {
        let_go(m, Vec3::ZERO);
        return air_move(s, m, feet, intent, rm);
    };
    let n = flat(chest.normal).normalize_or_zero();
    let into = n * -1.0;
    m.wall = Some(WallGrip { normal: n });
    m.facing_yaw = yaw_of(into);
    if up_in > 0.0 {
        let hands = feet.offset(UP * (shape.height() + 0.05));
        if s.query
            .raycast(&Ray::new(hands, into, reach), &s.filter)
            .is_none()
        {
            if let Some(plan) = plan_ledge(s, feet, into, Ledge::Over) {
                m.wall = None;
                m.hanging = false;
                return start_mantle(s, m, plan, into);
            }
            up_in = 0.0;
        }
    }
    let right = into.cross(UP);
    let gap = chest.distance - (p.radius + p.skin);
    let desired = UP * (up_in * p.climb_speed * dt)
        + right * (side_in * p.climb_lateral_speed * dt)
        + into * gap
        + rm;
    let r = move_and_slide(
        s.query,
        &shape,
        feet,
        desired,
        &p.free_settings(),
        &s.filter,
    );
    m.add_pushes(&r);
    m.velocity = r.displacement * (1.0 / dt);
    if up_in < 0.0 && r.grounded.is_some() {
        m.ground_body = r.grounded.map(|g| g.body);
        m.mode = MovementMode::Walking;
        m.wall = None;
        m.hanging = false;
        m.grounded = true;
        m.velocity = Vec3::ZERO;
        return landed(&r, p.skin);
    }
    r.position
}

fn ladder_tick(
    s: &Step,
    m: &mut CharacterMovement,
    feet: WorldPos,
    intent: &MoveIntent,
    edges: Edges,
    rm: Vec3,
) -> WorldPos {
    let p = s.params;
    let dt = s.dt;
    let Some(mut grip) = m.ladder else {
        let_go(m, Vec3::ZERO);
        return air_move(s, m, feet, intent, rm);
    };
    if edges.jump {
        let_go(m, grip.out * 3.0 + UP * 2.0);
        return air_move(s, m, feet, intent, rm);
    }
    let into = grip.out * -1.0;
    // Stamina, when the game drains it on ladders: hang in place when it runs out, climb again
    // after a rest. With both ladder drains at 0 the ladder is free.
    let moving = intent.move_axis.length() > 1e-3;
    if m.hanging {
        m.stamina = (m.stamina + p.hang_regen * dt).min(p.stamina_max);
        if m.stamina >= p.stamina_resume.min(p.stamina_max) && p.hang_regen > 0.0 {
            m.hanging = false;
        }
    } else {
        let drain = if moving {
            p.ladder_drain_moving
        } else {
            p.ladder_drain_idle
        };
        if drain > 0.0 {
            m.stamina = (m.stamina - drain * dt).max(0.0);
            if m.stamina <= 0.0 {
                m.hanging = true;
            }
        }
    }
    let mut up_in = if m.hanging { 0.0 } else { intent.move_axis.y };
    let exit_y = grip.top - f64::from(p.ladder_exit_margin);
    if up_in > 0.0 && feet.0.y >= exit_y - LADDER_EXIT_SLACK {
        if let Some(plan) = plan_ledge(s, feet, into, Ledge::Over) {
            m.ladder = None;
            return start_mantle(s, m, plan, into);
        }
        up_in = 0.0;
    }
    let frac = if grip.snap_left > dt {
        dt / grip.snap_left
    } else {
        1.0
    };
    grip.snap_left = (grip.snap_left - dt).max(0.0);
    let mut dy = up_in * p.ladder_speed * dt;
    if dy > 0.0 {
        dy = dy.min((exit_y - feet.0.y).max(0.0) as f32);
    }
    let desired = Vec3::new(
        ((grip.anchor_x - feet.0.x) as f32) * frac,
        dy,
        ((grip.anchor_z - feet.0.z) as f32) * frac,
    ) + rm;
    let r = move_and_slide(
        s.query,
        &p.shape(false),
        feet,
        desired,
        &p.free_settings(),
        &s.filter,
    );
    m.add_pushes(&r);
    m.velocity = r.displacement * (1.0 / dt);
    m.facing_yaw = yaw_of(into);
    m.ladder = Some(grip);
    if up_in < 0.0 && r.grounded.is_some() {
        m.ground_body = r.grounded.map(|g| g.body);
        m.mode = MovementMode::Walking;
        m.ladder = None;
        m.hanging = false;
        m.grounded = true;
        m.velocity = Vec3::ZERO;
        return landed(&r, p.skin);
    }
    if r.position.0.y < grip.bottom - 0.5 {
        let_go(m, Vec3::ZERO);
    }
    r.position
}

#[derive(Clone, Copy, PartialEq)]
enum Ledge {
    /// A jump into a low obstacle: over it when thin, onto it when deep.
    Vault,
    /// Over the top edge of a climb wall or off the top of a ladder.
    Over,
    /// Out of the water onto a bank, a dock or a boat whose side is met `low` above the feet.
    OutOfWater { low: f32 },
}

/// Plans a path over or onto the obstacle ahead along `dir`, or `None` when there is no
/// obstacle of the right height or the path is blocked.
fn plan_ledge(s: &PawnStep, feet: WorldPos, dir: Vec3, use_: Ledge) -> Option<Mantle> {
    let p = s.params;
    let dir = flat(dir).normalize_or_zero();
    if dir.length() < 0.5 {
        return None;
    }
    let shape = p.shape(false);
    let (min_rise, max_rise, probe) = match use_ {
        Ledge::Vault => (
            p.vault_min_height,
            p.vault_max_height,
            p.vault_probe_distance,
        ),
        Ledge::Over | Ledge::OutOfWater { .. } => (0.0, shape.height() + 0.3, 1.0),
    };
    let low = match use_ {
        Ledge::OutOfWater { low } => low,
        _ => (min_rise * 0.5).max(0.05),
    };
    let low = feet.offset(UP * low);
    let face = s
        .query
        .raycast(&Ray::new(low, dir, p.radius + p.skin + probe), &s.filter)?;
    if face.normal.y.abs() > WALL_NORMAL_Y {
        return None;
    }
    let drop_from = f64::from(max_rise + 0.05);
    let above = with_y(face.position, feet.0.y + drop_from).offset(dir * 0.05);
    let top = s
        .query
        .raycast(&Ray::new(above, DOWN, max_rise + 0.1), &s.filter)?;
    if top.distance < 1e-3 || top.normal.y < det::cos(p.max_slope_deg.to_radians()) {
        return None;
    }
    let y_top = top.position.0.y;
    let rise = (y_top - feet.0.y) as f32;
    if rise < min_rise || rise > max_rise {
        return None;
    }
    let face_d = face.position.relative_to(feet).dot(dir);
    let mut across = face_d + p.radius + p.skin + 0.05;
    let mut vault = false;
    if use_ == Ledge::Vault {
        let mut d = 0.1;
        while d <= p.vault_max_depth + 0.1 + 1e-4 {
            let q = with_y(face.position, y_top + 0.3).offset(dir * d);
            let edge = match s.query.raycast(&Ray::new(q, DOWN, 0.55), &s.filter) {
                Some(h) => (h.position.0.y - y_top).abs() > 0.2,
                None => true,
            };
            if edge {
                vault = true;
                across = face_d + d + p.radius + p.skin + 0.05;
                break;
            }
            d += 0.1;
        }
    }
    let lift = rise + p.vault_clearance + p.skin;
    let a = feet.offset(UP * lift);
    let b = a.offset(dir * across);
    if !path_clear(s, &shape, feet.offset(UP * p.skin), a) || !path_clear(s, &shape, a, b) {
        return None;
    }
    Some(Mantle {
        from: feet,
        mid: a,
        to: b,
        duration: if vault {
            p.vault_duration
        } else {
            p.mantle_duration
        },
        elapsed: 0.0,
        exit_velocity: if vault {
            dir * p.walk_speed
        } else {
            Vec3::ZERO
        },
        vault,
    })
}

fn start_mantle(s: &PawnStep, m: &mut CharacterMovement, plan: Mantle, dir: Vec3) -> WorldPos {
    m.mode = MovementMode::Mantling;
    m.mantle = Some(plan);
    m.wall = None;
    m.ladder = None;
    m.crouched = false;
    m.grounded = false;
    m.jump_buffer_left = 0.0;
    m.coyote_left = 0.0;
    m.facing_yaw = yaw_of(dir);
    mantle_tick(s, m, plan.from)
}

fn mantle_tick(s: &PawnStep, m: &mut CharacterMovement, feet: WorldPos) -> WorldPos {
    let Some(mut plan) = m.mantle else {
        let_go(m, Vec3::ZERO);
        return feet;
    };
    plan.elapsed += s.dt;
    let t = plan.elapsed / plan.duration;
    let pos = plan.at(t);
    m.velocity = pos.relative_to(feet) * (1.0 / s.dt);
    if t >= 1.0 {
        m.mantle = None;
        m.mode = MovementMode::Falling;
        m.velocity = plan.exit_velocity;
    } else {
        m.mantle = Some(plan);
    }
    pos
}
