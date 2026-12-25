//! The wire mirrors of a pawn's state (GAME-13).
//!
//! On a networked pawn the mirrors are the state: prediction keeps their history and rolls them
//! back, and each predicted step loads them into `euc_gameplay`'s components, runs gameplay's
//! pure step and stores the result. Rules for the fields:
//!
//! - A field that gates a branch (a timer, stamina, a mode, a bool, a grip) is lossless and
//!   compared exactly: quantising it would flip a comparison and mispredict every tick.
//! - Only continuous pose and speed values are quantised, with a tolerance (NETC-12), and only for
//!   clients that do not own the pawn: the quantised mirrors are `owner_exact` (REPL-25), so the
//!   owner gets each value bit for bit, the state its prediction compares and rolls back to is
//!   exactly the state the server simulates from, and the mirrors store exact values.
//! - Nothing world-local goes on the wire: `CharacterMovement::ground_body` is probed again on
//!   load, and no `Entity` is sent. `f64` values travel as their bits (`i64`).

use euc_ecs::Component;
use euc_gameplay::{
    AimPose, AimRig, AimStance, CharacterMovement, LadderGrip, Mantle, MovementMode,
    MovementParams, PawnEye, Shoulder, SprintStamina, Stamina, StaminaParams, WallGrip,
};

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{
    hermite, lerp_angle, BodyPose, Interpolated, PredictedComponent, PredictedPose, VisualError,
};
use euc_physics::LayerMask;
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

/// [`MovementMode`] on the wire.
#[derive(Reflect, NetCodec, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetMode {
    Walking,
    Sprinting,
    Crouching,
    Sliding,
    #[default]
    Falling,
    Mantling,
    Climbing,
    Ladder,
    External,
    Swimming,
    Diving,
}

impl From<MovementMode> for NetMode {
    fn from(m: MovementMode) -> Self {
        match m {
            MovementMode::Walking => Self::Walking,
            MovementMode::Sprinting => Self::Sprinting,
            MovementMode::Crouching => Self::Crouching,
            MovementMode::Sliding => Self::Sliding,
            MovementMode::Falling => Self::Falling,
            MovementMode::Mantling => Self::Mantling,
            MovementMode::Climbing => Self::Climbing,
            MovementMode::Ladder => Self::Ladder,
            MovementMode::External => Self::External,
            MovementMode::Swimming => Self::Swimming,
            MovementMode::Diving => Self::Diving,
        }
    }
}

impl From<NetMode> for MovementMode {
    fn from(m: NetMode) -> Self {
        match m {
            NetMode::Walking => Self::Walking,
            NetMode::Sprinting => Self::Sprinting,
            NetMode::Crouching => Self::Crouching,
            NetMode::Sliding => Self::Sliding,
            NetMode::Falling => Self::Falling,
            NetMode::Mantling => Self::Mantling,
            NetMode::Climbing => Self::Climbing,
            NetMode::Ladder => Self::Ladder,
            NetMode::External => Self::External,
            NetMode::Swimming => Self::Swimming,
            NetMode::Diving => Self::Diving,
        }
    }
}

/// The pawn's pose and motion everyone sees, and its pose carrier (NETC-15). Predicted by its
/// owner.
///
/// The ranges differ from the ruling's so that each is a power-of-two grid with zero on it
/// (review of #364): position `-1024..=1024 - 2^-10` (step 2^-10 m), velocity `-64..=64 - 2^-9`
/// (step 2^-9 m/s) and yaw `-4..=4 - 2^-13` (step 2^-13 rad, over movement's `-π..=π`). A pawn at
/// rest, or facing yaw 0, stays exactly so.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
#[predicted(pose)]
pub struct NetPawn {
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    #[predict(tolerance = 0.002)]
    pub x: f32,
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    #[predict(tolerance = 0.002)]
    pub y: f32,
    #[net(range = -1024.0..=1023.9990234375, bits = 21)]
    #[predict(tolerance = 0.002)]
    pub z: f32,
    #[net(range = -4.0..=3.999_877_929_687_5, bits = 16)]
    #[predict(tolerance = 0.001)]
    pub yaw: f32,
    #[net(range = -64.0..=63.998046875, bits = 16)]
    #[predict(tolerance = 0.01)]
    pub vx: f32,
    #[net(range = -64.0..=63.998046875, bits = 16)]
    #[predict(tolerance = 0.01)]
    pub vy: f32,
    #[net(range = -64.0..=63.998046875, bits = 16)]
    #[predict(tolerance = 0.01)]
    pub vz: f32,
    pub mode: NetMode,
    pub grounded: bool,
    pub crouched: bool,
    pub hanging: bool,
}

