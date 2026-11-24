//! The interaction field (TERR-10): characters and vehicles bend and flatten the ground cover
//! they move through, and leave trails that straighten over `foliage.interaction_decay_s`.
//!
//! **The field** is [`INTERACTION_TEXELS`]² texels over `foliage.interaction_window_m` (0.25 m
//! texels at the default 64 m), centred on the main view and addressed toroidally: the texel
//! of world texel `(tx, tz)` is `(tx mod 256, tz mod 256)`, so the window follows the camera
//! without copying. Each texel holds a bend vector as two `i16` (x low, z high), 32,767 being a
//! plant laid flat.
//!
//! **A frame** ([`InteractionField::step`] on the CPU, [`INTERACTION_PASS`] on the GPU, the
//! same integer arithmetic over the same words, so the two agree bit for bit):
//! 1. texels that entered the window since the last frame start straight;
//! 2. every texel moves toward straight by `32767 · dt / decay_s` a component;
//! 3. each [`InteractionStamp`] (a segment from where it was to where it is, with a radius and a
//!    strength) bends the texels within its radius away from the segment by
//!    `strength · (1 − d / r)`, and a texel keeps the stronger of what it had and this.
//!
//! Positions are in quarter texels relative to the window's corner, distances by an integer
//! square root. A stamp swept more than 64 texels in a frame (a teleport) is taken at its end.
//!
//! The field is drawing only: nothing in the simulation reads it, and what grows is unchanged.

use euc_math::{Vec2, WorldPos};

/// The compute pass that steps the field, as it appears in timings.
pub const INTERACTION_PASS: &str = "foliage.interaction";
/// The setting for the window's size in metres.
pub const INTERACTION_WINDOW: &str = "foliage.interaction_window_m";
/// The setting for the seconds a full bend takes to straighten.
pub const INTERACTION_DECAY: &str = "foliage.interaction_decay_s";
/// The field's texels a side, whatever the window's size.
pub const INTERACTION_TEXELS: u32 = 256;
/// Stamps a frame; more are left out (the first ones are kept).
pub const MAX_INTERACTION_STAMPS: usize = 64;
/// `foliage.interaction_window_m`'s default.
pub const DEFAULT_INTERACTION_WINDOW_M: f32 = 64.0;
/// `foliage.interaction_decay_s`'s default (the spec's "decays over ~20 s").
pub const DEFAULT_INTERACTION_DECAY_S: f32 = 20.0;
/// The longest step a frame's decay takes, in seconds: a hitch does not wipe the trails.
pub const MAX_INTERACTION_DT_S: f32 = 0.25;

const TEXELS: usize = (INTERACTION_TEXELS * INTERACTION_TEXELS) as usize;
/// Quarter texels a texel.
const SUB: i64 = 4;
/// A stamp's radius in quarter texels is at most this (32 texels, 8 m at the default window).
const MAX_RADIUS: i64 = 128;
/// A stamp swept further than this in quarter texels on either axis is taken at its end.
const MAX_SWEEP: i64 = 256;
/// Stamp coordinates are clamped to this range of quarter texels (a window either side).
const COORD_RANGE: (i64, i64) = (-1024, 2048);
/// The words of one step: a header of 8, then 8 a stamp.
pub(crate) const STEP_WORDS: usize = 8 + 8 * MAX_INTERACTION_STAMPS;
const FULL: i32 = 32767;

/// One thing bending ground cover this frame: a foot, a body or a wheel, swept from where it
/// was last frame to where it is. A game gives the frame's stamps to
/// [`crate::GroundCoverHandle::set_interactions`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InteractionStamp {
    /// Where it was last frame; the same as `to` for one that stands still or just arrived.
    pub from: WorldPos,
    pub to: WorldPos,
    /// How far from its path it bends plants, in metres (at most 32 texels: 8 m at the default
    /// window).
    pub radius_m: f32,
    /// How far over it lays a plant at its path, 0 to 1: 1 flattens (a wheel), 0.4 bends (a
    /// person walking).
    pub strength: f32,
}

