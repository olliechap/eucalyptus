//! Late-latched look (INPUT-02, module spec "Late-latch look").
//!
//! Mouse motion moves the local camera at the kernel's `LateLatch` phase, just before
//! `Extract`, instead of waiting for the next tick: at a 60 Hz tick and a 240 Hz display, look
//! still reaches the screen in one frame.
//!
//! [`LookLatch`] keeps the view the last tick used, and the mouse motion since. Each sample adds
//! the look player's mouse motion; at the tick's input cut-off, [`LookLatch::cut`] folds it into
//! the view the tick's `InputFrame` carries, so simulation gets the same angles the camera
//! showed. At `LateLatch`, [`LookLatch::latch`] adds the motion still waiting in the platform's
//! ring, read with `RawInput::peek_until` and left there, so the next sample hands it to the
//! actions as usual. The latched view is for the camera only: it never changes an action, an
//! edge or a frame, and hit-scan keeps using the tick's view.
//!
//! The latch reads raw mouse counts at [`LookLatch::radians_per_count`], which the game sets
//! from its sensitivity. Gyro look and flick stick ([`crate::GyroLook`]) add their turn in
//! radians at each sample ([`LookLatch::add_turn`]), so the camera shows it at the next latch;
//! gyro still in the ring is not latched yet. Gamepad stick look runs at tick rate for now.
//! With `input.late_latch` off, the camera gets the sampled motion only, a frame later.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use euc_platform::{RawInputEvent, RawInputKind};

use crate::frame::ViewAngles;
use crate::map::PlayerSlot;

/// What the camera shows this frame, and when the look in it happened.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LatchedView {
    pub view: ViewAngles,
    /// When the latch ran.
    pub at_ns: u64,
    /// The oldest mouse motion in the view that no tick has used yet, for the input-to-photon
    /// latency of look.
    pub oldest_event_ns: Option<u64>,
    /// The newest mouse motion in the view.
    pub newest_event_ns: Option<u64>,
}

/// One local player's look between ticks.
#[derive(Clone, Debug)]
pub struct LookLatch {
    pub player: PlayerSlot,
    /// `input.late_latch`.
    pub enabled: bool,
    /// Radians of turn per mouse count.
    pub radians_per_count: f32,
    /// Mouse down looks up when false (the default), down when true.
    pub invert_y: bool,
    view: ViewAngles,
    /// Counts sampled since the last cut.
    sampled: (f32, f32),
    /// Turn in radians (yaw right, pitch up) added since the last cut: gyro and flick stick.
    sampled_turn: (f32, f32),
    sampled_oldest_ns: Option<u64>,
    sampled_newest_ns: Option<u64>,
    /// The latest sample's time: ring events after it are not sampled yet.
    sampled_until_ns: u64,
    latched: LatchedView,
}

/// `view` turned by `(dx, dy)` counts, mouse right looking right: yaw wraps to `[-pi, pi)`, pitch
/// clamps to `+-pi/2`.
fn turned(view: ViewAngles, (dx, dy): (f32, f32), scale: f32, invert_y: bool) -> ViewAngles {
    let dy = if invert_y { dy } else { -dy };
    turned_by(view, (dx * scale, dy * scale))
}

/// `view` turned by `yaw` right and `pitch` up, in radians, wrapped and clamped as [`turned`].
/// A turn right takes from [`ViewAngles::yaw`], which grows to the left.
fn turned_by(view: ViewAngles, (yaw, pitch): (f32, f32)) -> ViewAngles {
    ViewAngles {
        yaw: (view.yaw - yaw + PI).rem_euclid(TAU) - PI,
        pitch: (view.pitch + pitch).clamp(-FRAC_PI_2, FRAC_PI_2),
    }
}

fn mouse_motion(event: &RawInputEvent) -> Option<(f32, f32)> {
    match event.kind {
        RawInputKind::MouseMove { dx, dy } => Some((dx, dy)),
        _ => None,
    }
}

impl LookLatch {
    pub fn new(player: PlayerSlot, radians_per_count: f32) -> Self {
        Self {
            player,
            enabled: true,
            radians_per_count,
            invert_y: false,
            view: ViewAngles::default(),
            sampled: (0.0, 0.0),
            sampled_turn: (0.0, 0.0),
            sampled_oldest_ns: None,
            sampled_newest_ns: None,
            sampled_until_ns: 0,
            latched: LatchedView::default(),
        }
    }

    /// The view the last tick used.
    pub fn tick_view(&self) -> ViewAngles {
        self.view
    }

    /// Sets the view, as a respawn or a cutscene does. Motion not yet used is dropped.
    pub fn set_view(&mut self, view: ViewAngles) {
        self.view = view;
        self.sampled = (0.0, 0.0);
        self.sampled_turn = (0.0, 0.0);
        self.sampled_oldest_ns = None;
        self.sampled_newest_ns = None;
    }

