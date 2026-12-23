//! Motion matching's database and search (ANIM-10): rows of pose and trajectory features
//! sampled from a list of clips, normalised per feature group, and an exact nearest-neighbour
//! search bounded by boxes of rows. `reviews/p5/anim10-ruling.md` (R3 to R5).
//!
//! A row's [`MOTION_FEATURES`] values, every one in the character frame at the row's time (the
//! frame [`AnimClip::root_delta`] uses: the root's ground position and yaw then, forward +Z):
//!
//! | Index | Group | Values |
//! |---|---|---|
//! | 0..6 | foot positions | left foot, right foot, model space after `strip_root` (xyz) |
//! | 6..12 | foot velocities | left foot, right foot (xyz, m/s), root motion included |
//! | 12..15 | hip velocity | the hips joint (xyz, m/s), root motion included |
//! | 15..17 | past position | the root [`MOTION_PAST_S`] ago (xz) |
//! | 17..19 | past facing | the model's forward then (xz, unit) |
//! | 19..25 | future positions | the root at each of [`MOTION_FUTURE_S`] ahead (xz each) |
//! | 25..31 | future facings | the model's forward at those times (xz each, unit) |
//!
//! Values 0 to 18 are the current state; 19 to 30 the goal.

use std::sync::Arc;

use euc_math::Transform;

use crate::lod::crowd_clip_key;
use crate::math::Fnv;
use crate::{AnimClip, AnimError, Pose, RootMotionDelta, Skeleton};

/// Features in a row.
pub const MOTION_FEATURES: usize = 31;
/// How far back the past trajectory point is, in seconds.
pub const MOTION_PAST_S: f32 = 0.2;
/// How far ahead the future trajectory points are, in seconds.
pub const MOTION_FUTURE_S: [f32; 3] = [0.2, 0.5, 1.0];
/// Most rows a database may hold.
pub const MAX_MOTION_ROWS: u32 = 1 << 18;
/// Where the goal half of a row starts.
pub(crate) const MOTION_GOAL_START: usize = 19;

/// Candidates in a small box and in a large one.
const SMALL_BOX: usize = 16;
const LARGE_BOX: usize = 64;

/// The feature groups: first index, end, and which weight scales them.
const GROUPS: [(usize, usize, Group); 7] = [
    (0, 6, Group::FootPosition),
    (6, 12, Group::FootVelocity),
    (12, 15, Group::HipVelocity),
    (15, 17, Group::PastPosition),
    (17, 19, Group::PastFacing),
    (19, 25, Group::FuturePosition),
    (25, 31, Group::FutureFacing),
];

#[derive(Clone, Copy)]
enum Group {
    FootPosition,
    FootVelocity,
    HipVelocity,
    PastPosition,
    PastFacing,
    FuturePosition,
    FutureFacing,
}

/// A clip's index in its [`MotionDatabase`], in the order given to [`MotionDatabase::build`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MotionClipId(pub u16);

/// One clip of a motion database.
#[derive(Clone, Debug)]
pub struct MotionClip {
    pub clip: Arc<AnimClip>,
    pub looping: bool,
}

/// One weight per feature group. A weight of 0 leaves the group out of every cost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionWeights {
    pub foot_position: f32,
    pub foot_velocity: f32,
    pub hip_velocity: f32,
    pub past_position: f32,
    pub past_facing: f32,
    pub future_position: f32,
    pub future_facing: f32,
}

impl Default for MotionWeights {
    fn default() -> Self {
        Self {
            foot_position: 1.0,
            foot_velocity: 1.0,
            hip_velocity: 1.0,
            past_position: 1.0,
            past_facing: 1.0,
            future_position: 1.0,
            future_facing: 1.0,
        }
    }
}

impl MotionWeights {
    fn of(&self, group: Group) -> f32 {
        match group {
            Group::FootPosition => self.foot_position,
            Group::FootVelocity => self.foot_velocity,
            Group::HipVelocity => self.hip_velocity,
            Group::PastPosition => self.past_position,
            Group::PastFacing => self.past_facing,
            Group::FuturePosition => self.future_position,
            Group::FutureFacing => self.future_facing,
        }
    }
}