impl InteractionStamp {
    /// A stamp standing at `pos`.
    pub fn at(pos: WorldPos, radius_m: f32, strength: f32) -> InteractionStamp {
        InteractionStamp {
            from: pos,
            to: pos,
            radius_m,
            strength,
        }
    }
}

/// One frame's step of the field: the words both the GPU pass and the CPU twin read.
#[derive(Clone, Debug)]
pub(crate) struct InteractionStep {
    pub(crate) words: Vec<u32>,
    /// The window's corner in world texels after the step.
    pub(crate) origin: [i64; 2],
    /// Metres a texel.
    pub(crate) texel_m: f64,
    /// Whether the step changes nothing: no stamps, no decay, no move.
    pub(crate) idle: bool,
}

/// The window of the field: its corner in world texels and the metres a texel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InteractionWindow {
    pub(crate) origin: [i64; 2],
    pub(crate) window_m: f32,
}

impl InteractionStep {
    /// The step from `last` (the window after the last step, `None` before the first) for a
    /// window of `window_m` centred on `eye`, `dt_s` seconds on, with `stamps`.
    pub(crate) fn plan(
        last: Option<InteractionWindow>,
        eye: WorldPos,
        window_m: f32,
        dt_s: f32,
        decay_s: f32,
        stamps: &[InteractionStamp],
    ) -> InteractionStep {
        let window_m = if window_m.is_finite() && window_m > 0.0 {
            window_m
        } else {
            DEFAULT_INTERACTION_WINDOW_M
        };
        let texel_m = f64::from(window_m) / f64::from(INTERACTION_TEXELS);
        let half = i64::from(INTERACTION_TEXELS / 2);
        let corner = |v: f64| {
            if v.is_finite() {
                (v / texel_m).floor() as i64 - half
            } else {
                0
            }
        };
        let origin = [corner(eye.0.x), corner(eye.0.z)];
        let side = i64::from(INTERACTION_TEXELS);
        let (delta, reset) = match last {
            Some(w) if w.window_m == window_m => {
                let d = [origin[0] - w.origin[0], origin[1] - w.origin[1]];
                if d[0].abs() >= side || d[1].abs() >= side {
                    ([0, 0], true)
                } else {
                    (d, false)
                }
            }
            _ => ([0, 0], true),
        };
        let dt = if dt_s.is_finite() {
            dt_s.clamp(0.0, MAX_INTERACTION_DT_S)
        } else {
            0.0
        };
        let decay = if decay_s.is_finite() && decay_s > 0.0 {
            ((f64::from(FULL) * f64::from(dt) / f64::from(decay_s)).round() as i64)
                .clamp(0, i64::from(FULL))
        } else {
            i64::from(FULL)
        };
        let mut words = vec![0u32; STEP_WORDS];
        words[0] = origin[0].rem_euclid(side) as u32;
        words[1] = origin[1].rem_euclid(side) as u32;
        words[2] = decay as u32;
        words[4] = delta[0] as i32 as u32;
        words[5] = delta[1] as i32 as u32;
        words[6] = u32::from(reset);
        let to_units = |p: WorldPos| -> Option<[i64; 2]> {
            let q = |v: f64, o: i64| {
                let units = ((v / texel_m) - o as f64) * SUB as f64;
                units
                    .is_finite()
                    .then(|| (units.round() as i64).clamp(COORD_RANGE.0, COORD_RANGE.1))
            };
            Some([q(p.0.x, origin[0])?, q(p.0.z, origin[1])?])
        };
        let mut count = 0usize;
        for stamp in stamps {
            if count == MAX_INTERACTION_STAMPS {
                break;
            }
            let (Some(b), Some(a)) = (to_units(stamp.to), to_units(stamp.from)) else {
                continue;
            };
            let a = if (b[0] - a[0]).abs() > MAX_SWEEP || (b[1] - a[1]).abs() > MAX_SWEEP {
                b
            } else {
                a
            };
            let radius = f64::from(stamp.radius_m) / texel_m * SUB as f64;
            let strength = f64::from(stamp.strength);
            if !radius.is_finite() || !strength.is_finite() {
                continue;
            }
            let radius = (radius.round() as i64).clamp(1, MAX_RADIUS);
            let strength = (strength.clamp(0.0, 1.0) * f64::from(FULL)).round() as i64;
            if strength == 0 {
                continue;
            }
            let at = 8 + count * 8;
            for (k, v) in [a[0], a[1], b[0], b[1], radius, strength]
                .into_iter()
                .enumerate()
            {
                words[at + k] = v as i32 as u32;
            }
            count += 1;
        }
        words[3] = count as u32;
        InteractionStep {
            words,
            origin,
            texel_m,
            idle: count == 0 && decay == 0 && !reset && delta == [0, 0],
        }
    }
}

