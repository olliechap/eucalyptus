//! Clustered light assignment: the view is cut into froxels (screen tiles times log-depth
//! slices) and each froxel gets the list of lights whose bounding sphere touches its view-space
//! box and, for a one-sided area light, whose lit half-space the box reaches. The GPU builds the lists in a compute pass (`build_clusters` in [`crate::shaders`]);
//! [`assign_lights`] is the same algorithm on the CPU, the oracle for tests and tools.
//!
//! The same pass marks, per froxel, which of the view's reflection captures may cover it
//! (LGT-26): a 64-bit mask a froxel, after the light indices; [`assign_captures`] is its CPU
//! oracle.

use euc_math::{Vec3, WorldPos};
use euc_renderer::{CaptureLists, GpuCapture, Projection, View, MAX_VIEW_CAPTURES};

use crate::lights::GpuLight;

/// How the view is cut into froxels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClusterConfig {
    /// Screen tile size in pixels.
    pub tile_px: u32,
    /// Depth slices, logarithmic between `near_m` and `far_m`; the last one runs to infinity.
    pub slices: u32,
    pub near_m: f32,
    pub far_m: f32,
}

impl Default for ClusterConfig {
    fn default() -> Self {
        Self {
            tile_px: 64,
            slices: 32,
            near_m: 0.1,
            far_m: 500.0,
        }
    }
}

/// Froxel counts along x, y and depth for one view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClusterGrid {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

impl ClusterGrid {
    pub fn for_view(config: &ClusterConfig, width: u32, height: u32) -> Self {
        let tile = config.tile_px.max(1);
        Self {
            x: width.div_ceil(tile).max(1),
            y: height.div_ceil(tile).max(1),
            z: config.slices.max(1),
        }
    }

    pub fn len(&self) -> u32 {
        self.x * self.y * self.z
    }

