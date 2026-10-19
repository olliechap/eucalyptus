//! IK: an analytic two-bone solver, and foot IK with pelvis adjustment, a sole clamp and a
//! narrow support.
//!
//! Solvers are pure: ground heights arrive precomputed in [`IkCtx`] (gathered from physics
//! before the IK pass), so a solve never calls physics and never allocates.

use euc_ecs::Component;
use euc_math::{Quat, Transform, Vec3, WorldPos};

use crate::math::{qfrom_to, qmul, qnorm, vfinite};
use crate::pose::Placement;
use crate::{AnimError, BoneFlag, Pose, Skeleton};

/// Ground under a foot, in the character's model space (Y up, feet at y = 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundHit {
    pub height: f32,
    pub normal: Vec3,
}

/// What a solver reads besides the pose and the goal.
#[derive(Clone, Copy, Debug)]
pub struct IkCtx<'a> {
    pub skeleton: &'a Skeleton,
    /// Ground hits, one per foot probe, gathered before the solve.
    pub ground: &'a [Option<GroundHit>],
}

/// A chain goal in model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IkGoal {
    /// Root, middle and end joints, such as thigh, calf and foot.
    pub chain: [u16; 3],
    pub target: Vec3,
    /// Direction the middle joint bends toward when the chain is straight (model space).
    pub pole: Vec3,
    /// 0 leaves the pose alone, 1 reaches the target.
    pub weight: f32,
}

/// An IK solver.
pub trait IkSolver: Send + Sync {
    fn name(&self) -> &'static str;
    fn solve(&self, pose: &mut Pose, goal: &IkGoal, ctx: &IkCtx) -> Result<(), AnimError>;
}

/// Analytic two-bone IK (law of cosines). An unreachable target straightens the chain toward
/// it, stopping `eps` short of full extension.
#[derive(Clone, Copy, Debug, Default)]
pub struct TwoBoneIk;

/// How far short of full extension the solver stops, in metres.
const EXTENSION_EPS: f32 = 1e-4;

impl IkSolver for TwoBoneIk {
    fn name(&self) -> &'static str {
        "two_bone"
    }

    fn solve(&self, pose: &mut Pose, goal: &IkGoal, ctx: &IkCtx) -> Result<(), AnimError> {
        let [a, b, c] = goal.chain;
        let n = pose.len().min(ctx.skeleton.len());
        if [a, b, c].iter().any(|j| *j as usize >= n) {
            return Err(AnimError::Ik("chain joint out of range".into()));
        }
        if ctx.skeleton.parent(b) != Some(a) || ctx.skeleton.parent(c) != Some(b) {
            return Err(AnimError::Ik(
                "chain joints are not parent and child".into(),
            ));
        }
        if !vfinite(goal.target) || !goal.weight.is_finite() {
            return Err(AnimError::IkDiverged);
        }
        let w = goal.weight.clamp(0.0, 1.0);
        if w <= 0.0 {
            return Ok(());
        }
        let ga = global(pose, ctx.skeleton, a);
        let gb = compose_child(&ga, &pose.local(b as usize));
        let gc = compose_child(&gb, &pose.local(c as usize));
        let (pa, pb, pc) = (ga.translation, gb.translation, gc.translation);
        let t = pc.lerp(goal.target, w);
        let lab = (pb - pa).length();
        let lcb = (pb - pc).length();
        if lab < 1e-6 || lcb < 1e-6 {
            return Err(AnimError::Ik("chain has a zero-length bone".into()));
        }
        let lat = (t - pa)
            .length()
            .clamp(EXTENSION_EPS, lab + lcb - EXTENSION_EPS);
        let unit = |v: Vec3| v.normalize_or_zero();
        let angle = |x: Vec3, y: Vec3| unit(x).dot(unit(y)).clamp(-1.0, 1.0).acos();
        let ac_ab_0 = angle(pc - pa, pb - pa);
        let ba_bc_0 = angle(pa - pb, pc - pb);
        let ac_at_0 = angle(pc - pa, t - pa);
        let cos = |num: f32, den: f32| (num / den).clamp(-1.0, 1.0).acos();
        let ac_ab_1 = cos(lcb * lcb - lab * lab - lat * lat, -2.0 * lab * lat);
        let ba_bc_1 = cos(lat * lat - lab * lab - lcb * lcb, -2.0 * lab * lcb);
        let mut axis0 = (pc - pa).cross(pb - pa);
        if axis0.length() < 1e-6 {
            axis0 = (pc - pa).cross(goal.pole);
        }
        if axis0.length() < 1e-6 {
            axis0 = (pc - pa).cross(Vec3::X);
        }
        let axis0 = unit(axis0);
        let mut axis1 = (pc - pa).cross(t - pa);
        if axis1.length() < 1e-9 {
            axis1 = axis0;
        }
        let axis1 = unit(axis1);
        let local_axis = |g: Quat, v: Vec3| g.inverse().rotate(v);
        let r0 = Quat::from_axis_angle(local_axis(ga.rotation, axis0), ac_ab_1 - ac_ab_0);
        let r1 = Quat::from_axis_angle(local_axis(gb.rotation, axis0), ba_bc_1 - ba_bc_0);
        let r2 = Quat::from_axis_angle(local_axis(ga.rotation, axis1), ac_at_0);
        let ra = qnorm(qmul(pose.rotation[a as usize], qmul(r2, r0)));
        let rb = qnorm(qmul(pose.rotation[b as usize], r1));
        if !(ra.x.is_finite() && ra.w.is_finite() && rb.x.is_finite() && rb.w.is_finite()) {
            return Err(AnimError::IkDiverged);
        }
        pose.rotation[a as usize] = ra;
        pose.rotation[b as usize] = rb;
        pose.flags[a as usize] = BoneFlag::Ik;
        pose.flags[b as usize] = BoneFlag::Ik;
        Ok(())
    }
}

