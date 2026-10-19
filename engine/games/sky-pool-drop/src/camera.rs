//! The game's camera framings on `euc_gameplay`'s camera rig (follow, beam, jump, fall) and the
//! tier-three camera beat on `euc_narrative`'s sequencer.

use std::sync::Arc;

use euc_gameplay::{CameraParams, CameraRig, CameraView};
use euc_math::{Quat, Vec3, WorldPos};
use euc_narrative::{CinematicCamera, NarrativeError, Sequence, Sequencer};

use crate::tuning::Tuning;

pub const TIER_THREE_BEAT: &str = include_str!("../content/sequences/tier-three-beat.ron");

/// Which framing the rig is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// On foot, on the ladder, on the mast, in the hoist.
    Follow,
    /// On a beam: further back and higher, wider with the wind.
    Beam,
    /// At the round's jump spot: risen, pulled out and pitched down so the pool and the slab
    /// are both in frame, and to one side of the jib where the spot is on it.
    Jump,
    /// In the fall: above and behind, pitched down, leading the drift, and kept to one side of
    /// the jib until it is clear above.
    Fall,
}

/// Rig numbers one framing asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shot {
    distance: f32,
    shoulder: f32,
    pivot: f32,
    fov: f32,
    /// Pitch to hold, radians; `None` leaves the player's look.
    pitch: Option<f32>,
    /// World-space shift of the pivot, metres: to one side of a lattice at a jump spot and in
    /// the fall past it.
    side: Vec3,
}

impl Shot {
    fn lerp(a: Shot, b: Shot, t: f32) -> Shot {
        let l = |x: f32, y: f32| x + (y - x) * t;
        let pitch = match (a.pitch, b.pitch) {
            (Some(x), Some(y)) => Some(l(x, y)),
            (None, Some(y)) => Some(y * t),
            (Some(x), None) => Some(x * (1.0 - t)),
            (None, None) => None,
        };
        Shot {
            distance: l(a.distance, b.distance),
            shoulder: l(a.shoulder, b.shoulder),
            pivot: l(a.pivot, b.pivot),
            fov: l(a.fov, b.fov),
            pitch,
            side: a.side + (b.side - a.side) * t,
        }
    }
}

/// The game's camera state.
pub struct GameCamera {
    pub framing: Framing,
    from: Shot,
    now: Shot,
    blend_t: f32,
    sway_s: f32,
    /// How far the jump framing raises the pivot now, eased toward what the session asks.
    rise_m: f32,
    /// How far the jump and fall framings shift the pivot sideways now, eased toward what the
    /// session asks.
    side: Vec3,
    beat: Arc<Sequence>,
    sequencer: Sequencer,
    pub beat_played: bool,
}

impl GameCamera {
    pub fn new() -> Result<Self, NarrativeError> {
        let follow = Self::follow(&Tuning::default());
        Ok(Self {
            framing: Framing::Follow,
            from: follow,
            now: follow,
            blend_t: 1.0,
            sway_s: 0.0,
            rise_m: 0.0,
            side: Vec3::ZERO,
            beat: Arc::new(Sequence::from_ron(TIER_THREE_BEAT)?),
            sequencer: Sequencer::new(),
            beat_played: false,
        })
    }

    fn follow(t: &Tuning) -> Shot {
        let d = CameraParams::default();
        Shot {
            distance: t.camera.follow_distance_m,
            shoulder: t.camera.shoulder_m,
            pivot: d.pivot_height,
            fov: d.fov_deg,
            pitch: None,
            side: Vec3::ZERO,
        }
    }

    fn target(&self, framing: Framing, wind_speed: f32, t: &Tuning) -> Shot {
        let follow = Self::follow(t);
        let c = &t.camera;
        match framing {
            Framing::Follow => follow,
            Framing::Beam => Shot {
                distance: c.beam_distance_m,
                pivot: follow.pivot + c.beam_height_m,
                fov: c.beam_fov_min_deg
                    + (c.beam_fov_max_deg - c.beam_fov_min_deg)
                        * (wind_speed / 15.0).clamp(0.0, 1.0),
                ..follow
            },
            Framing::Jump => Shot {
                distance: c.jump_distance_m,
                pivot: follow.pivot + self.rise_m,
                fov: c.jump_fov_deg,
                pitch: Some(-c.jump_pitch_deg.to_radians()),
                side: self.side,
                ..follow
            },
            Framing::Fall => Shot {
                distance: c.fall_distance_m,
                shoulder: 0.0,
                pivot: follow.pivot,
                fov: c.beam_fov_max_deg,
                pitch: Some(-c.fall_pitch_deg.to_radians()),
                side: self.side,
            },
        }
    }