/// How to build a [`MotionDatabase`]: the joints its features read, the sample rate and the
/// group weights.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionDbDesc {
    pub left_foot: String,
    pub right_foot: String,
    pub hips: String,
    /// Rows a second of clip, 10 to 120.
    pub sample_hz: f32,
    pub weights: MotionWeights,
}

impl MotionDbDesc {
    /// The three joints at 30 Hz with every weight 1.
    pub fn new(left_foot: &str, right_foot: &str, hips: &str) -> Self {
        Self {
            left_foot: left_foot.into(),
            right_foot: right_foot.into(),
            hips: hips.into(),
            sample_hz: 30.0,
            weights: MotionWeights::default(),
        }
    }
}

/// Raw (unnormalised) features in the character frame, in the module's order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionQuery {
    pub features: [f32; MOTION_FEATURES],
}

/// A search's answer: the row, its clip and time, and its cost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MatchHit {
    pub clip: MotionClipId,
    pub time_s: f32,
    pub row: u32,
    pub cost: f32,
}

/// What one search did: rows costed to the end, and boxes whose bound was tested.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MotionSearchStats {
    pub rows: u32,
    pub small_boxes: u32,
    pub large_boxes: u32,
}

/// The rows of one clip.
#[derive(Clone, Copy, Debug)]
struct ClipRows {
    first: u32,
    /// `max(1, round(duration × sample_hz))`; a looping clip has this many rows, a one-shot
    /// one more.
    frames: u32,
    count: u32,
}

/// Per-dimension bounds over a run of candidates.
#[derive(Clone, Debug)]
struct Bounds {
    lo: [f32; MOTION_FEATURES],
    hi: [f32; MOTION_FEATURES],
    /// Candidates `start..end` for a small box; small boxes `start..end` for a large one.
    start: u32,
    end: u32,
}

// The bound is summed in the cost's own dimension order, as one indexed loop (R5).
#[allow(clippy::needless_range_loop)]
impl Bounds {
    fn over<'a>(
        rows: impl Iterator<Item = &'a [f32; MOTION_FEATURES]>,
        start: u32,
        end: u32,
    ) -> Self {
        let mut b = Self {
            lo: [f32::INFINITY; MOTION_FEATURES],
            hi: [f32::NEG_INFINITY; MOTION_FEATURES],
            start,
            end,
        };
        for row in rows {
            for d in 0..MOTION_FEATURES {
                b.lo[d] = b.lo[d].min(row[d]);
                b.hi[d] = b.hi[d].max(row[d]);
            }
        }
        b
    }

    /// The squared distance from `q` to the box, summed in dimension order like a row's cost.
    fn bound(&self, q: &[f32; MOTION_FEATURES]) -> f32 {
        let mut sum = 0.0f32;
        for d in 0..MOTION_FEATURES {
            let x = q[d] - q[d].max(self.lo[d]).min(self.hi[d]);
            sum += x * x;
        }
        sum
    }
}

/// Feature database for motion matching. Query is allocation-free.
#[derive(Debug)]
pub struct MotionDatabase {
    skeleton: Arc<Skeleton>,
    clips: Vec<MotionClip>,
    clip_rows: Vec<ClipRows>,
    sample_hz: f32,
    weights: MotionWeights,
    joints: [u16; 3],
    /// Raw features by row.
    raw: Vec<[f32; MOTION_FEATURES]>,
    /// Normalised features by row.
    norm: Vec<[f32; MOTION_FEATURES]>,
    mean: [f32; MOTION_FEATURES],
    /// Per dimension: the group's scale; infinite for a group weighted 0.
    scale: [f32; MOTION_FEATURES],
    candidate: Vec<bool>,
    /// Candidate rows in row order, and their normalised features.
    cand_rows: Vec<u32>,
    cand_norm: Vec<[f32; MOTION_FEATURES]>,
    small: Vec<Bounds>,
    large: Vec<Bounds>,
}

