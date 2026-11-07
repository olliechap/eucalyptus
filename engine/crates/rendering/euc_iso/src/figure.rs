//! Figures from bones: a light rig of bones with primitives attached, posed per frame from keyed
//! clips and drawn as [`Prim`]s, so one rig gives every facing. Clips carry timed notifies that
//! fire once per crossing at any frame rate, by the same rule as `euc_animation`'s.
//!
//! Space: the figure's own frame has `x` forward, `y` left and `z` up; a placement turns it by a
//! facing yaw about `z` and moves it to a world position. Each bone has its own frame with its
//! root at the origin and the bone running `length` along its `+z`.

use std::fmt;

use euc_math::{det, Quat, Vec3};

use crate::frame::{Draw, Paint, Prim};

/// Most whole loops one [`ClipPlayer::advance`] may cross; more is clamped, as in
/// `euc_animation` (so a notify fires at most this many times plus one in a tick).
pub const MAX_LOOPS_PER_TICK: u32 = 4;

/// Most bones a rig may have.
pub const MAX_BONES: usize = 256;

/// A rotation of `radians` about `axis`, built with [`euc_math::det`] trigonometry. A zero axis
/// gives the identity.
pub fn rotation_about(axis: Vec3, radians: f32) -> Quat {
    let axis = axis.normalize_or_zero();
    if axis == Vec3::ZERO {
        return Quat::IDENTITY;
    }
    let half = radians * 0.5;
    let s = det::sin(half);
    Quat {
        x: axis.x * s,
        y: axis.y * s,
        z: axis.z * s,
        w: det::cos(half),
    }
}

/// The rotation that applies `b` first and `a` after.
fn qmul(a: Quat, b: Quat) -> Quat {
    Quat {
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
}

fn qnorm(q: Quat) -> Quat {
    let n = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if !n.is_finite() || n <= 0.0 {
        return Quat::IDENTITY;
    }
    let k = 1.0 / n;
    Quat {
        x: q.x * k,
        y: q.y * k,
        z: q.z * k,
        w: q.w * k,
    }
}

/// Normalised linear interpolation along the shorter arc: no trigonometry, so the same keys give
/// the same bits everywhere.
fn nlerp(a: Quat, b: Quat, t: f32) -> Quat {
    let dot = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
    let s = if dot < 0.0 { -1.0 } else { 1.0 };
    let u = 1.0 - t;
    qnorm(Quat {
        x: a.x * u + b.x * s * t,
        y: a.y * u + b.y * s * t,
        z: a.z * u + b.z * s * t,
        w: a.w * u + b.w * s * t,
    })
}

/// A set of a rig's bones, by index (ISO-12), for blending a clip over part of a figure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BoneMask {
    bits: [u64; MAX_BONES / 64],
}

impl BoneMask {
    /// No bones.
    pub const NONE: BoneMask = BoneMask {
        bits: [0; MAX_BONES / 64],
    };
    /// Every bone.
    pub const ALL: BoneMask = BoneMask {
        bits: [u64::MAX; MAX_BONES / 64],
    };

    /// The mask of `bones`; indices past [`MAX_BONES`] are left out.
    pub fn of(bones: &[u16]) -> Self {
        let mut m = Self::NONE;
        for &b in bones {
            m.insert(b);
        }
        m
    }

    pub fn insert(&mut self, bone: u16) {
        if (bone as usize) < MAX_BONES {
            self.bits[bone as usize / 64] |= 1 << (bone % 64);
        }
    }

    pub fn remove(&mut self, bone: u16) {
        if (bone as usize) < MAX_BONES {
            self.bits[bone as usize / 64] &= !(1 << (bone % 64));
        }
    }

    pub fn contains(&self, bone: u16) -> bool {
        (bone as usize) < MAX_BONES && self.bits[bone as usize / 64] & (1 << (bone % 64)) != 0
    }

    /// The bones in either mask.
    pub fn union(self, other: BoneMask) -> BoneMask {
        let mut bits = self.bits;
        for (b, o) in bits.iter_mut().zip(other.bits) {
            *b |= o;
        }
        BoneMask { bits }
    }

    /// The bones not in this mask.
    pub fn inverse(self) -> BoneMask {
        BoneMask {
            bits: self.bits.map(|b| !b),
        }
    }
}

/// One bone's blend: `b` at `weight` 0, `a` at 1, exactly; between, the normalised lerp on the
/// shorter arc.
fn blend_one(a: Quat, b: Quat, weight: f32) -> Quat {
    if weight.is_nan() || weight <= 0.0 {
        b
    } else if weight >= 1.0 {
        a
    } else {
        nlerp(b, a, weight)
    }
}