    /// Sets the rig for this tick. `rise` is how far the jump framing should lift the pivot
    /// (see [`jump_rise`]) and `side` how far the jump or fall framing should shift it sideways
    /// (see [`lattice_side`]). Returns the pitch to hold, if the framing holds one.
    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &mut self,
        rig: &mut CameraRig,
        framing: Framing,
        wind: Vec3,
        drift: Vec3,
        rise: f32,
        side: Vec3,
        dt: f32,
        t: &Tuning,
    ) -> Option<f32> {
        // Up at once, so a wall that stops the boom never drops the camera onto Troy; down
        // eased, so the camera settles when the wall passes.
        let rise = rise.max(0.0);
        if rise >= self.rise_m {
            self.rise_m = rise;
        } else {
            self.rise_m += (rise - self.rise_m) * (1.0 - (-dt / RISE_EASE_S).exp());
        }
        // Eased both ways: the side can change when the look turns past the lattice, and eases
        // out once the fall is clear of it.
        let sided = matches!(framing, Framing::Jump | Framing::Fall);
        let side = if sided && side.length().is_finite() {
            side
        } else {
            Vec3::ZERO
        };
        self.side = self.side + (side - self.side) * (1.0 - (-dt / SIDE_EASE_S).exp());
        if framing != self.framing {
            self.from = self.now;
            self.framing = framing;
            self.blend_t = 0.0;
        }
        let blend_s = t.camera.beam_blend_s.max(1e-3);
        self.blend_t = (self.blend_t + dt / blend_s).min(1.0);
        let speed = wind.length();
        let target = self.target(framing, speed, t);
        self.now = Shot::lerp(self.from, target, self.blend_t);
        rig.params.follow_distance = self.now.distance;
        rig.params.shoulder_offset = self.now.shoulder;
        rig.params.pivot_height = self.now.pivot;
        rig.params.fov_deg = self.now.fov;
        rig.pivot_offset = match framing {
            Framing::Beam => {
                // A little sway with the wind, on beams only.
                self.sway_s += dt;
                let dir = Vec3::new(wind.x, 0.0, wind.z).normalize_or_zero();
                dir * ((self.sway_s * 1.7).sin() * t.camera.sway_m_per_m_s * speed)
            }
            Framing::Fall => Vec3::new(drift.x, 0.0, drift.z) * t.camera.fall_lead_s,
            Framing::Follow | Framing::Jump => Vec3::ZERO,
        } + self.now.side;
        self.now.pitch
    }

    /// Starts the tier-three beat unless it has played.
    pub fn start_beat(&mut self) -> bool {
        if self.beat_played {
            return false;
        }
        self.beat_played = true;
        self.sequencer.play(Arc::clone(&self.beat));
        true
    }

    /// Advances the beat. Returns false once it has ended.
    pub fn tick_beat(&mut self, dt: f32) -> bool {
        self.sequencer.tick(f64::from(dt))
    }

    pub fn skip_beat(&mut self) {
        self.sequencer.skip_to_checkpoint();
    }

    pub fn beat_playing(&self) -> bool {
        self.sequencer.is_playing()
    }

    pub fn beat_length_s(&self) -> f64 {
        self.beat.length_s
    }

    /// The beat's camera as a view, while it plays.
    pub fn beat_view(&self) -> Option<CameraView> {
        self.sequencer.camera().map(cinematic_view)
    }
}

/// Seconds the jump framing's rise takes to come down once a wall behind Troy has passed.
const RISE_EASE_S: f32 = 0.4;

/// How far to lift the jump framing's pivot so the camera sits `height` above it. `reach` is
/// how far the camera's boom gets before a wall stops it (the core behind the tier one grating
/// stops it at once), `boom_up` the boom's upward share at the jump pitch, and `headroom` the
/// clear space above the pivot.
pub fn jump_rise(height: f32, reach: f32, boom_up: f32, headroom: f32) -> f32 {
    let wanted = (height - reach.max(0.0) * boom_up.max(0.0)).max(0.0);
    wanted.min((headroom - JUMP_HEADROOM_M).max(0.0))
}

/// Space kept between the risen pivot and anything above it, metres.
pub const JUMP_HEADROOM_M: f32 = 0.3;

/// How far below a lattice's steel the fall camera, unshifted, must sit before it leaves the
/// lattice's side, metres.
pub const FALL_CLEAR_M: f32 = 1.0;