/// Turns `(x, z)` about +Y by `a`, as `Quat::from_axis_angle(UP, a)` does: +Z goes to
/// `(sin a, cos a)`.
fn turn_xz(a: f32, x: f32, z: f32) -> (f32, f32) {
    let (s, c) = (euc_math::det::sin(a), euc_math::det::cos(a));
    (x * c + z * s, z * c - x * s)
}

/// Rows of a clip of `duration` at `sample_hz`.
fn frames_of(duration: f32, sample_hz: f32) -> u32 {
    ((duration * sample_hz).round() as u32).max(1)
}

fn row_time(duration: f32, frames: u32, f: u32) -> f32 {
    duration * f as f32 / frames as f32
}

/// Whether a one-shot row at `t` has its whole trajectory inside the clip.
fn one_shot_candidate(t: f32, duration: f32) -> bool {
    t - MOTION_PAST_S >= 0.0 && t + MOTION_FUTURE_S[2] <= duration
}

/// Scratch for sampling features.
struct Sampler<'a> {
    skeleton: &'a Skeleton,
    joints: [u16; 3],
    pose: Pose,
    model: Vec<Transform>,
}

impl Sampler<'_> {
    /// Model positions of the three joints at `t`, root held as a graph holds it.
    fn joints_at(&mut self, clip: &AnimClip, t: f32) -> Result<[[f32; 3]; 3], AnimError> {
        clip.sample(self.skeleton, t, &mut self.pose)?;
        clip.strip_root(self.skeleton, t, &mut self.pose);
        self.pose.model_transforms(self.skeleton, &mut self.model);
        Ok(self.joints.map(|j| {
            let p = self.model[j as usize].translation;
            [p.x, p.y, p.z]
        }))
    }

    /// The root's motion from `a` forward by `span` (through the loop, or clamped at the end).
    fn delta(
        clip: &AnimClip,
        skeleton: &Skeleton,
        looping: bool,
        a: f32,
        span: f32,
    ) -> RootMotionDelta {
        if looping {
            clip.root_delta_span(skeleton, a, span, true)
        } else {
            clip.root_delta(skeleton, a, (a + span).min(clip.duration_s))
        }
    }

    fn row(
        &mut self,
        clip: &AnimClip,
        looping: bool,
        t: f32,
        h: f32,
    ) -> Result<[f32; MOTION_FEATURES], AnimError> {
        let dur = clip.duration_s;
        let skel = self.skeleton;
        let mut f = [0.0f32; MOTION_FEATURES];
        // Velocities over one sample period ending at `t` (starting at 0 for a one-shot's
        // first rows).
        let (a, span) = if looping {
            ((t - h).rem_euclid(dur.max(f32::MIN_POSITIVE)), h)
        } else {
            let a = (t - h).max(0.0);
            (a, ((a + h).min(dur) - a).max(0.0))
        };
        let b = if looping { t } else { a + span };
        let now = self.joints_at(clip, b)?;
        let before = self.joints_at(clip, a)?;
        let d = Self::delta(clip, skel, looping, a, span);
        for (k, (p, q)) in now.iter().zip(before.iter()).enumerate() {
            let (x, z) = turn_xz(
                -d.yaw_rad,
                q[0] - d.translation_m[0],
                q[2] - d.translation_m[2],
            );
            let placed = [x, q[1] - d.translation_m[1], z];
            let base = if k < 2 { 6 + 3 * k } else { 12 };
            for i in 0..3 {
                f[base + i] = if span > 0.0 {
                    (p[i] - placed[i]) / span
                } else {
                    0.0
                };
            }
        }
        // Foot positions at the row's own time.
        let at = if b == t {
            now
        } else {
            self.joints_at(clip, t)?
        };
        f[0..3].copy_from_slice(&at[0]);
        f[3..6].copy_from_slice(&at[1]);
        // The past point.
        let (pa, pspan) = if looping {
            (
                (t - MOTION_PAST_S).rem_euclid(dur.max(f32::MIN_POSITIVE)),
                MOTION_PAST_S,
            )
        } else {
            let pa = (t - MOTION_PAST_S).max(0.0);
            (pa, t - pa)
        };
        let past = if pspan > 0.0 {
            Self::delta(clip, skel, looping, pa, pspan)
        } else {
            RootMotionDelta::default()
        };
        let (px, pz) = turn_xz(
            -past.yaw_rad,
            -past.translation_m[0],
            -past.translation_m[2],
        );
        f[15] = px;
        f[16] = pz;
        f[17] = euc_math::det::sin(-past.yaw_rad);
        f[18] = euc_math::det::cos(-past.yaw_rad);
        for (i, s) in MOTION_FUTURE_S.iter().enumerate() {
            let d = Self::delta(clip, skel, looping, t, *s);
            f[19 + 2 * i] = d.translation_m[0];
            f[20 + 2 * i] = d.translation_m[2];
            f[25 + 2 * i] = euc_math::det::sin(d.yaw_rad);
            f[26 + 2 * i] = euc_math::det::cos(d.yaw_rad);
        }
        Ok(f)
    }
}