impl Component for NetPawn {}

// The send path's cost rests on these writing their deltas from bits (TRAN-22): a field that
// stops that is a compile error here, not a silent slowdown.
euc_transport::assert_delta_bits!(NetPawn, NetAimStance);

/// `a` wrapped into `-π..=π`.
fn wrap_angle(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let w = (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI;
    if w < -std::f32::consts::PI {
        w + tau
    } else {
        w
    }
}

impl NetPawn {
    /// The mirror of `m` with its feet at `feet`, exact: its owner gets it bit for bit
    /// (REPL-25), and other clients get it quantised, a value outside a codec range clamped.
    pub fn capture(m: &CharacterMovement, feet: WorldPos) -> Self {
        Self {
            x: feet.0.x as f32,
            y: feet.0.y as f32,
            z: feet.0.z as f32,
            yaw: m.facing_yaw,
            vx: m.velocity.x,
            vy: m.velocity.y,
            vz: m.velocity.z,
            mode: m.mode.into(),
            grounded: m.grounded,
            crouched: m.crouched,
            hanging: m.hanging,
        }
    }

    pub fn feet(&self) -> WorldPos {
        WorldPos(DVec3::new(
            f64::from(self.x),
            f64::from(self.y),
            f64::from(self.z),
        ))
    }

    pub fn velocity(&self) -> Vec3 {
        Vec3::new(self.vx, self.vy, self.vz)
    }

    pub fn rotation(&self) -> Quat {
        Quat::from_axis_angle(Vec3::UP, self.yaw)
    }

    /// Writes this mirror's fields into `m`.
    pub fn load_into(&self, m: &mut CharacterMovement) {
        m.mode = self.mode.into();
        m.velocity = self.velocity();
        m.grounded = self.grounded;
        m.crouched = self.crouched;
        m.hanging = self.hanging;
        m.facing_yaw = self.yaw;
    }
}

impl PredictedPose for NetPawn {
    fn pose_error(old: &Self, new: &Self) -> VisualError {
        VisualError {
            translation: Vec3::new(new.x - old.x, new.y - old.y, new.z - old.z),
            rotation: Quat::from_axis_angle(Vec3::UP, wrap_angle(new.yaw - old.yaw)),
        }
    }

    fn pose_body(&self) -> Option<BodyPose> {
        Some(BodyPose {
            position: self.feet(),
            rotation: self.rotation(),
            linear: self.velocity(),
            angular: Vec3::ZERO,
        })
    }
}

/// Remote pawns are drawn between received states (NETC-05): position by Hermite with the
/// velocities at both ends, yaw the short way round, and the discrete fields (mode, grounded,
/// crouched, hanging) stepping at the later state's tick. Past the newest state a pawn runs on at
/// its velocity, as far as the extrapolation cap.
impl Interpolated for NetPawn {
    fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self {
        let lerp = |x: f32, y: f32| x + (y - x) * t;
        Self {
            x: hermite(a.x, a.vx, b.x, b.vx, t, dt_s),
            y: hermite(a.y, a.vy, b.y, b.vy, t, dt_s),
            z: hermite(a.z, a.vz, b.z, b.vz, t, dt_s),
            yaw: lerp_angle(a.yaw, b.yaw, t),
            vx: lerp(a.vx, b.vx),
            vy: lerp(a.vy, b.vy),
            vz: lerp(a.vz, b.vz),
            ..*a
        }
    }

    fn extrapolate(last: &Self, dt_s: f32) -> Self {
        Self {
            x: last.x + last.vx * dt_s,
            y: last.y + last.vy * dt_s,
            z: last.z + last.vz * dt_s,
            ..*last
        }
    }

    fn pose(&self) -> Option<(WorldPos, Quat)> {
        Some((self.feet(), self.rotation()))
    }
}

/// The flow that carries a pawn (GAME-71), for the clients that do not own it: they take it off
/// the pawn's velocity to animate what the pawn does itself. A pawn nothing carries has none, so
/// it costs nothing where there is no flow. Never predicted: the owner works its own out.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetCarried {
    #[net(range = -64.0..=63.96875, bits = 12)]
    pub x: f32,
    #[net(range = -64.0..=63.96875, bits = 12)]
    pub z: f32,
}

impl Component for NetCarried {}

impl NetCarried {
    pub fn capture(flow: Vec3) -> Option<Self> {
        (flow != Vec3::ZERO).then_some(Self {
            x: flow.x,
            z: flow.z,
        })
    }

    pub fn load(&self) -> Vec3 {
        Vec3::new(self.x, 0.0, self.z)
    }
}

/// An `f64` as its bits, in the `i64` reflection and the codec both carry losslessly.
fn bits64(v: f64) -> i64 {
    v.to_bits() as i64
}

