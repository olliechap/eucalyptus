//! Local-space poses, blending, model space and the skinning palette.

use euc_ecs::Component;
use euc_math::{Quat, Transform, Vec3, WorldPos};

use crate::math::{compose, nlerp, qalign, qmul, qnorm, Fnv, Mat3x4};
use crate::Skeleton;

/// Who last wrote a joint of a [`Pose`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BoneFlag {
    /// The skeleton's rest pose.
    #[default]
    Rest,
    /// A clip or a blend of clips.
    Animated,
    /// An IK solver.
    Ik,
    /// A physics ragdoll.
    Physics,
}

/// Local-space joint transforms, structure of arrays, in skeleton order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pose {
    /// [`Skeleton::hash`] of the skeleton this pose belongs to.
    pub skeleton: u64,
    pub translation: Vec<Vec3>,
    pub rotation: Vec<Quat>,
    pub scale: Vec<Vec3>,
    pub flags: Vec<BoneFlag>,
}

impl Component for Pose {}

impl Pose {
    /// The skeleton's rest pose.
    pub fn rest(skeleton: &Skeleton) -> Self {
        let mut pose = Self::default();
        pose.set_rest(skeleton);
        pose
    }

    pub fn len(&self) -> usize {
        self.translation.len()
    }

    pub fn is_empty(&self) -> bool {
        self.translation.is_empty()
    }

    /// Overwrites every joint with the rest pose. Allocates only when the joint count changes.
    pub fn set_rest(&mut self, skeleton: &Skeleton) {
        let n = skeleton.len();
        self.skeleton = skeleton.hash;
        self.translation.resize(n, Vec3::ZERO);
        self.rotation.resize(n, Quat::IDENTITY);
        self.scale.resize(n, Vec3::ONE);
        self.flags.resize(n, BoneFlag::Rest);
        for (i, rest) in skeleton.bind_local.iter().enumerate() {
            self.translation[i] = rest.translation;
            self.rotation[i] = rest.rotation;
            self.scale[i] = rest.scale;
            self.flags[i] = BoneFlag::Rest;
        }
    }

    pub fn local(&self, joint: usize) -> Transform {
        Transform {
            translation: self.translation[joint],
            rotation: self.rotation[joint],
            scale: self.scale[joint],
        }
    }

    pub fn set_local(&mut self, joint: usize, t: Transform, flag: BoneFlag) {
        self.translation[joint] = t.translation;
        self.rotation[joint] = t.rotation;
        self.scale[joint] = t.scale;
        self.flags[joint] = flag;
    }

    /// Copies `other` into this pose. Allocates only when the joint count changes.
    pub fn copy_from(&mut self, other: &Pose) {
        self.skeleton = other.skeleton;
        self.translation.clone_from(&other.translation);
        self.rotation.clone_from(&other.rotation);
        self.scale.clone_from(&other.scale);
        self.flags.clone_from(&other.flags);
    }

    /// `self = lerp(self, other, t)`: linear for translation and scale, nlerp for rotation.
    pub fn blend_toward(&mut self, other: &Pose, t: f32) {
        if t <= 0.0 {
            return;
        }
        let n = self.len().min(other.len());
        for i in 0..n {
            self.blend_joint(other, i, t);
        }
    }

    /// Like [`Pose::blend_toward`] with a weight per joint, scaled by `t`.
    pub fn blend_masked(&mut self, other: &Pose, t: f32, mask: &[f32]) {
        let n = self.len().min(other.len()).min(mask.len());
        for (i, m) in mask.iter().enumerate().take(n) {
            let w = t * m;
            if w > 0.0 {
                self.blend_joint(other, i, w);
            }
        }
    }

    fn blend_joint(&mut self, other: &Pose, i: usize, t: f32) {
        if t >= 1.0 {
            self.translation[i] = other.translation[i];
            self.rotation[i] = other.rotation[i];
            self.scale[i] = other.scale[i];
        } else {
            self.translation[i] = self.translation[i].lerp(other.translation[i], t);
            self.rotation[i] = nlerp(self.rotation[i], other.rotation[i], t);
            self.scale[i] = self.scale[i].lerp(other.scale[i], t);
        }
        if other.flags[i] != BoneFlag::Rest {
            self.flags[i] = other.flags[i];
        }
    }

