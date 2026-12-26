//! The participating-media contract (ENV-18): how a feature that owns particles (VFX's smoke)
//! adds medium to the volumetric fog without naming the feature that draws it. The renderer
//! defines the names, the layout and the WGSL ([`crate::shaders::MEDIA_WGSL`]); an environment
//! feature publishes, per view, a target laid on its fog's froxel grid under [`MEDIA_TARGET`]
//! and the grid under [`MEDIA_GRID`], clears the target in a pass at
//! [`crate::InsertionPoint::PreDepth`] and reads it in its light pass at
//! [`crate::InsertionPoint::Lighting`]. A writer declares [`MediaWrites`] in a pass at
//! [`crate::InsertionPoint::MaterialResolve`], between the two, so the graph orders the three by
//! insertion point whatever order the features build in, and adds its medium with
//! `media_add`. A view with no publisher has neither name, and a writer adds no pass.
//!
//! The target is 4 `u32` a froxel, added with atomics in fixed point ([`MEDIA_FIXED_PER_M`]
//! units a metre): the extinction, then the scattering coefficient's red, green and blue (the
//! albedo times the extinction). Emission is not carried.

use euc_math::Vec3;
use euc_rhi::{BindGroupLayoutEntry, BindingType, Buffer, ShaderStages};

use crate::graph::{BufferRead, BufferWrite, GraphBuffer, PassBuilder, PassContext};
use crate::View;

/// Uniform, [`MediaGrid::BYTES`]: the grid the view's target is laid on (one publisher a view).
pub const MEDIA_GRID: &str = "media.grid";
/// Storage, [`MEDIA_FROXEL_BYTES`] a froxel of [`MEDIA_GRID`] in `(z·dims[1] + y)·dims[0] + x`
/// order: extinction, scattering r, g, b, per metre, in fixed point. Cleared each frame by its
/// publisher before any writer runs.
pub const MEDIA_TARGET: &str = "media.target";
/// Fixed-point units a metre⁻¹ in [`MEDIA_TARGET`]: a froxel holds up to 65,535 per metre at a
/// step of 1/65,536.
pub const MEDIA_FIXED_PER_M: f32 = 65536.0;
/// Bytes a froxel of [`MEDIA_TARGET`].
pub const MEDIA_FROXEL_BYTES: u64 = 16;

/// The grid of a view's media target, the fog's froxel grid: `dims[0]` × `dims[1]` tiles of
/// `tile_px` render pixels and `dims[2]` slices spaced on the square of the view depth to
/// `far_m` (slice `s` spans depths `far_m·(s/n)²` to `far_m·((s+1)/n)²`), sampled at this
/// frame's `jitter` (in froxels, each axis in [-0.5, 0.5); 0 without temporal fog) and never
/// nearer than `near_m`. `Default` (all zero) is no target.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MediaGrid {
    pub dims: [u32; 3],
    pub tile_px: u32,
    pub far_m: f32,
    pub near_m: f32,
    pub jitter: [f32; 3],
}

impl MediaGrid {
    pub const BYTES: u64 = 48;