fn unbits64(b: i64) -> f64 {
    f64::from_bits(b as u64)
}

fn bits(p: WorldPos) -> [i64; 3] {
    [bits64(p.0.x), bits64(p.0.y), bits64(p.0.z)]
}

fn unbits(b: [i64; 3]) -> WorldPos {
    WorldPos(DVec3::new(unbits64(b[0]), unbits64(b[1]), unbits64(b[2])))
}

/// The rest of the pawn's movement state, which only its owner needs: all lossless and
/// compared exactly. A grip or a mantle is its `has_` flag and its fields (zero without one).
#[derive(
    Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, Default, PartialEq,
)]
#[replicated(stream = snapshot, condition = OwnerOnly)]
#[predicted]
pub struct NetPawnMotion {
    pub stamina: f32,
    pub mode_time: f32,
    pub coyote_left: f32,
    pub jump_buffer_left: f32,
    /// What a throw has left to carry the pawn (GAME-71).
    pub thrown_left: f32,
    pub ground_nx: f32,
    pub ground_ny: f32,
    pub ground_nz: f32,
    pub prev_jump: bool,
    pub prev_crouch: bool,
    pub has_wall: bool,
    pub wall_nx: f32,
    pub wall_ny: f32,
    pub wall_nz: f32,
    pub has_ladder: bool,
    pub ladder_out_x: f32,
    pub ladder_out_y: f32,
    pub ladder_out_z: f32,
    pub ladder_anchor_x: i64,
    pub ladder_anchor_z: i64,
    pub ladder_bottom: i64,
    pub ladder_top: i64,
    pub ladder_snap_left: f32,
    pub has_mantle: bool,
    pub mantle_from_x: i64,
    pub mantle_from_y: i64,
    pub mantle_from_z: i64,
    pub mantle_mid_x: i64,
    pub mantle_mid_y: i64,
    pub mantle_mid_z: i64,
    pub mantle_to_x: i64,
    pub mantle_to_y: i64,
    pub mantle_to_z: i64,
    pub mantle_duration: f32,
    pub mantle_elapsed: f32,
    pub mantle_exit_x: f32,
    pub mantle_exit_y: f32,
    pub mantle_exit_z: f32,
    pub mantle_vault: bool,
}

impl Component for NetPawnMotion {}

impl NetPawnMotion {
    pub fn capture(m: &CharacterMovement) -> Self {
        let mut s = Self {
            stamina: m.stamina,
            mode_time: m.mode_time,
            coyote_left: m.coyote_left,
            jump_buffer_left: m.jump_buffer_left,
            thrown_left: m.thrown_left,
            ground_nx: m.ground_normal.x,
            ground_ny: m.ground_normal.y,
            ground_nz: m.ground_normal.z,
            prev_jump: m.prev_jump,
            prev_crouch: m.prev_crouch,
            ..Self::default()
        };
        if let Some(w) = m.wall {
            s.has_wall = true;
            (s.wall_nx, s.wall_ny, s.wall_nz) = (w.normal.x, w.normal.y, w.normal.z);
        }
        if let Some(l) = m.ladder {
            s.has_ladder = true;
            (s.ladder_out_x, s.ladder_out_y, s.ladder_out_z) = (l.out.x, l.out.y, l.out.z);
            s.ladder_anchor_x = bits64(l.anchor_x);
            s.ladder_anchor_z = bits64(l.anchor_z);
            s.ladder_bottom = bits64(l.bottom);
            s.ladder_top = bits64(l.top);
            s.ladder_snap_left = l.snap_left;
        }
        if let Some(p) = m.mantle {
            s.has_mantle = true;
            [s.mantle_from_x, s.mantle_from_y, s.mantle_from_z] = bits(p.from);
            [s.mantle_mid_x, s.mantle_mid_y, s.mantle_mid_z] = bits(p.mid);
            [s.mantle_to_x, s.mantle_to_y, s.mantle_to_z] = bits(p.to);
            s.mantle_duration = p.duration;
            s.mantle_elapsed = p.elapsed;
            (s.mantle_exit_x, s.mantle_exit_y, s.mantle_exit_z) =
                (p.exit_velocity.x, p.exit_velocity.y, p.exit_velocity.z);
            s.mantle_vault = p.vault;
        }
        s
    }

