//! Reflection captures as shaders read them (LGT-17): the per-view block that lists a view's
//! resident captures, shared by lighting's passes and the forward-lighting contract, and the
//! CPU twin of `CAPTURE_WGSL` (a capture's weight at a point and its parallax-corrected lookup
//! direction). Lighting owns the captures, picks each view's and fills the block
//! ([`FORWARD_CAPTURES`]) and the cube array ([`FORWARD_CAPTURE_CUBES`]) it publishes.

use euc_math::Vec3;

/// Most captures a view's block lists.
pub const MAX_VIEW_CAPTURES: usize = 16;

/// The view's [`CaptureBlock`] (uniform, [`CaptureBlock::BYTES`]), published by lighting.
pub const FORWARD_CAPTURES: &str = "forward.captures";
/// The resident captures: a cube array (`Rgba16Float`, filterable, a mip chain), one cube a
/// slot, published by lighting.
pub const FORWARD_CAPTURE_CUBES: &str = "forward.capture_cubes";

/// Below this, a direction component is taken as parallel to a box face.
const PARALLEL: f32 = 1e-6;

/// One resident capture as a view reads it, relative to the scene origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuCapture {
    /// Where the capture's faces were seen from.
    pub position: Vec3,
    /// Its box: the centre, three unit axes and the half extent along each.
    pub centre: Vec3,
    pub axes: [Vec3; 3],
    pub half_extents: Vec3,
    /// The weight rises from 0 at the box's faces to 1 this far inside them.
    pub blend_m: f32,
    /// The cube in [`FORWARD_CAPTURE_CUBES`].
    pub slot: u32,
    /// The last mip (the one for roughness 1).
    pub max_lod: f32,
}

impl GpuCapture {
    pub const BYTES: u64 = 96;

    /// The point in the box's frame.
    fn local(&self, p: Vec3) -> Vec3 {
        let q = p - self.centre;
        Vec3::new(
            q.dot(self.axes[0]),
            q.dot(self.axes[1]),
            q.dot(self.axes[2]),
        )
    }

    /// The capture's share at `p`: 0 outside its box, rising by smoothstep to 1 at `blend_m`
    /// inside every face. `refl_capture_weight` in `CAPTURE_WGSL`, term for term.
    pub fn weight(&self, p: Vec3) -> f32 {
        let l = self.local(p);
        let h = self.half_extents;
        let d = (h.x - l.x.abs()).min(h.y - l.y.abs()).min(h.z - l.z.abs());
        if d <= 0.0 {
            return 0.0;
        }
        if self.blend_m <= 0.0 {
            return 1.0;
        }
        let t = (d / self.blend_m).min(1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// Where the ray from `p` along unit `d` leaves the box, relative to the capture's
    /// position, and how far along the ray that is (0 for a point outside the box).
    /// `refl_capture_hit` in `CAPTURE_WGSL`, term for term.
    fn hit(&self, p: Vec3, d: Vec3) -> (Vec3, f32) {
        let l = self.local(p);
        let dl = Vec3::new(
            d.dot(self.axes[0]),
            d.dot(self.axes[1]),
            d.dot(self.axes[2]),
        );
        let h = self.half_extents;
        let exit = |q: f32, v: f32, half: f32| {
            if v.abs() < PARALLEL {
                f32::MAX
            } else {
                (if v > 0.0 { half } else { -half } - q) / v
            }
        };
        let t = exit(l.x, dl.x, h.x)
            .min(exit(l.y, dl.y, h.y))
            .min(exit(l.z, dl.z, h.z))
            .max(0.0);
        (p + d * t - self.position, t)
    }

    /// The direction to read the capture in for a ray from `p` along unit `d`: from the
    /// capture's position to where the ray leaves its box. `d` itself where the ray leaves at
    /// the position. `refl_capture_dir` in `CAPTURE_WGSL`, term for term.
    pub fn lookup_dir(&self, p: Vec3, d: Vec3) -> Vec3 {
        let (out, _) = self.hit(p, d);
        if out.dot(out) < PARALLEL * PARALLEL {
            return d;
        }
        out
    }

    /// The direction to read the capture in for a ray from `p` along unit `d` on a surface of
    /// `roughness`, and the mip to read it at: `roughness × max_lod`, or with `correct` the
    /// roughness [`capture_roughness`] gives for the point's and the capture's distances to
    /// where the ray leaves the box (LGT-28). `refl_capture_dir` and `refl_capture_lod` in
    /// `CAPTURE_WGSL`, term for term.
    pub fn lookup(&self, p: Vec3, d: Vec3, roughness: f32, correct: bool) -> (Vec3, f32) {
        let (out, t) = self.hit(p, d);
        let r = roughness.clamp(0.0, 1.0);
        let lod = if correct && r > 0.0 {
            capture_roughness(r, t, out.length()) * self.max_lod
        } else {
            r * self.max_lod
        };
        let dir = if out.dot(out) < PARALLEL * PARALLEL {
            d
        } else {
            out
        };
        (dir, lod)
    }
}

/// The nearest a capture is taken to be to the wall it reads, in metres.
const MIN_CAPTURE_DISTANCE: f32 = 1e-3;

/// The roughness to read a capture at for a surface of `roughness` (0 to 1) whose reflected
/// ray leaves the capture's box `from_point` metres from the point, `from_capture` metres from
/// the capture's position (LGT-28). The capture's mip for roughness `r` is a GGX lobe of
/// `α = r²` seen from its position; a narrow GGX lobe is about `α` wide, so the point's lobe
/// covers `α · from_point` of the wall, which the capture sees as a lobe of
/// `α · from_point / from_capture`: the roughness is `r · √(from_point / from_capture)`,
/// clamped to 1, with `from_capture` at least 1 mm. A mirror stays a mirror, and a point as far
/// from the wall as the capture reads `roughness`. `refl_capture_lod` in `CAPTURE_WGSL`, term
/// for term.
pub fn capture_roughness(roughness: f32, from_point: f32, from_capture: f32) -> f32 {
    let ratio = from_point.max(0.0) / from_capture.max(MIN_CAPTURE_DISTANCE);
    (roughness * ratio.sqrt()).min(1.0)
}

/// A view's captures, in the order shading blends them (each adds its share of what the ones
/// before it left).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptureBlock {
    pub captures: Vec<GpuCapture>,
    /// Read each capture at the roughness [`capture_roughness`] corrects for the distance to
    /// the box wall (LGT-28, `r.gi.capture_roughness_correction`); packed in `counts.y`.
    pub roughness_correction: bool,
}

/// `counts.y` of the block: the roughness correction is on (`REFL_ROUGHNESS_CORRECTION` in
/// `CAPTURE_WGSL`).
pub const CAPTURE_FLAG_ROUGHNESS_CORRECTION: u32 = 1;

impl CaptureBlock {
    /// `counts` (16 bytes) and [`MAX_VIEW_CAPTURES`] captures.
    pub const BYTES: u64 = 16 + MAX_VIEW_CAPTURES as u64 * GpuCapture::BYTES;

