//! The visibility-buffer contract: what an id raster writes, what a classifier bins and what a
//! material resolve reads (MAT-03). Geometry and materials both depend on the renderer and on
//! nothing else they share, so the contract lives here.
//!
//! A pixel's id ([`VIS_IDS`], `R32Uint`) is `((cluster + 1) << 7) | triangle`, 0 for no
//! geometry. `cluster` indexes the view's [`VIS_CLUSTERS`] buffer of [`VisCluster`] records: a
//! run of at most 128 triangles of one instance in the mesh pool. Each `MaterialId` has one
//! [`MaterialBin`] in [`MATERIAL_BINS`], an indirect draw of 8 × 8 tiles listed in
//! [`MATERIAL_TILES`]. [`crate::shaders::VIS_FETCH_WGSL`] fetches a cluster's vertices and
//! rebuilds its triangles; [`crate::shaders::VIS_RESOLVE_WGSL`] reads the ids and the tiles.
//! [`barycentrics`] is the CPU twin of the WGSL barycentrics, term for term.
//!
//! The id raster and the classification that fills the bins are REND-06's.

use euc_rhi::{BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, ShaderStages};

use crate::mesh::MeshRange;

/// Per view, `R32Uint` at the render size, cleared to [`VIS_EMPTY`]: each pixel's visibility id.
pub const VIS_IDS: &str = "vis.ids";
/// Per view, storage: [`VisCluster`] records, [`VIS_CLUSTER_STRIDE`] bytes each, indexed by a
/// visibility id's cluster.
pub const VIS_CLUSTERS: &str = "vis.clusters";
/// Per view, indirect + storage: one [`MaterialBin`] per `MaterialId`, at
/// `id * MATERIAL_BIN_STRIDE`. At least `GpuScene::material_slots() * MATERIAL_BIN_STRIDE` bytes.
pub const MATERIAL_BINS: &str = "material.bins";
/// Per view, storage: packed tiles ([`pack_tile`]); a bin's tiles are
/// `[first_tile, first_tile + tiles)`.
pub const MATERIAL_TILES: &str = "material.tiles";

/// The id of a pixel no geometry covers.
pub const VIS_EMPTY: u32 = 0;
/// Bits of a visibility id that hold the triangle within its cluster.
pub const VIS_TRIANGLE_BITS: u32 = 7;
/// Triangles in one cluster record, at most.
pub const VIS_CLUSTER_TRIANGLES: u32 = 1 << VIS_TRIANGLE_BITS;
/// Visible clusters one view can name.
pub const VIS_MAX_CLUSTERS: u32 = (1 << (32 - VIS_TRIANGLE_BITS)) - 1;
/// Bytes per [`VisCluster`] record.
pub const VIS_CLUSTER_STRIDE: u64 = 16;
/// Pixels across and down one material tile.
pub const VIS_TILE_SIZE: u32 = 8;
/// Bytes per [`MaterialBin`].
pub const MATERIAL_BIN_STRIDE: u64 = 16;

/// Which mesh-pool vertex buffer a cluster's vertices are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VertexSource {
    Static = 0,
    Skinned = 1,
}

/// `((cluster + 1) << 7) | triangle`. Never [`VIS_EMPTY`].
pub fn encode_vis_id(cluster: u32, triangle: u32) -> u32 {
    debug_assert!(
        cluster < VIS_MAX_CLUSTERS,
        "cluster {cluster} is out of range"
    );
    debug_assert!(
        triangle < VIS_CLUSTER_TRIANGLES,
        "triangle {triangle} is out of range"
    );
    ((cluster + 1) << VIS_TRIANGLE_BITS) | triangle
}

/// `(cluster, triangle)`, or `None` for [`VIS_EMPTY`].
pub fn decode_vis_id(id: u32) -> Option<(u32, u32)> {
    let cluster = id >> VIS_TRIANGLE_BITS;
    (cluster != 0).then(|| (cluster - 1, id & (VIS_CLUSTER_TRIANGLES - 1)))
}