/// Model-space transform of `joint`, walking up its parents.
pub(crate) fn global(pose: &Pose, skeleton: &Skeleton, joint: u16) -> Transform {
    let mut g = pose.local(joint as usize);
    let mut at = skeleton.parent(joint);
    let mut steps = 0;
    while let Some(p) = at {
        g = compose_child(&pose.local(p as usize), &g);
        at = skeleton.parent(p);
        steps += 1;
        if steps > skeleton.len() {
            break;
        }
    }
    compose_child(&skeleton.origin, &g)
}

fn compose_child(parent: &Transform, child: &Transform) -> Transform {
    crate::math::compose(parent, child)
}

/// One leg for foot IK: hip, knee and ankle joints, and the ball of the foot when the rig
/// names one ([`FootIk::with_balls`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LegChain {
    pub hip: u16,
    pub knee: u16,
    pub ankle: u16,
    /// A joint under the ankle at the ball of the foot. With it the sole clamp and a support
    /// hold the front of the foot as well as the ankle.
    pub ball: Option<u16>,
}

/// Keeps a planted sole out of the ground foot IK found under it. Foot IK keeps each foot at
/// the clip's height over the ground, so where a clip, or a blend of two, has a toe or a heel
/// below its floor, the foot goes into the ground; this lifts it until the ball of the foot and
/// the ankle are each at least this high over the ground. Heights are metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoleClamp {
    /// Lowest the ball joint goes; 0 puts it on the ground. Needs ball joints.
    pub ball: f32,
    /// Lowest the ankle goes; the heel is under it.
    pub ankle: f32,
    /// Most a foot is lifted.
    pub max_lift: f32,
    /// How fast a lift follows, in metres per second; 0 snaps.
    pub lift_speed: f32,
}

impl Default for SoleClamp {
    /// The ball on the ground and the ankle at least 7 cm up, as a human rig stands; lifts of
    /// up to 12 cm, following at 3 m/s.
    fn default() -> Self {
        Self {
            ball: 0.0,
            ankle: 0.07,
            max_lift: 0.12,
            lift_speed: 3.0,
        }
    }
}

