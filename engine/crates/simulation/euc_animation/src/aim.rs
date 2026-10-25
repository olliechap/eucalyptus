//! Upper-body layers applied to an evaluated pose: aim offsets ([`AimOffset`], a 2D additive
//! blend by yaw and pitch), look-at for heads ([`LookAt`], a clamped turn of one joint) and hand
//! IK ([`HandIk`], the off hand held on a weapon socket).
//!
//! Each is pure and allocation-free once built: it reads and writes the pose and the skeleton
//! and never calls physics, so it can run inside the animation job.

use euc_math::{Quat, Transform, Vec3};

use crate::ik::{global, IkCtx, IkGoal, IkSolver, TwoBoneIk};
use crate::math::{compose, qfrom_to, qmul, qnorm, slerp, vfinite};
use crate::{AnimError, BoneFlag, Pose, Skeleton};

/// Most points an aim offset blends.
pub const MAX_AIM_POINTS: usize = 16;

/// Gradient-band weights (Johansen 2009) of `p` over `points`, normalised into `out`; the
/// nearest point when they all vanish. Shared with the graph's 2D blend spaces.
pub(crate) fn gradient_band_weights(
    points: impl Fn(usize) -> [f32; 2],
    n: usize,
    p: [f32; 2],
    out: &mut [f32],
) {
    let mut sum = 0.0;
    for (i, slot) in out.iter_mut().enumerate().take(n) {
        let pi = points(i);
        let mut w: f32 = 1.0;
        for j in 0..n {
            if i == j {
                continue;
            }
            let pj = points(j);
            let e = [pj[0] - pi[0], pj[1] - pi[1]];
            let len2 = e[0] * e[0] + e[1] * e[1];
            let d = [p[0] - pi[0], p[1] - pi[1]];
            let h = 1.0 - (d[0] * e[0] + d[1] * e[1]) / len2;
            w = w.min(h.clamp(0.0, 1.0));
        }
        *slot = w;
        sum += w;
    }
    if sum > 1e-12 {
        for w in out.iter_mut().take(n) {
            *w /= sum;
        }
    } else {
        let d = |i: usize| {
            let q = points(i);
            (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)
        };
        let near = (0..n).min_by(|a, b| d(*a).total_cmp(&d(*b))).unwrap_or(0);
        out[near] = 1.0;
    }
}

/// Aim poses on a plane of yaw and pitch (radians), blended with gradient-band weights and
/// added on a pose as their difference from the pose at (0, 0), so a character aims its upper
/// body over whatever its legs play. At (0, 0) the offset adds nothing.
#[derive(Clone, Debug)]
pub struct AimOffset {
    points: Vec<[f32; 2]>,
    poses: Vec<Pose>,
    /// The point at (0, 0), which the others are measured from.
    reference: usize,
    /// The blended aim pose, kept so applying allocates nothing.
    scratch: Pose,
}

impl AimOffset {
    /// `points` are `([yaw, pitch], pose)`: one at (0, 0), all finite and distinct, at most
    /// [`MAX_AIM_POINTS`], each pose of `skeleton`.
    pub fn new(skeleton: &Skeleton, points: Vec<([f32; 2], Pose)>) -> Result<Self, AnimError> {
        let err = |m: String| Err(AnimError::Ik(format!("aim offset: {m}")));
        if points.is_empty() || points.len() > MAX_AIM_POINTS {
            return err(format!(
                "needs 1 to {MAX_AIM_POINTS} points, has {}",
                points.len()
            ));
        }
        for (k, (p, pose)) in points.iter().enumerate() {
            if !(p[0].is_finite() && p[1].is_finite()) {
                return err(format!("a point at ({}, {})", p[0], p[1]));
            }
            if points[..k].iter().any(|(q, _)| q == p) {
                return err(format!("two points at ({}, {})", p[0], p[1]));
            }
            if pose.skeleton != skeleton.hash || pose.len() != skeleton.len() {
                return Err(AnimError::SkeletonMismatch {
                    clip: pose.skeleton,
                    pose: skeleton.hash,
                });
            }
        }
        let Some(reference) = points.iter().position(|(p, _)| *p == [0.0, 0.0]) else {
            return err("no point at (0, 0)".into());
        };
        let scratch = points[reference].1.clone();
        let (points, poses) = points.into_iter().unzip();
        Ok(Self {
            points,
            poses,
            reference,
            scratch,
        })
    }