/// A run of at most 128 triangles of one instance: indices
/// `[first_index, first_index + 3 * triangles)` of the pool's index buffer, plus `base_vertex`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisCluster {
    /// The instance's GPU scene slot.
    pub slot: u32,
    pub lod: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub triangles: u32,
    pub source: VertexSource,
    /// The impostor's share of the instance's pixels in sixteenths (1 to 15) while it is in its
    /// impostor cross-fade band, else 0 (GEOM-26): the id raster leaves the pixels
    /// `euc_renderer`'s `mesh_faded_out` gives the impostor.
    pub fade: u32,
}

impl VisCluster {
    /// `[slot | min(lod, 15) << 28, first_index, base_vertex as u32,
    /// triangles | source << 8 | fade << 12]`. Bits 16 to 31 of word 3 are 0 (reserved). Word
    /// 0 is a visible-list entry.
    pub fn to_words(&self) -> [u32; 4] {
        [
            (self.slot & 0x0fff_ffff) | (self.lod.min(15) << 28),
            self.first_index,
            self.base_vertex as u32,
            (self.triangles & 0xff) | ((self.source as u32) << 8) | ((self.fade & 0xf) << 12),
        ]
    }

    pub fn from_words(words: [u32; 4]) -> Self {
        Self {
            slot: words[0] & 0x0fff_ffff,
            lod: words[0] >> 28,
            first_index: words[1],
            base_vertex: words[2] as i32,
            triangles: words[3] & 0xff,
            source: if (words[3] >> 8) & 0xf == VertexSource::Skinned as u32 {
                VertexSource::Skinned
            } else {
                VertexSource::Static
            },
            fade: (words[3] >> 12) & 0xf,
        }
    }

    /// The record as GPU bytes.
    pub fn to_bytes(&self) -> [u8; VIS_CLUSTER_STRIDE as usize] {
        let mut out = [0u8; VIS_CLUSTER_STRIDE as usize];
        for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.to_words()) {
            chunk.copy_from_slice(&word.to_le_bytes());
        }
        out
    }
}

/// Splits one LOD's mesh range into records of 128 triangles, in index order (the last may be
/// shorter). For meshes without meshlets; GEOM-02 writes meshlet records itself.
pub fn clusters_of(slot: u32, lod: u32, range: MeshRange, source: VertexSource) -> Vec<VisCluster> {
    let triangles = range.index_count / 3;
    (0..triangles.div_ceil(VIS_CLUSTER_TRIANGLES))
        .map(|i| {
            let first = i * VIS_CLUSTER_TRIANGLES;
            VisCluster {
                slot,
                lod,
                first_index: range.first_index + 3 * first,
                base_vertex: range.base_vertex,
                triangles: (triangles - first).min(VIS_CLUSTER_TRIANGLES),
                source,
                fade: 0,
            }
        })
        .collect()
}

/// `x | y << 16`, in tiles.
pub fn pack_tile(x: u32, y: u32) -> u32 {
    debug_assert!(
        x < 1 << 16 && y < 1 << 16,
        "tile ({x}, {y}) is out of range"
    );
    x | (y << 16)
}

pub fn unpack_tile(tile: u32) -> (u32, u32) {
    (tile & 0xffff, tile >> 16)
}

/// Tiles across and down for a render size: `ceil(width / 8)`, `ceil(height / 8)`.
pub fn tile_count(width: u32, height: u32) -> (u32, u32) {
    (
        width.div_ceil(VIS_TILE_SIZE),
        height.div_ceil(VIS_TILE_SIZE),
    )
}

/// One material's bin: a non-indexed indirect draw of `tiles` tile quads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaterialBin {
    pub tiles: u32,
    pub first_tile: u32,
}

impl MaterialBin {
    /// Indirect draw args: `[6, tiles, 0, first_tile]` (vertex count, instance count, first
    /// vertex, first instance). A bin with no tiles draws nothing.
    pub fn to_words(&self) -> [u32; 4] {
        [6, self.tiles, 0, self.first_tile]
    }

