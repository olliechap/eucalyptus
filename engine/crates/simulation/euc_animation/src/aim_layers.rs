//! Aiming driven by targets (ANIM-35): each arm holds a weapon's line on its own target, the
//! spine takes a share of the turn, the head looks, and the off hand keeps its grip.
//!
//! [`AimLayers`] is a component on a character with a [`Pose`] and an
//! [`AnimGraphInstance`]. The game sets the targets; `anim.aim` runs after `anim.evaluate` and
//! `anim.mounts` and before `anim.sockets` on every side, so a weapon in the hand follows the
//! aimed arm on the same tick. No aiming pose or clip is needed: the arm is placed from the
//! skeleton's proportions, so it holds still on its target while the legs run under it.
//!
//! For each character, in entity order:
//!
//! 1. Each arm's direction turns toward its target at up to [`ArmAim::turn_speed`]. It is held
//!    in world space, so a body that turns under it does not drag the aim.
//! 2. The spine turns by [`AimSpine::share`] of the raised arms' mean direction, within its
//!    limits. Two arms aiming to opposite sides leave it facing ahead.
//! 3. Each arm reaches along its direction, within [`ArmLimits`] of the chest, and the hand
//!    turns so the line from the muzzle runs through the target.
//! 4. The head looks ([`HeadLook`]), then the off hand takes its socket ([`AimLayers::hold`]).
//!
//! Raising, lowering and easing are state on the component. The joints' own rotations are put
//! back before the next `anim.evaluate`, so a character at a reduced rate blends between its
//! animation and not its aim.
//!
//! The pose is cosmetic unless a game hangs hit zones on it. A server and a client agree on it
//! only when both set the same targets on the same ticks.

use euc_ecs::{Component, Entity, QueryState, With, World};
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_physics::{PhysicsWorld, WorldTransform};

use crate::ik::global;
use crate::math::{qfrom_to, qnorm, slerp, vfinite};
use crate::pose::Placement;
use crate::{
    placement_of, AnimError, AnimGraphInstance, AnimStats, BoneFlag, HandIk, LookAt, Pose, Skeleton,
};

/// System name, after [`crate::MOUNTS`] and before [`crate::SOCKETS`].
pub const AIM: &str = "anim.aim";

/// How far off a target given as a direction is taken to be.
const FAR_M: f32 = 1000.0;
/// The nearest a target is aimed at past the hand; a nearer one is aimed at along the same line.
const PAST_HAND_M: f32 = 0.25;
/// How close to its target an arm's line must be for [`ArmAim::on_target`].
const ON_TARGET_RAD: f32 = 0.01;

/// What to aim or look at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AimTarget {
    /// Nothing: the arm lowers, the head returns to its animation.
    #[default]
    None,
    Point(WorldPos),
    /// A world direction, such as a stick's.
    Direction(Vec3),
    /// A point `offset` (world space) from an entity's `WorldTransform`, followed as it moves.
    Entity {
        entity: Entity,
        offset: Vec3,
    },
}

/// How far an arm turns from straight ahead of the chest, radians. Outward is the arm's own
/// side, so one set of limits fits both arms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmLimits {
    pub outward: f32,
    pub inward: f32,
    pub up: f32,
    pub down: f32,
}

impl Default for ArmLimits {
    /// 110 degrees outward, 55 inward, 80 up and 70 down.
    fn default() -> Self {
        Self {
            outward: 110f32.to_radians(),
            inward: 55f32.to_radians(),
            up: 80f32.to_radians(),
            down: 70f32.to_radians(),
        }
    }
}

/// How a hand holds what it aims, in the hand joint's own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimGrip {
    /// The way the barrel points.
    pub barrel: Vec3,
    /// The way the top of the weapon faces. It is kept as upright as the aim allows.
    pub top: Vec3,
    /// Where the barrel's line starts.
    pub muzzle: Vec3,
}