/// A narrow support the feet stay on, such as a beam or a ledge: a line along its top and how
/// far either side of it the feet may go, in world space. Each foot moves across the line until
/// its ankle and its ball are within `half_width`, and its probe looks for the ground there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootSupport {
    /// A point on the line.
    pub point: WorldPos,
    /// The line's direction; only its level part counts.
    pub along: Vec3,
    /// How far either side of the line the feet may go, metres. A game keeps its own margin
    /// inside the support's edge by passing less than the support's half width.
    pub half_width: f32,
}

impl FootSupport {
    pub fn new(point: WorldPos, along: Vec3, half_width: f32) -> Self {
        Self {
            point,
            along,
            half_width,
        }
    }

    /// The level unit direction across the line, or zero when `along` is vertical.
    pub fn across(&self) -> Vec3 {
        let a = Vec3::new(self.along.x, 0.0, self.along.z).normalize_or_zero();
        Vec3::new(-a.z, 0.0, a.x)
    }
}

/// Foot IK tuning. Distances are metres. The defaults leave the sole clamp off, and the
/// support's ease matters only when a game sets a [`FootSupport`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootIkSettings {
    /// Probes start this far above the animated ankle.
    pub probe_up: f32,
    /// And reach this far below the capsule's feet.
    pub probe_down: f32,
    /// Highest a foot is raised onto a step.
    pub max_raise: f32,
    /// Lowest a foot or the pelvis drops into a dip.
    pub max_drop: f32,
    /// How fast offsets follow the ground, in metres per second; 0 snaps.
    pub follow_speed: f32,
    /// Tilts feet to the ground normal, at most this many radians.
    pub max_tilt: f32,
    /// Direction knees bend toward when a leg is straight (model space; the rig's forward).
    pub knee_forward: Vec3,
    /// Keeps each sole out of the ground; `None` keeps the clip's height over it.
    pub sole: Option<SoleClamp>,
    /// Seconds the feet take to come in over a [`FootSupport`], and to go back to the clip's
    /// stance after one; 0 snaps.
    pub support_ease_s: f32,
}

impl Default for FootIkSettings {
    fn default() -> Self {
        Self {
            probe_up: 0.5,
            probe_down: 0.5,
            max_raise: 0.45,
            max_drop: 0.45,
            follow_speed: 3.0,
            max_tilt: 0.5,
            knee_forward: Vec3::Z,
            sole: None,
            support_ease_s: 0.2,
        }
    }
}

/// A downward ray in world space for one foot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootProbe {
    pub origin: WorldPos,
    pub max_dist: f32,
}

/// Feet planted on uneven ground: two legs, a pelvis, settings, an optional narrow support and
/// what is carried between ticks.
#[derive(Clone, Debug, PartialEq)]
pub struct FootIk {
    pub pelvis: u16,
    pub legs: [LegChain; 2],
    pub settings: FootIkSettings,
    /// 0 turns ground following off (for example in the air), 1 is full.
    pub weight: f32,
    /// A narrow support to keep the feet on, which a game sets while the character stands on
    /// one and clears after. The feet come in over it, and go back to the clip's stance, over
    /// `settings.support_ease_s`, whatever `weight` is, so a jump off a beam does not snap them.
    pub support: Option<FootSupport>,
    /// Smoothed offsets carried between ticks: left foot, right foot, pelvis.
    pub offsets: [f32; 3],
    /// Each foot's lift out of the ground by the sole clamp, carried between ticks.
    pub lifts: [f32; 2],
    /// How far in over a support the feet are, 0 to 1, carried between ticks.
    pub support_weight: f32,
    /// The support the feet are on, kept while they ease back out after `support` clears.
    pub support_held: Option<FootSupport>,
}

impl Component for FootIk {}

/// What one foot IK pass did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FootIkReport {
    pub pelvis_offset: f32,
    pub foot_offsets: [f32; 2],
    /// Each foot's lift out of the ground by the sole clamp.
    pub lifts: [f32; 2],
    /// How far in over the support the feet are, 0 to 1.
    pub support_weight: f32,
    /// Model-space ankle targets.
    pub targets: [Vec3; 2],
}

