//! The lighting volume (LGT-16): per view, a coarse grid of cells on the light grid, each
//! holding the light that arrives at its centre as L1 spherical harmonics (the local lights in
//! its froxel and the ambient light) and how much of directional light 0 gets there. Forward
//! passes read it through the renderer's contract (`forward.lighting_volume`,
//! `fwd_volume_irradiance`) in O(1) a point. This module is the CPU side: the grid, the L1
//! maths and the twin of the `lighting.volume` pass ([`crate::shaders::VOLUME_WGSL`]).

use std::f32::consts::PI;

use euc_math::Vec3;
use euc_renderer::{ForwardVolume, FORWARD_VOLUME_BLOCKS};

use crate::cluster::{ClusterConfig, ClusterGrid, ClusterView};
use crate::lights::{GpuLight, KIND_SPOT};
use crate::probes::ShL2;

/// The graph name of the pass that writes the volume.
pub const VOLUME_PASS: &str = "lighting.volume";
/// Most cells per froxel along each axis (`r.light.volume_detail`).
pub const MAX_VOLUME_DETAIL: u32 = 4;
/// Most slices of cells, the texture's layers: the detail is lowered to stay within it.
pub const MAX_VOLUME_LAYERS: u32 = 256;
/// What the pass clamps every coefficient to: below the half float's largest value, so a
/// light inside a cell never writes infinity.
pub const VOLUME_HALF_MAX: f32 = 65_000.0;

const Y0: f32 = 0.282_095;
const Y1: f32 = 0.488_603;

/// The cells of one view's volume: `detail` cells per froxel of the light grid along each
/// axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeGrid {
    pub dims: [u32; 3],
    pub detail: u32,
    /// Cell size in render pixels (the light grid's tile over `detail`).
    pub cell_px: f32,
}

impl VolumeGrid {
    pub fn for_grid(config: &ClusterConfig, grid: &ClusterGrid, detail: u32) -> Self {
        let d = detail
            .clamp(1, MAX_VOLUME_DETAIL)
            .min((MAX_VOLUME_LAYERS / grid.z.max(1)).max(1));
        Self {
            dims: [grid.x * d, grid.y * d, grid.z * d],
            detail: d,
            cell_px: config.tile_px.max(1) as f32 / d as f32,
        }
    }

    pub fn len(&self) -> u32 {
        self.dims.iter().product()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Index of cell (x, y, z), x fastest: the order of the pass's invocations.
    pub fn index(&self, x: u32, y: u32, z: u32) -> u32 {
        (z * self.dims[1] + y) * self.dims[0] + x
    }

    /// The light grid's froxel that holds cell (x, y, z). Cell x spans tiles `[x, x + 1)/d`,
    /// which lies in tile `⌊x/d⌋`, and the same along y and the slices.
    pub fn froxel_of(&self, x: u32, y: u32, z: u32) -> [u32; 3] {
        [x, y, z].map(|i| i / self.detail.max(1))
    }

    /// What the renderer's contract publishes for this grid.
    pub fn forward(&self, config: &ClusterConfig, orthographic: bool) -> ForwardVolume {
        let (near, far) = near_far(config);
        let slices = config.slices.max(1) as f32;
        let scale = if orthographic {
            slices / (far - near)
        } else {
            slices / (far / near).ln()
        };
        ForwardVolume {
            dims: self.dims,
            near_m: near,
            slice_scale: scale * self.detail as f32,
            cell_px: self.cell_px,
        }
    }

    /// The render pixel at the centre of the cell's on-screen part along one axis: the cells of
    /// a part-covered last tile are held to the screen, as the light grid's boxes are.
    fn pixel_centre(i: u32, cell_px: f32, size: f32) -> f32 {
        let a = (i as f32 * cell_px).min(size);
        let b = ((i + 1) as f32 * cell_px).min(size);
        0.5 * (a + b)
    }

    /// The view distance at the centre of slice cell `z`.
    pub fn depth_of(&self, config: &ClusterConfig, orthographic: bool, z: u32) -> f32 {
        let (near, far) = near_far(config);
        let slices = config.slices.max(1) as f32;
        let s = (z as f32 + 0.5) / self.detail.max(1) as f32;
        if orthographic {
            near + (far - near) * s / slices
        } else {
            near * (far / near).powf(s / slices)
        }
    }

    /// The cell's centre in view space (looking down −Z) and the nearest any light is taken to
    /// be there: half the cell's width at its depth.
    pub fn cell_centre(
        &self,
        view: &ClusterView,
        config: &ClusterConfig,
        x: u32,
        y: u32,
        z: u32,
    ) -> (Vec3, f32) {
        let (w, h) = (view.width.max(1) as f32, view.height.max(1) as f32);
        let px = Self::pixel_centre(x, self.cell_px, w);
        let py = Self::pixel_centre(y, self.cell_px, h);
        let d = self.depth_of(config, view.orthographic, z);
        let ndc = [px / w * 2.0 - 1.0, 1.0 - py / h * 2.0];
        let mut v = [0, 1].map(|i| (ndc[i] - view.lens[i]) / view.scale[i]);
        let mut width = self.cell_px * 2.0 / (w * view.scale[0]);
        if !view.orthographic {
            v = v.map(|c| c * d);
            width *= d;
        }
        (Vec3::new(v[0], v[1], -d), 0.5 * width)
    }
}

fn near_far(config: &ClusterConfig) -> (f32, f32) {
    let near = config.near_m.max(1e-4);
    (near, config.far_m.max(near * 1.001))
}

/// Incident radiance as L0 and L1 spherical harmonics, rgb, in the probes' basis and order
/// (`sh_basis`'s first four: 1, y, z, x).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShL1 {
    pub coeffs: [[f32; 3]; 4],
}