/// One arm that aims at its own target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmAim {
    pub target: AimTarget,
    pub grip: AimGrip,
    pub limits: ArmLimits,
    /// How straight the arm is, as a share of its length: 1 is locked straight.
    pub extension: f32,
    /// The way the elbow bends, in model space.
    pub elbow: Vec3,
    /// Seconds to raise the arm onto a target, and to lower it when there is none.
    pub raise_s: f32,
    pub lower_s: f32,
    /// Fastest the aim swings from one target to the next, radians per second.
    pub turn_speed: f32,
    /// How far past its limits a target may go before the arm lowers, radians; it rises again
    /// once the target is back within them. `None` holds the arm at its limit instead.
    pub release: Option<f32>,
    /// Upper arm, forearm and hand.
    chain: [u16; 3],
    /// Their model-space rest rotations.
    rest: [Quat; 3],
    /// The arm is on the model's right.
    right: bool,
    /// How far raised, 0 to 1, before easing.
    raised: f32,
    released: bool,
    /// The world direction held from the shoulder, unit length.
    held: Option<Vec3>,
    /// How far along it the arm aims.
    far: f32,
    /// The model-space point it aims at this tick.
    aimed: Option<Vec3>,
    /// Angle between the barrel's line and the target after the last solve.
    error: Option<f32>,
}

impl ArmAim {
    /// An arm by joint names (upper arm, forearm, hand), aiming at nothing.
    pub fn new(skeleton: &Skeleton, arm: [&str; 3], grip: AimGrip) -> Result<Self, AnimError> {
        let mut chain = [0; 3];
        for (slot, name) in chain.iter_mut().zip(arm) {
            *slot = find(skeleton, name)?;
        }
        if skeleton.parent(chain[1]) != Some(chain[0])
            || skeleton.parent(chain[2]) != Some(chain[1])
        {
            return Err(AnimError::Ik("arm joints are not parent and child".into()));
        }
        let level = grip.barrel.normalize_or_zero().cross(grip.top);
        if !vfinite(grip.muzzle) || !vfinite(level) || level.length() < 1e-3 {
            return Err(AnimError::Ik(
                "a grip needs a barrel and a top that are not in line".into(),
            ));
        }
        let rest = Pose::rest(skeleton);
        Ok(Self {
            target: AimTarget::None,
            grip,
            limits: ArmLimits::default(),
            extension: 0.92,
            elbow: Vec3::new(0.0, -1.0, 0.0),
            raise_s: 0.15,
            lower_s: 0.25,
            turn_speed: 15.0,
            release: Some(15f32.to_radians()),
            chain,
            rest: chain.map(|j| global(&rest, skeleton, j).rotation),
            right: false,
            raised: 0.0,
            released: false,
            held: None,
            far: FAR_M,
            aimed: None,
            error: None,
        })
    }

    /// How much of the aim is on the arm: 0 is its animation, 1 is fully raised.
    pub fn weight(&self) -> f32 {
        self.raised * self.raised * (3.0 - 2.0 * self.raised)
    }

    /// The arm is fully raised and its line runs through the target: a shot now goes where the
    /// arm points.
    pub fn on_target(&self) -> bool {
        self.raised >= 1.0 && self.error.is_some_and(|e| e <= ON_TARGET_RAD)
    }

    /// The angle in radians between the barrel's line and the target, or `None` without one.
    pub fn error(&self) -> Option<f32> {
        self.error
    }
}

/// The part of the aim the spine takes.
#[derive(Clone, Debug, PartialEq)]
pub struct AimSpine {
    /// The share of the arms' turn the spine makes, 0 to 1.
    pub share: f32,
    /// Most it turns to either side, and up or down, radians.
    pub max_yaw: f32,
    pub max_pitch: f32,
    /// Parent first, each with its share of the spine's turn.
    joints: Vec<(u16, f32)>,
}

impl AimSpine {
    /// Turns `joints`, hips to chest, sharing the turn out evenly: half of the arms' turn, up
    /// to 50 degrees to the side and 25 up or down.
    pub fn new(skeleton: &Skeleton, joints: &[&str]) -> Result<Self, AnimError> {
        let mut list = Vec::with_capacity(joints.len());
        for name in joints {
            list.push((find(skeleton, name)?, 1.0 / joints.len() as f32));
        }
        // A joint comes after its parents in a skeleton.
        if list.is_empty() || !list.windows(2).all(|w| w[0].0 < w[1].0) {
            return Err(AnimError::Ik(
                "an aiming spine needs joints listed from hips to chest".into(),
            ));
        }
        Ok(Self {
            share: 0.5,
            max_yaw: 50f32.to_radians(),
            max_pitch: 25f32.to_radians(),
            joints: list,
        })
    }
}