/// A support in model space at its current weight.
#[derive(Clone, Copy, Debug)]
struct ModelSupport {
    centre: Vec3,
    across: Vec3,
    half: f32,
    weight: f32,
}

impl ModelSupport {
    fn new(support: &FootSupport, weight: f32, placement: Placement) -> Option<Self> {
        let across = placement
            .rotation
            .inverse()
            .rotate(support.across())
            .normalize_or_zero();
        let usable = weight > 0.0 && support.half_width.is_finite() && across.length() > 0.5;
        usable.then(|| Self {
            centre: placement.to_model(support.point),
            across,
            half: support.half_width.max(0.0),
            weight: weight.min(1.0),
        })
    }

    /// The move across the line that brings a foot with its ankle at `ankle` and its ball at
    /// `ball` within the half width, at the support's weight.
    fn shift(&self, ankle: Vec3, ball: Option<Vec3>) -> Vec3 {
        let off = |p: Vec3| (p - self.centre).dot(self.across);
        let (mut lo, mut hi) = (off(ankle), off(ankle));
        if let Some(b) = ball {
            lo = lo.min(off(b));
            hi = hi.max(off(b));
        }
        let d = if hi > self.half {
            self.half - hi
        } else if lo < -self.half {
            -self.half - lo
        } else {
            0.0
        };
        self.across * (d * self.weight)
    }
}

/// `value` moved toward `target` by at most `speed * dt`; a speed of 0 (or no `dt`) snaps.
fn follow(value: f32, target: f32, speed: f32, dt: f32) -> f32 {
    let step = if speed > 0.0 && dt > 0.0 {
        speed * dt
    } else {
        f32::INFINITY
    };
    let d = target - value;
    let out = if d.abs() <= step {
        target
    } else {
        value + d.signum() * step
    };
    if out.is_finite() {
        out
    } else {
        0.0
    }
}

impl FootIk {
    /// A rig from joint names: the pelvis, then hip, knee and ankle for each leg.
    pub fn from_names(
        skeleton: &Skeleton,
        pelvis: &str,
        left: [&str; 3],
        right: [&str; 3],
    ) -> Result<Self, AnimError> {
        let find = |n: &str| {
            skeleton
                .find(n)
                .ok_or_else(|| AnimError::Ik(format!("no joint named {n}")))
        };
        let leg = |names: [&str; 3]| -> Result<LegChain, AnimError> {
            let chain = LegChain {
                hip: find(names[0])?,
                knee: find(names[1])?,
                ankle: find(names[2])?,
                ball: None,
            };
            if skeleton.parent(chain.knee) != Some(chain.hip)
                || skeleton.parent(chain.ankle) != Some(chain.knee)
            {
                return Err(AnimError::Ik(format!("{names:?} is not a chain")));
            }
            Ok(chain)
        };
        Ok(Self {
            pelvis: find(pelvis)?,
            legs: [leg(left)?, leg(right)?],
            settings: FootIkSettings::default(),
            weight: 1.0,
            support: None,
            offsets: [0.0; 3],
            lifts: [0.0; 2],
            support_weight: 0.0,
            support_held: None,
        })
    }

    /// Names the ball of each foot, left then right: a joint under that leg's ankle.
    pub fn with_balls(mut self, skeleton: &Skeleton, balls: [&str; 2]) -> Result<Self, AnimError> {
        for (leg, name) in self.legs.iter_mut().zip(balls) {
            let ball = skeleton
                .find(name)
                .ok_or_else(|| AnimError::Ik(format!("no joint named {name}")))?;
            let mut at = skeleton.parent(ball);
            let mut steps = 0;
            while at.is_some_and(|j| j != leg.ankle) && steps <= skeleton.len() {
                at = at.and_then(|j| skeleton.parent(j));
                steps += 1;
            }
            if at != Some(leg.ankle) {
                return Err(AnimError::Ik(format!("{name} is not under the ankle")));
            }
            leg.ball = Some(ball);
        }
        Ok(self)
    }

    /// The support the feet are on or easing off, at its current weight, in model space.
    fn model_support(&self, placement: Placement) -> Option<ModelSupport> {
        let support = self.support.or(self.support_held)?;
        ModelSupport::new(&support, self.support_weight, placement)
    }