/// Blends two local poses (turns from rest, as [`Rig::pose`] takes them) into `out` (ISO-12):
/// each bone in `mask` goes from `b` at `weight` 0 to `a` at 1 (exactly at both ends), and every
/// other bone keeps `b`. A pose shorter than the other is the identity past its end. So a keyed
/// clip's pose as `a` with a mask of the arms drives the arms over procedural legs in `b`.
/// Clears `out` first; reuses its storage.
pub fn blend_poses(a: &[Quat], b: &[Quat], weight: f32, mask: &BoneMask, out: &mut Vec<Quat>) {
    out.clear();
    let n = a.len().max(b.len());
    out.extend((0..n).map(|i| {
        let qb = b.get(i).copied().unwrap_or(Quat::IDENTITY);
        if i < MAX_BONES && mask.contains(i as u16) {
            blend_one(a.get(i).copied().unwrap_or(Quat::IDENTITY), qb, weight)
        } else {
            qb
        }
    }));
}

fn clamp_time(t: f32, duration: f32) -> f32 {
    if t.is_finite() {
        t.clamp(0.0, duration.max(0.0))
    } else {
        0.0
    }
}

/// Why a bone or part was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum FigureError {
    /// A bone's parent is not an earlier bone.
    BadParent { parent: u16 },
    /// A bone's length is negative or not finite, or its offset or rest is not finite.
    BadBone,
    /// The rig already has [`MAX_BONES`] bones.
    TooManyBones,
    /// A part names a bone the rig does not have.
    NoSuchBone { bone: u16 },
}

impl fmt::Display for FigureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FigureError::BadParent { parent } => {
                write!(f, "bone parent {parent} is not an earlier bone")
            }
            FigureError::BadBone => f.write_str("bone length, offset or rest is not valid"),
            FigureError::TooManyBones => write!(f, "a rig has at most {MAX_BONES} bones"),
            FigureError::NoSuchBone { bone } => write!(f, "no bone {bone}"),
        }
    }
}

impl std::error::Error for FigureError {}

/// One bone. Its root sits at `offset` from its parent's tip, in the parent's frame (a root bone:
/// from the figure's origin, in the figure's frame), turned by `rest` from the parent's frame;
/// it runs `length` along its own `+z`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bone {
    pub parent: Option<u16>,
    pub length: f32,
    pub offset: Vec3,
    pub rest: Quat,
}

impl Bone {
    /// A bone straight on from its parent's tip.
    pub fn new(parent: Option<u16>, length: f32) -> Self {
        Self {
            parent,
            length,
            offset: Vec3::ZERO,
            rest: Quat::IDENTITY,
        }
    }

    pub fn with_offset(self, offset: Vec3) -> Self {
        Self { offset, ..self }
    }

    pub fn with_rest(self, rest: Quat) -> Self {
        Self { rest, ..self }
    }
}

/// A primitive in a bone's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PartShape {
    /// A capsule from the bone's root to its tip.
    Limb {
        radius: f32,
    },
    Sphere {
        center: Vec3,
        radius: f32,
    },
    Capsule {
        a: Vec3,
        b: Vec3,
        radius: f32,
    },
    /// A box drawn upright (as [`Prim::Box`] is): its centre follows the bone, and it turns by the
    /// yaw the bone's `x` axis has on the ground. Exact for bones that only turn about `z`.
    Box {
        center: Vec3,
        half: Vec3,
    },
}

/// A primitive attached to a bone, painted with `paint`. Parts draw in the order they were added.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub bone: u16,
    pub shape: PartShape,
    pub paint: Paint,
}

/// Where a figure stands: its origin at `position` (world metres), turned by `facing` radians
/// about `z` from facing `+x`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigurePlacement {
    pub position: Vec3,
    pub facing: f32,
}

impl FigurePlacement {
    pub fn new(position: Vec3, facing: f32) -> Self {
        Self { position, facing }
    }

    pub fn rotation(&self) -> Quat {
        rotation_about(Vec3::Z, self.facing)
    }

    /// A point in the figure's frame, in the world.
    pub fn to_world(&self, p: Vec3) -> Vec3 {
        self.position + self.rotation().rotate(p)
    }
}

/// A posed bone in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BonePose {
    pub root: Vec3,
    pub tip: Vec3,
    pub rotation: Quat,
}