impl AimSpine {
    /// The most it turns to the side and up or down; a limit that is no limit turns nothing.
    fn most(&self) -> [f32; 2] {
        [self.max_yaw, self.max_pitch].map(|v| v.max(0.0))
    }
}

/// A head that looks at a target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadLook {
    pub target: AimTarget,
    /// The joint, its facing axis, its limit and its full weight.
    pub look: LookAt,
    /// Seconds to turn to a first target, and back to the animation.
    pub ease_s: f32,
    /// Fastest the look swings from one target to the next, radians per second.
    pub turn_speed: f32,
    raised: f32,
    held: Option<Vec3>,
}

impl HeadLook {
    pub fn new(look: LookAt) -> Self {
        Self {
            target: AimTarget::None,
            look,
            ease_s: 0.25,
            turn_speed: 8.0,
            raised: 0.0,
            held: None,
        }
    }
}

/// Aims a character's upper body. See the module docs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AimLayers {
    pub spine: Option<AimSpine>,
    pub look: Option<HeadLook>,
    /// The off hand on a socket of the aiming hand or its weapon, for a weapon held in two
    /// hands. Its weight is the game's to set.
    pub hold: Option<HandIk>,
    arms: Vec<ArmAim>,
    /// The way the model faces, in model space.
    forward: Vec3,
    /// The skeleton these layers were made for.
    skeleton: u64,
    /// The rest rotation of the last spine joint, or of the joint the first arm hangs from.
    chest: Option<(u16, Quat)>,
    /// The joints the last solve changed, as the animation had them.
    animated: Vec<(u16, Quat, BoneFlag)>,
}

impl Component for AimLayers {}

impl AimLayers {
    /// Layers for `skeleton`, whose model faces `forward` (+Z for a glTF rig), that aim nothing
    /// yet.
    pub fn new(skeleton: &Skeleton, forward: Vec3) -> Result<Self, AnimError> {
        let forward = Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero();
        if !vfinite(forward) || forward == Vec3::ZERO {
            return Err(AnimError::Ik("a model faces a level direction".into()));
        }
        Ok(Self {
            forward,
            skeleton: skeleton.hash,
            ..Self::default()
        })
    }

    /// Adds an arm; [`Self::arm_mut`] reaches it by the order added.
    pub fn with_arm(mut self, skeleton: &Skeleton, mut arm: ArmAim) -> Self {
        let rest = Pose::rest(skeleton);
        let shoulder = global(&rest, skeleton, arm.chain[0]).translation;
        arm.right = shoulder.dot(self.forward.cross(Vec3::UP)) > 0.0;
        self.arms.push(arm);
        self.find_chest(skeleton);
        self
    }

    pub fn with_spine(mut self, skeleton: &Skeleton, spine: AimSpine) -> Self {
        self.spine = Some(spine);
        self.find_chest(skeleton);
        self
    }

    pub fn with_look(mut self, look: HeadLook) -> Self {
        self.look = Some(look);
        self
    }

    pub fn with_hold(mut self, hold: HandIk) -> Self {
        self.hold = Some(hold);
        self
    }

    fn find_chest(&mut self, skeleton: &Skeleton) {
        let spine = self.spine.as_ref().and_then(|s| s.joints.last());
        let joint = spine.map(|(j, _)| *j).or_else(|| {
            let arm = self.arms.first()?;
            skeleton.parent(arm.chain[0])
        });
        let rest = Pose::rest(skeleton);
        self.chest = joint.map(|j| (j, global(&rest, skeleton, j).rotation));
    }

    pub fn arms(&self) -> &[ArmAim] {
        &self.arms
    }

    pub fn arm_mut(&mut self, index: usize) -> Option<&mut ArmAim> {
        self.arms.get_mut(index)
    }

