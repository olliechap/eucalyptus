//! Camera rigs (GAME-12): a third-person follow camera with an aiming pull-in, and a first-person
//! mode.
//!
//! The camera is cosmetic. Authoritative aim lives in `euc_gameplay` (`AimRig`): the aim line
//! runs from the shoulder point along the look, and the shot converges on where that line meets
//! the world. A rig takes that shoulder point (and the eye, for first person) as a
//! [`CameraPose`] and adds only presentation: it sits `follow_distance` behind the shoulder on
//! the same line, so the screen centre is the aim line, with a sphere sweep that pulls it in
//! front of walls, rotational lag, and the field of view. With [`CameraParams::aim`] set, the
//! pose's aim fraction blends the follow distance and field of view to the aimed values; without
//! it, the rig never zooms. Geometry on layers left out of `collision_layers`, such as an open
//! lattice, does not pull the camera in.
//!
//! The crate knows nothing of pawns or controllers: gameplay's `gameplay.camera` system builds the
//! pose, so spectator, replay and photo cameras can use the same rigs. Nothing authoritative
//! reads [`CameraView`].
//!
//! Shake (GAME-30, `shake`) is one more cosmetic layer: the rig holds its running shakes, and
//! [`CameraRig::update_shaken`] turns the view by their offset and moves the point the sweep
//! starts from, so the camera still stays out of walls.
//!
//! Shooter feel (GAME-70, `feel`) is another, of options that are off by default: smoothed steps,
//! a landing dip, a kick, a wider view at speed and a tall screen's framing.
//!
//! The active view (GAME-23, [`view`]) chooses one camera to draw from among rigs and cinematic,
//! photo, spectator and replay cameras, and blends between them.
//!
//! A camera that flies by itself (GAME-75) is [`FreeCamera`]: photo mode's and the replay
//! viewer's.

mod feel;
mod free;
mod shake;
pub mod view;

pub use feel::{
    CameraFeel, CameraFeelState, CameraMotion, Kick, KickFeel, LandingDip, SpeedFov, StepSmoothing,
    TallScreen,
};
pub use free::{FreeCamera, FreeCameraInput, FreeCameraParams, FreeCameraRange};
pub use shake::{
    shake_offset, RunningShake, Shake, ShakeOffset, ShakeSettings, REDUCED_MOTION_KEY,
    SHAKE_SCALE_KEY,
};
pub use view::{
    mix, note_followed, resolve_views, source_view, ActiveView, BlendCurve, BlendRule, SourceView,
    ViewArbiter, ViewArbitration, ViewBlend, ViewBlendState, ViewBlends, ViewCandidate, ViewKind,
};

use euc_ecs::{Component, Entity};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{serde_math, LayerMask, QueryFilter, SceneQuery, ShapeRef};
use serde::{Deserialize, Serialize};

/// Camera parameters that make no sense.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum CameraError {
    #[error("{0}")]
    Invalid(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraMode {
    ThirdPerson,
    FirstPerson,
}

/// The camera while aiming. Where the shoulder sits while aiming is the aim rig's, not this.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AimParams {
    /// Distance behind the shoulder while aiming, metres.
    pub follow_distance: f32,
    /// Field of view while aiming, degrees. First person zooms to it too.
    pub fov_deg: f32,
}

impl Default for AimParams {
    fn default() -> Self {
        Self {
            follow_distance: 1.4,
            fov_deg: 55.0,
        }
    }
}

/// Camera feel numbers. The defaults are the feel spec's template defaults.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraParams {
    /// Distance behind the shoulder, metres.
    pub follow_distance: f32,
    /// Seconds for the view to catch up with the look input. 0 is no lag.
    pub rotation_lag: f32,
    pub fov_deg: f32,
    /// First-person eye height above the feet, metres, for a target that is not a pawn. A
    /// pawn's eye is `euc_gameplay::PawnEye`, the one its shots leave.
    pub eye_height: f32,
    /// Radius of the sweep that keeps the camera out of walls.
    pub collision_radius: f32,
    /// Collision layers that sweep hits. Leave out geometry the camera may pass through, such
    /// as an open lattice whose collider is its solid outline.
    pub collision_layers: LayerMask,
    pub min_pitch_deg: f32,
    pub max_pitch_deg: f32,
    /// The camera while aiming. `None` (the default) never zooms, whatever the pawn does.
    pub aim: Option<AimParams>,
    /// Steps smoothed, landing dip, kick, speed and tall screens (GAME-70). All off by default.
    pub feel: CameraFeel,
}