    /// Each point's weight at (`yaw`, `pitch`), in the order given to [`Self::new`].
    pub fn weights(&self, yaw: f32, pitch: f32) -> [f32; MAX_AIM_POINTS] {
        let mut out = [0.0; MAX_AIM_POINTS];
        let p = if yaw.is_finite() && pitch.is_finite() {
            [yaw, pitch]
        } else {
            [0.0, 0.0]
        };
        gradient_band_weights(|i| self.points[i], self.points.len(), p, &mut out);
        out
    }

    /// Adds the aim at (`yaw`, `pitch`) on `pose`, scaled by `weight` (0 to 1). A yaw or pitch
    /// that is not finite aims straight ahead.
    pub fn apply(&mut self, pose: &mut Pose, yaw: f32, pitch: f32, weight: f32) {
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if weight <= 0.0 {
            return;
        }
        let weights = self.weights(yaw, pitch);
        let mut first = true;
        for (k, w) in weights.iter().enumerate().take(self.poses.len()) {
            if *w <= 0.0 {
                continue;
            }
            if first {
                self.scratch.copy_from(&self.poses[k]);
                self.scratch.begin_sum(*w);
                first = false;
            } else {
                self.scratch.add_to_sum(&self.poses[k], *w);
            }
        }
        self.scratch.finish_sum();
        pose.add_additive(&self.scratch, &self.poses[self.reference], weight);
    }
}

/// What a [`LookAt`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LookAtReport {
    /// The turn applied, in radians.
    pub angle: f32,
    /// Whether the limit cut the turn short.
    pub clamped: bool,
}

/// Turns one joint, such as the head, so an axis of it points at a target, by at most
/// `max_angle` from where the animation points it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookAt {
    pub joint: u16,
    /// The joint's facing axis in its own space, such as +Z.
    pub forward: Vec3,
    /// Largest turn from the animated facing, in radians.
    pub max_angle: f32,
    /// 0 leaves the pose alone, 1 turns fully (within the limit).
    pub weight: f32,
}

impl LookAt {
    pub fn new(joint: u16, forward: Vec3, max_angle: f32) -> Self {
        Self {
            joint,
            forward,
            max_angle,
            weight: 1.0,
        }
    }

    /// Turns the joint toward `target`, a point in model space.
    pub fn solve(
        &self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        target: Vec3,
    ) -> Result<LookAtReport, AnimError> {
        let j = self.joint;
        if j as usize >= pose.len().min(skeleton.len()) {
            return Err(AnimError::Ik("look-at joint out of range".into()));
        }
        let forward = self.forward.normalize_or_zero();
        if !vfinite(target)
            || forward == Vec3::ZERO
            || !self.max_angle.is_finite()
            || !self.weight.is_finite()
        {
            return Err(AnimError::IkDiverged);
        }
        let w = self.weight.clamp(0.0, 1.0);
        let g = global(pose, skeleton, j);
        let to = (target - g.translation).normalize_or_zero();
        if w <= 0.0 || to == Vec3::ZERO {
            return Ok(LookAtReport::default());
        }
        let facing = g.rotation.rotate(forward).normalize_or_zero();
        let full = qfrom_to(facing, to);
        let angle = 2.0 * full.w.abs().min(1.0).acos();
        let limit = self.max_angle.max(0.0);
        let clamped = angle > limit;
        let mut turn = if clamped {
            slerp(Quat::IDENTITY, full, limit / angle)
        } else {
            full
        };
        turn = slerp(Quat::IDENTITY, turn, w);
        let parent = skeleton
            .parent(j)
            .map_or(skeleton.origin, |p| global(pose, skeleton, p));
        // New model rotation `turn * g`, back into the parent's space.
        let local = qnorm(qmul(parent.rotation.inverse(), qmul(turn, g.rotation)));
        if !(local.x.is_finite() && local.w.is_finite()) {
            return Err(AnimError::IkDiverged);
        }
        pose.rotation[j as usize] = local;
        pose.flags[j as usize] = BoneFlag::Ik;
        Ok(LookAtReport {
            angle: angle.min(limit) * w,
            clamped,
        })
    }
}