    /// Eases every layer by `dt` seconds and applies them to `pose`, which stands at
    /// `placement`. `position_of` finds an entity target; one it cannot find is no target.
    /// `anim.aim` calls it; a game with poses of its own may too.
    pub fn step(
        &mut self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        placement: Placement,
        position_of: impl Fn(Entity) -> Option<WorldPos>,
        dt: f32,
    ) -> Result<(), AnimError> {
        self.animated.clear();
        if pose.skeleton != self.skeleton || pose.len() != skeleton.len() {
            return Err(AnimError::SkeletonMismatch {
                clip: self.skeleton,
                pose: pose.skeleton,
            });
        }
        let frame = Frame {
            placement,
            forward: self.forward,
        };
        let spine_max = self
            .spine
            .as_ref()
            .map_or(([0.0; 2], 0.0), |s| (s.most(), s.share.clamp(0.0, 1.0)));
        // 1. Where each arm points this tick, seen from its animated shoulder.
        let (mut turn, mut total) = ([0.0f32; 2], 0.0f32);
        for arm in &mut self.arms {
            arm.aimed = None;
            let shoulder = global(pose, skeleton, arm.chain[0]).translation;
            let target = frame.resolve(&arm.target, shoulder, &position_of);
            arm.advance(&frame, target.map(|t| t - shoulder), spine_max, dt);
            let w = arm.weight();
            if let (Some(held), true) = (arm.held, w > 0.0) {
                let held = frame.to_model(held);
                // Taken before the spine moves the shoulder, so the arm aims at the point
                // itself and not along a line beside it.
                arm.aimed = Some(shoulder + held * arm.far);
                let angles = frame.angles(Quat::IDENTITY, held);
                turn = [turn[0] + angles[0] * w, turn[1] + angles[1] * w];
                total += w;
            }
        }
        // 2. The spine's share of the mean. A weight below 1 in all is an arm still rising, so
        //    the spine rises with it.
        if let (Some(spine), true) = (&self.spine, total > 0.0) {
            let share = spine.share.clamp(0.0, 1.0) / total.max(1.0);
            let most = spine.most();
            let yaw = (turn[0] * share).clamp(-most[0], most[0]);
            let pitch = (turn[1] * share).clamp(-most[1], most[1]);
            for &(j, part) in &spine.joints {
                let turn = frame.turn(yaw * part, pitch * part);
                let rotation = turn * global(pose, skeleton, j).rotation;
                set_global(pose, skeleton, j, rotation, &mut self.animated)?;
            }
        }
        // 3. The arms, from where the spine has put their shoulders.
        let chest = self.chest.map_or(Quat::IDENTITY, |(j, rest)| {
            qnorm(global(pose, skeleton, j).rotation * rest.inverse())
        });
        for arm in &mut self.arms {
            let target = {
                let shoulder = global(pose, skeleton, arm.chain[0]).translation;
                frame.resolve(&arm.target, shoulder, &position_of)
            };
            arm.solve(&frame, pose, skeleton, chest, target, &mut self.animated)?;
        }
        // 4. The head, then the off hand.
        if let Some(head) = &mut self.look {
            head.solve(&frame, pose, skeleton, &position_of, dt, &mut self.animated)?;
        }
        if let Some(hold) = &self.hold {
            for j in hold.chain {
                keep(pose, j, &mut self.animated)?;
            }
            hold.solve(pose, skeleton)?;
        }
        Ok(())
    }

    /// Puts the joints the last [`Self::step`] changed back as the animation had them.
    pub fn restore(&mut self, pose: &mut Pose) {
        if pose.skeleton == self.skeleton {
            // Newest first: a joint two layers changed goes back to what the first one found.
            while let Some((j, rotation, flag)) = self.animated.pop() {
                if let Some(slot) = pose.rotation.get_mut(usize::from(j)) {
                    *slot = rotation;
                    pose.flags[usize::from(j)] = flag;
                }
            }
        }
        self.animated.clear();
    }
}

impl ArmAim {
    /// The largest yaw and pitch each way, `[right, left, up, down]`.
    fn range(&self) -> [f32; 4] {
        let l = &self.limits;
        let (right, left) = if self.right {
            (l.outward, l.inward)
        } else {
            (l.inward, l.outward)
        };
        [right, left, l.up, l.down].map(|v| v.max(0.0))
    }