    /// The uniform block `CAPTURE_WGSL` reads as `ReflectionCaptures`; past
    /// [`MAX_VIEW_CAPTURES`] captures are left out.
    pub fn to_bytes(&self) -> Vec<u8> {
        let count = self.captures.len().min(MAX_VIEW_CAPTURES);
        let mut words = vec![0u32; Self::BYTES as usize / 4];
        words[0] = count as u32;
        if self.roughness_correction {
            words[1] |= CAPTURE_FLAG_ROUGHNESS_CORRECTION;
        }
        let f = |v: f32| v.to_bits();
        for (i, c) in self.captures.iter().take(count).enumerate() {
            let at = 4 + i * 24;
            let (p, o) = (c.position, c.centre);
            words[at..at + 4].copy_from_slice(&[f(p.x), f(p.y), f(p.z), f(c.max_lod)]);
            words[at + 4..at + 8].copy_from_slice(&[f(o.x), f(o.y), f(o.z), f(c.blend_m)]);
            let half = [c.half_extents.x, c.half_extents.y, c.half_extents.z];
            for (k, (a, h)) in c.axes.iter().zip(half).enumerate() {
                let w = at + 8 + 4 * k;
                words[w..w + 4].copy_from_slice(&[f(a.x), f(a.y), f(a.z), f(h)]);
            }
            words[at + 20] = c.slot;
        }
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The radiance shading reads for a ray from `p` along unit `d` on a surface of
    /// `roughness`: each capture's share of `read(capture, direction, lod)` in order (the mip
    /// from [`GpuCapture::lookup`]), and what remains of `fallback`. `fwd_specular_radiance` in `FORWARD_LIGHT_WGSL`, term for term.
    pub fn specular(
        &self,
        p: Vec3,
        d: Vec3,
        roughness: f32,
        fallback: [f32; 3],
        mut read: impl FnMut(&GpuCapture, Vec3, f32) -> [f32; 3],
    ) -> [f32; 3] {
        let mut color = [0.0f32; 3];
        let mut acc = 0.0f32;
        for c in self.captures.iter().take(MAX_VIEW_CAPTURES) {
            if acc >= ACCUMULATED {
                break;
            }
            let w = c.weight(p);
            if w > 0.0 {
                let (dir, lod) = c.lookup(p, d, roughness, self.roughness_correction);
                let s = read(c, dir, lod);
                let share = (1.0 - acc) * w;
                for k in 0..3 {
                    color[k] += s[k] * share;
                }
                acc += share;
            }
        }
        if acc < 1.0 {
            for k in 0..3 {
                color[k] += (1.0 - acc) * fallback[k];
            }
        }
        color
    }
}

/// Once the captures so far hold this much of a point, the rest are not read.
const ACCUMULATED: f32 = 0.999;

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_box() -> GpuCapture {
        GpuCapture {
            position: Vec3::new(0.5, 0.0, 0.0),
            centre: Vec3::ZERO,
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            half_extents: Vec3::new(2.0, 1.0, 3.0),
            blend_m: 0.5,
            slot: 3,
            max_lod: 5.0,
        }
    }