/// Keeps the off hand on a socket of the other hand or a weapon held in it: the arm reaches
/// the socket with two-bone IK and the hand takes the socket's rotation.
#[derive(Clone, Debug, PartialEq)]
pub struct HandIk {
    /// Upper arm, forearm and hand of the off arm.
    pub chain: [u16; 3],
    /// The socket the hand holds, from the skeleton's rig.
    pub socket: String,
    /// Direction the elbow bends toward when the arm is straight (model space).
    pub pole: Vec3,
    /// 0 leaves the arm alone, 1 holds the socket.
    pub weight: f32,
}

impl HandIk {
    /// The off arm by joint names, holding `socket`.
    pub fn from_names(
        skeleton: &Skeleton,
        arm: [&str; 3],
        socket: &str,
        pole: Vec3,
    ) -> Result<Self, AnimError> {
        let find = |name: &str| {
            skeleton
                .find(name)
                .ok_or_else(|| AnimError::Ik(format!("hand ik: no joint {name}")))
        };
        if skeleton.socket(socket).is_none() {
            return Err(AnimError::Ik(format!("hand ik: no socket {socket}")));
        }
        Ok(Self {
            chain: [find(arm[0])?, find(arm[1])?, find(arm[2])?],
            socket: socket.to_string(),
            pole,
            weight: 1.0,
        })
    }

    /// The socket's model-space transform in `pose`.
    pub fn target(&self, pose: &Pose, skeleton: &Skeleton) -> Option<Transform> {
        let s = skeleton.socket(&self.socket)?;
        Some(compose(&global(pose, skeleton, s.joint), &s.offset))
    }

    /// Moves the off arm so the hand sits on the socket with its rotation. The socket's joint
    /// must not be in the off arm's chain.
    pub fn solve(&self, pose: &mut Pose, skeleton: &Skeleton) -> Result<(), AnimError> {
        let target = self
            .target(pose, skeleton)
            .ok_or_else(|| AnimError::Ik(format!("hand ik: no socket {}", self.socket)))?;
        let w = if self.weight.is_finite() {
            self.weight.clamp(0.0, 1.0)
        } else {
            return Err(AnimError::IkDiverged);
        };
        let goal = IkGoal {
            chain: self.chain,
            target: target.translation,
            pole: self.pole,
            weight: w,
        };
        let ctx = IkCtx {
            skeleton,
            ground: &[],
        };
        TwoBoneIk.solve(pose, &goal, &ctx)?;
        if w <= 0.0 {
            return Ok(());
        }
        let [_, forearm, hand] = self.chain;
        let parent = global(pose, skeleton, forearm).rotation;
        let held = qnorm(qmul(parent.inverse(), target.rotation));
        let r = &mut pose.rotation[hand as usize];
        *r = slerp(*r, held, w);
        pose.flags[hand as usize] = BoneFlag::Ik;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use crate::math::qdot;
    use crate::{SkeletonRig, SocketDecl};

    fn skeleton() -> Skeleton {
        Skeleton::from_ir(&fixture::biped_with_arms()).unwrap()
    }

    fn model(pose: &Pose, skeleton: &Skeleton, joint: &str) -> Transform {
        global(pose, skeleton, skeleton.find(joint).unwrap())
    }

    /// The rest pose with `joint` turned by `angle` about `axis`.
    fn bent(skeleton: &Skeleton, joint: &str, axis: Vec3, angle: f32) -> Pose {
        let mut pose = Pose::rest(skeleton);
        let j = skeleton.find(joint).unwrap() as usize;
        pose.rotation[j] = qmul(pose.rotation[j], Quat::from_axis_angle(axis, angle));
        pose
    }

    #[test]
    fn aim_offset_at_zero_is_identity() {
        let skeleton = skeleton();
        // The aim poses differ from rest at the spine; the centre one is turned a little, so
        // the offset must measure from it, not from rest.
        let lean = |yaw: f32, pitch: f32| {
            let mut pose = bent(&skeleton, "spine", Vec3::Y, yaw + 0.1);
            let j = skeleton.find("spine").unwrap() as usize;
            pose.rotation[j] = qmul(pose.rotation[j], Quat::from_axis_angle(Vec3::X, -pitch));
            pose
        };
        let r = 1.0f32;
        let points = vec![
            ([0.0, 0.0], lean(0.0, 0.0)),
            ([-r, 0.0], lean(-r, 0.0)),
            ([r, 0.0], lean(r, 0.0)),
            ([0.0, -r], lean(0.0, -r)),
            ([0.0, r], lean(0.0, r)),
        ];
        let mut aim = AimOffset::new(&skeleton, points).unwrap();
        // A walking base pose with the knees bent.
        let base = bent(&skeleton, "calf_l", Vec3::X, 0.6);
        let mut pose = base.clone();
        aim.apply(&mut pose, 0.0, 0.0, 1.0);
        for j in 0..pose.len() {
            assert!((pose.translation[j] - base.translation[j]).length() < 1e-6);
            assert!(
                qdot(pose.rotation[j], base.rotation[j]).abs() > 1.0 - 1e-6,
                "{j}"
            );
        }
        assert_eq!(aim.weights(0.0, 0.0)[0], 1.0);

        // Aiming right turns the spine by the right point's yaw, on top of the base; a half
        // weight turns it half way; the legs keep the base pose.
        let spine = skeleton.find("spine").unwrap() as usize;
        let calf = skeleton.find("calf_l").unwrap() as usize;
        let yaw_of = |pose: &Pose| {
            let f = qmul(base.rotation[spine].inverse(), pose.rotation[spine]).rotate(Vec3::Z);
            f.x.atan2(f.z)
        };
        let mut right = base.clone();
        aim.apply(&mut right, r, 0.0, 1.0);
        assert!((yaw_of(&right) - r).abs() < 1e-3, "{}", yaw_of(&right));
        assert_eq!(right.rotation[calf], base.rotation[calf]);
        let mut half = base.clone();
        aim.apply(&mut half, r, 0.0, 0.5);
        assert!((yaw_of(&half) - r * 0.5).abs() < 1e-3);
        // Between points the weights sum to one.
        let weights = aim.weights(0.4, -0.3);
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);

        // No point at (0, 0), a repeated point or another skeleton's pose is refused.
        assert!(AimOffset::new(&skeleton, vec![([r, 0.0], lean(r, 0.0))]).is_err());
        assert!(AimOffset::new(
            &skeleton,
            vec![([0.0, 0.0], lean(0.0, 0.0)), ([0.0, 0.0], lean(r, 0.0))]
        )
        .is_err());
        let other = Skeleton::from_ir(&fixture::biped()).unwrap();
        assert!(AimOffset::new(&skeleton, vec![([0.0, 0.0], Pose::rest(&other))]).is_err());
    }