fn motion_err(msg: impl Into<String>) -> AnimError {
    AnimError::Motion(msg.into())
}

impl MotionDatabase {
    /// Samples every clip's rows and normalises them. Refuses bad input with
    /// [`AnimError::Motion`] (or [`AnimError::SkeletonMismatch`]) before sampling anything the
    /// counts already rule out; never panics.
    pub fn build(
        skeleton: Arc<Skeleton>,
        clips: &[MotionClip],
        desc: &MotionDbDesc,
    ) -> Result<Self, AnimError> {
        if clips.is_empty() {
            return Err(motion_err("a motion database needs at least one clip"));
        }
        if clips.len() > usize::from(u16::MAX) {
            return Err(motion_err(format!(
                "{} clips; a motion database holds at most {}",
                clips.len(),
                u16::MAX
            )));
        }
        if !(desc.sample_hz.is_finite() && (10.0..=120.0).contains(&desc.sample_hz)) {
            return Err(motion_err(format!(
                "sample_hz {} is outside 10 to 120",
                desc.sample_hz
            )));
        }
        for (_, _, g) in GROUPS {
            let w = desc.weights.of(g);
            if !(w.is_finite() && w >= 0.0) {
                return Err(motion_err(format!("weight {w} is negative or not finite")));
            }
        }
        let mut joints = [0u16; 3];
        for (slot, name) in joints
            .iter_mut()
            .zip([&desc.left_foot, &desc.right_foot, &desc.hips])
        {
            *slot = skeleton
                .find(name)
                .ok_or_else(|| motion_err(format!("no joint named {name}")))?;
        }
        let mut clip_rows = Vec::with_capacity(clips.len());
        let mut total: u64 = 0;
        let mut candidates: u64 = 0;
        for c in clips {
            if c.clip.skeleton != skeleton.hash {
                return Err(AnimError::SkeletonMismatch {
                    clip: c.clip.skeleton,
                    pose: skeleton.hash,
                });
            }
            let dur = c.clip.duration_s;
            if !(dur.is_finite() && dur >= 0.0) {
                return Err(motion_err(format!(
                    "clip {} has duration {dur}",
                    c.clip.name
                )));
            }
            let frames = frames_of(dur, desc.sample_hz);
            let count = if c.looping { frames } else { frames + 1 };
            if c.looping {
                candidates += u64::from(count);
            } else {
                candidates += (0..count)
                    .filter(|f| one_shot_candidate(row_time(dur, frames, *f), dur))
                    .count() as u64;
            }
            clip_rows.push(ClipRows {
                first: total.min(u64::from(u32::MAX)) as u32,
                frames,
                count,
            });
            total += u64::from(count);
            if total > u64::from(MAX_MOTION_ROWS) {
                return Err(motion_err(format!("more than {MAX_MOTION_ROWS} rows")));
            }
        }
        if candidates == 0 {
            return Err(motion_err(
                "no row can be a match: every clip is a one-shot too short for its trajectory",
            ));
        }

        let h = 1.0 / desc.sample_hz;
        let mut sampler = Sampler {
            skeleton: &skeleton,
            joints,
            pose: Pose::rest(&skeleton),
            model: vec![Transform::IDENTITY; skeleton.len()],
        };
        let mut raw = Vec::with_capacity(total as usize);
        let mut candidate = Vec::with_capacity(total as usize);
        for (c, rows) in clips.iter().zip(&clip_rows) {
            let dur = c.clip.duration_s;
            for f in 0..rows.count {
                let t = row_time(dur, rows.frames, f);
                let row = sampler.row(&c.clip, c.looping, t, h)?;
                if row.iter().any(|v| !v.is_finite()) {
                    return Err(motion_err(format!(
                        "clip {} at {t} s gives a feature that is not finite",
                        c.clip.name
                    )));
                }
                raw.push(row);
                candidate.push(c.looping || one_shot_candidate(t, dur));
            }
        }

        // Normalisation: per-dimension means, per-group scales, summed in f64 in row order.
        let n = raw.len() as f64;
        let mut mean64 = [0.0f64; MOTION_FEATURES];
        for row in &raw {
            for d in 0..MOTION_FEATURES {
                mean64[d] += f64::from(row[d]);
            }
        }
        for m in &mut mean64 {
            *m /= n;
        }
        let mut var64 = [0.0f64; MOTION_FEATURES];
        for row in &raw {
            for d in 0..MOTION_FEATURES {
                let x = f64::from(row[d]) - mean64[d];
                var64[d] += x * x;
            }
        }
        let mean = mean64.map(|m| m as f32);
        let mut scale = [1.0f32; MOTION_FEATURES];
        for (start, end, g) in GROUPS {
            let std: f64 =
                (start..end).map(|d| (var64[d] / n).sqrt()).sum::<f64>() / (end - start) as f64;
            let base = if std.is_finite() && std > 0.0 {
                std as f32
            } else {
                1.0
            };
            let base = if base > 0.0 && base.is_finite() {
                base
            } else {
                1.0
            };
            let w = desc.weights.of(g);
            let s = if w == 0.0 { f32::INFINITY } else { base / w };
            for slot in &mut scale[start..end] {
                *slot = s;
            }
        }
        let norm: Vec<[f32; MOTION_FEATURES]> =
            raw.iter().map(|r| normalise(r, &mean, &scale)).collect();
        if norm.iter().flatten().any(|v| !v.is_finite()) {
            return Err(motion_err("a normalised feature is not finite"));
        }

        let cand_rows: Vec<u32> = (0..raw.len() as u32)
            .filter(|r| candidate[*r as usize])
            .collect();
        let cand_norm: Vec<[f32; MOTION_FEATURES]> =
            cand_rows.iter().map(|r| norm[*r as usize]).collect();
        let small: Vec<Bounds> = (0..cand_norm.len())
            .step_by(SMALL_BOX)
            .map(|s| {
                let e = (s + SMALL_BOX).min(cand_norm.len());
                Bounds::over(cand_norm[s..e].iter(), s as u32, e as u32)
            })
            .collect();
        let per_large = LARGE_BOX / SMALL_BOX;
        let large: Vec<Bounds> = (0..small.len())
            .step_by(per_large)
            .map(|s| {
                let e = (s + per_large).min(small.len());
                let first = small[s].start as usize;
                let last = small[e - 1].end as usize;
                Bounds::over(cand_norm[first..last].iter(), s as u32, e as u32)
            })
            .collect();

        Ok(Self {
            skeleton: Arc::clone(&skeleton),
            clips: clips.to_vec(),
            clip_rows,
            sample_hz: desc.sample_hz,
            weights: desc.weights,
            joints,
            raw,
            norm,
            mean,
            scale,
            candidate,
            cand_rows,
            cand_norm,
            small,
            large,
        })
    }