impl ShL1 {
    /// The first four coefficients: the exact L1 part of an L2 projection.
    pub fn from_l2(sh: &ShL2) -> Self {
        Self {
            coeffs: [sh.coeffs[0], sh.coeffs[1], sh.coeffs[2], sh.coeffs[3]],
        }
    }

    /// The projection of the forward contract's sky: radiance `up` where y ≥ 0, `down` below.
    /// Its irradiance is the contract's `π (up t + down (1 − t))`, t = (1 + n.y) / 2, exactly.
    pub fn from_hemispheres(up: [f32; 3], down: [f32; 3]) -> Self {
        Self {
            coeffs: [
                std::array::from_fn(|c| Y0 * 2.0 * PI * (up[c] + down[c])),
                std::array::from_fn(|c| Y1 * PI * (up[c] - down[c])),
                [0.0; 3],
                [0.0; 3],
            ],
        }
    }

    /// Adds light arriving from direction `l` (unit, toward its source) with `irradiance`
    /// across a surface facing it: a delta of radiance.
    pub fn add_delta(&mut self, l: Vec3, irradiance: [f32; 3]) {
        let basis = [Y0, Y1 * l.y, Y1 * l.z, Y1 * l.x];
        for (c, b) in self.coeffs.iter_mut().zip(basis) {
            for ch in 0..3 {
                c[ch] += irradiance[ch] * b;
            }
        }
    }

    pub fn add(&mut self, other: &ShL1) {
        for (c, o) in self.coeffs.iter_mut().zip(other.coeffs) {
            for ch in 0..3 {
                c[ch] += o[ch];
            }
        }
    }

    /// Irradiance on a surface with normal `n`, clamped at zero: the reader's SH part.
    pub fn irradiance(&self, n: Vec3) -> [f32; 3] {
        let l1 = 2.0 * PI / 3.0 * Y1;
        std::array::from_fn(|c| {
            (PI * Y0 * self.coeffs[0][c]
                + l1 * (self.coeffs[1][c] * n.y
                    + self.coeffs[2][c] * n.z
                    + self.coeffs[3][c] * n.x))
                .max(0.0)
        })
    }

    /// The mean radiance over the sphere.
    pub fn mean(&self) -> [f32; 3] {
        self.coeffs[0].map(|c| (Y0 * c).max(0.0))
    }

    /// The four texels of a cell as the pass writes them (block 0's alpha is `visibility`),
    /// clamped to [`VOLUME_HALF_MAX`].
    pub fn texels(&self, visibility: f32) -> [[f32; 4]; 4] {
        let clamp = |v: f32| v.clamp(-VOLUME_HALF_MAX, VOLUME_HALF_MAX);
        std::array::from_fn(|k| {
            let c = self.coeffs[k];
            [
                clamp(c[0]),
                clamp(c[1]),
                clamp(c[2]),
                if k == 0 { visibility } else { 0.0 },
            ]
        })
    }
}