    #[test]
    fn look_at_respects_limits() {
        let skeleton = skeleton();
        let head = skeleton.find("head").unwrap();
        let rest = Pose::rest(&skeleton);
        let at = model(&rest, &skeleton, "head").translation;
        let look = LookAt::new(head, Vec3::Z, 60f32.to_radians());
        let facing = |pose: &Pose| model(pose, &skeleton, "head").rotation.rotate(Vec3::Z);
        let angle = |a: Vec3, b: Vec3| a.dot(b).clamp(-1.0, 1.0).acos();

        // Inside the limit: the head faces the target exactly.
        let target = at + Vec3::new(1.0, 0.3, 2.0);
        let mut pose = rest.clone();
        let report = look.solve(&mut pose, &skeleton, target).unwrap();
        assert!(!report.clamped);
        assert!(angle(facing(&pose), (target - at).normalize_or_zero()) < 1e-4);
        assert_eq!(pose.flags[head as usize], BoneFlag::Ik);

        // Outside it (to the side, and behind): the head turns exactly the limit toward it.
        for target in [
            at + Vec3::new(3.0, 0.0, 0.0),
            at + Vec3::new(0.5, 0.0, -3.0),
        ] {
            let mut pose = rest.clone();
            let report = look.solve(&mut pose, &skeleton, target).unwrap();
            assert!(report.clamped);
            let turned = angle(Vec3::Z, facing(&pose));
            assert!((turned - look.max_angle).abs() < 1e-4, "{turned}");
            // Toward the target: the turn's plane holds it.
            let normal = Vec3::Z.cross(facing(&pose)).normalize_or_zero();
            assert!(normal.dot((target - at).normalize_or_zero()).abs() < 1e-4);
        }

        // The limit is measured from the animated facing: a head already turned 50 degrees
        // left can turn 60 more toward a target on its left.
        let turned = bent(&skeleton, "head", Vec3::Y, 50f32.to_radians());
        let animated = facing(&turned);
        let mut pose = turned.clone();
        look.solve(&mut pose, &skeleton, at + Vec3::new(3.0, 0.0, -3.0))
            .unwrap();
        assert!((angle(animated, facing(&pose)) - look.max_angle).abs() < 1e-4);

        // Half weight turns half as far; zero weight and a target on the joint change nothing.
        let half = LookAt {
            weight: 0.5,
            ..look
        };
        let mut pose = rest.clone();
        half.solve(&mut pose, &skeleton, at + Vec3::new(3.0, 0.0, 0.0))
            .unwrap();
        assert!((angle(Vec3::Z, facing(&pose)) - look.max_angle * 0.5).abs() < 1e-4);
        let off = LookAt {
            weight: 0.0,
            ..look
        };
        let mut pose = rest.clone();
        off.solve(&mut pose, &skeleton, target).unwrap();
        assert_eq!(pose, rest);
        let mut pose = rest.clone();
        look.solve(&mut pose, &skeleton, at).unwrap();
        assert_eq!(pose, rest);

        assert!(look
            .solve(&mut rest.clone(), &skeleton, Vec3::new(f32::NAN, 0.0, 0.0))
            .is_err());
        assert!(LookAt::new(200, Vec3::Z, 1.0)
            .solve(&mut rest.clone(), &skeleton, target)
            .is_err());
    }