    /// Adds `additive`'s difference from `reference` on top of this pose, scaled by `w`:
    /// translation `+ w * (a - r)`, rotation `* nlerp(identity, r^-1 * a, w)`, scale
    /// `* lerp(1, a / r, w)`.
    pub fn add_additive(&mut self, additive: &Pose, reference: &Pose, w: f32) {
        if w <= 0.0 {
            return;
        }
        let n = self.len().min(additive.len()).min(reference.len());
        for i in 0..n {
            let dt = additive.translation[i] - reference.translation[i];
            self.translation[i] += dt * w;
            let dr = qmul(reference.rotation[i].inverse(), additive.rotation[i]);
            let dr = nlerp(Quat::IDENTITY, dr, w);
            self.rotation[i] = qnorm(qmul(self.rotation[i], dr));
            let r = reference.scale[i];
            let a = additive.scale[i];
            let ratio = |a: f32, r: f32| if r.abs() > 1e-8 { a / r } else { 1.0 };
            let ds = Vec3::new(ratio(a.x, r.x), ratio(a.y, r.y), ratio(a.z, r.z));
            let ds = Vec3::ONE.lerp(ds, w);
            self.scale[i] = Vec3::new(
                self.scale[i].x * ds.x,
                self.scale[i].y * ds.y,
                self.scale[i].z * ds.z,
            );
        }
    }

    /// Starts a weighted sum: this pose times `w` (rotations are aligned and normalised in
    /// [`Pose::finish_sum`]).
    pub(crate) fn begin_sum(&mut self, w: f32) {
        for i in 0..self.len() {
            self.translation[i] *= w;
            let q = self.rotation[i];
            self.rotation[i] = Quat {
                x: q.x * w,
                y: q.y * w,
                z: q.z * w,
                w: q.w * w,
            };
            self.scale[i] *= w;
        }
    }

    /// Adds `other * w` to a sum begun with [`Pose::begin_sum`].
    pub(crate) fn add_to_sum(&mut self, other: &Pose, w: f32) {
        let n = self.len().min(other.len());
        for i in 0..n {
            self.translation[i] += other.translation[i] * w;
            let q = qalign(self.rotation[i], other.rotation[i]);
            let acc = self.rotation[i];
            self.rotation[i] = Quat {
                x: acc.x + q.x * w,
                y: acc.y + q.y * w,
                z: acc.z + q.z * w,
                w: acc.w + q.w * w,
            };
            self.scale[i] += other.scale[i] * w;
            if other.flags[i] != BoneFlag::Rest {
                self.flags[i] = other.flags[i];
            }
        }
    }

    /// Normalises the rotations of a finished sum.
    pub(crate) fn finish_sum(&mut self) {
        for q in &mut self.rotation {
            *q = qnorm(*q);
        }
    }

    /// Model-space transforms (TRS), including [`Skeleton::origin`].
    pub fn model_transforms(&self, skeleton: &Skeleton, out: &mut [Transform]) {
        let n = self.len().min(skeleton.len()).min(out.len());
        for i in 0..n {
            let local = self.local(i);
            out[i] = match skeleton.parent(i as u16) {
                Some(p) if (p as usize) < i => compose(&out[p as usize], &local),
                _ => compose(&skeleton.origin, &local),
            };
        }
    }

    /// Model-space matrices, including [`Skeleton::origin`]. Exact for any scale.
    pub fn model_matrices(&self, skeleton: &Skeleton, out: &mut [Mat3x4]) {
        let n = self.len().min(skeleton.len()).min(out.len());
        let origin = Mat3x4::from_transform(&skeleton.origin);
        for i in 0..n {
            let local = Mat3x4::from_transform(&self.local(i));
            out[i] = match skeleton.parent(i as u16) {
                Some(p) if (p as usize) < i => out[p as usize].mul(&local),
                _ => origin.mul(&local),
            };
        }
    }