    #[test]
    fn weight_is_zero_outside_and_one_deep_inside() {
        let c = unit_box();
        assert_eq!(c.weight(Vec3::new(2.5, 0.0, 0.0)), 0.0);
        assert_eq!(c.weight(Vec3::ZERO), 1.0);
        // A quarter of the margin in: smoothstep(0.5).
        let w = c.weight(Vec3::new(1.75, 0.0, 0.0));
        assert!((w - 0.5).abs() < 1e-6, "{w}");
    }

    #[test]
    fn lookup_runs_from_the_position_to_the_box_wall() {
        let c = unit_box();
        // From the centre straight up: the ceiling at y = 1, seen from (0.5, 0, 0).
        let d = c.lookup_dir(Vec3::ZERO, Vec3::Y);
        assert!((d - Vec3::new(-0.5, 1.0, 0.0)).length() < 1e-6, "{d:?}");
    }

    #[test]
    fn block_packs_its_captures() {
        let block = CaptureBlock {
            captures: vec![unit_box(); 20],
            roughness_correction: false,
        };
        let bytes = block.to_bytes();
        assert_eq!(bytes.len() as u64, CaptureBlock::BYTES);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 16);
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 0);
        // Capture 0's slot.
        let slot = 16 + 80;
        assert_eq!(
            u32::from_le_bytes(bytes[slot..slot + 4].try_into().unwrap()),
            3
        );
    }

    #[test]
    fn no_capture_leaves_the_fallback_exactly() {
        let block = CaptureBlock::default();
        let f = [0.1, 0.2, 0.3];
        let out = block.specular(Vec3::ZERO, Vec3::Y, 0.5, f, |_, _, _| [9.0; 3]);
        assert_eq!(out, f);
    }

    #[test]
    fn block_packs_the_correction_flag() {
        let block = CaptureBlock {
            captures: vec![unit_box()],
            roughness_correction: true,
        };
        let bytes = block.to_bytes();
        assert_eq!(bytes.len() as u64, CaptureBlock::BYTES);
        assert_eq!(
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            CAPTURE_FLAG_ROUGHNESS_CORRECTION
        );
    }

    #[test]
    fn roughness_correction_follows_the_distance_ratio() {
        // As far from the wall as the capture: unchanged.
        assert_eq!(capture_roughness(0.4, 2.0, 2.0), 0.4);
        // A quarter of the distance: α a quarter, so roughness halved.
        assert!((capture_roughness(0.4, 0.5, 2.0) - 0.2).abs() < 1e-6);
        // Four times: roughness doubled.
        assert!((capture_roughness(0.4, 8.0, 2.0) - 0.8).abs() < 1e-6);
        // Clamped to 1, and a capture on the wall reads its roughest mip.
        assert_eq!(capture_roughness(0.4, 100.0, 2.0), 1.0);
        assert_eq!(capture_roughness(0.4, 1.0, 0.0), 1.0);
        // A mirror stays a mirror, and a point on the wall reads it sharp.
        assert_eq!(capture_roughness(0.0, 8.0, 2.0), 0.0);
        assert_eq!(capture_roughness(0.4, 0.0, 2.0), 0.0);
    }

    #[test]
    fn lookup_corrects_the_mip_by_the_distances() {
        let c = unit_box();
        // From (0.5, -0.5, 0) straight up: the ceiling at y = 1 is 1.5 m away; the capture at
        // (0.5, 0, 0) is 1 m from it. Roughness 0.4 × √1.5.
        let p = Vec3::new(0.5, -0.5, 0.0);
        let (dir, lod) = c.lookup(p, Vec3::Y, 0.4, true);
        assert!((dir - Vec3::Y).length() < 1e-6, "{dir:?}");
        let want = 0.4 * 1.5f32.sqrt() * c.max_lod;
        assert!((lod - want).abs() < 1e-5, "{lod} {want}");
        // A mirror reads mip 0 either way.
        assert_eq!(c.lookup(p, Vec3::Y, 0.0, true).1, 0.0);
    }

    #[test]
    fn correction_off_is_lgt17s_lookup() {
        let c = unit_box();
        for (p, d, r) in [
            (Vec3::ZERO, Vec3::Y, 0.35),
            (Vec3::new(1.2, -0.3, 2.0), Vec3::new(0.6, 0.0, -0.8), 0.8),
            (Vec3::new(-1.9, 0.9, -2.9), Vec3::new(-0.48, 0.6, 0.64), 1.3),
        ] {
            let (dir, lod) = c.lookup(p, d, r, false);
            assert_eq!(dir, c.lookup_dir(p, d));
            assert_eq!(lod, r.clamp(0.0, 1.0) * c.max_lod);
        }
    }
}