impl Default for CameraParams {
    fn default() -> Self {
        Self {
            follow_distance: 3.2,
            rotation_lag: 0.0,
            fov_deg: 70.0,
            eye_height: 1.65,
            collision_radius: 0.2,
            collision_layers: LayerMask::ALL,
            min_pitch_deg: -70.0,
            max_pitch_deg: 70.0,
            aim: None,
            feel: CameraFeel::default(),
        }
    }
}

impl CameraParams {
    pub fn validate(&self) -> Result<(), CameraError> {
        let aim = self.aim.unwrap_or_default();
        let all = [
            self.follow_distance,
            self.rotation_lag,
            self.fov_deg,
            self.eye_height,
            self.collision_radius,
            self.min_pitch_deg,
            self.max_pitch_deg,
            aim.follow_distance,
            aim.fov_deg,
        ];
        if all.iter().any(|v| !v.is_finite()) {
            return Err(CameraError::Invalid("values must be finite".into()));
        }
        if self.follow_distance < 0.0
            || self.rotation_lag < 0.0
            || self.collision_radius <= 0.0
            || aim.follow_distance < 0.0
        {
            return Err(CameraError::Invalid(
                "distances and lag must be 0 or more".into(),
            ));
        }
        let fov = 1.0..=179.0;
        if !fov.contains(&self.fov_deg)
            || !fov.contains(&aim.fov_deg)
            || self.min_pitch_deg > self.max_pitch_deg
        {
            return Err(CameraError::Invalid(
                "fov or pitch limits out of range".into(),
            ));
        }
        self.feel.validate()
    }
}

/// Put on a controller (or any entity) to get a [`CameraView`] each tick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraRig {
    pub mode: CameraMode,
    pub params: CameraParams,
    /// The pawn to follow. `None` follows the controller's possessed pawn.
    #[serde(with = "serde_math::opt_entity")]
    pub target: Option<Entity>,
    pub yaw: f32,
    pub pitch: f32,
    pub started: bool,
    /// World-space offset added to the shoulder point, in metres, such as a lead toward where
    /// the target is heading or a little sway. The game sets it; the rig keeps it until changed.
    /// Cosmetic: it moves the camera, not the aim.
    #[serde(default, with = "serde_math::vec3")]
    pub pivot_offset: Vec3,
    /// Shakes running on this rig (GAME-30). Cosmetic; [`CameraRig::shake_at`] drops the
    /// finished ones.
    #[serde(default)]
    pub shakes: Vec<RunningShake>,
    /// The view's discontinuities so far, wrapping (GAME-23): [`CameraRig::cut`], a change of
    /// target and a teleport of the target ([`note_followed`]). The active view counts a cut
    /// when it changes, so the frame that draws it keeps no motion history.
    #[serde(default)]
    pub cuts: u32,
    /// Where [`CameraParams::feel`] is now (GAME-70). A cut clears it.
    #[serde(default)]
    pub feel_state: CameraFeelState,
}

impl Default for CameraRig {
    fn default() -> Self {
        Self {
            mode: CameraMode::ThirdPerson,
            params: CameraParams::default(),
            target: None,
            yaw: 0.0,
            pitch: 0.0,
            started: false,
            pivot_offset: Vec3::ZERO,
            shakes: Vec::new(),
            cuts: 0,
            feel_state: CameraFeelState::default(),
        }
    }
}

impl Component for CameraRig {}

/// Where the camera is this tick.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraView {
    #[serde(with = "serde_math::world_pos")]
    pub position: WorldPos,
    #[serde(with = "serde_math::quat")]
    pub rotation: Quat,
    pub fov_deg: f32,
    pub mode: CameraMode,
}

impl Component for CameraView {}

/// What a rig frames this tick: the authoritative shoulder point and eye, the look, and how far
/// into the aim the pawn is (0 to 1, already eased).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPose {
    pub shoulder: WorldPos,
    pub eye: WorldPos,
    pub yaw: f32,
    pub pitch: f32,
    pub aim: f32,
}