    /// Writes the skinning palette for this pose placed at `placement`, with translations
    /// relative to `camera`. The palette's old `current` becomes its `previous`; on the first
    /// write both are the same.
    pub fn write_palette(
        &self,
        skeleton: &Skeleton,
        placement: Placement,
        camera: WorldPos,
        out: &mut SkinningPalette,
    ) {
        let n = self.len().min(skeleton.len());
        let first = out.current.len() != n;
        std::mem::swap(&mut out.current, &mut out.previous);
        out.current.resize(n, Mat3x4::IDENTITY);
        let world = Mat3x4::from_transform(&Transform {
            translation: placement.position.relative_to(camera),
            rotation: placement.rotation,
            scale: Vec3::ONE,
        });
        let origin = world.mul(&Mat3x4::from_transform(&skeleton.origin));
        // Model matrices first (parents before children), then times the inverse binds.
        for i in 0..n {
            let local = Mat3x4::from_transform(&self.local(i));
            out.current[i] = match skeleton.parent(i as u16) {
                Some(p) if (p as usize) < i => out.current[p as usize].mul(&local),
                _ => origin.mul(&local),
            };
        }
        for i in (0..n).rev() {
            out.current[i] = out.current[i].mul(&skeleton.inverse_bind[i]);
        }
        if first {
            out.previous.clone_from(&out.current);
        }
    }

    /// A stable hash of every joint's bits, for determinism tests.
    pub fn hash(&self) -> u64 {
        let mut h = Fnv::new();
        h.bytes(&self.skeleton.to_le_bytes());
        for i in 0..self.len() {
            let (t, r, s) = (self.translation[i], self.rotation[i], self.scale[i]);
            for v in [t.x, t.y, t.z, r.x, r.y, r.z, r.w, s.x, s.y, s.z] {
                h.f32(v);
            }
        }
        h.0
    }
}

/// Where a pose's model space sits in the world: the capsule's feet and facing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub position: WorldPos,
    pub rotation: Quat,
}

impl Placement {
    pub fn new(position: WorldPos, rotation: Quat) -> Self {
        Self { position, rotation }
    }

    /// A model-space point in the world.
    pub fn to_world(&self, p: Vec3) -> WorldPos {
        self.position.offset(self.rotation.rotate(p))
    }

    /// A world point in model space.
    pub fn to_model(&self, p: WorldPos) -> Vec3 {
        self.rotation.inverse().rotate(p.relative_to(self.position))
    }
}

impl Default for Placement {
    fn default() -> Self {
        Self::new(WorldPos::ORIGIN, Quat::IDENTITY)
    }
}

/// The skinning matrices of one character, the buffer geometry and character rendering bind:
/// contiguous [`Mat3x4`] in skeleton order, each `world(joint) * inverse_bind(joint)` with the
/// translation relative to the camera, for this tick (`current`) and the last (`previous`, for
/// motion vectors). It is the only skinning output of this crate.
///
/// `anim.palette` writes it every frame from the pose drawn between ticks (ANIM-16), so
/// `previous` is the last frame's palette.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkinningPalette {
    pub current: Vec<Mat3x4>,
    pub previous: Vec<Mat3x4>,
    /// `euc_physics::drawn_snaps` when it was last written. When the count changes,
    /// `anim.palette` sets `previous` to `current`, so the joints have no motion on the frame
    /// that draws a snap (REND-28).
    pub snaps: u32,
}

impl Component for SkinningPalette {}

impl SkinningPalette {
    /// A stable hash of the current matrices' bits.
    pub fn hash(&self) -> u64 {
        let mut h = Fnv::new();
        for m in &self.current {
            for v in m.rows.iter().flatten() {
                h.f32(*v);
            }
        }
        h.0
    }

    pub fn is_finite(&self) -> bool {
        self.current.iter().all(Mat3x4::is_finite)
    }
}