impl BonePose {
    /// A point in the bone's frame, in the world.
    pub fn to_world(&self, p: Vec3) -> Vec3 {
        self.root + self.rotation.rotate(p)
    }
}

/// Bones in parent-first order and the parts attached to them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rig {
    bones: Vec<Bone>,
    parts: Vec<Part>,
}

impl Rig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bones(&self) -> &[Bone] {
        &self.bones
    }

    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The mask of `bone` and every bone below it (ISO-12): an arm and its hand, so a clip can
    /// drive them while code drives the rest. Empty for a bone the rig does not have.
    pub fn subtree_mask(&self, bone: u16) -> BoneMask {
        let mut mask = BoneMask::NONE;
        if bone as usize >= self.bones.len() {
            return mask;
        }
        mask.insert(bone);
        // Parents come first, so one pass in order finds every descendant.
        for (i, b) in self.bones.iter().enumerate().skip(bone as usize + 1) {
            if b.parent.is_some_and(|p| mask.contains(p)) {
                mask.insert(i as u16);
            }
        }
        mask
    }

    /// Adds a bone and returns its index. Its parent must already be in the rig.
    pub fn add_bone(&mut self, bone: Bone) -> Result<u16, FigureError> {
        if self.bones.len() >= MAX_BONES {
            return Err(FigureError::TooManyBones);
        }
        if let Some(parent) = bone.parent
            && parent as usize >= self.bones.len()
        {
            return Err(FigureError::BadParent { parent });
        }
        let r = bone.rest;
        let finite = [
            bone.offset.x,
            bone.offset.y,
            bone.offset.z,
            r.x,
            r.y,
            r.z,
            r.w,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !bone.length.is_finite() || bone.length < 0.0 || !finite {
            return Err(FigureError::BadBone);
        }
        self.bones.push(Bone {
            rest: qnorm(bone.rest),
            ..bone
        });
        Ok((self.bones.len() - 1) as u16)
    }

    /// Attaches a part to a bone already in the rig.
    pub fn add_part(&mut self, part: Part) -> Result<(), FigureError> {
        if part.bone as usize >= self.bones.len() {
            return Err(FigureError::NoSuchBone { bone: part.bone });
        }
        self.parts.push(part);
        Ok(())
    }

    /// Poses every bone in world space: `local[i]` turns bone `i` from its rest (a missing entry
    /// is the identity), and `place` stands the figure in the world. Clears `out` first.
    pub fn pose(&self, local: &[Quat], place: FigurePlacement, out: &mut Vec<BonePose>) {
        out.clear();
        let facing = place.rotation();
        for (i, bone) in self.bones.iter().enumerate() {
            let anim = local.get(i).copied().map(qnorm).unwrap_or(Quat::IDENTITY);
            let (base, frame) = match bone.parent {
                Some(p) => {
                    let p = out[p as usize];
                    (p.tip, p.rotation)
                }
                None => (place.position, facing),
            };
            let rotation = qnorm(qmul(frame, qmul(bone.rest, anim)));
            let root = base + frame.rotate(bone.offset);
            let tip = root + rotation.rotate(Vec3::new(0.0, 0.0, bone.length));
            out.push(BonePose {
                root,
                tip,
                rotation,
            });
        }
    }

    /// Appends the rig's parts, posed by `posed` (from [`Rig::pose`]), to `out` as world
    /// primitives in the order they were added.
    pub fn append_draws<'a>(&self, posed: &[BonePose], out: &mut Vec<Draw<'a>>) {
        for part in &self.parts {
            let Some(b) = posed.get(part.bone as usize) else {
                continue;
            };
            let prim = match part.shape {
                PartShape::Limb { radius } => Prim::Capsule {
                    a: b.root,
                    b: b.tip,
                    radius,
                },
                PartShape::Sphere { center, radius } => Prim::Sphere {
                    center: b.to_world(center),
                    radius,
                },
                PartShape::Capsule { a, b: end, radius } => Prim::Capsule {
                    a: b.to_world(a),
                    b: b.to_world(end),
                    radius,
                },
                PartShape::Box { center, half } => {
                    let x = b.rotation.rotate(Vec3::X);
                    let yaw = if x.x * x.x + x.y * x.y > 1e-12 {
                        det::atan2(x.y, x.x)
                    } else {
                        0.0
                    };
                    Prim::Box {
                        center: b.to_world(center),
                        half,
                        yaw,
                    }
                }
            };
            out.push(Draw::new(prim, part.paint));
        }
    }

    /// Samples `clip` at `time_s`, poses the rig at `place` and appends its draws to `out`.
    pub fn draw_clip<'a>(
        &self,
        clip: &FigureClip,
        time_s: f32,
        place: FigurePlacement,
        out: &mut Vec<Draw<'a>>,
    ) {
        let mut local = Vec::with_capacity(self.bones.len());
        clip.sample(self.bones.len(), time_s, &mut local);
        let mut posed = Vec::with_capacity(self.bones.len());
        self.pose(&local, place, &mut posed);
        self.append_draws(&posed, out);
    }
}