/// `floor(√n)`, exactly, bit by bit: the pass's `isqrt`.
pub(crate) fn isqrt(n: u32) -> u32 {
    let mut x = n;
    let mut r = 0u32;
    let mut b = 1u32 << 30;
    while b > x {
        b >>= 2;
    }
    while b != 0 {
        if x >= r + b {
            x -= r + b;
            r = (r >> 1) + b;
        } else {
            r >>= 1;
        }
        b >>= 2;
    }
    r
}

fn unpack(w: u32) -> [i32; 2] {
    [((w << 16) as i32) >> 16, (w as i32) >> 16]
}

fn pack(v: [i32; 2]) -> u32 {
    (v[0] as u32 & 0xffff) | ((v[1] as u32) << 16)
}

fn mag2(v: [i32; 2]) -> u32 {
    (v[0] * v[0]) as u32 + (v[1] * v[1]) as u32
}

fn toward_zero(v: i32, step: i32) -> i32 {
    if v > 0 {
        (v - step).max(0)
    } else {
        (v + step).min(0)
    }
}

/// The pass's kernel for one texel, in the same integer arithmetic.
fn texel(index: usize, old: u32, w: &[u32]) -> u32 {
    let side = INTERACTION_TEXELS;
    let (i, j) = (index as u32 % side, index as u32 / side);
    let lx = ((i + side - w[0]) % side) as i32;
    let lz = ((j + side - w[1]) % side) as i32;
    let (dx, dz) = (w[4] as i32, w[5] as i32);
    let s = side as i32;
    let kept = w[6] == 0 && (0..s).contains(&(lx + dx)) && (0..s).contains(&(lz + dz));
    let mut v = if kept { unpack(old) } else { [0, 0] };
    let step = w[2] as i32;
    v = [toward_zero(v[0], step), toward_zero(v[1], step)];
    let c = [4 * lx + 2, 4 * lz + 2];
    for k in 0..w[3] as usize {
        let at = 8 + k * 8;
        let a = [w[at] as i32, w[at + 1] as i32];
        let b = [w[at + 2] as i32, w[at + 3] as i32];
        let (r, strength) = (w[at + 4] as i32, w[at + 5] as i32);
        let ab = [b[0] - a[0], b[1] - a[1]];
        let ap = [c[0] - a[0], c[1] - a[1]];
        let len2 = ab[0] * ab[0] + ab[1] * ab[1];
        let t = if len2 > 0 {
            ((ap[0] * ab[0] + ap[1] * ab[1]) * 256 / len2).clamp(0, 256)
        } else {
            0
        };
        let d = [
            c[0] * 256 - (a[0] * 256 + ab[0] * t),
            c[1] * 256 - (a[1] * 256 + ab[1] * t),
        ];
        let d = [(d[0] + 128) >> 8, (d[1] + 128) >> 8];
        let dist2 = d[0] * d[0] + d[1] * d[1];
        if dist2 >= r * r {
            continue;
        }
        let dist = isqrt(dist2 as u32) as i32;
        if dist == 0 {
            continue;
        }
        let fall = (r - dist) * FULL / r;
        let amount = (strength * fall) >> 15;
        let dir = [d[0] * FULL / dist, d[1] * FULL / dist];
        let bend = [(dir[0] * amount) >> 15, (dir[1] * amount) >> 15];
        if mag2(bend) > mag2(v) {
            v = bend;
        }
    }
    pack(v)
}