    /// Raises or lowers the arm, and turns its held direction toward `to` (model space, from
    /// the shoulder).
    fn advance(
        &mut self,
        frame: &Frame,
        to: Option<Vec3>,
        (most, share): ([f32; 2], f32),
        dt: f32,
    ) {
        // What the arm reaches with the spine's help. A spine that turns a share of the whole
        // leaves the rest to the arm, so it helps by that share and no more than its own limit.
        let help = |limit: f32, most: f32| (limit + most).min(limit / (1.0 - share));
        let [right, left, up, down] = self.range();
        let (right, left) = (help(right, most[0]), help(left, most[0]));
        let (up, down) = (help(up, most[1]), help(down, most[1]));
        let clamp = |a: [f32; 2]| {
            let pi = std::f32::consts::PI;
            [
                a[0].clamp(-left.min(pi), right.min(pi)),
                a[1].clamp(-down, up),
            ]
        };
        if let Some(t) = to {
            self.far = t.length();
        }
        let want = to.filter(|t| t.length() > 1e-4).map(|t| {
            let angles = frame.angles(Quat::IDENTITY, t);
            (angles, clamp(angles))
        });
        if let Some((angles, reach)) = want {
            let past = (angles[0] - reach[0])
                .abs()
                .max((angles[1] - reach[1]).abs());
            self.released = match self.release {
                Some(release) => past > if self.released { 0.0 } else { release.max(0.0) },
                None => false,
            };
        }
        let raise = want.is_some() && !self.released;
        // An arm that starts from its animation rises straight onto its target.
        if self.raised <= 0.0 {
            self.held = None;
        }
        if let (Some((_, reach)), true) = (want, raise) {
            let next = match self.held {
                Some(held) => {
                    let at = clamp(frame.angles(Quat::IDENTITY, frame.to_model(held)));
                    let d = [reach[0] - at[0], reach[1] - at[1]];
                    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
                    let most = self.turn_speed.max(0.0) * dt;
                    if len <= most {
                        reach
                    } else {
                        [at[0] + d[0] * most / len, at[1] + d[1] * most / len]
                    }
                }
                None => reach,
            };
            self.held = Some(frame.to_world(frame.direction(Quat::IDENTITY, next)));
        }
        self.raised = ramp(self.raised, raise, self.raise_s, self.lower_s, dt);
    }

