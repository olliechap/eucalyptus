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

    /// The direction to read the capture in for a ray from `p` along unit `d`: from the
    /// capture's position to where the ray leaves its box. `d` itself where the ray leaves at
    /// the position. `refl_capture_dir` in `CAPTURE_WGSL`, term for term.
    pub fn lookup_dir(&self, p: Vec3, d: Vec3) -> Vec3 {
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
        let out = p + d * t - self.position;
        if out.dot(out) < PARALLEL * PARALLEL {
            return d;
        }
        out
    }
}

/// A view's captures, in the order shading blends them (each adds its share of what the ones
/// before it left).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptureBlock {
    pub captures: Vec<GpuCapture>,
}

impl CaptureBlock {
    /// `counts` (16 bytes) and [`MAX_VIEW_CAPTURES`] captures.
    pub const BYTES: u64 = 16 + MAX_VIEW_CAPTURES as u64 * GpuCapture::BYTES;

    /// The uniform block `CAPTURE_WGSL` reads as `ReflectionCaptures`; past
    /// [`MAX_VIEW_CAPTURES`] captures are left out.
    pub fn to_bytes(&self) -> Vec<u8> {
        let count = self.captures.len().min(MAX_VIEW_CAPTURES);
        let mut words = vec![0u32; Self::BYTES as usize / 4];
        words[0] = count as u32;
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
    /// `roughness`: each capture's share of `read(capture, direction, lod)` in order, and what
    /// remains of `fallback`. `fwd_specular_radiance` in `FORWARD_LIGHT_WGSL`, term for term.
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
                let lod = roughness.clamp(0.0, 1.0) * c.max_lod;
                let s = read(c, c.lookup_dir(p, d), lod);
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
        };
        let bytes = block.to_bytes();
        assert_eq!(bytes.len() as u64, CaptureBlock::BYTES);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 16);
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
}