/// One frame of a rig besides its pose, for [`CameraRig::update_frame`]. The default has no time
/// in it, no shake and nothing known of the pawn's motion or the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraFrame {
    /// Seconds in the frame, real ones: slow motion does not slow the camera's own movement.
    pub dt: f32,
    pub shake: ShakeOffset,
    /// How the followed thing moves. `None` smooths no steps, dips on no landing and widens for
    /// no speed.
    pub motion: Option<CameraMotion>,
    /// The screen's width over its height, for [`TallScreen`].
    pub aspect: Option<f32>,
    /// How much of the dip, the kick and the widening is drawn: [`ShakeSettings::effective`].
    pub motion_scale: f32,
}

impl Default for CameraFrame {
    fn default() -> Self {
        Self {
            dt: 0.0,
            shake: ShakeOffset::default(),
            motion: None,
            aspect: None,
            motion_scale: 1.0,
        }
    }
}

/// Hamilton product `a * b`: rotate by `b`, then by `a`. Now `euc_math`'s `Quat * Quat`, the
/// same bits (MATH-15); kept for callers outside the engine.
#[deprecated(note = "use `a * b`, euc_math's quaternion product (MATH-15)")]
pub fn quat_mul(a: Quat, b: Quat) -> Quat {
    a * b
}

fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl CameraRig {
    pub fn first_person() -> Self {
        Self {
            mode: CameraMode::FirstPerson,
            ..Self::default()
        }
    }

    /// A cut: the next update snaps to the pose, and the view counts a discontinuity
    /// ([`Self::cuts`]), so the frame that draws it is drawn with no motion history.
    pub fn cut(&mut self) {
        self.started = false;
        self.cuts = self.cuts.wrapping_add(1);
    }

    /// Starts `shake` on this rig at presentation time `now_s`, seconds.
    pub fn start_shake(&mut self, shake: Shake, now_s: f64) {
        self.shakes.push(RunningShake {
            shake,
            started_s: now_s,
        });
    }

    /// What the running shakes add at presentation time `now_s`, drawn at `scale`; drops the
    /// shakes that are over.
    pub fn shake_at(&mut self, now_s: f64, scale: f32) -> ShakeOffset {
        self.shakes.retain(|s| !s.done(now_s));
        shake_offset(&self.shakes, now_s, scale)
    }

    /// Kicks the view, as a shot does (GAME-70). Does nothing on a rig whose
    /// [`CameraFeel::kick`] is off.
    pub fn kick(&mut self, kick: Kick) {
        if let Some(feel) = self.params.feel.kick.filter(|feel| feel.peak_s > 0.0) {
            self.feel_state.kick(&feel, kick);
        }
    }

    /// [`CameraRig::update_shaken`] with no shake.
    pub fn update(
        &mut self,
        query: &SceneQuery,
        filter: &QueryFilter,
        pose: &CameraPose,
        dt: f32,
    ) -> CameraView {
        self.update_shaken(query, filter, pose, dt, &ShakeOffset::default())
    }

    /// Moves the rig `dt` seconds toward framing `pose`. A `dt` of 0 (or NaN, or negative) holds
    /// the rotation lag where it is; position, collision and, with no `rotation_lag`, the look still
    /// update. Call [`Self::cut`] for a cut (a teleport, a respawn, a new pawn): the next update
    /// snaps to the pose. Setting `started` to false snaps it too, but the active view does not
    /// see that as a cut.
    ///
    /// `shake` turns the view after the look and, in third person, moves the point the sweep
    /// starts from, so the shaken camera stays out of walls. A first-person camera has no sweep,
    /// so it only turns. Shake never changes the rig's yaw and pitch, the lag or the pose.
    pub fn update_shaken(
        &mut self,
        query: &SceneQuery,
        filter: &QueryFilter,
        pose: &CameraPose,
        dt: f32,
        shake: &ShakeOffset,
    ) -> CameraView {
        let frame = CameraFrame {
            dt,
            shake: *shake,
            ..CameraFrame::default()
        };
        self.update_frame(query, filter, pose, &frame)
    }

    /// [`CameraRig::update_shaken`] with everything a frame can tell the rig: what
    /// [`CameraParams::feel`] needs besides the pose (GAME-70).
    pub fn update_frame(
        &mut self,
        query: &SceneQuery,
        filter: &QueryFilter,
        pose: &CameraPose,
        frame: &CameraFrame,
    ) -> CameraView {
        let (dt, shake) = (frame.dt, &frame.shake);
        let p = self.params;
        if !self.started {
            // A cut: nothing carries over, and there is no last frame to measure from.
            self.feel_state = CameraFeelState::default();
        }
        let scale = if frame.motion_scale.is_finite() {
            frame.motion_scale.max(0.0)
        } else {
            0.0
        };
        let feel = self
            .feel_state
            .step(&p.feel, frame.motion.as_ref(), dt, scale);
        let pitch = pose
            .pitch
            .clamp(p.min_pitch_deg.to_radians(), p.max_pitch_deg.to_radians());
        if !self.started || p.rotation_lag <= 0.0 {
            self.yaw = pose.yaw;
            self.pitch = pitch;
            self.started = true;
        } else if dt > 0.0 {
            let a = 1.0 - euc_math::det::exp(-dt / p.rotation_lag);
            self.yaw = wrap(self.yaw + wrap(pose.yaw - self.yaw) * a);
            self.pitch += (pitch - self.pitch) * a;
        }
        let rotation =
            Quat::from_axis_angle(Vec3::UP, self.yaw) * Quat::from_axis_angle(Vec3::X, self.pitch);
        let t = if p.aim.is_some() {
            pose.aim.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let aim = p.aim.unwrap_or_default();
        let offset = if self.pivot_offset.length().is_finite() {
            self.pivot_offset
        } else {
            Vec3::ZERO
        };
        let shake_move = if shake.translation.length().is_finite() {
            shake.translation
        } else {
            Vec3::ZERO
        };
        let fov_deg = lerp(p.fov_deg, aim.fov_deg, t);
        let (fov_deg, distance_scale) = match (p.feel.tall_screen, frame.aspect) {
            (Some(tall), Some(aspect)) => tall.frame(aspect, fov_deg, p.fov_deg),
            _ => (fov_deg, 1.0),
        };
        let ball = ShapeRef::sphere(p.collision_radius);
        let filter = &filter.layers(LayerMask(filter.layers.0 & p.collision_layers.0));
        // A smoothed step or a dip stops short of a ceiling or a floor.
        let raised = |from: WorldPos| {
            if feel.up_m == 0.0 {
                return from;
            }
            let (way, dist) = (Vec3::UP * feel.up_m.signum(), feel.up_m.abs());
            let reach = query
                .sweep(&ball, from, Quat::IDENTITY, way, dist, filter)
                .map_or(dist, |h| h.distance.clamp(0.0, dist));
            from.offset(way * reach)
        };
        let position = match self.mode {
            CameraMode::FirstPerson => raised(pose.eye),
            CameraMode::ThirdPerson => {
                let from = raised(pose.shoulder.offset(offset + shake_move));
                let dist = (lerp(p.follow_distance, aim.follow_distance, t) * distance_scale
                    + feel.back_m)
                    .max(0.0);
                let back = rotation.rotate(Vec3::Z);
                let reach = query
                    .sweep(&ball, from, Quat::IDENTITY, back, dist, filter)
                    .map_or(dist, |h| h.distance.clamp(0.0, dist));
                from.offset(back * reach)
            }
        };
        let mut turned = rotation * shake.rotation;
        if feel.pitch != 0.0 || feel.yaw != 0.0 {
            turned = turned
                * Quat::from_axis_angle(Vec3::UP, -feel.yaw)
                * Quat::from_axis_angle(Vec3::X, feel.pitch);
        }
        let rotation = if [turned.w, turned.x, turned.y, turned.z]
            .iter()
            .all(|v| v.is_finite())
        {
            turned
        } else {
            rotation
        };
        CameraView {
            position,
            rotation,
            // A game's own field of view is drawn as it is; only what speed adds is bounded.
            fov_deg: if feel.fov_deg == 0.0 {
                fov_deg
            } else {
                (fov_deg + feel.fov_deg * (1.0 - t)).clamp(1.0, 170.0)
            },
            mode: self.mode,
        }
    }
}
