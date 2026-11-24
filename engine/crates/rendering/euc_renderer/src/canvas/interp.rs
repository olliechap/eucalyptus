//! Tick interpolation for 2D entities (REND-29).
//!
//! A 2D game moves its entities once a tick and draws several canvas frames a tick. A
//! [`TickPose2d`] keeps an entity's pose at the start of the current tick beside its current
//! one, and [`TickPose2d::drawn`] blends them at the frame's alpha, so a sprite moves every
//! frame instead of every tick. The rules are the 3D path's (`euc_physics`' tick
//! interpolation, REND-17), for a pose on the canvas's plane:
//!
//! - **Record** as each tick begins, before anything moves: [`TickPose2d::record`] for one
//!   pose, [`TickRecorder2d::record`] for every [`TickPose2d`] component of an ECS world.
//! - **Alpha.** The clock's `TickClock::alpha()`, held at 1 from a frame that ran fewer ticks
//!   than were due until a tick runs again, so a paused game holds still: [`TickAlphaHold`]
//!   does that for a lean 2D client, which links no physics. A client that also runs
//!   `euc_physics::TickInterpolationPlugin` passes its `TickAlpha` instead, so 2D and 3D share
//!   one alpha.
//! - **Exact endpoints.** At alpha 1 or above the drawn pose is the current one bit for bit,
//!   so the canvas draws today's pixels; at 0 or below it is the previous one.
//! - **Discontinuities say so.** A teleport or respawn calls [`TickPose2d::snap`] after the
//!   move, and the current pose is drawn until the next record; a correction that the entity
//!   should keep moving through calls [`TickPose2d::shift`]. There is no distance heuristic.
//!
//! Positions are in whatever unit the game simulates in (metres, tiles or canvas pixels); the
//! game turns the drawn pose into canvas pixels as it turns the current one, so the blend
//! happens before any rounding to the pixel grid. Rotation is in radians from +x toward +y,
//! the canvas's convention ([`CanvasQuad::rotated`](super::CanvasQuad::rotated)), and blends
//! the short way round. This is presentation only: the simulation never reads a drawn pose,
//! and the previous pose is in no save or state hash unless the game puts it there.

use std::f32::consts::{PI, TAU};

use euc_ecs::{Component, QueryState, World};
use euc_math::Vec2;

/// A pose on the canvas's plane: a position and a rotation in radians from +x toward +y.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose2d {
    pub position: Vec2,
    pub rotation: f32,
}

impl Pose2d {
    pub fn new(position: Vec2, rotation: f32) -> Self {
        Self { position, rotation }
    }

    /// At `position`, unturned.
    pub fn at(position: Vec2) -> Self {
        Self::new(position, 0.0)
    }
}

/// A 2D entity's pose now and at the start of the current tick, for drawing between ticks.
/// It is a component, so an ECS game keeps it on its entities and records them all with
/// [`TickRecorder2d`]; a game with its own entity storage keeps one per entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TickPose2d {
    previous: Pose2d,
    current: Pose2d,
    teleport: bool,
}

impl Component for TickPose2d {}

impl TickPose2d {
    /// Tracked from `pose`, with no motion until it moves.
    pub fn new(pose: Pose2d) -> Self {
        Self {
            previous: pose,
            current: pose,
            teleport: false,
        }
    }

    /// Call as a tick begins, before anything moves the entity: the current pose becomes the
    /// previous one and a snap ends.
    pub fn record(&mut self) {
        self.previous = self.current;
        self.teleport = false;
    }

    /// The simulation's pose: what the tick moved the entity to.
    pub fn current(&self) -> Pose2d {
        self.current
    }

    /// The pose at the start of the current tick.
    pub fn previous(&self) -> Pose2d {
        self.previous
    }

    /// Whether a snap holds the drawn pose at the current one until the next record.
    pub fn snapped(&self) -> bool {
        self.teleport
    }

    /// Moves the entity: inside a tick, after the record.
    pub fn set(&mut self, pose: Pose2d) {
        self.current = pose;
    }

    /// Moves the position and keeps the rotation.
    pub fn set_position(&mut self, position: Vec2) {
        self.current.position = position;
    }

    /// Marks a discontinuity (a teleport, a respawn): the current pose is drawn, with no
    /// blend, until the next record. Call it after the move.
    pub fn snap(&mut self) {
        self.teleport = true;
    }