    pub fn skeleton(&self) -> &Arc<Skeleton> {
        &self.skeleton
    }

    pub fn clips(&self) -> &[MotionClip] {
        &self.clips
    }

    pub fn clip(&self, id: MotionClipId) -> Option<&MotionClip> {
        self.clips.get(usize::from(id.0))
    }

    pub fn find_clip(&self, name: &str) -> Option<MotionClipId> {
        self.clips
            .iter()
            .position(|c| c.clip.name == name)
            .map(|i| MotionClipId(i as u16))
    }

    pub fn sample_hz(&self) -> f32 {
        self.sample_hz
    }

    pub fn weights(&self) -> &MotionWeights {
        &self.weights
    }

    pub fn rows(&self) -> u32 {
        self.raw.len() as u32
    }

    pub fn candidates(&self) -> u32 {
        self.cand_rows.len() as u32
    }

    pub fn is_candidate(&self, row: u32) -> bool {
        self.candidate.get(row as usize).copied().unwrap_or(false)
    }

    /// The row nearest `time_s` in `clip` (wrapped if looping, clamped if not).
    pub fn row_at(&self, clip: MotionClipId, time_s: f32) -> Option<u32> {
        let c = self.clips.get(usize::from(clip.0))?;
        let rows = self.clip_rows[usize::from(clip.0)];
        let dur = c.clip.duration_s;
        let f = if dur > 0.0 && time_s.is_finite() {
            (time_s * rows.frames as f32 / dur).round()
        } else {
            0.0
        };
        let f = if c.looping {
            (f as i64).rem_euclid(i64::from(rows.frames)) as u32
        } else {
            f.clamp(0.0, rows.frames as f32) as u32
        };
        Some(rows.first + f)
    }

