//! FABRIK chains (ANIM-09): forward and backward reaching IK for a chain of any length up to
//! [`MAX_FABRIK_JOINTS`], for spines, tails, tentacles and arms of more than two bones.
//!
//! The solve is pure and allocation-free (fixed arrays), and uses only `+ - * /` and `sqrt`,
//! so it gives the same bits on every platform without `euc_math::det`.

use euc_math::{Quat, Transform, Vec3};

use crate::ik::global;
use crate::math::{compose, qfrom_to, qmul, qnorm, vfinite};
use crate::{AnimError, BoneFlag, Pose, Skeleton};

/// Most joints a [`FabrikIk`] chain may have, root and tip included.
pub const MAX_FABRIK_JOINTS: usize = 16;

/// A joint chain, parent to child, that reaches a model-space target by FABRIK.
///
/// An unreachable target straightens the chain toward it. With a `pole`, each inner joint
/// turns about the line through its neighbours toward the pole, which picks the side the
/// chain bends to. Bone lengths are kept exactly; each bone turns by the shortest arc from
/// where the animation pointed it, so its twist is kept. The tip's local rotation is not
/// changed: it turns with its parent.
#[derive(Clone, Debug, PartialEq)]
pub struct FabrikIk {
    /// Most backward and forward passes; 8 by default, the spec's value.
    pub max_iters: u8,
    /// The tip is close enough within this many metres.
    pub tolerance_m: f32,
    /// A model-space point the chain bends toward.
    pub pole: Option<Vec3>,
    /// 0 leaves the pose alone, 1 reaches the target.
    pub weight: f32,
    chain: [u16; MAX_FABRIK_JOINTS],
    len: u8,
}

/// What a [`FabrikIk`] solve did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FabrikReport {
    /// Backward and forward passes run; 0 when the target was out of reach or already met.
    pub iterations: u8,
    /// How far the tip ended from the (weighted) target, in metres.
    pub error_m: f32,
    /// The tip is within `tolerance_m` of the target.
    pub reached: bool,
}

impl FabrikIk {
    /// The chain from `root` down to `tip`. Refuses a tip that is not under the root, a chain
    /// of fewer than two joints or more than [`MAX_FABRIK_JOINTS`].
    pub fn new(skeleton: &Skeleton, root: u16, tip: u16) -> Result<Self, AnimError> {
        let n = skeleton.len();
        if root as usize >= n || tip as usize >= n {
            return Err(AnimError::Ik("FABRIK joint out of range".into()));
        }
        let mut rev = [0u16; MAX_FABRIK_JOINTS];
        let mut len = 0usize;
        let mut at = Some(tip);
        loop {
            let Some(j) = at else {
                return Err(AnimError::Ik(format!(
                    "FABRIK tip {} is not under root {}",
                    skeleton.names[tip as usize], skeleton.names[root as usize]
                )));
            };
            if len == MAX_FABRIK_JOINTS {
                return Err(AnimError::Ik(format!(
                    "FABRIK chain has more than {MAX_FABRIK_JOINTS} joints"
                )));
            }
            rev[len] = j;
            len += 1;
            if j == root {
                break;
            }
            at = skeleton.parent(j);
        }
        if len < 2 {
            return Err(AnimError::Ik("FABRIK chain needs two joints".into()));
        }
        let mut chain = [0u16; MAX_FABRIK_JOINTS];
        for i in 0..len {
            chain[i] = rev[len - 1 - i];
        }
        Ok(Self {
            max_iters: 8,
            tolerance_m: 1e-4,
            pole: None,
            weight: 1.0,
            chain,
            len: len as u8,
        })
    }

    /// [`Self::new`] by joint names.
    pub fn from_names(skeleton: &Skeleton, root: &str, tip: &str) -> Result<Self, AnimError> {
        let find = |name: &str| {
            skeleton
                .find(name)
                .ok_or_else(|| AnimError::Ik(format!("no joint named {name}")))
        };
        Self::new(skeleton, find(root)?, find(tip)?)
    }

    /// The chain's joints, root first.
    pub fn chain(&self) -> &[u16] {
        &self.chain[..self.len as usize]
    }