    /// [`set`](Self::set) and [`snap`](Self::snap) in one call.
    pub fn snap_to(&mut self, pose: Pose2d) {
        self.set(pose);
        self.snap();
    }

    /// Moves the current pose by a correction made outside a tick, and the previous pose with
    /// it, so the entity is drawn moving along the same segment, displaced.
    pub fn shift(&mut self, by: Vec2) {
        self.current.position += by;
        self.previous.position += by;
    }

    /// The pose to draw at `alpha`: the position lerped and the rotation turned the short way
    /// from the previous pose to the current one. Exactly the current pose at alpha 1 or above,
    /// not a number, after a snap, or when the entity has not moved; exactly the previous pose
    /// at 0 or below.
    pub fn drawn(&self, alpha: f32) -> Pose2d {
        let (a, b) = (self.previous, self.current);
        if alpha >= 1.0 || alpha.is_nan() || self.teleport || a == b {
            return b;
        }
        if alpha <= 0.0 {
            return a;
        }
        let rotation = if a.rotation == b.rotation {
            b.rotation
        } else {
            a.rotation + short_turn(b.rotation - a.rotation) * alpha
        };
        Pose2d {
            position: Vec2::new(
                a.position.x + (b.position.x - a.position.x) * alpha,
                a.position.y + (b.position.y - a.position.y) * alpha,
            ),
            rotation,
        }
    }
}

/// `turn` brought into `[-π, π]`, the short way to the same heading. A turn that is not
/// finite counts as none.
fn short_turn(turn: f32) -> f32 {
    if !turn.is_finite() {
        return 0.0;
    }
    let t = (turn + PI).rem_euclid(TAU) - PI;
    // `rem_euclid` can round up to TAU itself.
    if t > PI {
        t - TAU
    } else {
        t
    }
}

/// Records every [`TickPose2d`] of an ECS world as a tick begins, keeping its query across
/// ticks so a steady tick allocates nothing.
#[derive(Default)]
pub struct TickRecorder2d {
    query: Option<QueryState<&'static mut TickPose2d>>,
}

impl std::fmt::Debug for TickRecorder2d {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TickRecorder2d").finish_non_exhaustive()
    }
}

impl TickRecorder2d {
    pub fn new() -> Self {
        Self::default()
    }

    /// [`TickPose2d::record`] for every entity that has one. Call it as each tick begins.
    pub fn record(&mut self, world: &mut World) {
        let query = self.query.get_or_insert_with(|| QueryState::new(world));
        for pose in query.iter_mut(world) {
            pose.record();
        }
    }
}

/// The alpha a lean 2D client draws with: the clock's, held at 1 from a frame that ran fewer
/// ticks than were due (the studio's Play paused or stepping) until a tick runs again, so a
/// paused game shows its newest tick and holds still while its clock runs on. The same rule
/// as `euc_physics::publish_tick_alpha`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickAlphaHold {
    held: bool,
}

impl TickAlphaHold {
    pub fn new() -> Self {
        Self::default()
    }

    /// The frame's alpha, after its ticks: `clock_alpha` is `TickClock::alpha()`, `ticks_ran`
    /// the ticks the game ran this frame and `ticks_due` the ticks the clock made due. In
    /// `[0, 1]`; a clock alpha that is not finite gives 1.
    pub fn alpha(&mut self, clock_alpha: f32, ticks_ran: u32, ticks_due: u32) -> f32 {
        self.held = ticks_ran < ticks_due || (self.held && ticks_ran == 0);
        if self.held || !clock_alpha.is_finite() {
            1.0
        } else {
            clock_alpha.clamp(0.0, 1.0)
        }
    }