    /// The clip and time of a row.
    pub fn row_clip_time(&self, row: u32) -> Option<(MotionClipId, f32)> {
        if row >= self.rows() {
            return None;
        }
        let i = self
            .clip_rows
            .partition_point(|r| r.first <= row)
            .checked_sub(1)?;
        let rows = self.clip_rows[i];
        let dur = self.clips[i].clip.duration_s;
        Some((
            MotionClipId(i as u16),
            row_time(dur, rows.frames, row - rows.first),
        ))
    }

    /// A row's raw features.
    pub fn features(&self, row: u32) -> Option<[f32; MOTION_FEATURES]> {
        self.raw.get(row as usize).copied()
    }

    /// A row's normalised features, as the search compares them.
    pub fn normalised(&self, row: u32) -> Option<[f32; MOTION_FEATURES]> {
        self.norm.get(row as usize).copied()
    }

    /// The query's normalised features.
    pub fn normalise(&self, query: &MotionQuery) -> [f32; MOTION_FEATURES] {
        normalise(&query.features, &self.mean, &self.scale)
    }

    /// The cost of `row` for `query` (any row, candidate or not); infinite past the end.
    pub fn cost(&self, query: &MotionQuery, row: u32) -> f32 {
        let q = self.normalise(query);
        self.norm
            .get(row as usize)
            .map_or(f32::INFINITY, |r| cost(&q, r, f32::INFINITY).0)
    }

    pub fn query(&self, query: &MotionQuery) -> Option<MatchHit> {
        self.query_with_stats(query, &mut MotionSearchStats::default())
    }

    /// The bounded search: large boxes, then small ones, then rows, each skipped once it
    /// cannot beat the best so far. Returns what [`MotionDatabase::query_brute`] returns, to
    /// the bit.
    pub fn query_with_stats(
        &self,
        query: &MotionQuery,
        stats: &mut MotionSearchStats,
    ) -> Option<MatchHit> {
        let q = self.normalise(query);
        let mut best = f32::INFINITY;
        let mut found: Option<usize> = None;
        for large in &self.large {
            stats.large_boxes += 1;
            if large.bound(&q) >= best {
                continue;
            }
            for small in &self.small[large.start as usize..large.end as usize] {
                stats.small_boxes += 1;
                if small.bound(&q) >= best {
                    continue;
                }
                for i in small.start as usize..small.end as usize {
                    let (c, full) = cost(&q, &self.cand_norm[i], best);
                    if full {
                        stats.rows += 1;
                    }
                    if c < best {
                        best = c;
                        found = Some(i);
                    }
                }
            }
        }
        found.map(|i| self.hit(self.cand_rows[i], best))
    }