    /// The bin as GPU bytes.
    pub fn to_bytes(&self) -> [u8; MATERIAL_BIN_STRIDE as usize] {
        let mut out = [0u8; MATERIAL_BIN_STRIDE as usize];
        for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.to_words()) {
            chunk.copy_from_slice(&word.to_le_bytes());
        }
        out
    }
}

fn fetch_entries() -> Vec<BindGroupLayoutEntry> {
    (0..4)
        .map(|b| {
            BindGroupLayoutEntry::new(b, ShaderStages::VERTEX_FRAGMENT, BindingType::STORAGE_READ)
        })
        .collect()
}

/// Group 2 of an id raster: bindings 0 to 3 of `VIS_FETCH_WGSL` (records, static vertices,
/// skinned vertices, indices).
pub fn vis_fetch_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new("renderer.vis_fetch", fetch_entries())
}

/// Group 2 of a resolve: bindings 0 to 5 (`VIS_FETCH_WGSL`, then `VIS_RESOLVE_WGSL`'s ids
/// texture and tile list).
pub fn vis_resolve_layout_desc() -> BindGroupLayoutDesc {
    let mut entries = fetch_entries();
    entries.push(BindGroupLayoutEntry::new(
        4,
        ShaderStages::FRAGMENT,
        BindingType::TEXTURE_2D_UINT,
    ));
    entries.push(BindGroupLayoutEntry::new(
        5,
        ShaderStages::VERTEX,
        BindingType::STORAGE_READ,
    ));
    BindGroupLayoutDesc::new("renderer.vis_resolve", entries)
}