    /// Writes this mirror's fields into `m`.
    pub fn load_into(&self, m: &mut CharacterMovement) {
        m.stamina = self.stamina;
        m.mode_time = self.mode_time;
        m.coyote_left = self.coyote_left;
        m.jump_buffer_left = self.jump_buffer_left;
        m.thrown_left = self.thrown_left;
        m.ground_normal = Vec3::new(self.ground_nx, self.ground_ny, self.ground_nz);
        m.prev_jump = self.prev_jump;
        m.prev_crouch = self.prev_crouch;
        m.wall = self.has_wall.then(|| WallGrip {
            normal: Vec3::new(self.wall_nx, self.wall_ny, self.wall_nz),
        });
        m.ladder = self.has_ladder.then(|| LadderGrip {
            out: Vec3::new(self.ladder_out_x, self.ladder_out_y, self.ladder_out_z),
            anchor_x: unbits64(self.ladder_anchor_x),
            anchor_z: unbits64(self.ladder_anchor_z),
            bottom: unbits64(self.ladder_bottom),
            top: unbits64(self.ladder_top),
            snap_left: self.ladder_snap_left,
        });
        m.mantle = self.has_mantle.then(|| Mantle {
            from: unbits([self.mantle_from_x, self.mantle_from_y, self.mantle_from_z]),
            mid: unbits([self.mantle_mid_x, self.mantle_mid_y, self.mantle_mid_z]),
            to: unbits([self.mantle_to_x, self.mantle_to_y, self.mantle_to_z]),
            duration: self.mantle_duration,
            elapsed: self.mantle_elapsed,
            exit_velocity: Vec3::new(self.mantle_exit_x, self.mantle_exit_y, self.mantle_exit_z),
            vault: self.mantle_vault,
        });
    }
}

/// A pawn's movement state from its mirrors, for `params`. Without `motion` (a pawn this client
/// does not own) the owner-only fields keep `CharacterMovement::new`'s values. The ground body
/// is left `None`; the stepper probes it.
pub fn load_movement(
    pawn: &NetPawn,
    motion: Option<&NetPawnMotion>,
    params: &MovementParams,
) -> CharacterMovement {
    let mut m = CharacterMovement::new(params, pawn.yaw);
    pawn.load_into(&mut m);
    if let Some(motion) = motion {
        motion.load_into(&mut m);
    }
    m
}

/// [`Shoulder`] on the wire.
#[derive(Reflect, NetCodec, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetShoulder {
    #[default]
    Right,
    Left,
}

/// The pawn's aim stance, which `aim_of` and the server's rewound aim read. Predicted by its
/// owner; no pose.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
#[predicted]
pub struct NetAimStance {
    pub shoulder: NetShoulder,
    pub started: bool,
    #[net(range = -1.0..=1.0, bits = 10)]
    #[predict(tolerance = 0.005)]
    pub side: f32,
    #[net(range = 0.0..=1.0, bits = 10)]
    #[predict(tolerance = 0.005)]
    pub aim_blend: f32,
}

impl Component for NetAimStance {}

impl NetAimStance {
    /// The mirror of `s`, exact (REPL-25).
    pub fn capture(s: &AimStance) -> Self {
        Self {
            shoulder: match s.shoulder {
                Shoulder::Right => NetShoulder::Right,
                Shoulder::Left => NetShoulder::Left,
            },
            started: s.started,
            side: s.side,
            aim_blend: s.aim_blend,
        }
    }

    pub fn load(&self) -> AimStance {
        AimStance {
            shoulder: match self.shoulder {
                NetShoulder::Right => Shoulder::Right,
                NetShoulder::Left => Shoulder::Left,
            },
            side: self.side,
            aim_blend: self.aim_blend,
            started: self.started,
        }
    }
}

/// The pawn's eye and aim rig: configuration, replicated and sent when it changes, never
/// predicted. The server publishes it from the pawn's `PawnEye` and `AimRig`; a client applies
/// it to its copy.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetPawnRig {
    pub eye_height_m: f32,
    pub pivot_height: f32,
    pub crouch_drop: f32,
    pub shoulder_offset: f32,
    pub has_aim: bool,
    pub aim_shoulder_offset: f32,
    pub aim_pivot_height: f32,
    pub aim_blend_s: f32,
    pub shoulder_swap_s: f32,
    pub probe_radius: f32,
    pub probe_layers: i64,
    pub target_range_m: f32,
}

impl Component for NetPawnRig {}

impl NetPawnRig {
    pub fn capture(eye: &PawnEye, rig: &AimRig) -> Self {
        let aim = rig.aim.unwrap_or_default();
        Self {
            eye_height_m: eye.eye_height_m,
            pivot_height: rig.pivot_height,
            crouch_drop: rig.crouch_drop,
            shoulder_offset: rig.shoulder_offset,
            has_aim: rig.aim.is_some(),
            aim_shoulder_offset: aim.shoulder_offset,
            aim_pivot_height: aim.pivot_height,
            aim_blend_s: rig.aim_blend_s,
            shoulder_swap_s: rig.shoulder_swap_s,
            probe_radius: rig.probe_radius,
            probe_layers: rig.probe_layers.0 as i64,
            target_range_m: rig.target_range_m,
        }
    }