    /// The grid's columns and rows over a `width` × `height` render rectangle at its top left,
    /// with every slice: what the cluster pass builds when the grid covers a larger
    /// allocation (POST-27). The whole grid when the rectangle is the grid's own size.
    pub fn drawn(&self, config: &ClusterConfig, width: u32, height: u32) -> Self {
        let tile = config.tile_px.max(1);
        Self {
            x: width.div_ceil(tile).min(self.x),
            y: height.div_ceil(tile).min(self.y),
            z: self.z,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn index(&self, x: u32, y: u32, z: u32) -> u32 {
        (z * self.y + y) * self.x + x
    }
}

/// The view-space depth range of slice `k` (positive distances in front of the camera).
pub fn slice_range(config: &ClusterConfig, orthographic: bool, k: u32) -> (f32, f32) {
    let near = config.near_m.max(1e-4);
    let far = config.far_m.max(near * 1.001);
    let z = config.slices.max(1) as f32;
    let at = |i: f32| {
        if orthographic {
            near + (far - near) * i / z
        } else {
            near * (far / near).powf(i / z)
        }
    };
    let start = if k == 0 { 0.0 } else { at(k as f32) };
    let end = if k + 1 >= config.slices {
        1.0e7
    } else {
        at(k as f32 + 1.0)
    };
    (start, end)
}

/// The slice a view-space distance falls in.
pub fn slice_of(config: &ClusterConfig, orthographic: bool, depth: f32) -> u32 {
    let near = config.near_m.max(1e-4);
    let far = config.far_m.max(near * 1.001);
    let z = config.slices.max(1) as f32;
    let k = if orthographic {
        (depth - near) / (far - near) * z
    } else {
        (depth.max(1e-6) / near).ln() / (far / near).ln() * z
    };
    (k.floor().max(0.0) as u32).min(config.slices.max(1) - 1)
}

/// What the froxel maths needs from a view: its projection scale and its view matrix.
#[derive(Clone, Copy, Debug)]
pub struct ClusterView {
    pub width: u32,
    pub height: u32,
    /// `proj[0][0]` and `proj[1][1]`.
    pub scale: [f32; 2],
    /// [`View::lens_ndc`].
    pub lens: [f32; 2],
    pub orthographic: bool,
    pub view: euc_renderer::Mat4,
}

impl ClusterView {
    pub fn new(view: &View, origin: WorldPos) -> Self {
        let proj = view.projection_matrix();
        Self {
            width: view.width,
            height: view.height,
            scale: [proj.at(0, 0), proj.at(1, 1)],
            lens: view.lens_ndc(),
            orthographic: matches!(view.projection, Projection::Orthographic { .. }),
            view: view.view_matrix(origin),
        }
    }

    /// The view-space box of froxel `(x, y, z)`; view space looks down −Z.
    pub fn froxel_box(
        &self,
        config: &ClusterConfig,
        grid: &ClusterGrid,
        x: u32,
        y: u32,
        z: u32,
    ) -> (Vec3, Vec3) {
        let _ = grid;
        self.padded_box(config, x, y, z, false)
    }

    /// The froxel's box as the capture lists test it (LGT-26): [`Self::froxel_box`] grown by
    /// [`CAPTURE_PAD_PX`] pixels across and [`CAPTURE_PAD_DEPTH`] of its depth range at both
    /// ends, so a point a shader finds in the froxel (through a jittered projection, or a
    /// rounded slice) is inside the box. `capture_froxel_box` in `build_clusters`, term for
    /// term.
    pub fn capture_froxel_box(
        &self,
        config: &ClusterConfig,
        x: u32,
        y: u32,
        z: u32,
    ) -> (Vec3, Vec3) {
        self.padded_box(config, x, y, z, true)
    }

    fn padded_box(
        &self,
        config: &ClusterConfig,
        x: u32,
        y: u32,
        z: u32,
        pad: bool,
    ) -> (Vec3, Vec3) {
        let tile = config.tile_px.max(1) as f32;
        let (w, h) = (self.width as f32, self.height as f32);
        let mut x0 = (x as f32 * tile).min(w) / w * 2.0 - 1.0;
        let mut x1 = ((x + 1) as f32 * tile).min(w) / w * 2.0 - 1.0;
        let mut y0 = 1.0 - ((y + 1) as f32 * tile).min(h) / h * 2.0;
        let mut y1 = 1.0 - (y as f32 * tile).min(h) / h * 2.0;
        let (mut dn, mut df) = slice_range(config, self.orthographic, z);
        if pad {
            let (px, py) = (CAPTURE_PAD_PX * 2.0 / w, CAPTURE_PAD_PX * 2.0 / h);
            (x0, x1, y0, y1) = (x0 - px, x1 + px, y0 - py, y1 + py);
            let span = (df - dn).min(dn.max(1.0));
            (dn, df) = (
                (dn - span * CAPTURE_PAD_DEPTH).max(0.0),
                df + span * CAPTURE_PAD_DEPTH,
            );
        }
        let mut lo = Vec3::new(f32::MAX, f32::MAX, -df);
        let mut hi = Vec3::new(f32::MIN, f32::MIN, -dn);
        for d in [dn, df] {
            for (nx, ny) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
                let (nx, ny) = (nx - self.lens[0], ny - self.lens[1]);
                let (vx, vy) = if self.orthographic {
                    (nx / self.scale[0], ny / self.scale[1])
                } else {
                    (nx * d / self.scale[0], ny * d / self.scale[1])
                };
                lo.x = lo.x.min(vx);
                lo.y = lo.y.min(vy);
                hi.x = hi.x.max(vx);
                hi.y = hi.y.max(vy);
            }
        }
        (lo, hi)
    }

    /// How shading finds a point's froxel and its capture mask on this view's grid (LGT-26):
    /// the masks start at word `mask_base` of the light-index buffer.
    pub fn capture_lists(&self, config: &ClusterConfig, mask_base: u32) -> CaptureLists {
        let grid = ClusterGrid::for_view(config, self.width, self.height);
        let near = config.near_m.max(1e-4);
        let far = config.far_m.max(near * 1.001);
        let z = grid.z as f32;
        CaptureLists {
            mask_base,
            grid: [grid.x, grid.y, grid.z],
            orthographic: self.orthographic,
            near_m: near,
            slice_scale: if self.orthographic {
                z / (far - near)
            } else {
                z / (far / near).ln()
            },
            tile_px: config.tile_px.max(1) as f32,
        }
    }

    /// A light's bounding sphere in view space.
    pub fn light_sphere(&self, light: &GpuLight) -> (Vec3, f32) {
        let (center, radius) = light.bounding_sphere();
        (self.view.transform_point(center), radius)
    }

    /// The half-space a one-sided area light shines into, in view space: unit normal `n` and
    /// offset `o`, lit where n·x > o. None for every other light.
    pub fn light_half_space(&self, light: &GpuLight) -> Option<(Vec3, f32)> {
        if !light.is_area() || light.two_sided() {
            return None;
        }
        let n = self
            .view
            .transform_vector(light.face_normal()?)
            .normalize_or_zero();
        Some((n, n.dot(self.view.transform_point(light.position()))))
    }
}

/// Pixels a froxel's box grows by across for the capture lists (LGT-26): TAA's jitter is under
/// a pixel.
pub const CAPTURE_PAD_PX: f32 = 1.0;
/// The share of a froxel's depth range (at most a metre's worth of its near distance) its box
/// grows by at each end for the capture lists (LGT-26).
pub const CAPTURE_PAD_DEPTH: f32 = 1e-3;

/// True when the oriented box (`centre`, unit `axes`, `half` extents) may touch the
/// axis-aligned box `lo..hi`: no separating axis among the aligned box's three and the
/// oriented box's three. Conservative: the edge-pair axes are not tested, so a few boxes that
/// miss near an edge pass. `obb_touches_box` in `build_clusters`, term for term.
pub fn obb_touches_box(centre: Vec3, axes: [Vec3; 3], half: Vec3, lo: Vec3, hi: Vec3) -> bool {
    let bc = (lo + hi) * 0.5;
    let be = (hi - lo) * 0.5;
    let t = centre - bc;
    let h = [half.x, half.y, half.z];
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let (ta, ba, ax) = (arr(t), arr(be), axes.map(arr));
    // The aligned box's axes.
    for k in 0..3 {
        let reach = h[0] * ax[0][k].abs() + h[1] * ax[1][k].abs() + h[2] * ax[2][k].abs();
        if ta[k].abs() > ba[k] + reach {
            return false;
        }
    }
    // The oriented box's axes.
    for (i, a) in axes.iter().enumerate() {
        let r = be.x * a.x.abs() + be.y * a.y.abs() + be.z * a.z.abs();
        if t.dot(*a).abs() > h[i] + r {
            return false;
        }
    }
    true
}

/// Per froxel, the mask of `captures` (a view's block, at most [`MAX_VIEW_CAPTURES`]; bit `i`
/// capture `i`) whose box may touch the froxel's padded box
/// ([`ClusterView::capture_froxel_box`]): what `build_clusters` writes after the light
/// indices (LGT-26). Captures are relative to the scene origin the view's matrix is for.
pub fn assign_captures(
    view: &ClusterView,
    config: &ClusterConfig,
    captures: &[GpuCapture],
) -> (ClusterGrid, Vec<u64>) {
    let grid = ClusterGrid::for_view(config, view.width, view.height);
    let boxes: Vec<(Vec3, [Vec3; 3], Vec3)> = captures
        .iter()
        .take(MAX_VIEW_CAPTURES)
        .map(|c| {
            let axes = c.axes.map(|a| view.view.transform_vector(a));
            (view.view.transform_point(c.centre), axes, c.half_extents)
        })
        .collect();
    let mut out = Vec::with_capacity(grid.len() as usize);
    for z in 0..grid.z {
        for y in 0..grid.y {
            for x in 0..grid.x {
                let (lo, hi) = view.capture_froxel_box(config, x, y, z);
                let mut mask = 0u64;
                for (i, (c, a, h)) in boxes.iter().enumerate() {
                    if obb_touches_box(*c, *a, *h, lo, hi) {
                        mask |= 1 << i;
                    }
                }
                out.push(mask);
            }
        }
    }
    (grid, out)
}

/// True when part of the box lies on the lit side: n·s ≥ o at the box's support point s along n.
pub fn box_reaches_half_space(normal: Vec3, offset: f32, lo: Vec3, hi: Vec3) -> bool {
    let pick = |n: f32, lo: f32, hi: f32| if n >= 0.0 { hi } else { lo };
    let s = Vec3::new(
        pick(normal.x, lo.x, hi.x),
        pick(normal.y, lo.y, hi.y),
        pick(normal.z, lo.z, hi.z),
    );
    normal.dot(s) >= offset
}

/// True when the sphere touches the box.
pub fn sphere_touches_box(center: Vec3, radius: f32, lo: Vec3, hi: Vec3) -> bool {
    let c = Vec3::new(
        center.x.clamp(lo.x, hi.x),
        center.y.clamp(lo.y, hi.y),
        center.z.clamp(lo.z, hi.z),
    );
    let d = center - c;
    d.dot(d) <= radius * radius
}

/// The light slots in every froxel, in slot order, at most `max_per_froxel` each: what the GPU
/// pass writes. `lights` are slots of the light list; empty slots are skipped.
pub fn assign_lights(
    view: &ClusterView,
    config: &ClusterConfig,
    lights: &[GpuLight],
    max_per_froxel: u32,
) -> (ClusterGrid, Vec<Vec<u32>>) {
    let grid = ClusterGrid::for_view(config, view.width, view.height);
    // Each light's bounding sphere and, one-sided, the half-space it lights.
    type Bounds = ((Vec3, f32), Option<(Vec3, f32)>);
    let bounds: Vec<Option<Bounds>> = lights
        .iter()
        .map(|l| (!l.is_empty()).then(|| (view.light_sphere(l), view.light_half_space(l))))
        .collect();
    let mut out = Vec::with_capacity(grid.len() as usize);
    for z in 0..grid.z {
        for y in 0..grid.y {
            for x in 0..grid.x {
                let (lo, hi) = view.froxel_box(config, &grid, x, y, z);
                let list: Vec<u32> = bounds
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, b)| {
                        let ((c, r), half) = (*b)?;
                        let lit = half.is_none_or(|(n, o)| box_reaches_half_space(n, o, lo, hi));
                        (sphere_touches_box(c, r, lo, hi) && lit).then_some(slot as u32)
                    })
                    .take(max_per_froxel as usize)
                    .collect();
                out.push(list);
            }
        }
    }
    (grid, out)
}