    /// The CPU reference: every candidate in row order.
    pub fn query_brute(&self, query: &MotionQuery) -> Option<MatchHit> {
        let q = self.normalise(query);
        let mut best = f32::INFINITY;
        let mut found: Option<usize> = None;
        for (i, row) in self.cand_norm.iter().enumerate() {
            let (c, _) = cost(&q, row, f32::INFINITY);
            if c < best {
                best = c;
                found = Some(i);
            }
        }
        found.map(|i| self.hit(self.cand_rows[i], best))
    }

    fn hit(&self, row: u32, cost: f32) -> MatchHit {
        let (clip, time_s) = self.row_clip_time(row).unwrap_or((MotionClipId(0), 0.0));
        MatchHit {
            clip,
            time_s,
            row,
            cost,
        }
    }

    /// FNV-1a 64 over the layout, the clips, the normalisation and every stored row.
    pub fn hash(&self) -> u64 {
        let mut h = Fnv::new();
        h.bytes(&(MOTION_FEATURES as u32).to_le_bytes());
        h.f32(self.sample_hz);
        h.bytes(&self.skeleton.hash.to_le_bytes());
        h.bytes(&(self.clips.len() as u32).to_le_bytes());
        for c in &self.clips {
            h.bytes(&crowd_clip_key(&c.clip.name, c.clip.skeleton).to_le_bytes());
            h.bytes(&[u8::from(c.looping)]);
        }
        for j in self.joints {
            h.bytes(&j.to_le_bytes());
        }
        for v in self.mean.iter().chain(self.scale.iter()) {
            h.f32(*v);
        }
        h.bytes(&self.rows().to_le_bytes());
        for (r, n) in self.raw.iter().zip(&self.norm) {
            for v in r.iter().chain(n.iter()) {
                h.f32(*v);
            }
        }
        for c in &self.candidate {
            h.bytes(&[u8::from(*c)]);
        }
        h.0
    }

    /// Bytes the database holds on the heap.
    pub fn resident_bytes(&self) -> u64 {
        let row = std::mem::size_of::<[f32; MOTION_FEATURES]>();
        let bounds = std::mem::size_of::<Bounds>();
        (self.raw.capacity() * row
            + self.norm.capacity() * row
            + self.cand_norm.capacity() * row
            + self.cand_rows.capacity() * 4
            + self.candidate.capacity()
            + (self.small.capacity() + self.large.capacity()) * bounds
            + self.clip_rows.capacity() * std::mem::size_of::<ClipRows>()
            + self.clips.capacity() * std::mem::size_of::<MotionClip>()) as u64
    }
}

fn normalise(
    x: &[f32; MOTION_FEATURES],
    mean: &[f32; MOTION_FEATURES],
    scale: &[f32; MOTION_FEATURES],
) -> [f32; MOTION_FEATURES] {
    std::array::from_fn(|d| {
        if scale[d].is_infinite() {
            0.0
        } else {
            (x[d] - mean[d]) / scale[d]
        }
    })
}

/// The squared distance in dimension order, stopped once it reaches `stop`. Returns the sum and
/// whether every dimension was added.
fn cost(q: &[f32; MOTION_FEATURES], row: &[f32; MOTION_FEATURES], stop: f32) -> (f32, bool) {
    let mut sum = 0.0f32;
    for d in 0..MOTION_FEATURES {
        let x = q[d] - row[d];
        sum += x * x;
        if sum >= stop {
            return (sum, d + 1 == MOTION_FEATURES);
        }
    }
    (sum, true)
}