/// The field's CPU twin: what [`INTERACTION_PASS`] holds after the same steps.
#[derive(Clone, Debug)]
pub struct InteractionField {
    window: Option<InteractionWindow>,
    texel_m: f64,
    texels: Vec<u32>,
}

impl Default for InteractionField {
    fn default() -> Self {
        Self::new()
    }
}

impl InteractionField {
    /// A field with every plant straight and no window yet.
    pub fn new() -> InteractionField {
        InteractionField {
            window: None,
            texel_m: f64::from(DEFAULT_INTERACTION_WINDOW_M) / f64::from(INTERACTION_TEXELS),
            texels: vec![0; TEXELS],
        }
    }

    /// One frame: the window of `window_m` moves to `eye`, `dt_s` seconds pass (at most
    /// [`MAX_INTERACTION_DT_S`]) of a decay of `decay_s`, and `stamps` bend the plants.
    pub fn step(
        &mut self,
        eye: WorldPos,
        window_m: f32,
        dt_s: f32,
        decay_s: f32,
        stamps: &[InteractionStamp],
    ) {
        let step = InteractionStep::plan(self.window, eye, window_m, dt_s, decay_s, stamps);
        self.apply(&step, window_m);
    }

    pub(crate) fn apply(&mut self, step: &InteractionStep, window_m: f32) {
        for (index, t) in self.texels.iter_mut().enumerate() {
            *t = texel(index, *t, &step.words);
        }
        self.window = Some(InteractionWindow {
            origin: step.origin,
            window_m,
        });
        self.texel_m = step.texel_m;
    }

    /// Every texel as the pass stores it, texel `(i, j)` at `j * 256 + i`.
    pub fn texels(&self) -> &[u32] {
        &self.texels
    }

    /// The window's corner in world texels, after the first step.
    pub fn origin(&self) -> Option<[i64; 2]> {
        self.window.map(|w| w.origin)
    }

    /// The bend at `pos`: its direction and how far over, 1 laid flat. Zero outside the window.
    pub fn bend_at(&self, pos: WorldPos) -> Vec2 {
        let Some(w) = self.window else {
            return Vec2::ZERO;
        };
        let side = i64::from(INTERACTION_TEXELS);
        let tx = (pos.0.x / self.texel_m).floor();
        let tz = (pos.0.z / self.texel_m).floor();
        if !tx.is_finite() || !tz.is_finite() {
            return Vec2::ZERO;
        }
        let (tx, tz) = (tx as i64, tz as i64);
        let (lx, lz) = (tx - w.origin[0], tz - w.origin[1]);
        if !(0..side).contains(&lx) || !(0..side).contains(&lz) {
            return Vec2::ZERO;
        }
        let index = tz.rem_euclid(side) * side + tx.rem_euclid(side);
        let [x, z] = unpack(self.texels[index as usize]);
        Vec2::new(x as f32, z as f32) / FULL as f32
    }
}

/// The interaction pass: [`InteractionField::step`] in WGSL, one invocation a texel. Group 0:
/// the field (read and written in place; a texel reads only itself) and the step's words.
pub fn interaction_wgsl() -> String {
    format!(
        "const STEP_VEC4S: u32 = {}u;\n{INTERACTION_WGSL}",
        STEP_WORDS / 4
    )
}