    fn solve(
        &mut self,
        frame: &Frame,
        pose: &mut Pose,
        skeleton: &Skeleton,
        chest: Quat,
        target: Option<Vec3>,
        animated: &mut Vec<(u16, Quat, BoneFlag)>,
    ) -> Result<(), AnimError> {
        self.error = None;
        let w = self.weight();
        let (Some(aimed), true) = (self.aimed, w > 0.0) else {
            return Ok(());
        };
        let [upper, fore, hand] = self.chain;
        let at = [upper, fore, hand].map(|j| global(pose, skeleton, j).translation);
        let [shoulder, elbow, wrist] = at;
        let lengths = [(elbow - shoulder).length(), (wrist - elbow).length()];
        if lengths[0] < 1e-3 || lengths[1] < 1e-3 {
            return Err(AnimError::Ik(
                "an arm bone is shorter than a millimetre".into(),
            ));
        }
        // The direction the arm holds, within its reach of the chest where the spine left it.
        let held = (aimed - shoulder).normalize_or_zero();
        if held == Vec3::ZERO {
            return Ok(());
        }
        let [right, left, up, down] = self.range();
        let a = frame.angles(chest, held);
        let near = [a[0].clamp(-left, right), a[1].clamp(-down, up)];
        let dir = if near == a {
            held
        } else {
            frame.direction(chest, near)
        };
        let straight = lengths[0] + lengths[1];
        let slack = (lengths[0] - lengths[1]).abs();
        let reach =
            (straight * self.extension.clamp(0.1, 1.0)).clamp(slack + 1e-3, straight - 1e-4);
        let wrist = shoulder + dir * reach;
        let mut point = if near == a {
            aimed
        } else {
            shoulder + dir * (aimed - shoulder).length()
        };
        let past = reach + self.grip.muzzle.length() + PAST_HAND_M;
        if (point - shoulder).length() < past {
            point = shoulder + dir * past;
        }
        // The hand's turn moves the muzzle, which moves the line: a few rounds settle it.
        let barrel = self.grip.barrel.normalize_or_zero();
        let upright = chest.rotate(Vec3::UP);
        let mut hold = hand_rotation(barrel, self.grip.top, dir, upright);
        for _ in 0..4 {
            let muzzle = wrist + hold.rotate(self.grip.muzzle);
            let line = (point - muzzle).normalize_or_zero();
            hold = hand_rotation(barrel, self.grip.top, line, upright);
        }
        // The elbow, off the line from shoulder to wrist on the side the arm bends.
        let along =
            (lengths[0] * lengths[0] - lengths[1] * lengths[1] + reach * reach) / (2.0 * reach);
        let off = (lengths[0] * lengths[0] - along * along).max(0.0).sqrt();
        let mut side = perpendicular(chest.rotate(self.elbow), dir);
        if side == Vec3::ZERO {
            side = perpendicular(chest.rotate(frame.forward), dir);
        }
        let elbow = shoulder + dir * along + side * off;
        // Each bone turns the shortest way from its rest pose carried by the chest, so its roll
        // does not swing with the animation under the aim.
        let rest = [fore, hand].map(|j| skeleton.bind_local[usize::from(j)].translation);
        let u0 = chest * self.rest[0];
        let bone = u0.rotate(rest[0]).normalize_or_zero();
        let u = qnorm(qfrom_to(bone, (elbow - shoulder).normalize_or_zero()) * u0);
        let f0 = u * (self.rest[0].inverse() * self.rest[1]);
        let bone = f0.rotate(rest[1]).normalize_or_zero();
        let f = qnorm(qfrom_to(bone, (wrist - elbow).normalize_or_zero()) * f0);
        for (j, rotation) in [(upper, u), (fore, f), (hand, hold)] {
            keep(pose, j, animated)?;
            let parent = parent_rotation(pose, skeleton, j);
            // Solved against solved parents, so the chain is right at full weight.
            pose.rotation[usize::from(j)] = qnorm(parent.inverse() * rotation);
        }
        if w < 1.0 {
            for &(j, rotation, _) in &animated[animated.len() - 3..] {
                let slot = &mut pose.rotation[usize::from(j)];
                *slot = slerp(rotation, *slot, w);
            }
        }
        for j in self.chain {
            let r = pose.rotation[usize::from(j)];
            if !(r.x.is_finite() && r.w.is_finite()) {
                return Err(AnimError::IkDiverged);
            }
            pose.flags[usize::from(j)] = BoneFlag::Ik;
        }
        if let (Some(t), false) = (target, self.released) {
            let g = global(pose, skeleton, hand);
            let muzzle = g.translation + g.rotation.rotate(self.grip.muzzle);
            let to = if (t - shoulder).length() < past {
                dir
            } else {
                (t - muzzle).normalize_or_zero()
            };
            self.error = Some(angle(g.rotation.rotate(barrel), to));
        }
        Ok(())
    }
}

impl HeadLook {
    fn solve(
        &mut self,
        frame: &Frame,
        pose: &mut Pose,
        skeleton: &Skeleton,
        position_of: &impl Fn(Entity) -> Option<WorldPos>,
        dt: f32,
        animated: &mut Vec<(u16, Quat, BoneFlag)>,
    ) -> Result<(), AnimError> {
        let j = self.look.joint;
        keep(pose, j, animated)?;
        let head = global(pose, skeleton, j).translation;
        let to = frame
            .resolve(&self.target, head, position_of)
            .map(|t| frame.to_world((t - head).normalize_or_zero()))
            .filter(|t| *t != Vec3::ZERO);
        if self.raised <= 0.0 {
            self.held = None;
        }
        if let Some(to) = to {
            self.held = Some(match self.held {
                Some(held) => {
                    let full = angle(held, to);
                    let most = self.turn_speed.max(0.0) * dt;
                    if full <= most {
                        to
                    } else {
                        let turn = slerp(Quat::IDENTITY, qfrom_to(held, to), most / full);
                        turn.rotate(held).normalize_or_zero()
                    }
                }
                None => to,
            });
        }
        self.raised = ramp(self.raised, to.is_some(), self.ease_s, self.ease_s, dt);
        let eased = self.raised * self.raised * (3.0 - 2.0 * self.raised);
        if let (Some(held), true) = (self.held, eased > 0.0) {
            let look = LookAt {
                weight: self.look.weight.clamp(0.0, 1.0) * eased,
                ..self.look
            };
            look.solve(pose, skeleton, head + frame.to_model(held))?;
        }
        Ok(())
    }
}