const _: () = assert!(FORWARD_VOLUME_BLOCKS == 4);

/// The light one local light sends to `p`: its direction (toward the light), the irradiance
/// across a surface facing it, and the distance its shadow is looked up at. Point and spot
/// lights by the resolve's windowed inverse square (and the cone); area lights as
/// `fwd_local` does, a cosine-lobed point at the centre. No light is nearer than `min_dist_m`.
/// `None` where the light gives nothing.
pub fn incident(light: &GpuLight, p: Vec3, min_dist_m: f32) -> Option<(Vec3, [f32; 3], f32)> {
    let range = light.range();
    if range <= 0.0 {
        return None;
    }
    let color = [light.color[0], light.color[1], light.color[2]];
    let min2 = (min_dist_m * min_dist_m).max(1e-4);
    if light.is_area() {
        let normal = light.face_normal()?;
        if !light.two_sided() && normal.dot(p - light.position()) <= 0.0 {
            return None;
        }
        let (centre, extent) = light.center_extent();
        let d = ((p - centre).length() - extent).max(0.0);
        let ratio = d * d / (range * range).max(1e-8);
        let w = (1.0 - ratio * ratio).clamp(0.0, 1.0);
        let window = w * w;
        if window <= 0.0 {
            return None;
        }
        let to = centre - p;
        let d2 = to.dot(to).max(1e-8);
        let dist = d2.sqrt();
        let l = to * (1.0 / dist);
        let cos_l = -normal.dot(l);
        let cos_l = if light.two_sided() {
            cos_l.abs()
        } else {
            cos_l.max(0.0)
        };
        let s = area_size(light) * cos_l / d2.max(min2) * window;
        if s <= 0.0 {
            return None;
        }
        return Some((l, color.map(|c| c * s), dist));
    }
    let to = light.position() - p;
    let dist2 = to.dot(to);
    if dist2 >= range * range {
        return None;
    }
    let dist = dist2.sqrt();
    let l = to * (1.0 / dist.max(1e-5));
    let ratio = dist2 / (range * range);
    let window = (1.0 - ratio * ratio).clamp(0.0, 1.0);
    let mut attenuation = window * window / dist2.max(min2);
    if light.kind_code() == KIND_SPOT {
        let axis = Vec3::new(light.dir_kind[0], light.dir_kind[1], light.dir_kind[2]);
        let a = ((l * -1.0).dot(axis) * light.cone[1] + light.cone[2]).clamp(0.0, 1.0);
        attenuation *= a * a;
    }
    if attenuation <= 0.0 {
        return None;
    }
    Some((l, color.map(|c| c * attenuation), dist))
}

/// One face's area of an area light (`area_size` in the shaders).
fn area_size(light: &GpuLight) -> f32 {
    let a = Vec3::new(light.dir_kind[0], light.dir_kind[1], light.dir_kind[2]);
    let b = Vec3::new(light.cone[0], light.cone[1], light.cone[2]);
    match light.kind_code() {
        crate::lights::KIND_QUAD => 4.0 * b.cross(a).length(),
        crate::lights::KIND_TRIANGLE => 0.5 * a.cross(b).length(),
        _ => PI * light.cone[0] * light.cone[0],
    }
}

/// The CPU twin of `lighting.volume` at one cell centre `p` (relative to the scene origin),
/// unshadowed: each light given (the cell's froxel's list) projected as a delta, then the
/// ambient light (the L1 part of the probes', the sky's SH or the hemispheres).
pub fn volume_cell(lights: &[GpuLight], p: Vec3, min_dist_m: f32, ambient: &ShL1) -> ShL1 {
    let mut sh = ShL1::default();
    for light in lights {
        if let Some((l, e, _)) = incident(light, p, min_dist_m) {
            sh.add_delta(l, e);
        }
    }
    sh.add(ambient);
    sh
}