    /// Model-space position of `leg`'s ball, if it has one in the pose.
    fn ball_of(pose: &Pose, skeleton: &Skeleton, leg: &LegChain) -> Option<Vec3> {
        let ball = leg.ball.filter(|b| (*b as usize) < pose.len())?;
        Some(global(pose, skeleton, ball).translation)
    }

    /// The two foot probes for a pose placed in the world. On a support each probe looks
    /// under where the support brings the ankle.
    pub fn probes(&self, pose: &Pose, skeleton: &Skeleton, placement: Placement) -> [FootProbe; 2] {
        let support = self.model_support(placement);
        std::array::from_fn(|i| {
            let leg = &self.legs[i];
            let mut ankle = global(pose, skeleton, leg.ankle).translation;
            if let Some(s) = support {
                ankle = ankle + s.shift(ankle, Self::ball_of(pose, skeleton, leg));
            }
            let top = Vec3::new(ankle.x, ankle.y.max(0.0) + self.settings.probe_up, ankle.z);
            FootProbe {
                origin: placement.to_world(top),
                max_dist: top.y + self.settings.probe_down,
            }
        })
    }

    /// A world-space hit as a model-space [`GroundHit`].
    pub fn ground_hit(placement: Placement, position: WorldPos, normal: Vec3) -> GroundHit {
        GroundHit {
            height: placement.to_model(position).y,
            normal: placement
                .rotation
                .inverse()
                .rotate(normal)
                .normalize_or_zero(),
        }
    }