/// A light for [`cluster_indices`]: a world position and the radius it reaches.
#[derive(Clone, Copy, Debug)]
pub struct BinLight {
    pub position: Vec3,
    pub radius: f32,
}

/// World-space bins: every cell of a `cells` grid of `cell_size` cubes from `origin` lists the
/// lights whose sphere touches it. A coarse CPU binning for tools.
pub fn cluster_indices(
    lights: &[BinLight],
    cells: [u32; 3],
    origin: Vec3,
    cell_size: f32,
) -> Vec<Vec<u32>> {
    let cell_size = cell_size.max(f32::EPSILON);
    let count = (cells[0] * cells[1] * cells[2]) as usize;
    let mut bins = vec![Vec::new(); count];
    for (index, light) in lights.iter().enumerate() {
        let local = light.position - origin;
        let r = light.radius.max(0.0);
        let range = |v: f32, n: u32| {
            let last = n.saturating_sub(1) as f32;
            let lo = ((v - r) / cell_size).floor().clamp(0.0, last) as u32;
            let hi = ((v + r) / cell_size).floor().clamp(0.0, last) as u32;
            lo..=hi
        };
        for z in range(local.z, cells[2]) {
            for y in range(local.y, cells[1]) {
                for x in range(local.x, cells[0]) {
                    let lo = Vec3::new(x as f32, y as f32, z as f32) * cell_size;
                    let hi = lo + Vec3::ONE * cell_size;
                    if sphere_touches_box(local, r, lo, hi) {
                        let slot = (z * cells[1] * cells[0] + y * cells[0] + x) as usize;
                        bins[slot].push(index as u32);
                    }
                }
            }
        }
    }
    bins
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::LightDesc;
    use euc_math::{DVec3, Rng, StreamId};
    use euc_renderer::ViewId;

    #[test]
    fn world_bins_follow_light_reach() {
        let lights = [BinLight {
            position: Vec3::new(0.2, 0.2, 0.2),
            radius: 0.1,
        }];
        let bins = cluster_indices(&lights, [2, 2, 2], Vec3::ZERO, 1.0);
        assert_eq!(bins.iter().flatten().copied().collect::<Vec<_>>(), vec![0]);
        let wide = [BinLight {
            position: Vec3::new(1.0, 1.0, 1.0),
            radius: 0.5,
        }];
        assert_eq!(
            cluster_indices(&wide, [2, 2, 2], Vec3::ZERO, 1.0)
                .iter()
                .filter(|b| !b.is_empty())
                .count(),
            8
        );
    }

    #[test]
    fn slices_cover_depth_in_order() {
        let config = ClusterConfig::default();
        let mut previous = 0.0;
        for k in 0..config.slices {
            let (a, b) = slice_range(&config, false, k);
            assert!((a - previous).abs() < 1e-3 * previous.max(1.0) && b > a);
            assert_eq!(slice_of(&config, false, (a + b) * 0.5), k);
            previous = b;
        }
        assert_eq!(slice_of(&config, false, 0.01), 0);
        assert_eq!(slice_of(&config, false, 1.0e6), config.slices - 1);
    }

    /// Froxel culling never drops a light that reaches a point inside the froxel.
    #[test]
    fn froxels_never_miss_a_light_that_reaches_them() {
        let config = ClusterConfig {
            tile_px: 16,
            slices: 12,
            near_m: 0.1,
            far_m: 60.0,
        };
        let mut rng = Rng::stream(7, StreamId(1));
        let mut f = || rng.f32();
        for case in 0..20 {
            let eye = WorldPos(DVec3::new(f() as f64 * 10.0, 2.0, f() as f64 * 10.0));
            let target = eye.offset(Vec3::new(f() - 0.5, f() * 0.4 - 0.2, -1.0));
            let view = View::perspective(ViewId(0), eye, 1.1, 64, 48).looking_at(target);
            let cv = ClusterView::new(&view, WorldPos::ORIGIN);
            let lights: Vec<GpuLight> = (0..36)
                .map(|i| {
                    let p = eye.offset(Vec3::new(
                        (f() - 0.5) * 30.0,
                        (f() - 0.5) * 10.0,
                        -f() * 50.0,
                    ));
                    let mut dir = || Vec3::new(f() - 0.5, f() - 0.5, f() - 0.5);
                    let (a, b) = (dir(), dir());
                    let two_sided = i % 2 == 0;
                    let range = 0.5 + f() * 5.0;
                    let desc = if i >= 24 {
                        match i % 3 {
                            0 => LightDesc::quad(p, a * 2.0, b * 2.0, 1.0, range),
                            1 => LightDesc::disc(p, a, 0.2 + f(), 1.0, range),
                            _ => LightDesc::triangle(p, a * 3.0, b * 3.0, 1.0, range),
                        }
                        .with_two_sided(two_sided)
                    } else if i % 3 == 0 {
                        LightDesc::spot(
                            p,
                            Vec3::new(f() - 0.5, -1.0, f() - 0.5),
                            1.0,
                            2.0 + f() * 6.0,
                            0.2,
                            0.3 + f(),
                        )
                    } else {
                        LightDesc::point(p, 1.0, 0.5 + f() * 5.0)
                    };
                    GpuLight::pack(&desc, WorldPos::ORIGIN).unwrap()
                })
                .collect();
            let (grid, lists) = assign_lights(&cv, &config, &lights, 1024);
            let inv = cv.view.inverse().unwrap();
            for _ in 0..400 {
                let (x, y, z) = (
                    (f() * grid.x as f32) as u32 % grid.x,
                    (f() * grid.y as f32) as u32 % grid.y,
                    (f() * 8.0) as u32,
                );
                let (lo, hi) = cv.froxel_box(&config, &grid, x, y, z);
                // A point inside the froxel's frustum piece is inside its box.
                let d = {
                    let (a, b) = slice_range(&config, false, z);
                    a + (b.min(80.0) - a) * f()
                };
                let px = (x as f32 + f()) * config.tile_px as f32;
                let py = (y as f32 + f()) * config.tile_px as f32;
                if px >= 64.0 || py >= 48.0 {
                    continue;
                }
                let nx = px / 64.0 * 2.0 - 1.0;
                let ny = 1.0 - py / 48.0 * 2.0;
                let p_view = Vec3::new(nx * d / cv.scale[0], ny * d / cv.scale[1], -d);
                assert!(sphere_touches_box(p_view, 1e-3, lo, hi), "case {case}");
                let p_world = inv.transform_point(p_view);
                let list = &lists[grid.index(x, y, z) as usize];
                for (slot, light) in lights.iter().enumerate() {
                    let reach = if light.is_area() {
                        let (c, e) = light.center_extent();
                        let d_w = ((p_world - c).length() - e).max(0.0);
                        let front = light.two_sided()
                            || light.face_normal().unwrap().dot(p_world - light.position()) > 0.0;
                        d_w < light.range() && front
                    } else {
                        (p_world - light.position()).length() < light.range()
                    };
                    let in_cone = !light.is_spot() || {
                        let axis =
                            Vec3::new(light.dir_kind[0], light.dir_kind[1], light.dir_kind[2]);
                        (p_world - light.position()).normalize_or_zero().dot(axis) >= light.cone[0]
                    };
                    if reach && in_cone {
                        assert!(list.contains(&(slot as u32)), "case {case} light {slot}");
                    }
                }
            }
        }
    }

    fn random_capture(f: &mut impl FnMut() -> f32, around: Vec3) -> GpuCapture {
        let rotation = euc_math::Quat::from_axis_angle(
            Vec3::new(f() - 0.5, f() - 0.5, f() - 0.5).normalize_or_zero(),
            f() * 6.0,
        );
        let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| rotation.rotate(a).normalize_or_zero());
        GpuCapture {
            position: around,
            centre: around,
            axes,
            half_extents: Vec3::new(0.2 + f() * 4.0, 0.2 + f() * 2.0, 0.2 + f() * 6.0),
            blend_m: 0.3,
            slot: 0,
            max_lod: 5.0,
        }
    }

    /// LGT-26: a point inside a capture's box finds the capture marked in the froxel a shader
    /// looks it up in (`CaptureLists::froxel`, from its view-space position), whatever the box's
    /// rotation, for perspective and orthographic views.
    #[test]
    fn captures_in_a_froxel_never_miss_a_point() {
        let config = ClusterConfig {
            tile_px: 16,
            slices: 12,
            near_m: 0.1,
            far_m: 60.0,
        };
        let mut rng = Rng::stream(11, StreamId(2));
        let mut f = || rng.f32();
        let mut checked = 0;
        for case in 0..24 {
            let eye = WorldPos(DVec3::new(f() as f64 * 10.0, 2.0, f() as f64 * 10.0));
            let target = eye.offset(Vec3::new(f() - 0.5, f() * 0.4 - 0.2, -1.0));
            let mut view = View::perspective(ViewId(0), eye, 1.1, 64, 48).looking_at(target);
            if case % 4 == 3 {
                view.projection = Projection::Orthographic {
                    height: 20.0,
                    near: 0.1,
                    far: 60.0,
                };
            }
            let cv = ClusterView::new(&view, WorldPos::ORIGIN);
            let fwd = cv.view.inverse().unwrap();
            let captures: Vec<GpuCapture> = (0..MAX_VIEW_CAPTURES)
                .map(|_| {
                    let ahead = Vec3::new((f() - 0.5) * 30.0, (f() - 0.5) * 10.0, -f() * 50.0);
                    random_capture(&mut f, fwd.transform_point(ahead))
                })
                .collect();
            let (grid, masks) = assign_captures(&cv, &config, &captures);
            assert_eq!(masks.len() as u32, grid.len());
            let lists = cv.capture_lists(&config, 0);
            let viewport = [64.0, 48.0];
            for (i, c) in captures.iter().enumerate() {
                for _ in 0..60 {
                    let local = Vec3::new(f() * 2.0 - 1.0, f() * 2.0 - 1.0, f() * 2.0 - 1.0);
                    let p = c.centre
                        + c.axes[0] * (local.x * c.half_extents.x)
                        + c.axes[1] * (local.y * c.half_extents.y)
                        + c.axes[2] * (local.z * c.half_extents.z);
                    let q = cv.view.transform_point(p);
                    // Only points a pixel shows: on the screen, in front of the camera.
                    let mut ndc = [q.x * cv.scale[0], q.y * cv.scale[1]];
                    if !cv.orthographic {
                        if -q.z < config.near_m {
                            continue;
                        }
                        ndc = [ndc[0] / -q.z, ndc[1] / -q.z];
                    }
                    if ndc[0].abs() >= 1.0 || ndc[1].abs() >= 1.0 || -q.z < 0.0 {
                        continue;
                    }
                    let froxel = lists.froxel(q, cv.scale, viewport);
                    assert!(
                        masks[froxel as usize] & (1 << i) != 0,
                        "case {case} capture {i} froxel {froxel}"
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 5000, "{checked} points");
    }

    /// LGT-26: froxels away from a capture's box are not marked, and the separating-axis test
    /// rejects boxes apart along either box's axes.
    #[test]
    fn froxels_far_from_a_box_are_not_marked() {
        let config = ClusterConfig {
            tile_px: 16,
            slices: 12,
            near_m: 0.1,
            far_m: 60.0,
        };
        let eye = WorldPos::ORIGIN.offset(Vec3::new(0.0, 1.5, 0.0));
        let view = View::perspective(ViewId(0), eye, 1.1, 64, 48)
            .looking_at(eye.offset(Vec3::new(0.0, 0.0, -1.0)));
        let cv = ClusterView::new(&view, WorldPos::ORIGIN);
        // A 1 m cube 10 m ahead, straight on.
        let cube = GpuCapture {
            position: Vec3::new(0.0, 1.5, -10.0),
            centre: Vec3::new(0.0, 1.5, -10.0),
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            half_extents: Vec3::new(0.5, 0.5, 0.5),
            blend_m: 0.1,
            slot: 0,
            max_lod: 5.0,
        };
        let (grid, masks) = assign_captures(&cv, &config, &[cube]);
        let marked = masks.iter().filter(|m| **m != 0).count();
        // It covers about 3 × 3 tiles in the middle and two or three slices.
        assert!(
            marked > 0 && marked <= 4 * 4 * 3,
            "{marked} of {}",
            grid.len()
        );
        let lists = cv.capture_lists(&config, 0);
        let near_slice = lists.froxel(Vec3::new(0.0, 0.0, -2.0), cv.scale, [64.0, 48.0]);
        assert_eq!(masks[near_slice as usize], 0);
        let middle = lists.froxel(Vec3::new(0.0, 0.0, -10.0), cv.scale, [64.0, 48.0]);
        assert_eq!(masks[middle as usize], 1);
        // Apart along an aligned axis, along a rotated one, and touching.
        let (lo, hi) = (Vec3::ZERO, Vec3::ONE);
        let r = euc_math::Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_4);
        let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| r.rotate(a));
        assert!(!obb_touches_box(
            Vec3::new(3.0, 0.5, 0.5),
            axes,
            Vec3::new(0.5, 0.5, 0.5),
            lo,
            hi
        ));
        assert!(obb_touches_box(
            Vec3::new(1.6, 0.5, 0.5),
            axes,
            Vec3::new(0.5, 0.5, 0.5),
            lo,
            hi
        ));
        // Diagonal: apart along the rotated box's axis only.
        let c = Vec3::new(1.0, 0.5, 1.0) + (Vec3::new(1.0, 0.0, 1.0).normalize_or_zero() * 0.75);
        assert!(!obb_touches_box(
            c,
            axes,
            Vec3::new(0.05, 0.5, 0.05),
            lo,
            hi
        ));
    }

    #[test]
    fn one_sided_area_lights_skip_froxels_behind_them() {
        let config = ClusterConfig {
            tile_px: 16,
            slices: 12,
            near_m: 0.1,
            far_m: 60.0,
        };
        let eye = WorldPos::ORIGIN.offset(Vec3::new(0.0, 1.5, 6.0));
        let view = View::perspective(ViewId(0), eye, 1.1, 64, 48)
            .looking_at(WorldPos::ORIGIN.offset(Vec3::new(0.0, 1.5, 0.0)));
        let cv = ClusterView::new(&view, WorldPos::ORIGIN);
        // A sign facing the camera from 6 m away, on a wall at z = 0.
        let at = WorldPos::ORIGIN.offset(Vec3::new(0.0, 1.5, 0.0));
        let facing = LightDesc::rect(at, Vec3::Z, Vec3::X, 2.0, 1.0, 100.0, 8.0);
        let away = LightDesc::rect(at, Vec3::Z * -1.0, Vec3::X, 2.0, 1.0, 100.0, 8.0);
        let lights: Vec<GpuLight> = [facing, away, away.with_two_sided(true)]
            .iter()
            .map(|d| GpuLight::pack(d, WorldPos::ORIGIN).unwrap())
            .collect();
        let (_, lists) = assign_lights(&cv, &config, &lights, 64);
        let count = |slot: u32| lists.iter().filter(|l| l.contains(&slot)).count();
        let (front, back, both) = (count(0), count(1), count(2));
        assert!(front > 0 && both > 0);
        assert_eq!(
            both,
            back + front
                - lists
                    .iter()
                    .filter(|l| l.contains(&0) && l.contains(&1))
                    .count()
        );
        assert!(back < front, "front {front} back {back}");
        let (n, o) = cv.light_half_space(&lights[0]).unwrap();
        assert!(cv.light_half_space(&lights[2]).is_none());
        // The camera is in front of the sign.
        assert!(n.dot(Vec3::ZERO) > o);
        assert!(box_reaches_half_space(
            n,
            o,
            Vec3::new(-1.0, -1.0, -1.0),
            Vec3::new(1.0, 1.0, 1.0)
        ));
    }
}