    /// The uniform block `MEDIA_WGSL` reads: `grid` (dims, tile size), `depth` (far, near,
    /// fixed-point scale, 0), `jitter`. Zero when any dimension, the tile or the far distance
    /// is.
    pub fn to_bytes(&self) -> [u8; 48] {
        let mut out = [0u8; 48];
        if !self.live() {
            return out;
        }
        let words = [
            self.dims[0],
            self.dims[1],
            self.dims[2],
            self.tile_px,
            self.far_m.to_bits(),
            self.near_m.to_bits(),
            MEDIA_FIXED_PER_M.to_bits(),
            0,
            self.jitter[0].to_bits(),
            self.jitter[1].to_bits(),
            self.jitter[2].to_bits(),
            0,
        ];
        for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            chunk.copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    /// Whether the grid holds any froxel.
    pub fn live(&self) -> bool {
        self.dims.iter().all(|d| *d > 0) && self.tile_px > 0 && self.far_m > 0.0
    }

    /// Froxels in the grid.
    pub fn froxels(&self) -> u64 {
        self.dims.iter().map(|&d| u64::from(d)).product()
    }

    /// The froxel's index in the target.
    pub fn index(&self, [x, y, z]: [u32; 3]) -> usize {
        ((z as usize * self.dims[1] as usize) + y as usize) * self.dims[0] as usize + x as usize
    }

    /// The view depth at continuous slice coordinate `s`.
    pub fn slice_depth(&self, s: f32) -> f32 {
        let u = s / self.dims[2].max(1) as f32;
        self.far_m * u * u
    }

    /// Where the fog samples froxel `[x, y, z]` of `view` this frame, relative to the eye: on
    /// the ray through its tile's centre moved by the jitter, at its slice's middle (moved by
    /// the jitter) or on the near plane when that is nearer. `media_froxel_point` in WGSL.
    pub fn froxel_point(&self, view: &View, [x, y, z]: [u32; 3]) -> Vec3 {
        let tile = self.tile_px as f32;
        let c = |i: u32, j: f32, n: u32| ((i as f32 + 0.5 + j) * tile).min(n.max(1) as f32 - 0.5);
        let (px, py) = (
            c(x, self.jitter[0], view.width),
            c(y, self.jitter[1], view.height),
        );
        let p = view.projection_matrix();
        let [lens_x, lens_y] = view.lens_ndc();
        let ndc_x = px / view.width.max(1) as f32 * 2.0 - 1.0;
        let ndc_y = 1.0 - py / view.height.max(1) as f32 * 2.0;
        let local = Vec3::new(
            (ndc_x - lens_x) / p.at(0, 0),
            (ndc_y - lens_y) / p.at(1, 1),
            -1.0,
        )
        .normalize_or_zero();
        let dir = view.rotation.rotate(local);
        let cos = (-local.z).max(1e-4);
        let depth = self
            .slice_depth(z as f32 + 0.5 + self.jitter[2])
            .max(self.near_m);
        dir * (depth / cos)
    }
}

/// A medium in metres⁻¹ as the target holds it: rounded to the nearest unit, 0 for anything
/// not positive, saturating at `u32::MAX`. `media_fixed` in WGSL.
pub fn media_fixed(per_m: f32) -> u32 {
    if per_m.is_nan() || per_m <= 0.0 {
        return 0;
    }
    let v = (per_m * MEDIA_FIXED_PER_M + 0.5).floor();
    if v >= u32::MAX as f32 {
        u32::MAX
    } else {
        v as u32
    }
}

/// A froxel's words read back as metres⁻¹: (extinction, scattering r, g, b).
pub fn media_from_fixed(words: [u32; 4]) -> [f32; 4] {
    words.map(|w| w as f32 / MEDIA_FIXED_PER_M)
}

/// A media pass's group bindings, visible to `visibility`: 0 the grid (uniform), 1 the target
/// (read-write storage).
pub fn media_layout_entries(visibility: ShaderStages) -> Vec<BindGroupLayoutEntry> {
    vec![
        BindGroupLayoutEntry::new(0, visibility, BindingType::UniformBuffer),
        BindGroupLayoutEntry::new(1, visibility, BindingType::STORAGE_RW),
    ]
}

/// A writer's use of its view's published target. Declared in setup, resolved in the
/// executor.
#[derive(Clone, Copy, Debug, Default)]
pub struct MediaWrites {
    grid: Option<GraphBuffer>,
    target: Option<GraphBuffer>,
}

impl MediaWrites {
    /// Declares a read of [`MEDIA_GRID`] (`BufferRead::Uniform`) and a read and a write of
    /// [`MEDIA_TARGET`] (`BufferRead::Storage`, `BufferWrite::Storage`) when the pass's view has
    /// both; otherwise nothing.
    pub fn declare(pass: &mut PassBuilder<'_>) -> Self {
        let (Some(grid), Some(target)) = (pass.buffer(MEDIA_GRID), pass.buffer(MEDIA_TARGET))
        else {
            return Self::default();
        };
        // The writer adds to what is there (atomics), so it reads the cleared target too: the
        // graph keeps the publisher's clear only for a pass that reads its output.
        pass.read_buffer(target, BufferRead::Storage);
        Self {
            grid: Some(pass.read_buffer(grid, BufferRead::Uniform)),
            target: Some(pass.write_buffer(target, BufferWrite::Storage)),
        }
    }

    /// The view has a target published for it.
    pub fn published(&self) -> bool {
        self.target.is_some()
    }

    /// The grid and the target, when published.
    pub fn resolve(&self, ctx: &PassContext<'_>) -> Option<(Buffer, Buffer)> {
        Some((ctx.buffer(self.grid?)?, ctx.buffer(self.target?)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_packs_its_words_or_nothing() {
        let g = MediaGrid {
            dims: [4, 3, 8],
            tile_px: 16,
            far_m: 100.0,
            near_m: 0.1,
            jitter: [0.25, -0.5, 0.125],
        };
        let b = g.to_bytes();
        let w = |i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!([w(0), w(1), w(2), w(3)], [4, 3, 8, 16]);
        assert_eq!(f32::from_bits(w(4)), 100.0);
        assert_eq!(f32::from_bits(w(5)), 0.1);
        assert_eq!(f32::from_bits(w(6)), MEDIA_FIXED_PER_M);
        assert_eq!(f32::from_bits(w(9)), -0.5);
        assert_eq!(g.froxels(), 96);
        assert_eq!(g.index([1, 2, 3]), (3 * 3 + 2) * 4 + 1);
        assert_eq!(MediaGrid::default().to_bytes(), [0; 48]);
        let flat = MediaGrid {
            dims: [4, 0, 8],
            ..g
        };
        assert_eq!(flat.to_bytes(), [0; 48]);
    }

    #[test]
    fn fixed_point_rounds_and_saturates() {
        assert_eq!(media_fixed(0.0), 0);
        assert_eq!(media_fixed(-1.0), 0);
        assert_eq!(media_fixed(f32::NAN), 0);
        assert_eq!(media_fixed(1.0), 65536);
        assert_eq!(media_fixed(0.4 / MEDIA_FIXED_PER_M), 0);
        assert_eq!(media_fixed(0.6 / MEDIA_FIXED_PER_M), 1);
        assert_eq!(media_fixed(1e9), u32::MAX);
        assert_eq!(media_fixed(f32::INFINITY), u32::MAX);
        let back = media_from_fixed([media_fixed(0.02), media_fixed(0.5), 0, 65536]);
        assert!((back[0] - 0.02).abs() < 1.0 / MEDIA_FIXED_PER_M);
        assert_eq!(back[1], 0.5);
        assert_eq!(back[3], 1.0);
    }
}