/// Seconds the jump and fall framings' sideways shift takes to settle.
const SIDE_EASE_S: f32 = 0.4;

/// A lattice the camera keeps beside, such as the jib: the horizontal line through `from` along
/// `dir`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatticeLine {
    pub from: Vec3,
    pub dir: Vec3,
}

impl LatticeLine {
    /// The horizontal unit vector across the line, if it has a horizontal run.
    pub fn across(&self) -> Option<Vec3> {
        let along = Vec3::new(self.dir.x, 0.0, self.dir.z).normalize_or_zero();
        (along.length() > 0.5).then(|| Vec3::new(-along.z, 0.0, along.x))
    }

    /// How far `p` lies across the line, signed along [`LatticeLine::across`].
    pub fn offset(&self, p: Vec3) -> f32 {
        self.across().map_or(0.0, |a| (p - self.from).dot(a))
    }
}

/// How far to shift the framing's pivot so the camera keeps `side` metres to one side of
/// `line`. `feet` is Troy's feet and `boom` the camera's horizontal offset from them (shoulder,
/// boom and any lead). Within `side` of the line the camera goes to the side `prefer` names by
/// its sign, or with no preference to whichever side the boom already puts it; outside, it is
/// left alone.
pub fn lattice_side(feet: Vec3, boom: Vec3, line: LatticeLine, side: f32, prefer: f32) -> Vec3 {
    let Some(across) = line.across() else {
        return Vec3::ZERO;
    };
    let off = line.offset(feet) + boom.dot(across);
    if off.abs() >= side {
        return Vec3::ZERO;
    }
    let toward = if prefer != 0.0 { prefer } else { off };
    let want = if toward < 0.0 { -side } else { side };
    across * (want - off)
}

