//! The wire mirrors of a pawn's state (GAME-13).
//!
//! On a networked pawn the mirrors are the state: prediction keeps their history and rolls them
//! back, and each predicted step loads them into `euc_gameplay`'s components, runs gameplay's
//! pure step and stores the result. Rules for the fields:
//!
//! - A field that gates a branch (a timer, stamina, a mode, a bool, a grip) is lossless and
//!   compared exactly: quantising it would flip a comparison and mispredict every tick.
//! - Only continuous pose and speed values are quantised, with a tolerance of at least their
//!   codec step (NETC-12). REPL-25 re-pins these ranges in one place, the `#[net]` attributes.
//! - The quantised mirrors are stored quantised, on the server and in prediction alike
//!   ([`on_grid`]): every step ends on the codec's grid, so the state a client receives is
//!   exactly the state the server simulates from, and a client predicting the same inputs
//!   computes the same bits. Without it the owner would carry a step of quantisation after every
//!   correction, and the exact fields that depend on the pose (the ground normal, a mantle's
//!   path) would mispredict until REPL-25 sends the owner lossless values.
//! - Nothing world-local goes on the wire: `CharacterMovement::ground_body` is probed again on
//!   load, and no `Entity` is sent. `f64` values travel as their bits (`i64`).

use euc_ecs::Component;
use euc_gameplay::{
    AimPose, AimRig, AimStance, CharacterMovement, LadderGrip, Mantle, MovementMode,
    MovementParams, PawnEye, Shoulder, WallGrip,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{BodyPose, PredictedComponent, PredictedPose, VisualError};
use euc_physics::LayerMask;
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::{BitReader, BitWriter, NetCodec};

/// `value` as it arrives after its codec: the nearest point of its quantisation grid. A value
/// that does not encode (a NaN) is returned unchanged.
pub fn on_grid<T: NetCodec>(value: &T) -> T {
    let mut buf = [0u8; 256];
    debug_assert!(T::MAX_BITS as usize <= buf.len() * 8);
    let mut w = BitWriter::new(&mut buf);
    if value.encode(&mut w).is_err() {
        return value.clone();
    }
    let used = w.finish();
    let mut r = BitReader::new(&buf[..used]);
    T::decode(&mut r).unwrap_or_else(|_| value.clone())
}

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
        }
    }
}

/// The pawn's pose and motion everyone sees, and its pose carrier (NETC-15). Predicted by its
/// owner.
///
/// Yaw is `CharacterMovement::facing_yaw`, which movement keeps in `-π..=π`: the same 2π span
/// as the review's `0..2π`, so the same step.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
#[predicted(pose)]
pub struct NetPawn {
    #[net(range = -1024.0..=1024.0, bits = 21)]
    #[predict(tolerance = 0.002)]
    pub x: f32,
    #[net(range = -1024.0..=1024.0, bits = 21)]
    #[predict(tolerance = 0.002)]
    pub y: f32,
    #[net(range = -1024.0..=1024.0, bits = 21)]
    #[predict(tolerance = 0.002)]
    pub z: f32,
    #[net(range = -3.1416..=3.1416, bits = 16)]
    #[predict(tolerance = 0.001)]
    pub yaw: f32,
    #[net(range = -64.0..=64.0, bits = 16)]
    #[predict(tolerance = 0.01)]
    pub vx: f32,
    #[net(range = -64.0..=64.0, bits = 16)]
    #[predict(tolerance = 0.01)]
    pub vy: f32,
    #[net(range = -64.0..=64.0, bits = 16)]
    #[predict(tolerance = 0.01)]
    pub vz: f32,
    pub mode: NetMode,
    pub grounded: bool,
    pub crouched: bool,
    pub hanging: bool,
}

impl Component for NetPawn {}

impl NetPawn {
    /// The mirror of `m` with its feet at `feet`, on the codec's grid ([`on_grid`]).
    pub fn capture(m: &CharacterMovement, feet: WorldPos) -> Self {
        on_grid(&Self {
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
        })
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
            rotation: Quat::from_axis_angle(Vec3::UP, new.yaw - old.yaw),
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
#[replicated(stream = snapshot, condition = All)]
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
    /// The mirror of `s`, on the codec's grid ([`on_grid`]).
    pub fn capture(s: &AimStance) -> Self {
        on_grid(&Self {
            shoulder: match s.shoulder {
                Shoulder::Right => NetShoulder::Right,
                Shoulder::Left => NetShoulder::Left,
            },
            started: s.started,
            side: s.side,
            aim_blend: s.aim_blend,
        })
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

#[cfg(test)]
mod tests {
    use super::*;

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
        // The exact fields come back exactly; the pose and speed on their grid.
        assert_eq!(NetPawnMotion::capture(&back), motion);
        assert_eq!(
            (back.mode, back.mantle, back.ladder, back.wall),
            (m.mode, m.mantle, m.ladder, m.wall)
        );
        assert!((back.velocity - m.velocity).length() < 0.002);
        assert!(pawn.feet().relative_to(feet).length() < 0.001);
        assert_eq!(on_grid(&pawn), pawn, "the grid is a fixed point");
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
        assert!(
            (back.side - stance.side).abs() < 0.002
                && (back.aim_blend - stance.aim_blend).abs() < 0.001
        );
    }
}