    /// Moves the chain so its tip reaches `target`, a point in model space.
    pub fn solve(
        &self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        target: Vec3,
    ) -> Result<FabrikReport, AnimError> {
        let chain = self.chain();
        let n = chain.len();
        if chain
            .iter()
            .any(|j| *j as usize >= pose.len().min(skeleton.len()))
        {
            return Err(AnimError::Ik("FABRIK joint out of range".into()));
        }
        if !vfinite(target)
            || !self.weight.is_finite()
            || !self.tolerance_m.is_finite()
            || self.pole.is_some_and(|p| !vfinite(p))
        {
            return Err(AnimError::IkDiverged);
        }
        let w = self.weight.clamp(0.0, 1.0);
        if w <= 0.0 {
            return Ok(FabrikReport::default());
        }
        // Model transforms down the chain, as the animation left them.
        let mut model = [Transform::IDENTITY; MAX_FABRIK_JOINTS];
        model[0] = global(pose, skeleton, chain[0]);
        for i in 1..n {
            model[i] = compose(&model[i - 1], &pose.local(chain[i] as usize));
        }
        let mut p = [Vec3::ZERO; MAX_FABRIK_JOINTS];
        let mut lengths = [0.0f32; MAX_FABRIK_JOINTS];
        let mut total = 0.0f32;
        for i in 0..n {
            p[i] = model[i].translation;
        }
        for i in 0..n - 1 {
            lengths[i] = (p[i + 1] - p[i]).length();
            if lengths[i] < 1e-6 {
                return Err(AnimError::Ik("FABRIK chain has a zero-length bone".into()));
            }
            total += lengths[i];
        }
        let original = p;
        let root = p[0];
        let goal = p[n - 1].lerp(target, w);
        let tol = self.tolerance_m.max(0.0);
        let mut iterations = 0u8;
        // Direction from `from` toward `to`, or the bone's animated direction if they meet.
        let dir = |from: Vec3, to: Vec3, i: usize| {
            let d = (to - from).normalize_or_zero();
            if d == Vec3::ZERO {
                (original[i + 1] - original[i]).normalize_or_zero()
            } else {
                d
            }
        };
        if (goal - root).length() >= total {
            for i in 0..n - 1 {
                let d = dir(p[i], goal, i);
                p[i + 1] = p[i] + d * lengths[i];
            }
        } else {
            // A straight chain cannot fold by reaching along its own line: bend it slightly
            // toward the pole (or a fixed side) first.
            if n > 2 {
                let axis = (p[n - 1] - root).normalize_or_zero();
                let straight = (1..n - 1).all(|i| {
                    let off = p[i] - root;
                    (off - axis * off.dot(axis)).length() < 1e-4 * total
                });
                if straight && axis != Vec3::ZERO {
                    let side = self
                        .pole
                        .map(|pole| {
                            let to = pole - root;
                            (to - axis * to.dot(axis)).normalize_or_zero()
                        })
                        .filter(|s| *s != Vec3::ZERO)
                        .unwrap_or_else(|| {
                            let x = axis.cross(Vec3::X);
                            if x.length() > 0.1 {
                                x
                            } else {
                                axis.cross(Vec3::Z)
                            }
                            .normalize_or_zero()
                        });
                    for (i, q) in p.iter_mut().enumerate().take(n - 1).skip(1) {
                        let bend = (i.min(n - 1 - i)) as f32 * 0.01 * total;
                        *q += side * bend;
                    }
                }
            }
            while iterations < self.max_iters && (p[n - 1] - goal).length() > tol {
                iterations += 1;
                p[n - 1] = goal;
                for i in (0..n - 1).rev() {
                    let d = dir(p[i + 1], p[i], i);
                    p[i] = p[i + 1] + d * lengths[i];
                }
                p[0] = root;
                for i in 0..n - 1 {
                    let d = dir(p[i], p[i + 1], i);
                    p[i + 1] = p[i] + d * lengths[i];
                }
            }
        }
        if let Some(pole) = self.pole {
            for i in 1..n - 1 {
                p[i] = toward_pole(p[i - 1], p[i], p[i + 1], pole);
            }
        }
        // Rotations from positions, parent to child: each bone turns by the shortest arc from
        // its animated direction to its solved one.
        let parent = skeleton
            .parent(chain[0])
            .map_or(skeleton.origin, |j| global(pose, skeleton, j));
        let mut parent_rot = parent.rotation;
        let mut rotations = [Quat::IDENTITY; MAX_FABRIK_JOINTS];
        for i in 0..n - 1 {
            let from = (original[i + 1] - original[i]).normalize_or_zero();
            let to = (p[i + 1] - p[i]).normalize_or_zero();
            let turned = qnorm(qmul(qfrom_to(from, to), model[i].rotation));
            let local = qnorm(qmul(parent_rot.inverse(), turned));
            if !(local.x.is_finite()
                && local.y.is_finite()
                && local.z.is_finite()
                && local.w.is_finite())
            {
                return Err(AnimError::IkDiverged);
            }
            rotations[i] = local;
            parent_rot = turned;
        }
        for i in 0..n - 1 {
            let j = chain[i] as usize;
            pose.rotation[j] = rotations[i];
            pose.flags[j] = BoneFlag::Ik;
        }
        let error_m = (p[n - 1] - goal).length();
        Ok(FabrikReport {
            iterations,
            error_m,
            reached: error_m <= tol,
        })
    }
}

/// `mid` turned about the line through `a` and `b` so it lies on the pole's side. Distances to
/// `a` and `b` are kept.
fn toward_pole(a: Vec3, mid: Vec3, b: Vec3, pole: Vec3) -> Vec3 {
    let axis = (b - a).normalize_or_zero();
    if axis == Vec3::ZERO {
        return mid;
    }
    let off = mid - a;
    let along = axis * off.dot(axis);
    let radial = off - along;
    let to_pole = pole - a;
    let pole_radial = to_pole - axis * to_pole.dot(axis);
    let r = radial.length();
    let dir = pole_radial.normalize_or_zero();
    if r < 1e-9 || dir == Vec3::ZERO {
        return mid;
    }
    a + along + dir * r
}