/// A sequencer camera as a camera view.
pub fn cinematic_view(c: &CinematicCamera) -> CameraView {
    let d = (c.look_at - c.position).normalize_or_zero();
    let yaw = (-d.x).atan2(-d.z);
    let pitch = d.y.clamp(-1.0, 1.0).asin();
    CameraView {
        position: WorldPos(euc_math::DVec3::new(
            f64::from(c.position.x),
            f64::from(c.position.y),
            f64::from(c.position.z),
        )),
        rotation: euc_gameplay::camera::quat_mul(
            Quat::from_axis_angle(Vec3::UP, yaw),
            Quat::from_axis_angle(Vec3::X, pitch),
        ),
        fov_deg: c.fov_deg,
        mode: euc_gameplay::CameraMode::ThirdPerson,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framings_blend_to_the_feel_numbers() {
        let t = Tuning::default();
        let mut cam = GameCamera::new().unwrap();
        let mut rig = CameraRig::default();
        let wind = Vec3::new(0.0, 0.0, 15.0);
        for _ in 0..18 {
            cam.apply(
                &mut rig,
                Framing::Beam,
                wind,
                Vec3::ZERO,
                0.0,
                Vec3::ZERO,
                1.0 / 60.0,
                &t,
            );
        }
        assert!(rig.params.follow_distance > 3.2 && rig.params.follow_distance < 6.0);
        for _ in 0..30 {
            cam.apply(
                &mut rig,
                Framing::Beam,
                wind,
                Vec3::ZERO,
                0.0,
                Vec3::ZERO,
                1.0 / 60.0,
                &t,
            );
        }
        assert!((rig.params.follow_distance - 6.0).abs() < 1e-4);
        assert!((rig.params.fov_deg - 78.0).abs() < 1e-3);
        assert!(rig.pivot_offset.length() > 0.0);
        let mut pitch = None;
        for _ in 0..60 {
            pitch = cam.apply(
                &mut rig,
                Framing::Fall,
                wind,
                Vec3::new(2.0, -20.0, 0.0),
                0.0,
                Vec3::ZERO,
                1.0 / 60.0,
                &t,
            );
        }
        assert!((pitch.unwrap() + 50f32.to_radians()).abs() < 1e-4);
        assert!((rig.pivot_offset.x - 0.6).abs() < 1e-5);
    }

    #[test]
    fn the_jump_framing_rises_where_a_wall_stops_the_boom() {
        let t = Tuning::default();
        let up = t.camera.jump_pitch_deg.to_radians().sin();
        // Open space behind: the boom's own lift is enough, so the pivot stays.
        assert_eq!(jump_rise(4.0, 5.0, up, 10.0), 0.0);
        // A wall right behind (the core): the pivot rises nearly all the way.
        assert!((jump_rise(4.0, 0.3, up, 10.0) - (4.0 - 0.3 * up)).abs() < 1e-5);
        // Something overhead caps the rise below it.
        assert!((jump_rise(4.0, 0.0, up, 1.0) - (1.0 - JUMP_HEADROOM_M)).abs() < 1e-5);
        assert_eq!(jump_rise(4.0, 0.0, up, 0.1), 0.0);

        let mut cam = GameCamera::new().unwrap();
        let mut rig = CameraRig::default();
        let mut pitch = None;
        for _ in 0..120 {
            pitch = cam.apply(
                &mut rig,
                Framing::Jump,
                Vec3::ZERO,
                Vec3::ZERO,
                3.0,
                Vec3::ZERO,
                1.0 / 60.0,
                &t,
            );
        }
        let follow = CameraParams::default().pivot_height;
        assert!((rig.params.pivot_height - (follow + 3.0)).abs() < 0.01);
        assert!((rig.params.follow_distance - t.camera.jump_distance_m).abs() < 1e-4);
        assert!((pitch.unwrap() + t.camera.jump_pitch_deg.to_radians()).abs() < 1e-4);
    }

    #[test]
    fn the_jump_framing_keeps_to_one_side_of_a_lattice() {
        let v = Vec3::new;
        let jib = LatticeLine {
            from: v(3.0, 171.0, 0.0),
            dir: v(59.0, 0.0, 0.0),
        };
        assert_eq!(jib.across(), Some(v(0.0, 0.0, 1.0)));
        let feet = v(30.5, 171.0, 0.0);
        // Looking along the jib with the shoulder to +z: out to that side.
        let s = lattice_side(feet, v(-2.9, 0.0, 0.55), jib, 2.5, 0.0);
        assert!((s - v(0.0, 0.0, 1.95)).length() < 1e-5, "{s:?}");
        // Looking back along it, the shoulder is to -z.
        let s = lattice_side(feet, v(2.9, 0.0, -0.55), jib, 2.5, 0.0);
        assert!((s - v(0.0, 0.0, -1.95)).length() < 1e-5, "{s:?}");
        // A preferred side wins over the shoulder's.
        let s = lattice_side(feet, v(-2.9, 0.0, 0.55), jib, 2.5, -1.0);
        assert!((s - v(0.0, 0.0, -3.05)).length() < 1e-5, "{s:?}");
        // Looking across it, the boom already clears it.
        assert_eq!(
            lattice_side(feet, v(0.55, 0.0, 2.9), jib, 2.5, -1.0),
            Vec3::ZERO
        );

        // The rig eases to the shift and back out of it once the framing ends.
        let t = Tuning::default();
        let mut cam = GameCamera::new().unwrap();
        let mut rig = CameraRig::default();
        let side = v(0.0, 0.0, 1.95);
        let mut apply = |cam: &mut GameCamera, framing| {
            cam.apply(
                &mut rig,
                framing,
                Vec3::ZERO,
                Vec3::ZERO,
                0.0,
                side,
                1.0 / 60.0,
                &t,
            );
            rig.pivot_offset
        };
        let first = apply(&mut cam, Framing::Jump);
        assert!(first.z > 0.0 && first.z < 0.2, "{first:?}");
        let mut last = first;
        for _ in 0..180 {
            last = apply(&mut cam, Framing::Jump);
        }
        assert!((last - side).length() < 0.01, "{last:?}");
        // The fall keeps it while the session asks.
        for _ in 0..60 {
            last = apply(&mut cam, Framing::Fall);
        }
        assert!((last - side).length() < 0.01, "{last:?}");
        let leaving = apply(&mut cam, Framing::Follow);
        assert!(leaving.z > 1.8, "{leaving:?}");
        for _ in 0..180 {
            last = apply(&mut cam, Framing::Follow);
        }
        assert!(last.length() < 0.01, "{last:?}");
    }

    #[test]
    fn the_beat_plays_once_for_four_seconds_and_can_be_skipped() {
        let mut cam = GameCamera::new().unwrap();
        assert!(cam.start_beat());
        assert!(!cam.start_beat());
        let mut ticks = 0;
        while cam.tick_beat(1.0 / 60.0) {
            assert!(cam.beat_view().is_some());
            ticks += 1;
        }
        assert!((235..=241).contains(&ticks), "{ticks}");
        let mut again = GameCamera::new().unwrap();
        again.start_beat();
        again.skip_beat();
        assert!(!again.beat_playing());
    }
}