const INTERACTION_WGSL: &str = r#"
@group(0) @binding(0) var<storage, read_write> field: array<u32>;
@group(0) @binding(1) var<uniform> step: array<vec4<u32>, STEP_VEC4S>;

fn isqrt(n: u32) -> u32 {
    var x = n;
    var r = 0u;
    var b = 1u << 30u;
    while (b > x) {
        b = b >> 2u;
    }
    loop {
        if (b == 0u) {
            break;
        }
        if (x >= r + b) {
            x = x - (r + b);
            r = (r >> 1u) + b;
        } else {
            r = r >> 1u;
        }
        b = b >> 2u;
    }
    return r;
}

fn toward_zero(v: i32, s: i32) -> i32 {
    if (v > 0) {
        return max(v - s, 0);
    }
    return min(v + s, 0);
}

fn mag2(v: vec2<i32>) -> u32 {
    return u32(v.x * v.x) + u32(v.y * v.y);
}

@compute @workgroup_size(64)
fn cs_interaction(@builtin(global_invocation_id) gid: vec3<u32>) {
    let head = step[0];
    let shift = bitcast<vec4<i32>>(step[1]);
    let index = gid.x;
    if (index >= 65536u) {
        return;
    }
    let i = index % 256u;
    let j = index / 256u;
    let lx = i32((i + 256u - head.x) % 256u);
    let lz = i32((j + 256u - head.y) % 256u);
    let mx = lx + shift.x;
    let mz = lz + shift.y;
    let kept = shift.z == 0 && mx >= 0 && mx < 256 && mz >= 0 && mz < 256;
    let old = field[index];
    var v = vec2<i32>(bitcast<i32>(old << 16u) >> 16u, bitcast<i32>(old) >> 16u);
    if (!kept) {
        v = vec2<i32>(0, 0);
    }
    let s = i32(head.z);
    v = vec2<i32>(toward_zero(v.x, s), toward_zero(v.y, s));
    let c = vec2<i32>(4 * lx + 2, 4 * lz + 2);
    for (var k = 0u; k < head.w; k = k + 1u) {
        let p = bitcast<vec4<i32>>(step[2u + 2u * k]);
        let q = bitcast<vec4<i32>>(step[3u + 2u * k]);
        let a = p.xy;
        let b = p.zw;
        let r = q.x;
        let strength = q.y;
        let ab = b - a;
        let ap = c - a;
        let len2 = ab.x * ab.x + ab.y * ab.y;
        var t = 0;
        if (len2 > 0) {
            t = clamp((ap.x * ab.x + ap.y * ab.y) * 256 / len2, 0, 256);
        }
        let d0 = c * 256 - (a * 256 + ab * t);
        let d = (d0 + vec2<i32>(128)) >> vec2<u32>(8u);
        let dist2 = d.x * d.x + d.y * d.y;
        if (dist2 >= r * r) {
            continue;
        }
        let dist = i32(isqrt(u32(dist2)));
        if (dist == 0) {
            continue;
        }
        let fall = (r - dist) * 32767 / r;
        let amount = (strength * fall) >> 15u;
        let dir = d * 32767 / vec2<i32>(dist);
        let bend = (dir * amount) >> vec2<u32>(15u);
        if (mag2(bend) > mag2(v)) {
            v = bend;
        }
    }
    field[index] = (u32(v.x) & 0xffffu) | (u32(v.y) << 16u);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, z))
    }

    #[test]
    fn isqrt_is_exact() {
        for n in (0u32..70_000).chain([u32::MAX, 1 << 30, (1 << 30) - 1, 4_000_000_000]) {
            let r = u64::from(isqrt(n));
            assert!(
                r * r <= u64::from(n) && (r + 1) * (r + 1) > u64::from(n),
                "{n}"
            );
        }
    }

    #[test]
    fn a_stamp_bends_grass_away_from_its_path() {
        let mut field = InteractionField::new();
        let eye = at(10.0, 10.0);
        // A wheel rolling east along z = 12 from x = 8 to x = 12, 1 m wide.
        let wheel = InteractionStamp {
            from: at(8.0, 12.0),
            to: at(12.0, 12.0),
            radius_m: 1.0,
            strength: 1.0,
        };
        field.step(eye, 64.0, 0.0, 20.0, &[wheel]);
        // North of the path bends north, south bends south; nearer bends further.
        let north = field.bend_at(at(10.0, 12.3));
        let south = field.bend_at(at(10.0, 11.6));
        let near = field.bend_at(at(10.0, 12.1));
        assert!(north.y > 0.4 && north.x.abs() < 0.05, "{north:?}");
        assert!(south.y < -0.4, "{south:?}");
        assert!(near.length() > north.length(), "{near:?} {north:?}");
        assert!(north.length() <= 1.0);
        // Past the radius and past the ends, nothing.
        assert_eq!(field.bend_at(at(10.0, 13.5)), Vec2::ZERO);
        assert_eq!(field.bend_at(at(14.0, 12.0)), Vec2::ZERO);
        // Beyond an end, plants bend away from the end.
        let beyond = field.bend_at(at(12.6, 12.1));
        assert!(beyond.x > 0.3, "{beyond:?}");
        // A gentle step bends less.
        let mut soft = InteractionField::new();
        soft.step(
            eye,
            64.0,
            0.0,
            20.0,
            &[InteractionStamp {
                strength: 0.3,
                ..wheel
            }],
        );
        assert!(soft.bend_at(at(10.0, 12.3)).length() < north.length() * 0.4);
    }

    #[test]
    fn trails_fade_over_the_decay_time() {
        let mut field = InteractionField::new();
        let eye = at(0.0, 0.0);
        let p = at(1.0, 1.0);
        field.step(
            eye,
            64.0,
            0.0,
            10.0,
            &[InteractionStamp::at(at(1.0, 0.5), 1.5, 1.0)],
        );
        let start = field.bend_at(p).length();
        assert!(start > 0.2, "{start}");
        // Half the decay time later at 60 fps: less, and not gone if it was over half.
        for _ in 0..300 {
            field.step(eye, 64.0, 1.0 / 60.0, 10.0, &[]);
        }
        let half = field.bend_at(p).length();
        assert!(half < start && half > start - 0.6, "{start} {half}");
        for _ in 0..330 {
            field.step(eye, 64.0, 1.0 / 60.0, 10.0, &[]);
        }
        assert!(field.texels().iter().all(|&t| t == 0));
        // A paused game keeps its trails, and a hitch takes at most a quarter second.
        field.step(
            eye,
            64.0,
            0.0,
            10.0,
            &[InteractionStamp::at(at(1.0, 0.5), 1.5, 1.0)],
        );
        let before = field.texels().to_vec();
        field.step(eye, 64.0, 0.0, 10.0, &[]);
        assert_eq!(field.texels(), &before[..]);
        field.step(eye, 64.0, 30.0, 10.0, &[]);
        assert!(field.bend_at(p).length() > start - 0.05);
    }

    #[test]
    fn a_moving_window_clears_what_enters_and_keeps_what_stays() {
        let mut field = InteractionField::new();
        field.step(
            at(0.0, 0.0),
            64.0,
            0.0,
            20.0,
            &[
                InteractionStamp::at(at(5.0, 5.0), 1.0, 1.0),
                InteractionStamp::at(at(-30.0, 5.0), 1.0, 1.0),
            ],
        );
        let kept = field.bend_at(at(5.0, 5.6));
        assert!(kept.length() > 0.2);
        assert!(field.bend_at(at(-30.0, 5.6)).length() > 0.2);
        // The camera walks 20 m east: (5, 5) stays in the window, (-30, 5) leaves it.
        for step in 1..=20 {
            field.step(at(f64::from(step), 0.0), 64.0, 0.0, 20.0, &[]);
        }
        assert_eq!(field.origin(), Some([(20.0f64 / 0.25) as i64 - 128, -128]));
        assert_eq!(field.bend_at(at(5.0, 5.6)), kept);
        assert_eq!(field.bend_at(at(-30.0, 5.6)), Vec2::ZERO);
        // What entered on the east is straight, though its texels held (-30, 5)'s bend.
        assert_eq!(field.bend_at(at(34.0, 5.6)), Vec2::ZERO);
        let nonzero = field.texels().iter().filter(|&&t| t != 0).count();
        let mut only_kept = InteractionField::new();
        only_kept.step(
            at(0.0, 0.0),
            64.0,
            0.0,
            20.0,
            &[InteractionStamp::at(at(5.0, 5.0), 1.0, 1.0)],
        );
        assert_eq!(
            nonzero,
            only_kept.texels().iter().filter(|&&t| t != 0).count()
        );
        // A jump of a whole window, or a new window size, starts straight.
        field.step(at(500.0, 0.0), 64.0, 0.0, 20.0, &[]);
        assert!(field.texels().iter().all(|&t| t == 0));
        field.step(
            at(500.0, 0.0),
            64.0,
            0.0,
            20.0,
            &[InteractionStamp::at(at(500.0, 1.0), 1.0, 1.0)],
        );
        field.step(at(500.0, 0.0), 32.0, 0.0, 20.0, &[]);
        assert!(field.texels().iter().all(|&t| t == 0));
    }

    #[test]
    fn the_stronger_bend_wins() {
        let mut field = InteractionField::new();
        let eye = at(0.0, 0.0);
        let p = at(0.0, 0.5);
        field.step(
            eye,
            64.0,
            0.0,
            20.0,
            &[InteractionStamp::at(at(0.0, 0.0), 1.0, 1.0)],
        );
        let strong = field.bend_at(p);
        // A weaker stamp over it changes nothing; a stronger one from the other side wins.
        field.step(
            eye,
            64.0,
            0.0,
            20.0,
            &[InteractionStamp::at(at(0.0, 1.0), 1.0, 0.3)],
        );
        assert_eq!(field.bend_at(p), strong);
        field.step(
            eye,
            64.0,
            0.0,
            20.0,
            &[InteractionStamp::at(at(0.0, 0.8), 1.0, 1.0)],
        );
        let flipped = field.bend_at(p);
        assert!(
            flipped.y < 0.0 && flipped.length() > strong.length(),
            "{flipped:?}"
        );
        // Stamps past the limit, of no strength or not finite are left out.
        let many = vec![InteractionStamp::at(at(3.0, 3.0), 0.5, 0.0); 70];
        let step = InteractionStep::plan(None, eye, 64.0, 0.0, 20.0, &many);
        assert_eq!(step.words[3], 0);
        let bad = InteractionStamp::at(WorldPos(DVec3::new(f64::NAN, 0.0, 0.0)), 1.0, 1.0);
        let step = InteractionStep::plan(None, eye, 64.0, 0.0, 20.0, &[bad]);
        assert_eq!(step.words[3], 0);
        let full = vec![InteractionStamp::at(at(3.0, 3.0), 0.5, 1.0); 70];
        let step = InteractionStep::plan(None, eye, 64.0, 0.0, 20.0, &full);
        assert_eq!(step.words[3], MAX_INTERACTION_STAMPS as u32);
    }

    #[test]
    fn the_pass_meets_its_layout() {
        let s = interaction_wgsl();
        assert!(s.contains("const STEP_VEC4S: u32 = 130u;"));
        assert!(s.contains("fn cs_interaction("));
        assert!(!s.contains("f32"), "the pass is integers only");
        assert_eq!(STEP_WORDS * 4, 2080);
    }
}