/// The CPU twin of WGSL `vis_barycentrics`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Barycentrics {
    /// Perspective-correct weights at the pixel, summing to 1.
    pub b: [f32; 3],
    /// Weights at the pixel one to the right, minus `b`, on the same triangle's plane.
    pub dx: [f32; 3],
    /// Weights at the pixel one below, minus `b`.
    pub dy: [f32; 3],
    /// Counter-clockwise in NDC (y up), which the renderer's pipelines treat as front.
    pub front: bool,
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Barycentrics by 2D homogeneous rasterisation (Olano and Greer 1997), so triangles that
/// cross the camera plane resolve correctly. `clip`: the three vertices' clip positions;
/// `pixel`: the pixel centre in render pixels (`x + 0.5`, `y + 0.5`, y down); `size`: the
/// render size. `None` when the triangle is degenerate (|det| < 1e-20) or the pixel lies on its
/// horizon (|Σe| < 1e-20).
pub fn barycentrics(clip: [[f32; 4]; 3], pixel: [f32; 2], size: [u32; 2]) -> Option<Barycentrics> {
    let h = clip.map(|c| [c[0], c[1], c[3]]);
    let r = [cross3(h[1], h[2]), cross3(h[2], h[0]), cross3(h[0], h[1])];
    let det = dot3(r[0], h[0]);
    let (sx, sy) = (1.0 / size[0].max(1) as f32, 1.0 / size[1].max(1) as f32);
    let q = [pixel[0] * 2.0 * sx - 1.0, 1.0 - pixel[1] * 2.0 * sy, 1.0];
    let at = |q: [f32; 3]| {
        let e = [dot3(r[0], q), dot3(r[1], q), dot3(r[2], q)];
        (e, e[0] + e[1] + e[2])
    };
    let (e, sum) = at(q);
    let (ex, sum_x) = at([q[0] + 2.0 * sx, q[1], 1.0]);
    let (ey, sum_y) = at([q[0], q[1] - 2.0 * sy, 1.0]);
    if det.abs() < 1e-20 || sum.abs() < 1e-20 {
        return None;
    }
    let b = e.map(|v| v / sum);
    Some(Barycentrics {
        b,
        dx: [0, 1, 2].map(|k| ex[k] / sum_x - b[k]),
        dy: [0, 1, 2].map(|k| ey[k] / sum_y - b[k]),
        front: det > 0.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{perspective_reverse_z, Mat4Ext};
    use euc_math::Vec3;

    /// A small deterministic generator (xorshift).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }

        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (hi - lo) * self.next()
        }
    }

    #[test]
    fn vis_ids_round_trip() {
        for (cluster, triangle) in [(0, 0), (0, 127), (VIS_MAX_CLUSTERS - 1, 127)] {
            let id = encode_vis_id(cluster, triangle);
            assert_ne!(id, VIS_EMPTY);
            assert_eq!(decode_vis_id(id), Some((cluster, triangle)));
        }
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..1000 {
            let cluster = (rng.next() * (VIS_MAX_CLUSTERS - 1) as f32) as u32;
            let triangle = (rng.next() * 127.0) as u32;
            let id = encode_vis_id(cluster, triangle);
            assert_ne!(id, VIS_EMPTY);
            assert_eq!(decode_vis_id(id), Some((cluster, triangle)));
        }
        assert_eq!(decode_vis_id(VIS_EMPTY), None);
    }

    #[test]
    fn clusters_cover_a_range_once() {
        let range = MeshRange {
            first_index: 600,
            index_count: 900,
            base_vertex: 77,
            skinned: true,
        };
        let clusters = clusters_of(5, 2, range, VertexSource::Skinned);
        assert_eq!(
            clusters.iter().map(|c| c.triangles).collect::<Vec<_>>(),
            [128, 128, 44]
        );
        let mut covered = vec![0u32; 300];
        for (i, c) in clusters.iter().enumerate() {
            assert_eq!(c.first_index, 600 + 384 * i as u32);
            assert_eq!(
                (c.slot, c.lod, c.base_vertex, c.source),
                (5, 2, 77, VertexSource::Skinned)
            );
            for t in 0..c.triangles {
                covered[((c.first_index - 600) / 3 + t) as usize] += 1;
            }
        }
        assert!(covered.iter().all(|n| *n == 1));
    }

    #[test]
    fn cluster_words_round_trip() {
        for cluster in [
            VisCluster {
                slot: 0x0fff_fffe,
                lod: 15,
                first_index: u32::MAX - 3,
                base_vertex: -40,
                triangles: 128,
                source: VertexSource::Skinned,
                fade: 15,
            },
            VisCluster {
                slot: 3,
                lod: 0,
                first_index: 12,
                base_vertex: 9000,
                triangles: 1,
                source: VertexSource::Static,
                fade: 0,
            },
            VisCluster {
                slot: 9,
                lod: 2,
                first_index: 30,
                base_vertex: 4,
                triangles: 77,
                source: VertexSource::Static,
                fade: 6,
            },
        ] {
            let words = cluster.to_words();
            assert_eq!(words[3] >> 16, 0, "reserved bits are zero");
            assert_eq!(
                (words[3] & 0xff, (words[3] >> 8) & 0xf),
                (cluster.triangles, cluster.source as u32),
                "the share leaves the count and source as the shaders read them"
            );
            assert_eq!(VisCluster::from_words(words), cluster);
        }
        // LODs past 15 are clamped as the ids target clamps them.
        let deep = VisCluster {
            slot: 1,
            lod: 20,
            first_index: 0,
            base_vertex: 0,
            triangles: 3,
            source: VertexSource::Static,
            fade: 0,
        };
        assert_eq!(VisCluster::from_words(deep.to_words()).lod, 15);
    }

    #[test]
    fn tiles_round_trip_and_count() {
        for (x, y) in [(0, 0), (15, 11), (65_535, 65_535), (300, 2)] {
            assert_eq!(unpack_tile(pack_tile(x, y)), (x, y));
        }
        assert_eq!(tile_count(124, 92), (16, 12));
        assert_eq!(tile_count(128, 96), (16, 12));
        assert_eq!(tile_count(1, 1), (1, 1));
        assert_eq!(MaterialBin::default().to_words(), [6, 0, 0, 0]);
        assert_eq!(
            MaterialBin {
                tiles: 9,
                first_tile: 4
            }
            .to_words(),
            [6, 9, 0, 4]
        );
    }

    fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// Barycentrics of where the camera ray through NDC point `q` meets the triangle's plane,
    /// in f64.
    fn direct(view: &[[f64; 4]; 4], eye: [f64; 3], world: [[f64; 3]; 3], q: [f64; 2]) -> [f64; 3] {
        // The ray: points whose clip position projects to q, from the inverse of the camera's
        // 3x4 rows x, y, w: solve x - qx w = 0 and y - qy w = 0 on the plane.
        let row = |r: usize| view[r];
        let (rx, ry, rw) = (row(0), row(1), row(3));
        let plane_x = [
            rx[0] - q[0] * rw[0],
            rx[1] - q[0] * rw[1],
            rx[2] - q[0] * rw[2],
        ];
        let plane_y = [
            ry[0] - q[1] * rw[0],
            ry[1] - q[1] * rw[1],
            ry[2] - q[1] * rw[2],
        ];
        let dir = cross(plane_x, plane_y);
        let n = cross(sub(world[1], world[0]), sub(world[2], world[0]));
        let t = dot(n, sub(world[0], eye)) / dot(n, dir);
        let p = [
            eye[0] + dir[0] * t,
            eye[1] + dir[1] * t,
            eye[2] + dir[2] * t,
        ];
        let area = dot(n, n);
        let b0 = dot(n, cross(sub(world[1], p), sub(world[2], p))) / area;
        let b1 = dot(n, cross(sub(world[2], p), sub(world[0], p))) / area;
        [b0, b1, 1.0 - b0 - b1]
    }

    #[test]
    fn barycentrics_match_a_direct_solve() {
        let size = [124u32, 92u32];
        let eye = Vec3::new(0.3, 1.7, 3.6);
        let rotation = crate::math::look_rotation(eye, Vec3::new(-0.4, 0.3, -0.3), Vec3::Y);
        let proj = perspective_reverse_z(1.0, size[0] as f32 / size[1] as f32, 0.1, None);
        let view_proj = proj * crate::math::view_matrix(eye, rotation);
        let rows: [[f64; 4]; 4] =
            std::array::from_fn(|r| std::array::from_fn(|c| f64::from(view_proj.at(r, c))));
        let eye64 = [f64::from(eye.x), f64::from(eye.y), f64::from(eye.z)];
        let forward = rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let (mut tested, mut crossing) = (0, 0);
        while tested < 500 {
            let behind = tested % 5 == 0;
            // A point in front of the camera, and a triangle around it.
            let depth = rng.range(1.0, 8.0);
            let centre = eye
                + forward * depth
                + Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.7, 0.7), 0.0) * (depth * 0.4);
            let mut world = [0, 1, 2].map(|_| {
                centre
                    + Vec3::new(
                        rng.range(-1.0, 1.0),
                        rng.range(-1.0, 1.0),
                        rng.range(-1.0, 1.0),
                    ) * 1.5
            });
            if behind {
                // One or two vertices behind the camera.
                let count = 1 + (rng.next() * 2.0) as usize;
                for v in world.iter_mut().take(count.min(2)) {
                    *v = eye - forward * rng.range(0.5, 3.0)
                        + Vec3::new(rng.range(-2.0, 2.0), rng.range(-2.0, 2.0), 0.0);
                }
            }
            let clip = world.map(|p| view_proj.clip_point(p));
            // A point of the triangle in front of the near plane and on screen, as a pixel.
            let mut lambda = [rng.next(), rng.next(), 0.0];
            if lambda[0] + lambda[1] > 1.0 {
                lambda = [1.0 - lambda[0], 1.0 - lambda[1], 0.0];
            }
            lambda[2] = 1.0 - lambda[0] - lambda[1];
            let p = world[0] * lambda[0] + world[1] * lambda[1] + world[2] * lambda[2];
            let c = view_proj.clip_point(p);
            if c[3] < 0.2 || (c[0] / c[3]).abs() > 0.95 || (c[1] / c[3]).abs() > 0.95 {
                continue;
            }
            let ndc = [c[0] / c[3], c[1] / c[3]];
            let pixel = [
                (ndc[0] + 1.0) * 0.5 * size[0] as f32,
                (1.0 - ndc[1]) * 0.5 * size[1] as f32,
            ];
            let world64 = world.map(|v| [f64::from(v.x), f64::from(v.y), f64::from(v.z)]);
            let n = cross(sub(world64[1], world64[0]), sub(world64[2], world64[0]));
            let normal_dir = dot(n, sub(world64[0], eye64)).abs() / dot(n, n).sqrt();
            if normal_dir < 0.05 {
                // Seen nearly edge-on; the f32 maths has nothing to resolve.
                continue;
            }
            let Some(bary) = barycentrics(clip, pixel, size) else {
                continue;
            };
            let q = |px: f32, py: f32| {
                [
                    f64::from(px) * 2.0 / f64::from(size[0]) - 1.0,
                    1.0 - f64::from(py) * 2.0 / f64::from(size[1]),
                ]
            };
            let at = direct(&rows, eye64, world64, q(pixel[0], pixel[1]));
            let right = direct(&rows, eye64, world64, q(pixel[0] + 1.0, pixel[1]));
            let below = direct(&rows, eye64, world64, q(pixel[0], pixel[1] + 1.0));
            // Absolute within 1e-4, relative for neighbours whose ray meets the plane far
            // outside the triangle (near its horizon).
            let near = |a: f32, b: f64| (f64::from(a) - b).abs() < 1e-4 * b.abs().max(1.0);
            for k in 0..3 {
                assert!(near(bary.b[k], at[k]), "b {k}: {:?} vs {at:?}", bary.b);
                assert!(
                    near(bary.dx[k], right[k] - at[k]),
                    "dx {k}: {:?} vs {:?}",
                    bary.dx,
                    sub(right, at)
                );
                assert!(
                    near(bary.dy[k], below[k] - at[k]),
                    "dy {k}: {:?} vs {:?}",
                    bary.dy,
                    sub(below, at)
                );
            }
            if clip.iter().all(|c| c[3] > 0.0) {
                let n = clip.map(|c| [c[0] / c[3], c[1] / c[3]]);
                let area = (n[1][0] - n[0][0]) * (n[2][1] - n[0][1])
                    - (n[2][0] - n[0][0]) * (n[1][1] - n[0][1]);
                assert_eq!(bary.front, area > 0.0);
            } else {
                crossing += 1;
            }
            tested += 1;
        }
        assert!(
            crossing >= 50,
            "{crossing} triangles crossed the camera plane"
        );
    }

    #[test]
    fn vis_layouts_match_the_wgsl() {
        use crate::shaders::{VIS_FETCH_WGSL, VIS_RESOLVE_WGSL};
        let bindings = |wgsl: &str| -> Vec<u32> {
            wgsl.lines()
                .filter_map(|l| l.trim().strip_prefix("@group(2) @binding("))
                .map(|rest| rest.split(')').next().unwrap().parse().unwrap())
                .collect()
        };
        let fetch = bindings(VIS_FETCH_WGSL);
        let resolve: Vec<u32> = fetch
            .iter()
            .copied()
            .chain(bindings(VIS_RESOLVE_WGSL))
            .collect();
        let entries =
            |desc: BindGroupLayoutDesc| desc.entries.iter().map(|e| e.binding).collect::<Vec<_>>();
        assert_eq!(fetch, entries(vis_fetch_layout_desc()));
        assert_eq!(resolve, entries(vis_resolve_layout_desc()));
        // The ids texture is an unsigned-integer texture, the tile list a storage buffer.
        assert!(VIS_RESOLVE_WGSL.contains("var vis_ids: texture_2d<u32>;"));
        assert!(VIS_RESOLVE_WGSL.contains("var<storage, read> material_tiles: array<u32>;"));
    }

    #[test]
    fn vis_wgsl_validates() {
        use crate::shaders::{SCENE_WGSL, VIEW_WGSL, VIS_FETCH_WGSL, VIS_RESOLVE_WGSL};
        use euc_rhi::{
            BindGroupLayoutDesc, ColorTarget, Device, Format, GraphicsPipelineDesc, PipelineDesc,
            PipelineStatus, ShaderLibrary,
        };
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let scene = crate::GpuScene::new(&device, 16).unwrap();
        let view = device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "renderer.view",
                vec![BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::ALL,
                    BindingType::UniformBuffer,
                )],
            ))
            .unwrap();
        let vis = device
            .create_bind_group_layout(&vis_resolve_layout_desc())
            .unwrap();
        // Entries that call every function of both preludes.
        let entries = r#"