    /// Moves the support's weight one tick toward its support, or toward none.
    fn ease_support(&mut self, dt_s: f32) {
        let ease = self.settings.support_ease_s;
        let step = if ease > 0.0 && ease.is_finite() {
            dt_s.max(0.0) / ease
        } else {
            1.0
        };
        let w = if self.support_weight.is_finite() {
            self.support_weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if let Some(s) = self.support {
            self.support_held = Some(s);
            self.support_weight = (w + step).min(1.0);
        } else {
            self.support_weight = (w - step).max(0.0);
            if self.support_weight == 0.0 {
                self.support_held = None;
            }
        }
    }

    /// Plants the feet on `ground` (one hit per leg, `None` where a probe found nothing),
    /// lowering the pelvis so the lower foot can reach. Offsets move toward their targets at
    /// `follow_speed` over `dt_s`. On a [`FootSupport`] each foot comes in across it, and with a
    /// [`SoleClamp`] a foot whose ball or ankle is under its floor lifts out of the ground.
    /// `placement` is where the pose stands in the world, for the support.
    pub fn solve(
        &mut self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        placement: Placement,
        ground: &[Option<GroundHit>; 2],
        dt_s: f32,
    ) -> Result<FootIkReport, AnimError> {
        let s = self.settings;
        let w = if self.weight.is_finite() {
            self.weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Target offsets: how far each foot's ground is from the capsule's floor.
        let mut want = [0.0f32; 3];
        let mut found = [false; 2];
        for i in 0..2 {
            if let Some(hit) = ground[i] {
                if hit.height.is_finite() {
                    want[i] = hit.height.clamp(-s.max_drop, s.max_raise) * w;
                    found[i] = true;
                }
            }
        }
        want[2] = want[0].min(want[1]).min(0.0).max(-s.max_drop);
        for (o, t) in self.offsets.iter_mut().zip(want) {
            *o = follow(*o, t, s.follow_speed, dt_s);
        }
        self.ease_support(dt_s);
        let support = self.model_support(placement);
        let report_offsets = self.offsets;
        // Pelvis down (or up) in model space, written in its parent's space.
        let pelvis = self.pelvis as usize;
        if report_offsets[2] != 0.0 && pelvis < pose.len() {
            let parent = match skeleton.parent(self.pelvis) {
                Some(p) => global(pose, skeleton, p),
                None => skeleton.origin,
            };
            let model = Vec3::new(0.0, report_offsets[2], 0.0);
            let local = parent.rotation.inverse().rotate(model);
            let inv = |v: f32| if v.abs() > 1e-8 { 1.0 / v } else { 0.0 };
            let local = Vec3::new(
                local.x * inv(parent.scale.x),
                local.y * inv(parent.scale.y),
                local.z * inv(parent.scale.z),
            );
            pose.translation[pelvis] = pose.translation[pelvis] + local;
            pose.flags[pelvis] = BoneFlag::Ik;
        }
        let mut report = FootIkReport {
            pelvis_offset: report_offsets[2],
            foot_offsets: [report_offsets[0], report_offsets[1]],
            lifts: [0.0; 2],
            support_weight: support.map_or(0.0, |s| s.weight),
            targets: [Vec3::ZERO; 2],
        };
        let ctx = IkCtx {
            skeleton,
            ground: ground.as_slice(),
        };
        for (i, leg) in self.legs.iter().enumerate() {
            // The animated ankle before the pelvis moved, raised by the ground offset.
            let ankle_before = global(pose, skeleton, leg.ankle);
            let anim = ankle_before.translation - Vec3::new(0.0, report_offsets[2], 0.0);
            let mut target = Vec3::new(anim.x, anim.y + report_offsets[i], anim.z);
            let foot_rotation = ankle_before.rotation;
            // Keep the foot's model-space rotation, tilted toward the ground normal.
            let mut want_rot = foot_rotation;
            let mut tilted = false;
            if let Some(hit) = ground[i] {
                let flat = hit.normal.y > 1.0 - 1e-6;
                if s.max_tilt > 0.0 && w > 0.0 && vfinite(hit.normal) && hit.normal.y > 0.1 && !flat
                {
                    tilted = true;
                    let tilt = qfrom_to(Vec3::UP, hit.normal);
                    let limited = crate::math::slerp(Quat::IDENTITY, tilt, w);
                    let angle = 2.0 * limited.w.clamp(-1.0, 1.0).acos();
                    let limited = if angle > s.max_tilt {
                        crate::math::slerp(Quat::IDENTITY, limited, s.max_tilt / angle)
                    } else {
                        limited
                    };
                    want_rot = qnorm(qmul(limited, foot_rotation));
                }
            }
            // Where the ball ends up for an ankle at `at`: it turns with the foot.
            let ball_rel = Self::ball_of(pose, skeleton, leg)
                .map(|b| foot_rotation.inverse().rotate(b - ankle_before.translation));
            let ball_at = |at: Vec3| ball_rel.map(|r| at + want_rot.rotate(r));
            if let Some(sup) = support {
                target = target + sup.shift(target, ball_at(target));
            }
            // Out of the ground the probe found: the ball and the ankle over their floors.
            let lift = match s.sole {
                Some(sole) if found[i] && w > 0.0 => {
                    let floor = report_offsets[i];
                    let mut need = floor + sole.ankle - target.y;
                    if let Some(b) = ball_at(target) {
                        need = need.max(floor + sole.ball - b.y);
                    }
                    need.clamp(0.0, sole.max_lift.max(0.0)) * w
                }
                _ => 0.0,
            };
            let speed = s.sole.map_or(0.0, |sole| sole.lift_speed);
            self.lifts[i] = follow(self.lifts[i], lift, speed, dt_s);
            if s.sole.is_none() {
                self.lifts[i] = 0.0;
            }
            target.y += self.lifts[i];
            report.lifts[i] = self.lifts[i];
            report.targets[i] = target;
            let moved = (target - ankle_before.translation).length() > 1e-6;
            if moved {
                TwoBoneIk.solve(
                    pose,
                    &IkGoal {
                        chain: [leg.hip, leg.knee, leg.ankle],
                        target,
                        pole: s.knee_forward,
                        weight: 1.0,
                    },
                    &ctx,
                )?;
            }
            if moved || tilted {
                let knee = global(pose, skeleton, leg.knee);
                let ankle = leg.ankle as usize;
                pose.rotation[ankle] = qnorm(qmul(knee.rotation.inverse(), want_rot));
                pose.flags[ankle] = BoneFlag::Ik;
            }
        }
        Ok(report)
    }
}