/// The model's axes and where it stands.
struct Frame {
    placement: Placement,
    forward: Vec3,
}

impl Frame {
    fn right(&self) -> Vec3 {
        self.forward.cross(Vec3::UP)
    }

    fn to_model(&self, world: Vec3) -> Vec3 {
        self.placement.rotation.inverse().rotate(world)
    }

    fn to_world(&self, model: Vec3) -> Vec3 {
        self.placement.rotation.rotate(model)
    }

    /// `target` as a model-space point, seen from `from`.
    fn resolve(
        &self,
        target: &AimTarget,
        from: Vec3,
        position_of: &impl Fn(Entity) -> Option<WorldPos>,
    ) -> Option<Vec3> {
        let point = match *target {
            AimTarget::None => return None,
            AimTarget::Point(p) => self.placement.to_model(p),
            AimTarget::Direction(d) => {
                let d = d.normalize_or_zero();
                if d == Vec3::ZERO {
                    return None;
                }
                from + self.to_model(d) * FAR_M
            }
            AimTarget::Entity { entity, offset } => {
                self.placement.to_model(position_of(entity)?.offset(offset))
            }
        };
        vfinite(point).then_some(point)
    }

    /// The yaw (positive to the right) and pitch (positive up) of a model-space direction from
    /// straight ahead of a body turned by `body`.
    fn angles(&self, body: Quat, dir: Vec3) -> [f32; 2] {
        let d = body.inverse().rotate(dir).normalize_or_zero();
        [
            det::atan2(d.dot(self.right()), d.dot(self.forward)),
            det::asin(d.y.clamp(-1.0, 1.0)),
        ]
    }

    /// The direction [`Self::angles`] reads as `[yaw, pitch]`.
    fn direction(&self, body: Quat, [yaw, pitch]: [f32; 2]) -> Vec3 {
        let level = self.forward * det::cos(yaw) + self.right() * det::sin(yaw);
        body.rotate(level * det::cos(pitch) + Vec3::UP * det::sin(pitch))
    }

    /// The model-space rotation that turns straight ahead to `yaw` and `pitch`.
    fn turn(&self, yaw: f32, pitch: f32) -> Quat {
        about(Vec3::UP, -yaw) * about(self.right(), pitch)
    }
}

/// A rotation through `det`, so a strict simulation poses the same bits everywhere.
fn about(axis: Vec3, angle: f32) -> Quat {
    let (s, c) = (det::sin(0.5 * angle), det::cos(0.5 * angle));
    Quat {
        x: axis.x * s,
        y: axis.y * s,
        z: axis.z * s,
        w: c,
    }
}

fn angle(a: Vec3, b: Vec3) -> f32 {
    det::atan2(a.cross(b).length(), a.dot(b))
}

/// The unit part of `v` square to the unit vector `to`, or zero when they are in line.
fn perpendicular(v: Vec3, to: Vec3) -> Vec3 {
    let p = v - to * v.dot(to);
    if p.length() < 1e-3 {
        Vec3::ZERO
    } else {
        p.normalize_or_zero()
    }
}

/// The hand rotation that points `barrel` along `line` with `top` as near `up` as it goes.
fn hand_rotation(barrel: Vec3, top: Vec3, line: Vec3, up: Vec3) -> Quat {
    let point = qfrom_to(barrel, line);
    let have = perpendicular(point.rotate(top), line);
    let want = perpendicular(up, line);
    if have == Vec3::ZERO || want == Vec3::ZERO {
        return point;
    }
    let roll = det::atan2(have.cross(want).dot(line), have.dot(want));
    qnorm(about(line, roll) * point)
}

fn ramp(at: f32, up: bool, up_s: f32, down_s: f32, dt: f32) -> f32 {
    let (to, over) = if up { (1.0f32, up_s) } else { (0.0f32, down_s) };
    if over.is_finite() && over > 0.0 {
        let step = (dt / over).max(0.0);
        at + (to - at).clamp(-step, step)
    } else {
        to
    }
}

fn find(skeleton: &Skeleton, name: &str) -> Result<u16, AnimError> {
    skeleton
        .find(name)
        .ok_or_else(|| AnimError::Ik(format!("no joint named {name}")))
}