@vertex
fn vs_test(@builtin(vertex_index) i: u32, @builtin(instance_index) t: u32) -> @builtin(position) vec4<f32> {
    return vis_cluster_clip(t, i) + vis_tile_corner(t, i);
}

@fragment
fn fs_test(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let id = vis_id_at(vec2<i32>(pos.xy));
    let ct = vis_decode(id);
    let c = vis_cluster(ct.x);
    let tri = vis_triangle(c, ct.y);
    let v0 = vis_world_vertex(c.slot, c.source, tri.x);
    let v1 = vis_world_vertex(c.slot, c.source, tri.y);
    let v2 = vis_world_vertex(c.slot, c.source, tri.z);
    let p0 = u_view.view_proj * vec4<f32>(v0.world, 1.0);
    let p1 = u_view.view_proj * vec4<f32>(v1.world, 1.0);
    let p2 = u_view.view_proj * vec4<f32>(v2.world, 1.0);
    let b = vis_barycentrics(p0, p1, p2, pos.xy);
    let uv = vis_interp2(b.dx, v0.uv, v1.uv1, v2.uv);
    let n = vis_interp3(b.b, v0.normal, v1.prev_world, v2.normal);
    let t = vis_interp4(b.dy, v0.tangent, v1.tangent, v2.tangent);
    return vec4<f32>(uv, n.x, t.w + select(0.0, 1.0, b.front && b.ok));
}
"#;
        let source = format!("{VIEW_WGSL}{SCENE_WGSL}{VIS_FETCH_WGSL}{VIS_RESOLVE_WGSL}{entries}");
        let shaders = ShaderLibrary::new();
        let mut desc = GraphicsPipelineDesc::new("test.vis", shaders.stage(&source, "vs_test"));
        desc.fragment = Some(shaders.stage(&source, "fs_test"));
        desc.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
        desc.layouts = vec![view, scene.layout(), vis];
        let cache = device.pipeline_cache();
        let handle = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &shaders);
        assert_eq!(
            cache.status(handle),
            PipelineStatus::Ready,
            "{:?}",
            cache.error(handle)
        );
        assert_eq!(device.take_validation_errors(), Vec::new());
    }

    #[test]
    fn vis_wgsl_strides_match_the_mesh_pool() {
        use crate::mesh::{SKINNED_STRIDE, STATIC_STRIDE};
        use crate::shaders::VIS_FETCH_WGSL;
        assert!(VIS_FETCH_WGSL.contains(&format!(
            "const VIS_STATIC_WORDS: u32 = {}u;",
            STATIC_STRIDE / 4
        )));
        assert!(VIS_FETCH_WGSL.contains(&format!(
            "const VIS_SKINNED_WORDS: u32 = {}u;",
            SKINNED_STRIDE / 4
        )));
        assert!(VIS_FETCH_WGSL.contains(&format!(
            "const VIS_TRIANGLE_BITS: u32 = {VIS_TRIANGLE_BITS}u;"
        )));
    }
}