    #[test]
    fn hand_ik_reaches_socket_within_1mm() {
        let mut skeleton = skeleton();
        // A rifle in the right hand: its fore grip 10 cm on along the forearm's line, turned
        // round the barrel.
        let rig = SkeletonRig {
            sockets: vec![SocketDecl {
                name: "fore_grip".into(),
                joint: "hand_r".into(),
                translation: [-0.1, 0.0, 0.0],
                rotation: {
                    let q = Quat::from_axis_angle(Vec3::Z, 0.5);
                    [q.x, q.y, q.z, q.w]
                },
                scale: [1.0; 3],
            }],
            ..SkeletonRig::default()
        };
        skeleton.apply_rig(&rig).unwrap();
        let ik = HandIk::from_names(
            &skeleton,
            ["upperarm_l", "lowerarm_l", "hand_l"],
            "fore_grip",
            Vec3::new(0.0, -1.0, 0.0),
        )
        .unwrap();
        // The right arm forward and bent across the chest, as if shouldering the rifle.
        let mut base = bent(
            &skeleton,
            "upperarm_r",
            Vec3::Y,
            std::f32::consts::FRAC_PI_2,
        );
        let elbow = skeleton.find("lowerarm_r").unwrap() as usize;
        base.rotation[elbow] = Quat::from_axis_angle(Vec3::Y, 1.0);
        let mut pose = base.clone();
        ik.solve(&mut pose, &skeleton).unwrap();
        let target = ik.target(&pose, &skeleton).unwrap();
        let hand = model(&pose, &skeleton, "hand_l");
        let miss = (hand.translation - target.translation).length();
        assert!(miss < 1e-3, "{miss} m");
        assert!(qdot(hand.rotation, target.rotation).abs() > 1.0 - 1e-5);
        // Only the off arm moved.
        let [upper, fore, off] = ik.chain;
        for j in 0..pose.len() {
            if ![upper, fore, off].contains(&(j as u16)) {
                assert_eq!(pose.rotation[j], base.rotation[j], "joint {j}");
            }
        }

        // A socket out of reach straightens the arm toward it; zero weight leaves the arm.
        let mut far = base.clone();
        let root = skeleton.find("upperarm_r").unwrap() as usize;
        far.translation[root] = far.translation[root] + Vec3::new(-2.0, 0.0, 0.0);
        ik.solve(&mut far, &skeleton).unwrap();
        let reach = model(&far, &skeleton, "hand_l").translation;
        let shoulder = model(&far, &skeleton, "upperarm_l").translation;
        let to_target = ik.target(&far, &skeleton).unwrap().translation - shoulder;
        assert!(
            (reach - shoulder)
                .normalize_or_zero()
                .dot(to_target.normalize_or_zero())
                > 0.999
        );
        let mut still = base.clone();
        HandIk {
            weight: 0.0,
            ..ik.clone()
        }
        .solve(&mut still, &skeleton)
        .unwrap();
        assert_eq!(still, base);

        assert!(HandIk::from_names(
            &skeleton,
            ["upperarm_l", "lowerarm_l", "hand_l"],
            "x",
            Vec3::Y
        )
        .is_err());
    }
}