    /// Adds the player's events from one sample at `now_ns`.
    pub fn observe(&mut self, events: &[RawInputEvent], now_ns: u64) {
        for event in events {
            if let Some((dx, dy)) = mouse_motion(event) {
                self.sampled.0 += dx;
                self.sampled.1 += dy;
                self.sampled_oldest_ns.get_or_insert(event.t_ns);
                self.sampled_newest_ns = Some(event.t_ns);
            }
        }
        self.sampled_until_ns = self.sampled_until_ns.max(now_ns);
    }

    /// Adds a turn already in radians, `yaw` right and `pitch` up, from one sample: gyro look,
    /// flick stick, and a game's own stick look. It joins the view at the next cut and shows at the next latch.
    pub fn add_turn(&mut self, yaw: f32, pitch: f32) {
        if yaw.is_finite() && pitch.is_finite() {
            self.sampled_turn.0 += yaw;
            self.sampled_turn.1 += pitch;
        }
    }

    /// The tick's input cut-off: the sampled motion joins the view, which the tick's
    /// `InputFrame` carries.
    pub fn cut(&mut self) -> ViewAngles {
        self.view = turned_by(
            turned(
                self.view,
                self.sampled,
                self.radians_per_count,
                self.invert_y,
            ),
            self.sampled_turn,
        );
        self.sampled = (0.0, 0.0);
        self.sampled_turn = (0.0, 0.0);
        self.sampled_oldest_ns = None;
        self.sampled_newest_ns = None;
        self.view
    }

    /// The camera's view at `now_ns`: the tick's view, the sampled motion, and, when enabled,
    /// the player's motion still in the ring (`pending`, from `RawInput::peek_until`, already
    /// narrowed to the player's devices).
    pub fn latch(&mut self, pending: &[RawInputEvent], now_ns: u64) -> LatchedView {
        let mut motion = self.sampled;
        let mut oldest = self.sampled_oldest_ns;
        let mut newest = self.sampled_newest_ns;
        if self.enabled {
            for event in pending.iter().filter(|e| e.t_ns > self.sampled_until_ns) {
                if let Some((dx, dy)) = mouse_motion(event) {
                    motion.0 += dx;
                    motion.1 += dy;
                    oldest.get_or_insert(event.t_ns);
                    newest = Some(event.t_ns);
                }
            }
        }
        self.latched = LatchedView {
            view: turned_by(
                turned(self.view, motion, self.radians_per_count, self.invert_y),
                self.sampled_turn,
            ),
            at_ns: now_ns,
            oldest_event_ns: oldest,
            newest_event_ns: newest,
        };
        self.latched
    }

    /// The last [`LookLatch::latch`].
    pub fn latched(&self) -> LatchedView {
        self.latched
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_platform::DeviceId;

    fn mouse(t_ns: u64, dx: f32, dy: f32) -> RawInputEvent {
        RawInputEvent {
            device: DeviceId::MOUSE,
            t_ns,
            kind: RawInputKind::MouseMove { dx, dy },
        }
    }

    #[test]
    fn views_wrap_and_clamp() {
        let v = turned(ViewAngles::default(), (4.0, 0.0), 1.0, false);
        assert!((v.yaw - (TAU - 4.0)).abs() < 1e-5, "{v:?}");
        let v = turned(ViewAngles::default(), (0.0, 10.0), 1.0, false);
        assert_eq!(v.pitch, -FRAC_PI_2, "mouse down looks down");
        let v = turned(ViewAngles::default(), (0.0, 10.0), 1.0, true);
        assert_eq!(v.pitch, FRAC_PI_2);
    }

    /// Yaw 0 looks along -Z and -90 degrees along +X, as gameplay and aim assist read it, so a
    /// mouse moved right, or a turn right, looks from -Z towards +X.
    #[test]
    fn right_turns_right() {
        let mut latch = LookLatch::new(PlayerSlot(0), 0.01);
        latch.observe(&[mouse(10, 10.0, 0.0)], 20);
        latch.add_turn(0.1, 0.0);
        let yaw = latch.cut().yaw;
        let (x, z) = (-yaw.sin(), -yaw.cos());
        assert!(x > 0.19 && z < -0.9, "looks along ({x}, {z})");
    }

    #[test]
    fn disabled_latch_shows_only_sampled_motion() {
        let mut latch = LookLatch::new(PlayerSlot(0), 0.01);
        latch.enabled = false;
        latch.observe(&[mouse(10, 5.0, 0.0)], 20);
        let view = latch.latch(&[mouse(30, 100.0, 0.0)], 40);
        assert!((view.view.yaw + 0.05).abs() < 1e-6);
        assert_eq!(view.newest_event_ns, Some(10));
    }

    #[test]
    fn added_turn_shows_at_the_latch_and_joins_the_cut() {
        let mut latch = LookLatch::new(PlayerSlot(0), 0.01);
        latch.observe(&[mouse(10, 5.0, 0.0)], 20);
        latch.add_turn(0.2, 0.1);
        let shown = latch.latch(&[], 30).view;
        assert!((shown.yaw + 0.25).abs() < 1e-6 && (shown.pitch - 0.1).abs() < 1e-6);
        assert_eq!(latch.cut(), shown);
        assert_eq!(latch.latch(&[], 40).view, shown, "the cut used the turn up");
    }
}