    pub fn eye(&self) -> PawnEye {
        PawnEye {
            eye_height_m: self.eye_height_m,
        }
    }

    pub fn rig(&self) -> AimRig {
        AimRig {
            pivot_height: self.pivot_height,
            crouch_drop: self.crouch_drop,
            shoulder_offset: self.shoulder_offset,
            aim: self.has_aim.then_some(AimPose {
                shoulder_offset: self.aim_shoulder_offset,
                pivot_height: self.aim_pivot_height,
            }),
            aim_blend_s: self.aim_blend_s,
            shoulder_swap_s: self.shoulder_swap_s,
            probe_radius: self.probe_radius,
            probe_layers: LayerMask(self.probe_layers as u64),
            target_range_m: self.target_range_m,
        }
    }
}

/// Declares [`NetMovementParams`] from the list of `MovementParams` fields. `load` builds the
/// params with no `..`, so a field added to `MovementParams` and not listed here is a compile
/// error rather than a value that silently stays at its default on clients.
macro_rules! movement_params_mirror {
    (f32: [$($f:ident),* $(,)?], u32: [$($t:ident),* $(,)?]) => {
        /// A pawn's `MovementParams` on the wire (GAME-40): sent to every client, reliably as
        /// snapshot state, and only when it changes, as `NetPawnRig` is. It is predicted, so the
        /// owner's history holds the params of each tick and a rollback that crosses a change
        /// re-simulates each tick with its own. Every field travels exactly (raw `f32` bits):
        /// the params gate branches and set speeds, and the server steps with these values.
        ///
        /// The server publishes it from the pawn's `MovementParams`, which stays the source
        /// there; a client's pawn step and `gameplay_net.follow_pawns` load it into the pawn's
        /// `MovementParams`. Until it arrives a client uses `NetPawnParams`.
        #[derive(
            Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq,
        )]
        #[replicated(stream = snapshot, condition = All)]
        #[predicted]
        pub struct NetMovementParams {
            $(pub $f: f32,)*
            $(pub $t: u32,)*
        }

        impl NetMovementParams {
            pub fn capture(p: &MovementParams) -> Self {
                Self {
                    $($f: p.$f,)*
                    $($t: p.$t,)*
                }
            }

            pub fn load(&self) -> MovementParams {
                MovementParams {
                    $($f: self.$f,)*
                    $($t: self.$t,)*
                }
            }
        }
    };
}

movement_params_mirror!(
    f32: [
        radius,
        standing_half_height,
        crouch_half_height,
        skin,
        max_slope_deg,
        step_height_m,
        snap_down,
        walk_speed,
        sprint_speed,
        crouch_speed,
        accel_time,
        stop_time,
        turn_time,
        gravity,
        max_fall_speed,
        air_control,
        thrown_accel,
        swim_speed,
        swim_sprint_speed,
        swim_accel,
        swim_depth,
        swim_float,
        jump_height,
        coyote_time,
        jump_buffer,
        slide_min_speed,
        slide_boost,
        slide_friction,
        slide_end_speed,
        slide_max_time,
        vault_min_height,
        vault_max_height,
        vault_max_depth,
        vault_probe_distance,
        vault_duration,
        mantle_duration,
        vault_clearance,
        climb_speed,
        climb_lateral_speed,
        stamina_max,
        stamina_drain_moving,
        stamina_drain_idle,
        hang_regen,
        stamina_resume,
        stamina_ground_regen,
        ladder_speed,
        ladder_snap_time,
        ladder_exit_margin,
        ladder_drain_moving,
        ladder_drain_idle,
        footstep_walk_m,
        footstep_sprint_m,
        footstep_crouch_m,
        footstep_slide_m,
        stride_m,
        landing_m,
        landing_min_speed,
    ],
    u32: [climbable_tag, ladder_tag, contact_group, contact_same, contact_other]
);

impl Component for NetMovementParams {}

/// A pawn's sprint `StaminaParams` on the wire (GAME-53), beside [`NetSprint`]: sent reliably as
/// snapshot state and only when it changes, as [`NetMovementParams`] is, and predicted, so a
/// rollback that crosses a change re-simulates each tick with its own params. Every field
/// travels exactly (raw `f32` bits): the server gates sprint with these values.
///
/// Only the owner predicts the meter, so only the owner is sent its params (`OwnerOnly`, as
/// [`NetSprint`]); every other client takes a pawn's mode from [`NetPawn`]. The server writes it
/// from the pawn's `SprintStamina`, which stays the source there; on the owner's client the
/// mirror is the source. [`capture`](Self::capture) and [`load`](Self::load) name every field
/// with no `..`, so a field added to `StaminaParams` and not carried here is a compile error.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = OwnerOnly)]
#[predicted]
pub struct NetSprintParams {
    pub max: f32,
    pub drain: f32,
    pub regen: f32,
    pub regen_delay_s: f32,
    pub recover_fraction: f32,
}