/// A rotation key: the bone's turn from its rest at `time_s`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigureKey {
    pub time_s: f32,
    pub rotation: Quat,
}

/// One bone's keys in time order.
#[derive(Clone, Debug, PartialEq)]
pub struct FigureTrack {
    pub bone: u16,
    pub keys: Vec<FigureKey>,
}

/// A notify marker at a time in a clip; `id` is the game's own cue number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigureNotify {
    pub time_s: f32,
    pub id: u32,
}

/// Keyed poses over `duration_s`, looping or not, with notify markers. Keys interpolate linearly
/// (normalised, along the shorter arc) and hold before the first and after the last key; a
/// looping clip that should be seamless keys its last time like its first.
#[derive(Clone, Debug, PartialEq)]
pub struct FigureClip {
    duration_s: f32,
    looping: bool,
    tracks: Vec<FigureTrack>,
    notifies: Vec<FigureNotify>,
}

impl FigureClip {
    /// A duration that is negative or not finite is 0. A looping clip of length 0 plays once.
    pub fn new(duration_s: f32, looping: bool) -> Self {
        let duration_s = if duration_s.is_finite() {
            duration_s.max(0.0)
        } else {
            0.0
        };
        Self {
            duration_s,
            looping,
            tracks: Vec::new(),
            notifies: Vec::new(),
        }
    }

    pub fn duration_s(&self) -> f32 {
        self.duration_s
    }

    /// Whether the clip wraps (a clip of length 0 never does).
    pub fn looping(&self) -> bool {
        self.looping && self.duration_s > 0.0
    }

    pub fn tracks(&self) -> &[FigureTrack] {
        &self.tracks
    }

    /// The markers in time order.
    pub fn notifies(&self) -> &[FigureNotify] {
        &self.notifies
    }

    /// Adds a rotation key for `bone`. Times outside the clip are clamped into it; a key at the
    /// same time as one already there goes after it.
    pub fn add_key(&mut self, bone: u16, time_s: f32, rotation: Quat) {
        let time_s = clamp_time(time_s, self.duration_s);
        let rotation = qnorm(rotation);
        let at = self.tracks.partition_point(|t| t.bone < bone);
        if self.tracks.get(at).is_none_or(|t| t.bone != bone) {
            self.tracks.insert(
                at,
                FigureTrack {
                    bone,
                    keys: Vec::new(),
                },
            );
        }
        let keys = &mut self.tracks[at].keys;
        let k = keys.partition_point(|k| k.time_s <= time_s);
        keys.insert(k, FigureKey { time_s, rotation });
    }

    /// Adds a notify marker. Times outside the clip are clamped into it.
    pub fn add_notify(&mut self, time_s: f32, id: u32) {
        let time_s = clamp_time(time_s, self.duration_s);
        let at = self.notifies.partition_point(|n| n.time_s <= time_s);
        self.notifies.insert(at, FigureNotify { time_s, id });
    }

    /// Writes each of `bones` bones' turn from rest at `time_s` (clamped into the clip) to `out`,
    /// the identity for bones without keys. Clears `out` first.
    pub fn sample(&self, bones: usize, time_s: f32, out: &mut Vec<Quat>) {
        out.clear();
        out.resize(bones, Quat::IDENTITY);
        let t = clamp_time(time_s, self.duration_s);
        for track in &self.tracks {
            let Some(slot) = out.get_mut(track.bone as usize) else {
                continue;
            };
            if let Some(q) = sample_track(&track.keys, t) {
                *slot = q;
            }
        }
    }