/// The ambient part of a cell: the probes where they cover the point, else the sky's SH, else
/// the two hemispheres, as the pass picks it.
pub fn ambient_l1(probe: Option<&ShL2>, sky_sh: Option<&ShL2>, sky: ([f32; 3], [f32; 3])) -> ShL1 {
    match probe.or(sky_sh) {
        Some(sh) => ShL1::from_l2(sh),
        None => ShL1::from_hemispheres(sky.0, sky.1),
    }
}

/// One view's volume as read back: the grid and four coefficients a cell (`[0][3]` is the
/// visibility of directional light 0), in [`VolumeGrid::index`] order.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeData {
    pub grid: VolumeGrid,
    pub forward: ForwardVolume,
    pub cells: Vec<[[f32; 4]; 4]>,
    /// The texture's texels as `twin::volume_sample` takes them: layer by layer, row by row.
    pub texels: Vec<[f32; 4]>,
}

impl VolumeData {
    pub fn cell(&self, x: u32, y: u32, z: u32) -> [[f32; 4]; 4] {
        self.cells[self.grid.index(x, y, z) as usize]
    }

    /// Decodes the texture's layers (each `BLOCKS × dims[0]` by `dims[1]` texels).
    pub fn from_layers(grid: VolumeGrid, forward: ForwardVolume, layers: &[Vec<[f32; 4]>]) -> Self {
        let [dx, dy, dz] = grid.dims;
        let width = FORWARD_VOLUME_BLOCKS * dx;
        let texels: Vec<[f32; 4]> = layers.iter().flatten().copied().collect();
        let at = |x: u32, y: u32, z: u32| {
            layers
                .get(z as usize)
                .and_then(|l| l.get((y * width + x) as usize))
                .copied()
                .unwrap_or([0.0; 4])
        };
        let mut cells = Vec::with_capacity(grid.len() as usize);
        for z in 0..dz {
            for y in 0..dy {
                for x in 0..dx {
                    cells.push(std::array::from_fn(|b| at(b as u32 * dx + x, y, z)));
                }
            }
        }
        Self {
            grid,
            forward,
            cells,
            texels,
        }
    }
}