impl Component for NetSprintParams {}

impl NetSprintParams {
    pub fn capture(p: &StaminaParams) -> Self {
        let StaminaParams {
            max,
            drain,
            regen,
            regen_delay_s,
            recover_fraction,
        } = *p;
        Self {
            max,
            drain,
            regen,
            regen_delay_s,
            recover_fraction,
        }
    }

    pub fn load(&self) -> StaminaParams {
        let Self {
            max,
            drain,
            regen,
            regen_delay_s,
            recover_fraction,
        } = *self;
        StaminaParams {
            max,
            drain,
            regen,
            regen_delay_s,
            recover_fraction,
        }
    }
}

/// A pawn's sprint stamina meter on the wire (GAME-53): the parts of its `SprintStamina`'s
/// [`Stamina`]. Every field gates the sprint branch, so all three are lossless (raw `f32` bits
/// and a bool) and compared exactly, on the grid both sides share as [`NetPawnMotion`]'s fields
/// are. A rested meter's `since_use_s` is `INFINITY`, which travels exactly.
///
/// Predicted, so netcode's history rolls the meter back with the pawn's other mirrors and a
/// correction restores it, and sent to the owner only (`OwnerOnly`): only the owner predicts it.
/// The server captures it from the pawn's `SprintStamina` each time prediction takes the pawn
/// over (the hand-over removes it when prediction gives the pawn back to `gameplay.movement`),
/// so a bot's meter carries on when a player takes the pawn and back again.
#[derive(
    Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, Default, PartialEq,
)]
#[replicated(stream = snapshot, condition = OwnerOnly)]
#[predicted]
pub struct NetSprint {
    pub value: f32,
    pub since_use_s: f32,
    pub exhausted: bool,
}

impl Component for NetSprint {}

impl NetSprint {
    pub fn capture(meter: &Stamina) -> Self {
        let (value, since_use_s, exhausted) = meter.parts();
        Self {
            value,
            since_use_s,
            exhausted,
        }
    }

    pub fn load(&self) -> Stamina {
        Stamina::from_parts(self.value, self.since_use_s, self.exhausted)
    }