    /// Whether the alpha is held at 1.
    pub fn held(&self) -> bool {
        self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(p: Pose2d) -> [u32; 3] {
        [
            p.position.x.to_bits(),
            p.position.y.to_bits(),
            p.rotation.to_bits(),
        ]
    }

    /// A small seeded generator, so the poses are the same on every run.
    struct Lcg(u64);

    impl Lcg {
        fn f32(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }
    }

    #[test]
    fn the_endpoints_are_exact() {
        let mut rng = Lcg(29);
        for i in 0..256 {
            let mut pose = TickPose2d::new(Pose2d::new(
                Vec2::new(rng.f32() * 4096.0 - 2048.0, rng.f32() * 4096.0 - 2048.0),
                rng.f32() * TAU - PI,
            ));
            pose.record();
            let to = Pose2d::new(
                pose.current().position + Vec2::new(rng.f32() * 64.0, -rng.f32() * 64.0),
                rng.f32() * 20.0 - 10.0,
            );
            pose.set(to);
            for alpha in [1.0, 1.5, f32::INFINITY, f32::NAN] {
                assert_eq!(bits(pose.drawn(alpha)), bits(to), "pose {i}, alpha {alpha}");
            }
            for alpha in [0.0, -0.0, -1.0, f32::NEG_INFINITY] {
                assert_eq!(
                    bits(pose.drawn(alpha)),
                    bits(pose.previous()),
                    "pose {i}, alpha {alpha}"
                );
            }
        }
    }

    /// The canvas pixel a game draws a position at: whole pixels, as `SpriteSheet::quad`
    /// takes them.
    fn pixel(p: Vec2) -> [i32; 2] {
        [p.x.round() as i32, p.y.round() as i32]
    }

    /// A hand-stepped 2D loop at a 60 Hz tick and `fps` frames a second: a sprite moves `step`
    /// canvas pixels a tick along x, and each frame's drawn pixel is returned. Without
    /// `interpolate` the current pose is drawn, as before REND-29.
    fn run(fps: f64, frames: u32, step: f32, interpolate: bool) -> Vec<[i32; 2]> {
        let mut clock = euc_kernel::TickClock::new(60).unwrap();
        let mut pose = TickPose2d::new(Pose2d::at(Vec2::new(8.0, 20.0)));
        let mut hold = TickAlphaHold::new();
        let mut out = Vec::new();
        for _ in 0..frames {
            let due = clock.advance(1.0 / fps);
            for _ in 0..due {
                pose.record();
                pose.set_position(pose.current().position + Vec2::new(step, 0.0));
            }
            let alpha = if interpolate {
                hold.alpha(clock.alpha(), due, due)
            } else {
                1.0
            };
            out.push(pixel(pose.drawn(alpha).position));
        }
        out
    }

    #[test]
    fn a_sprite_at_constant_speed_is_drawn_evenly_spaced() {
        // Four pixels a tick at 240 frames a second: one pixel every frame.
        let drawn = run(240.0, 480, 4.0, true);
        for (i, w) in drawn[8..].windows(2).enumerate() {
            assert_eq!(w[1][0] - w[0][0], 1, "frame {i}: {w:?}");
            assert_eq!(w[1][1], 20);
        }
        // Without it, three frames in four stand still and the fourth jumps four pixels.
        let stairs = run(240.0, 480, 4.0, false);
        let jumps = stairs[8..].windows(2).filter(|w| w[1] != w[0]).count();
        let still = stairs[8..].windows(2).count() - jumps;
        assert!(
            still >= 3 * jumps - 3 && jumps > 100,
            "{still} still, {jumps} jumps"
        );
        // At 30 frames a second, two ticks a frame, it moves eight pixels a frame.
        let slow = run(30.0, 60, 4.0, true);
        for w in slow[4..].windows(2) {
            assert_eq!(w[1][0] - w[0][0], 8);
        }
    }

    #[test]
    fn alpha_one_draws_todays_pixels() {
        let order = super::super::DirectionOrder::DOWN_CCW;
        let sheet = super::super::SpriteSheet::new(
            super::super::CanvasTexture(1),
            [48, 64],
            [16, 8],
            4,
            order,
            [8, 7],
        )
        .unwrap();
        let mut pose = TickPose2d::new(Pose2d::new(Vec2::new(40.3, 17.6), 0.4));
        pose.record();
        pose.set(Pose2d::new(Vec2::new(47.9, 12.2), -0.3));
        let quad = |p: Pose2d| {
            let heading = [p.rotation.cos(), p.rotation.sin()];
            sheet
                .quad(1, sheet.direction_for(heading), 2, pixel(p.position))
                .rotated(p.rotation)
        };
        assert_eq!(quad(pose.drawn(1.0)), quad(pose.current()));
        assert_eq!(quad(pose.drawn(0.0)), quad(pose.previous()));
        assert_ne!(quad(pose.drawn(0.5)), quad(pose.current()));
    }

    #[test]
    fn rotation_turns_the_short_way() {
        let mut pose = TickPose2d::new(Pose2d::new(Vec2::ZERO, 3.0));
        pose.record();
        pose.set(Pose2d::new(Vec2::ZERO, -3.0));
        // From 3 to -3 is 0.283 the short way, through π, not 6 back through 0.
        let half = pose.drawn(0.5).rotation;
        assert!((half - (3.0 + (TAU - 6.0) / 2.0)).abs() < 1e-5, "{half}");
        // Several turns at once count as their remainder.
        pose.record();
        pose.set(Pose2d::new(Vec2::ZERO, -3.0 + 4.0 * TAU + 0.5));
        let half = pose.drawn(0.5).rotation;
        // From -3, the last tick's heading, the turn is 0.5 the short way: halfway is 0.25.
        assert!((half - (-2.75)).abs() < 1e-4, "{half}");
        assert_eq!(short_turn(f32::NAN), 0.0);
        // A half turn either way is the same heading.
        assert!((short_turn(PI).abs() - PI).abs() < 1e-6);
        assert!((short_turn(-PI - 0.1) - (PI - 0.1)).abs() < 1e-5);
    }

    #[test]
    fn a_snap_draws_no_in_between_frame_and_a_shift_keeps_the_segment() {
        let mut pose = TickPose2d::new(Pose2d::at(Vec2::new(10.0, 0.0)));
        pose.record();
        pose.snap_to(Pose2d::at(Vec2::new(900.0, 40.0)));
        assert!(pose.snapped());
        for alpha in [0.0, 0.25, 0.5, 0.75] {
            assert_eq!(pose.drawn(alpha).position, Vec2::new(900.0, 40.0));
        }
        pose.record();
        assert!(!pose.snapped());
        pose.set_position(Vec2::new(904.0, 40.0));
        assert_eq!(pose.drawn(0.5).position, Vec2::new(902.0, 40.0));
        pose.shift(Vec2::new(0.0, 8.0));
        assert_eq!(pose.drawn(0.5).position, Vec2::new(902.0, 48.0));
        assert_eq!(pose.previous().position, Vec2::new(900.0, 48.0));
    }

    #[test]
    fn the_alpha_holds_while_paused() {
        let mut hold = TickAlphaHold::new();
        assert_eq!(hold.alpha(0.25, 1, 1), 0.25);
        assert_eq!(hold.alpha(0.5, 0, 0), 0.5);
        // Paused: a tick was due and none ran; held until one runs.
        assert_eq!(hold.alpha(0.75, 0, 1), 1.0);
        assert_eq!(hold.alpha(0.25, 0, 0), 1.0);
        assert!(hold.held());
        assert_eq!(hold.alpha(0.25, 1, 1), 0.25);
        assert!(!hold.held());
        assert_eq!(hold.alpha(f32::NAN, 1, 1), 1.0);
        assert_eq!(hold.alpha(7.0, 1, 1), 1.0);
        assert_eq!(hold.alpha(-7.0, 1, 1), 0.0);
    }

    #[test]
    fn the_recorder_records_every_component() {
        use euc_ecs::WorldDesc;
        let mut world = World::new(WorldDesc::default());
        let a = world.spawn();
        let b = world.spawn();
        world
            .insert(a, TickPose2d::new(Pose2d::at(Vec2::new(0.0, 0.0))))
            .unwrap();
        world
            .insert(b, TickPose2d::new(Pose2d::at(Vec2::new(5.0, 0.0))))
            .unwrap();
        let mut recorder = TickRecorder2d::new();
        for tick in 1..=3 {
            recorder.record(&mut world);
            for e in [a, b] {
                let pose = world.get_mut::<TickPose2d>(e).unwrap();
                let at = pose.current().position + Vec2::new(2.0, 0.0);
                pose.set_position(at);
            }
            let x = |e| world.get::<TickPose2d>(e).unwrap().drawn(0.5).position.x;
            assert_eq!(
                (x(a), x(b)),
                (2.0 * tick as f32 - 1.0, 2.0 * tick as f32 + 4.0)
            );
        }
        world.get_mut::<TickPose2d>(a).unwrap().snap();
        recorder.record(&mut world);
        assert!(!world.get::<TickPose2d>(a).unwrap().snapped());
    }
}