    /// Blends this clip at `time_s` over `pose` in place (ISO-12): each bone of `pose` in `mask`
    /// goes toward the clip's turn for it (the identity for a bone without keys) by `weight`, 0
    /// leaving it and 1 taking the clip's exactly; the other bones keep `pose`. The same as
    /// [`blend_poses`] of [`FigureClip::sample`] over `pose`, with no allocation, so code can
    /// pose the legs and a clip the arms each frame.
    pub fn sample_over(&self, time_s: f32, weight: f32, mask: &BoneMask, pose: &mut [Quat]) {
        if weight.is_nan() || weight <= 0.0 {
            return;
        }
        let t = clamp_time(time_s, self.duration_s);
        let mut tracks = self.tracks.iter().peekable();
        for (i, slot) in pose.iter_mut().enumerate().take(MAX_BONES) {
            // Tracks are in bone order.
            while tracks.next_if(|tr| (tr.bone as usize) < i).is_some() {}
            let keyed = tracks
                .peek()
                .filter(|tr| tr.bone as usize == i)
                .and_then(|tr| sample_track(&tr.keys, t));
            if !mask.contains(i as u16) {
                continue;
            }
            *slot = blend_one(keyed.unwrap_or(Quat::IDENTITY), *slot, weight);
        }
    }
}

/// A track's turn at `t` (already clamped into the clip), `None` without keys.
fn sample_track(keys: &[FigureKey], t: f32) -> Option<Quat> {
    let next = keys.partition_point(|k| k.time_s <= t);
    match (
        next.checked_sub(1).map(|i| keys[i]),
        keys.get(next).copied(),
    ) {
        (None, None) => None,
        (None, Some(k)) | (Some(k), None) => Some(k.rotation),
        (Some(a), Some(b)) => {
            let span = b.time_s - a.time_s;
            let f = if span > 0.0 {
                (t - a.time_s) / span
            } else {
                1.0
            };
            Some(nlerp(a.rotation, b.rotation, f.clamp(0.0, 1.0)))
        }
    }
}

/// A cursor playing one [`FigureClip`]. Notifies fire once per crossing whatever the steps: the
/// markers crossed moving from the stored time to the next stored time, so consecutive advances
/// cover the clip's timeline without gaps or overlaps. A marker at 0 fires on the first advance.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClipPlayer {
    time_s: f32,
    started: bool,
}

impl ClipPlayer {
    /// A player at the start, before its first advance.
    pub fn new() -> Self {
        Self::default()
    }

    /// The time to sample the clip at, in `[0, duration]` (`[0, duration)` when looping).
    pub fn time_s(&self) -> f32 {
        self.time_s
    }

    /// Back to the start; the next advance fires a marker at 0 again.
    pub fn restart(&mut self) {
        *self = Self::new();
    }

    /// Whether a clip that does not loop has reached its end.
    pub fn finished(&self, clip: &FigureClip) -> bool {
        self.started && !clip.looping() && self.time_s >= clip.duration_s
    }

    /// Moves the cursor `dt` seconds forward and pushes the ids of the markers it crossed to
    /// `out` in time order: markers in `(from, to]`, wrapping at the end when the clip loops (at
    /// most [`MAX_LOOPS_PER_TICK`] whole loops; the rest are skipped). A `dt` that is negative or
    /// not finite does nothing.
    pub fn advance(&mut self, clip: &FigureClip, dt: f32, out: &mut Vec<u32>) {
        if !dt.is_finite() || dt < 0.0 {
            return;
        }
        let dur = clip.duration_s;
        let from = clamp_time(self.time_s, dur);
        let fresh = !self.started;
        self.started = true;
        // Whether a marker at `m` is after the cursor's start in the first pass.
        let after_from = |m: f32| fresh || from < m;
        if !clip.looping() {
            let to = (from as f64 + dt as f64).min(dur as f64) as f32;
            let to = to.max(from);
            for n in &clip.notifies {
                if after_from(n.time_s) && n.time_s <= to {
                    out.push(n.id);
                }
            }
            self.time_s = to;
            return;
        }
        let (d, end) = (dur as f64, from as f64 + dt as f64);
        let mut loops = (end / d).floor();
        let mut to = (end - loops * d) as f32;
        if to >= dur {
            to = 0.0;
            loops += 1.0;
        }
        let to = to.max(0.0);
        let loops = (loops.max(0.0) as u64).min(MAX_LOOPS_PER_TICK as u64) as u32;
        if loops == 0 {
            for n in &clip.notifies {
                if after_from(n.time_s) && n.time_s <= to {
                    out.push(n.id);
                }
            }
        } else {
            // The rest of this pass, the whole loops between, then the start of the last.
            for n in &clip.notifies {
                if after_from(n.time_s) {
                    out.push(n.id);
                }
            }
            for _ in 1..loops {
                out.extend(clip.notifies.iter().map(|n| n.id));
            }
            for n in &clip.notifies {
                if n.time_s <= to {
                    out.push(n.id);
                }
            }
        }
        self.time_s = to;
    }
}