fn parent_rotation(pose: &Pose, skeleton: &Skeleton, joint: u16) -> Quat {
    skeleton
        .parent(joint)
        .map_or(skeleton.origin, |p| global(pose, skeleton, p))
        .rotation
}

/// Notes `joint` as the animation has it, before a layer changes it.
fn keep(
    pose: &Pose,
    joint: u16,
    animated: &mut Vec<(u16, Quat, BoneFlag)>,
) -> Result<(), AnimError> {
    let j = usize::from(joint);
    if j >= pose.len() {
        return Err(AnimError::Ik("aim joint out of range".into()));
    }
    animated.push((joint, pose.rotation[j], pose.flags[j]));
    Ok(())
}

fn set_global(
    pose: &mut Pose,
    skeleton: &Skeleton,
    joint: u16,
    rotation: Quat,
    animated: &mut Vec<(u16, Quat, BoneFlag)>,
) -> Result<(), AnimError> {
    keep(pose, joint, animated)?;
    let local = qnorm(parent_rotation(pose, skeleton, joint).inverse() * rotation);
    if !(local.x.is_finite() && local.w.is_finite()) {
        return Err(AnimError::IkDiverged);
    }
    pose.rotation[usize::from(joint)] = local;
    pose.flags[usize::from(joint)] = BoneFlag::Ik;
    Ok(())
}

/// Before `anim.evaluate` writes the tick's poses: every aimed character's pose is its
/// animation's again.
pub(crate) fn restore_animated(world: &mut World) {
    let aimed: Vec<Entity> = QueryState::<Entity, (With<AimLayers>, With<Pose>)>::new(world)
        .iter(world)
        .collect();
    for e in aimed {
        let Some(mut layers) = world.get_mut::<AimLayers>(e).map(std::mem::take) else {
            continue;
        };
        if let Some(pose) = world.get_mut::<Pose>(e) {
            layers.restore(pose);
        }
        if let Some(slot) = world.get_mut::<AimLayers>(e) {
            *slot = layers;
        }
    }
}

/// `anim.aim`. Keeps its query and list between ticks.
#[derive(Default)]
pub(crate) struct Aims {
    aimed: Option<QueryState<Entity, With<AimLayers>>>,
    list: Vec<Entity>,
}

impl Aims {
    pub(crate) fn run(&mut self, world: &mut World) {
        let aimed = self.aimed.get_or_insert_with(|| QueryState::new(world));
        self.list.clear();
        self.list.extend(aimed.iter(world));
        if self.list.is_empty() {
            return;
        }
        self.list.sort_unstable_by_key(|e| e.to_bits());
        let dt = world
            .resource::<PhysicsWorld>()
            .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
        let mut errors = 0u32;
        let mut last_error = None;
        for i in 0..self.list.len() {
            let e = self.list[i];
            let Some(skeleton) = world
                .get::<AnimGraphInstance>(e)
                .map(|g| std::sync::Arc::clone(&g.graph().skeleton))
            else {
                errors += 1;
                last_error = Some(format!("aim of {e:?}: no graph"));
                continue;
            };
            let placement = placement_of(world, e);
            // Both are taken out and put back, so nothing is cloned.
            let Some(mut pose) = world.get_mut::<Pose>(e).map(std::mem::take) else {
                errors += 1;
                last_error = Some(format!("aim of {e:?}: no pose"));
                continue;
            };
            let mut layers = world
                .get_mut::<AimLayers>(e)
                .map(std::mem::take)
                .unwrap_or_default();
            let place = |t: Entity| world.get::<WorldTransform>(t).map(|t| t.position);
            if let Err(err) = layers.step(&mut pose, &skeleton, placement, place, dt) {
                layers.restore(&mut pose);
                errors += 1;
                last_error = Some(format!("aim of {e:?}: {err}"));
            }
            if let Some(slot) = world.get_mut::<Pose>(e) {
                *slot = pose;
            }
            if let Some(slot) = world.get_mut::<AimLayers>(e) {
                *slot = layers;
            }
        }
        if errors > 0 {
            if world.resource::<AnimStats>().is_none() {
                world.insert_resource(AnimStats::default());
            }
            if let Some(stats) = world.resource_mut::<AnimStats>() {
                stats.aim_errors += errors;
                stats.last_error = last_error;
            }
        }
    }
}