    /// The pawn's `SprintStamina` from this meter and `params`' mirror.
    pub fn sprint(&self, params: &NetSprintParams) -> SprintStamina {
        SprintStamina {
            params: params.load(),
            meter: self.load(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_transport::{BitReader, BitWriter};

    /// `value` after the quantised codec, as a client that does not own the pawn gets it.
    fn wire<T: NetCodec>(value: &T) -> T {
        let mut buf = [0u8; 256];
        let mut w = BitWriter::new(&mut buf);
        value.encode(&mut w).unwrap();
        let used = w.finish();
        T::decode(&mut BitReader::new(&buf[..used])).unwrap()
    }

    /// `value` after the exact codec, as the pawn's owner gets it (REPL-25).
    fn exact<T: NetCodec>(value: &T) -> T {
        let mut buf = [0u8; 256];
        let mut w = BitWriter::new(&mut buf);
        value.encode_exact(&mut w).unwrap();
        let used = w.finish();
        T::decode_exact(&mut BitReader::new(&buf[..used])).unwrap()
    }

    #[test]
    fn a_climber_on_a_mantle_round_trips_through_its_mirrors() {
        let params = MovementParams::default();
        let mut m = CharacterMovement::new(&params, 0.7);
        m.mode = MovementMode::Mantling;
        m.velocity = Vec3::new(1.0, 2.0, -3.0);
        m.grounded = false;
        m.stamina = 0.4;
        m.mode_time = 0.25;
        m.prev_jump = true;
        m.wall = Some(WallGrip {
            normal: Vec3::new(-1.0, 0.0, 0.0),
        });
        m.ladder = Some(LadderGrip {
            out: Vec3::new(0.0, 0.0, 1.0),
            anchor_x: 10.123_456_789,
            anchor_z: -3.5,
            bottom: 0.0,
            top: 3.0,
            snap_left: 0.1,
        });
        m.mantle = Some(Mantle {
            from: WorldPos(DVec3::new(1.000_000_001, 2.0, 3.0)),
            mid: WorldPos(DVec3::new(1.0, 3.0, 3.0)),
            to: WorldPos(DVec3::new(2.0, 3.0, 3.0)),
            duration: 0.4,
            elapsed: 0.1,
            exit_velocity: Vec3::new(3.0, 0.0, 0.0),
            vault: true,
        });
        let feet = WorldPos(DVec3::new(1.5, 2.5, 3.0));
        let pawn = NetPawn::capture(&m, feet);
        let motion = NetPawnMotion::capture(&m);
        let back = load_movement(&pawn, Some(&motion), &params);
        // Every field comes back exactly.
        assert_eq!(NetPawnMotion::capture(&back), motion);
        assert_eq!(
            (back.mode, back.mantle, back.ladder, back.wall),
            (m.mode, m.mantle, m.ladder, m.wall)
        );
        assert_eq!(back.velocity, m.velocity);
        assert_eq!(pawn.feet(), feet);
        assert_eq!(exact(&pawn), pawn, "the owner gets it bit for bit");
        assert!(NetPawnMotion::matches(
            &motion,
            &NetPawnMotion::capture(&back)
        ));
    }

    #[test]
    fn the_rig_round_trips() {
        let rig = AimRig {
            aim: Some(AimPose::default()),
            probe_layers: LayerMask(0b1011),
            ..AimRig::default()
        };
        let eye = PawnEye { eye_height_m: 1.7 };
        let net = NetPawnRig::capture(&eye, &rig);
        assert_eq!(net.rig(), rig);
        assert_eq!(net.eye(), eye);
        let stance = AimStance {
            shoulder: Shoulder::Left,
            side: -0.3,
            aim_blend: 0.6,
            started: true,
        };
        let back = NetAimStance::capture(&stance).load();
        assert_eq!(
            (back.shoulder, back.started),
            (stance.shoulder, stance.started)
        );
        assert_eq!((back.side, back.aim_blend), (stance.side, stance.aim_blend));
        let net = NetAimStance::capture(&stance);
        assert_eq!(exact(&net), net, "the owner gets it bit for bit");
        assert_ne!(wire(&net), net, "everyone else gets it quantised");
    }

    #[test]
    fn movement_params_round_trip_exactly() {
        let params = MovementParams {
            jump_height: 2.345_678,
            ladder_tag: 77,
            radius: 0.1 + 0.2,
            ..MovementParams::default()
        };
        let net = NetMovementParams::capture(&params);
        assert_eq!(net.load(), params);
        assert_eq!(wire(&net), net, "every field travels exactly");
    }

    #[test]
    fn sprint_stamina_round_trips_exactly() {
        let params = StaminaParams {
            max: 1.0 / 3.0,
            drain: 0.1 + 0.2,
            regen: 0.7,
            regen_delay_s: 1.25,
            recover_fraction: 0.3,
        };
        let net = NetSprintParams::capture(&params);
        assert_eq!(net.load(), params);
        assert_eq!(wire(&net), net, "every param travels exactly");
        // A rested meter: `since_use_s` is `INFINITY`, and the wire carries it exactly.
        let mut meter = Stamina::full(&params);
        let rested = NetSprint::capture(&meter);
        assert_eq!(rested.since_use_s, f32::INFINITY);
        assert_eq!(wire(&rested), rested);
        assert_eq!(wire(&rested).load(), meter);
        // Through a drain to empty, the exhausted walk and the refill, every meter travels and
        // loads back exactly.
        let mut exhausted = false;
        for i in 0..400 {
            meter.step(&params, i < 120, 1.0 / 60.0);
            exhausted |= meter.exhausted();
            let net = NetSprint::capture(&meter);
            assert_eq!(wire(&net), net, "tick {i}");
            assert_eq!(wire(&net).load(), meter, "tick {i}");
            assert!(NetSprint::matches(&net, &wire(&net)));
        }
        assert!(
            exhausted && !meter.exhausted(),
            "the meter emptied and recovered"
        );
        let sprint = NetSprint::capture(&meter).sprint(&net);
        assert_eq!((sprint.params, sprint.meter), (params, meter));
    }

    #[test]
    fn the_sprint_mirrors_cost_what_the_spec_reports() {
        // Three raw fields: 32 + 32 + 1 bits in full; a delta is a changed bit per field and
        // each changed field in full.
        assert_eq!(NetSprint::MAX_BITS, 65);
        assert_eq!(NetSprintParams::MAX_BITS, 5 * 32);
        let rest = NetSprint {
            value: 0.5,
            since_use_s: 2.0,
            exhausted: false,
        };
        let bits = |t: &NetSprint, b: &NetSprint| {
            let mut buf = [0u8; 32];
            let mut w = BitWriter::new(&mut buf);
            t.encode_delta(b, &mut w).unwrap();
            w.bits_written()
        };
        // Regenerating after the delay: the value and the time move, the flag does not.
        let regen = NetSprint {
            value: 0.6,
            since_use_s: 2.5,
            ..rest
        };
        assert_eq!(bits(&regen, &rest), 3 + 64);
        // Waiting out the delay (or sprinting with `since_use_s` held at 0): one field moves.
        let waiting = NetSprint {
            since_use_s: 2.5,
            ..rest
        };
        assert_eq!(bits(&waiting, &rest), 3 + 32);
        assert_eq!(bits(&rest, &rest), 3);
        assert!(u64::from(NetSprint::MAX_DELTA_BITS) <= 3 + 65);
    }

    #[test]
    fn zero_stays_exactly_zero() {
        let params = MovementParams::default();
        let mut m = CharacterMovement::new(&params, 0.0);
        m.velocity = Vec3::ZERO;
        let pawn = NetPawn::capture(&m, WorldPos(DVec3::new(0.0, 0.0, 0.0)));
        assert_eq!((pawn.x, pawn.y, pawn.z), (0.0, 0.0, 0.0));
        assert_eq!((pawn.vx, pawn.vy, pawn.vz), (0.0, 0.0, 0.0));
        assert_eq!(pawn.yaw, 0.0);
        // A pawn at rest stays at rest, on the wire too: zero is on every grid.
        assert_eq!(NetPawn::capture(&m, pawn.feet()), pawn);
        assert_eq!(wire(&pawn), pawn);
    }

    #[test]
    fn the_codec_ranges_are_power_of_two_grids() {
        // Position: ±1024 m at 2^-10 m; velocity: ±64 m/s at 2^-9 m/s; yaw: ±4 rad at 2^-13. The
        // top of each range encodes to itself, and past it clamps to it.
        let (p_top, v_top) = (1024.0 - 1.0 / 1024.0, 64.0 - 1.0 / 512.0);
        let pawn = NetPawn {
            x: p_top,
            y: -1024.0,
            z: 1.0 / 1024.0,
            yaw: 4.0 - 1.0 / 8192.0,
            vx: v_top,
            vy: -64.0,
            vz: 1.0 / 512.0,
            mode: NetMode::Walking,
            grounded: true,
            crouched: false,
            hanging: false,
        };
        assert_eq!(wire(&pawn), pawn);
        let far = NetPawn {
            x: 2000.0,
            vx: 80.0,
            ..pawn
        };
        let clamped = wire(&far);
        assert_eq!((clamped.x, clamped.vx), (p_top, v_top));
    }

    #[test]
    fn the_owner_gets_exact_values_and_everyone_else_the_grid() {
        let params = MovementParams::default();
        let mut m = CharacterMovement::new(&params, 0.123_456_7);
        m.velocity = Vec3::new(-90.0, 0.123_456, 1.0 / 3.0);
        let pawn = NetPawn::capture(&m, WorldPos(DVec3::new(1500.0, -2.000_123, 3.125_77)));
        // The mirror holds what movement holds, outside a codec range too.
        assert_eq!((pawn.x, pawn.vx, pawn.yaw), (1500.0, -90.0, 0.123_456_7));
        let owned = exact(&pawn);
        assert_eq!(
            [owned.x, owned.y, owned.z, owned.yaw, owned.vx, owned.vy, owned.vz].map(f32::to_bits),
            [pawn.x, pawn.y, pawn.z, pawn.yaw, pawn.vx, pawn.vy, pawn.vz].map(f32::to_bits)
        );
        let seen = wire(&pawn);
        assert_eq!((seen.x, seen.vx), (1024.0 - 1.0 / 1024.0, -64.0));
        assert_ne!(seen.y, pawn.y);
        assert!((seen.y - pawn.y).abs() <= 1.0 / 2048.0);
        // The exact codec costs 32 bits a ranged float; the rest are as quantised.
        assert_eq!(NetPawn::MAX_EXACT_BITS, NetPawn::MAX_BITS + 3 * 11 + 4 * 16);
    }

    #[test]
    fn a_yaw_correction_across_pi_takes_the_short_way() {
        let mut old = NetPawn::capture(
            &CharacterMovement::new(&MovementParams::default(), 3.1),
            WorldPos(DVec3::new(0.0, 0.0, 0.0)),
        );
        let mut new = old;
        old.yaw = 3.1;
        new.yaw = -3.1;
        let err = NetPawn::pose_error(&old, &new);
        // cos(half the turn): near 1 for the short 0.08 rad way, near -1 for the 6.2 rad spin.
        assert!(err.rotation.w > 0.99, "{:?}", err.rotation);
    }
}