/// L1 of a uniform distribution of directions weighted by `radiance(d)`, by quadrature: for
/// tests of the projections.
#[cfg(test)]
fn project(radiance: impl Fn(Vec3) -> [f32; 3]) -> ShL1 {
    let mut sh = ShL1::default();
    let (nt, np) = (256, 512);
    for i in 0..nt {
        let theta = (i as f32 + 0.5) / nt as f32 * PI;
        for j in 0..np {
            let phi = (j as f32 + 0.5) / np as f32 * 2.0 * PI;
            let d = Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            );
            let w = theta.sin() * (PI / nt as f32) * (2.0 * PI / np as f32);
            let r = radiance(d);
            let b = crate::probes::sh_basis(d);
            for (coeff, basis) in sh.coeffs.iter_mut().zip(b) {
                for (v, rc) in coeff.iter_mut().zip(r) {
                    *v += rc * basis * w;
                }
            }
        }
    }
    sh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cluster::slice_range;
    use crate::components::LightDesc;
    use euc_math::WorldPos;

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol * (1.0 + b.abs())
    }

    #[test]
    fn cells_lie_in_their_froxel() {
        let config = ClusterConfig::default();
        for orthographic in [false, true] {
            // An odd size, so the last tile is part off the screen.
            let view = ClusterView {
                width: 200,
                height: 130,
                scale: if orthographic {
                    [0.1, 0.15]
                } else {
                    [1.2, 1.85]
                },
                lens: [0.0; 2],
                orthographic,
                view: euc_renderer::Mat4::IDENTITY,
            };
            let grid = ClusterGrid::for_view(&config, view.width, view.height);
            for detail in 1..=MAX_VOLUME_DETAIL {
                let volume = VolumeGrid::for_grid(&config, &grid, detail);
                assert_eq!(
                    volume.dims,
                    [grid.x * detail, grid.y * detail, grid.z * detail]
                );
                for z in 0..volume.dims[2] {
                    for y in 0..volume.dims[1] {
                        for x in 0..volume.dims[0] {
                            let [fx, fy, fz] = volume.froxel_of(x, y, z);
                            assert!(fx < grid.x && fy < grid.y && fz < grid.z);
                            let (lo, hi) = view.froxel_box(&config, &grid, fx, fy, fz);
                            let (c, r) = volume.cell_centre(&view, &config, x, y, z);
                            let eps = 1e-4 * (1.0 + c.length());
                            assert!(
                                c.x >= lo.x - eps
                                    && c.x <= hi.x + eps
                                    && c.y >= lo.y - eps
                                    && c.y <= hi.y + eps
                                    && c.z >= lo.z - eps
                                    && c.z <= hi.z + eps,
                                "cell {x} {y} {z} detail {detail} ortho {orthographic}: \
                                 {c:?} outside {lo:?}..{hi:?}"
                            );
                            assert!(r > 0.0);
                        }
                    }
                }
                // Never more slices of cells than a texture has layers.
                let deep = ClusterGrid { z: 100, ..grid };
                assert_eq!(VolumeGrid::for_grid(&config, &deep, 4).detail, 2);
                // The slice cells split each slice evenly.
                let (a, b) = slice_range(&config, orthographic, 3);
                let mid = volume.depth_of(&config, orthographic, 3 * detail + detail / 2);
                assert!(mid > a && mid < b);
            }
        }
    }

    #[test]
    fn the_forward_grid_maps_a_cell_centre_back_to_its_cell() {
        let config = ClusterConfig::default();
        let grid = ClusterGrid::for_view(&config, 320, 180);
        for orthographic in [false, true] {
            for detail in [1, 2, 3] {
                let volume = VolumeGrid::for_grid(&config, &grid, detail);
                let forward = volume.forward(&config, orthographic);
                for z in [0, 5, volume.dims[2] - 1] {
                    let d = volume.depth_of(&config, orthographic, z);
                    let c = euc_renderer::forward_light::twin::volume_coord(
                        &forward,
                        [(2.5) * volume.cell_px, 0.5 * volume.cell_px],
                        d,
                        !orthographic,
                    );
                    assert!((c[0] - 2.5).abs() < 1e-4 && (c[1] - 0.5).abs() < 1e-4);
                    assert!((c[2] - (z as f32 + 0.5)).abs() < 1e-3, "{c:?} {z}");
                }
            }
        }
    }

    #[test]
    fn l1_of_a_uniform_sky_is_exact() {
        let sh = ShL1::from_hemispheres([0.3, 0.5, 0.7], [0.3, 0.5, 0.7]);
        for n in [Vec3::X, Vec3::Y, Vec3::Y * -1.0, Vec3::new(0.6, 0.0, 0.8)] {
            let e = sh.irradiance(n);
            for (c, l) in e.iter().zip([0.3, 0.5, 0.7]) {
                assert!(close(*c, PI * l, 1e-5), "{c} {l}");
            }
        }
        let mean = sh.mean();
        assert!(close(mean[1], 0.5, 1e-5));
    }

    #[test]
    fn l1_of_two_hemispheres_is_their_projection() {
        let (up, down) = ([2.0, 1.0, 0.5], [0.2, 0.1, 0.4]);
        let exact = ShL1::from_hemispheres(up, down);
        let quad = project(|d| if d.y >= 0.0 { up } else { down });
        for k in 0..4 {
            for c in 0..3 {
                assert!(
                    (exact.coeffs[k][c] - quad.coeffs[k][c]).abs() < 2e-3,
                    "{k} {c}: {} {}",
                    exact.coeffs[k][c],
                    quad.coeffs[k][c]
                );
            }
        }
        // And its irradiance is the forward contract's hemisphere irradiance, for every normal.
        let light = euc_renderer::ForwardLight {
            directional: Vec::new(),
            sky_up: up,
            sky_down: down,
        };
        for n in [Vec3::Y, Vec3::Y * -1.0, Vec3::X, Vec3::new(0.0, 0.6, 0.8)] {
            let want = euc_renderer::forward_light::twin::sky_irradiance(&light, n);
            let got = exact.irradiance(n);
            for c in 0..3 {
                assert!(close(got[c], want[c], 1e-5), "{n:?}: {got:?} {want:?}");
            }
        }
    }

    #[test]
    fn l1_irradiance_of_a_delta_is_the_clamped_linear_lobe() {
        let l = Vec3::new(0.0, 0.6, 0.8);
        let mut sh = ShL1::default();
        sh.add_delta(l, [4.0; 3]);
        // The L1 lobe of a delta E from l is E (1/4 + n.l/2), clamped at 0.
        for n in [l, l * -1.0, Vec3::X, Vec3::new(0.0, 0.8, -0.6)] {
            let want = (4.0 * (0.25 + 0.5 * n.dot(l))).max(0.0);
            assert!(close(sh.irradiance(n)[0], want, 1e-4), "{n:?}");
        }
        // Its mean over the sphere is exact: E / 4π.
        assert!(close(sh.mean()[0], 4.0 / (4.0 * PI), 1e-5));
    }

    #[test]
    fn l2_to_l1_keeps_the_first_four() {
        let mut l2 = ShL2::default();
        for (k, c) in l2.coeffs.iter_mut().enumerate() {
            *c = [k as f32, 2.0 * k as f32, 3.0 * k as f32];
        }
        let l1 = ShL1::from_l2(&l2);
        assert_eq!(
            l1.coeffs,
            [l2.coeffs[0], l2.coeffs[1], l2.coeffs[2], l2.coeffs[3]]
        );
        let amb = ambient_l1(None, Some(&l2), ([9.0; 3], [9.0; 3]));
        assert_eq!(amb, l1);
        let probe = ShL2::default();
        assert_eq!(
            ambient_l1(Some(&probe), Some(&l2), ([9.0; 3], [9.0; 3])),
            ShL1::default()
        );
        assert_eq!(
            ambient_l1(None, None, ([1.0; 3], [0.0; 3])),
            ShL1::from_hemispheres([1.0; 3], [0.0; 3])
        );
    }

    #[test]
    fn a_cell_with_no_light_is_its_ambient() {
        let ambient = ShL1::from_hemispheres([0.5; 3], [0.1; 3]);
        let far = GpuLight::pack(
            &LightDesc::point(
                WorldPos::ORIGIN.offset(Vec3::new(50.0, 0.0, 0.0)),
                100.0,
                2.0,
            ),
            WorldPos::ORIGIN,
        )
        .unwrap();
        let cell = volume_cell(
            &[far, GpuLight::EMPTY],
            Vec3::new(0.0, 0.0, 0.0),
            0.1,
            &ambient,
        );
        assert_eq!(cell, ambient);
    }

    #[test]
    fn a_point_light_projects_its_inverse_square_and_clamps_inside_the_cell() {
        let light = GpuLight::pack(
            &LightDesc::point(
                WorldPos::ORIGIN.offset(Vec3::new(0.0, 3.0, 0.0)),
                1000.0,
                20.0,
            )
            .with_color([1.0, 0.5, 0.25]),
            WorldPos::ORIGIN,
        )
        .unwrap();
        let p = Vec3::new(0.0, 0.0, 0.0);
        let (l, e, dist) = incident(&light, p, 0.1).unwrap();
        assert!(close(dist, 3.0, 1e-6) && close(l.y, 1.0, 1e-6));
        let intensity = light.color[0];
        let ratio = 9.0f32 / 400.0;
        let window = (1.0 - ratio * ratio).powi(2);
        assert!(close(e[0], intensity * window / 9.0, 1e-5));
        // Inside the clamp, the distance is the clamp's.
        let near = Vec3::new(0.0, 2.95, 0.0);
        let (_, e_near, _) = incident(&light, near, 0.5).unwrap();
        assert!(e_near[0] < intensity / 0.25 * 1.0001);
        // The cell sees it as a delta: facing irradiance (1/4 + 1/2) E, the L1 lobe.
        let cell = volume_cell(&[light], p, 0.1, &ShL1::default());
        assert!(close(cell.irradiance(Vec3::Y)[0], 0.75 * e[0], 1e-4));
    }

    #[test]
    fn texels_clamp_to_the_half_float_range() {
        let mut sh = ShL1::default();
        sh.add_delta(Vec3::Y, [1e9, 1.0, -1e9]);
        let t = sh.texels(0.25);
        assert_eq!(t[0][0], VOLUME_HALF_MAX);
        assert_eq!(t[0][2], -VOLUME_HALF_MAX);
        assert_eq!(t[0][3], 0.25);
        assert!(t[1..].iter().all(|b| b[3] == 0.0));
    }
}
