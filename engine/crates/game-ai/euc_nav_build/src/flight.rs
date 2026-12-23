//! Bakes the space flyers move in from the triangles a navmesh bakes from (NAV-26).

use euc_math::{Aabb, Vec3, WorldPos};
use euc_nav::{FlightVolume, FlightVolumeBuilder, NavError, NavSettings};

use crate::NavInput;

/// What a [`FlightVolume`] is baked with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightBuildConfig {
    /// Voxel size (`nav.flight_voxel_size_m`).
    pub voxel_size_m: f32,
    /// The radius of the largest flyer that will use the volume. A gap closes when it is
    /// narrower than about twice this and a voxel together. For flyers of very different sizes,
    /// bake a volume each.
    pub clearance_m: f32,
    /// How far above the highest geometry the volume goes, when `bounds` is not given.
    pub headroom_m: f32,
    /// The space to cover, in level-local metres, made up to whole voxels at its high sides;
    /// everything outside is solid. `None` covers all the geometry, which one large ground
    /// triangle can make far larger than the level.
    pub bounds: Option<Aabb>,
    /// Most bricks of 32 voxels a side; a larger volume is refused. A brick with something solid
    /// in it takes under 5 KB, and an empty one a few bytes.
    pub max_bricks: usize,
}

impl Default for FlightBuildConfig {
    fn default() -> Self {
        Self {
            voxel_size_m: 0.5,
            clearance_m: 0.4,
            headroom_m: 20.0,
            bounds: None,
            max_bricks: 32768,
        }
    }
}

impl FlightBuildConfig {
    /// The defaults with navigation's settings applied.
    pub fn from_settings(settings: &NavSettings) -> Self {
        Self {
            voxel_size_m: settings.flight_voxel_size_m,
            ..Self::default()
        }
    }
}

/// Bakes the space flyers move in. Every triangle blocks, whatever its area; area volumes, links
/// and ladders do not matter to a flyer. A voxel is solid if any triangle may come within the
/// clearance of any part of it, so a flyer in an open one touches nothing.
///
/// Triangles are surfaces: the inside of a closed box, and the space under the ground, is open
/// space that nothing outside can reach. The same input gives the same volume.
pub fn bake_flight(
    input: &NavInput,
    origin: WorldPos,
    config: &FlightBuildConfig,
) -> Result<FlightVolume, NavError> {
    let g = &input.geometry;
    let mut triangles = Vec::with_capacity(g.triangles.len());
    for t in &g.triangles {
        let mut corners = [Vec3::ZERO; 3];
        for (corner, &i) in corners.iter_mut().zip(t) {
            *corner = g
                .vertices
                .get(i as usize)
                .copied()
                .filter(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
                .ok_or_else(|| NavError::BadGeometry(format!("triangle corner {i}")))?;
        }
        triangles.push(corners);
    }
    if !(config.voxel_size_m.is_finite() && config.voxel_size_m > 0.0) {
        return Err(NavError::BadConfig(
            "flight_voxel_size_m must be positive".into(),
        ));
    }
    let (min, max) = match config.bounds {
        Some(b) => (b.min(), b.max()),
        None => {
            let mut corners = triangles.iter().flatten().copied();
            let first = corners.next().ok_or(NavError::EmptyGeometry)?;
            let (lo, hi) = corners.fold((first, first), |(lo, hi), v| (least(lo, v), most(hi, v)));
            (lo, hi + Vec3::UP * config.headroom_m.max(0.0))
        }
    };
    let voxels = |m: f32| ((m / config.voxel_size_m - 1e-3).ceil().max(1.0)) as u32;
    let size = max - min;
    let mut volume = FlightVolumeBuilder::new(
        origin.offset(min),
        [voxels(size.x), voxels(size.y), voxels(size.z)],
        config.voxel_size_m,
        config.clearance_m,
        config.max_bricks,
    )?;
    let limit = volume.size().map(|s| s as i32);
    // In voxels from here on, with a hair over the clearance for rounding.
    let scale = 1.0 / config.voxel_size_m;
    let grow = config.clearance_m * scale + 1e-3;
    for corners in triangles {
        let tri = Triangle::new(corners.map(|v| (v - min) * scale));
        let (lo, hi) = tri.bounds();
        let grow3 = Vec3::ONE * grow;
        let (lo, hi) = (lo - grow3, hi + grow3);
        let first = [lo.x, lo.y, lo.z].map(|c| (c / 32.0).floor().max(0.0) as i32);
        let last = [0, 1, 2].map(|i| {
            let c = [hi.x, hi.y, hi.z][i].min(limit[i] as f32 - 0.5);
            (c / 32.0).floor() as i32
        });
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                for x in first[0]..=last[0] {
                    fill(&mut volume, &tri, grow, [x * 32, y * 32, z * 32], 32);
                }
            }
        }
    }
    Ok(volume.build())
}

/// Blocks the voxels of a cube that the grown triangle may touch, halving it down to them.
fn fill(volume: &mut FlightVolumeBuilder, tri: &Triangle, grow: f32, at: [i32; 3], size: i32) {
    let half = size as f32 * 0.5;
    let centre = Vec3::new(at[0] as f32, at[1] as f32, at[2] as f32) + Vec3::ONE * half;
    if !tri.near_cube(centre, half, grow) {
        return;
    }
    if size == 1 {
        volume.block(at.map(|c| c as u32));
        return;
    }
    let h = size / 2;
    for c in 0..8 {
        let child = [
            at[0] + (c & 1) * h,
            at[1] + (c >> 1 & 1) * h,
            at[2] + (c >> 2) * h,
        ];
        fill(volume, tri, grow, child, h);
    }
}

fn least(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z))
}

fn most(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z))
}

struct Triangle {
    v: [Vec3; 3],
    normal: Vec3,
}

impl Triangle {
    fn new(v: [Vec3; 3]) -> Self {
        let normal = (v[1] - v[0]).cross(v[2] - v[0]).normalize_or_zero();
        Self { v, normal }
    }

    fn bounds(&self) -> (Vec3, Vec3) {
        let [a, b, c] = self.v;
        (least(least(a, b), c), most(most(a, b), c))
    }

    /// True when the triangle may come within `grow` of the cube. Two tests that never miss one
    /// that does, and each wrong in different places: the cube grown to a larger cube, and the
    /// ball round it grown.
    fn near_cube(&self, centre: Vec3, half: f32, grow: f32) -> bool {
        self.meets_box(centre, half + grow) && {
            let reach = half * 3f32.sqrt() + grow;
            let d = self.nearest(centre) - centre;
            d.dot(d) <= reach * reach
        }
    }

    /// Whether the triangle meets a cube, by the axes that could part them.
    fn meets_box(&self, centre: Vec3, half: f32) -> bool {
        let v = self.v.map(|p| p - centre);
        let edges = [v[1] - v[0], v[2] - v[1], v[0] - v[2]];
        let apart = |axis: Vec3| {
            let d = v.map(|p| p.dot(axis));
            let r = half * (axis.x.abs() + axis.y.abs() + axis.z.abs());
            d[0].min(d[1]).min(d[2]) > r + 1e-4 || d[0].max(d[1]).max(d[2]) < -r - 1e-4
        };
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        !(axes.iter().any(|&a| apart(a))
            || apart(self.normal)
            || axes
                .iter()
                .any(|a| edges.iter().any(|&e| apart(a.cross(e).normalize_or_zero()))))
    }

    /// The nearest point of the triangle to `p`.
    fn nearest(&self, p: Vec3) -> Vec3 {
        let [a, b, c] = self.v;
        let inside = |from: Vec3, to: Vec3| (to - from).cross(p - from).dot(self.normal) >= 0.0;
        if self.normal != Vec3::ZERO && inside(a, b) && inside(b, c) && inside(c, a) {
            return p - self.normal * (p - a).dot(self.normal);
        }
        let on = |from: Vec3, to: Vec3| {
            let way = to - from;
            let len2 = way.dot(way);
            let t = if len2 > 0.0 {
                ((p - from).dot(way) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            from + way * t
        };
        let far2 = |q: Vec3| (q - p).dot(q - p);
        let mut best = on(a, b);
        for q in [on(b, c), on(c, a)] {
            if far2(q) < far2(best) {
                best = q;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Rng, StreamId};

    /// No sample of a triangle is within the clearance of any part of an open voxel, and the
    /// solid is no thicker than it has to be.
    #[test]
    fn open_voxels_keep_their_clearance() {
        let mut rng = Rng::stream(3, StreamId::from_name("flight triangles"));
        let mut point = |far: f32| {
            Vec3::new(
                4.0 + rng.f32() * far,
                4.0 + rng.f32() * far,
                4.0 + rng.f32() * far,
            )
        };
        for round in 0..16 {
            let far = if round % 2 == 0 { 3.0 } else { 12.0 };
            let tri = [point(far), point(far), point(far)];
            let mut input = NavInput::default();
            input
                .geometry
                .add_triangle(tri[0], tri[1], tri[2], euc_nav::AreaId::WALKABLE);
            let config = FlightBuildConfig {
                bounds: Some(Aabb::from_min_max(Vec3::ZERO, Vec3::ONE * 20.0)),
                ..FlightBuildConfig::default()
            };
            let volume = bake_flight(&input, WorldPos::ORIGIN, &config).unwrap();
            let clear = |v: i32, p: f32| {
                let (lo, hi) = (v as f32 * 0.5, v as f32 * 0.5 + 0.5);
                (lo - p).max(p - hi).max(0.0)
            };
            let mut samples = Vec::new();
            for i in 0..=20 {
                for j in 0..=20 - i {
                    let (s, t) = (i as f32 / 20.0, j as f32 / 20.0);
                    samples.push(tri[0] + (tri[1] - tri[0]) * s + (tri[2] - tri[0]) * t);
                }
            }
            // The widest a sample can be from the part of the triangle it stands for.
            let longest = (0..3)
                .map(|i| (tri[i] - tri[(i + 1) % 3]).length())
                .fold(0.0, f32::max);
            let slack = longest / 20.0;
            for z in 0..40 {
                for y in 0..40 {
                    for x in 0..40 {
                        let at = Vec3::new(x as f32, y as f32, z as f32) * 0.5 + Vec3::ONE * 0.25;
                        let near = samples
                            .iter()
                            .map(|p| {
                                Vec3::new(clear(x, p.x), clear(y, p.y), clear(z, p.z)).length()
                            })
                            .fold(f32::INFINITY, f32::min);
                        let open = volume.is_open(WorldPos::ORIGIN.offset(at));
                        assert!(!open || near > 0.4, "open at {near} m: {tri:?}");
                        assert!(open || near < 0.4 * 1.25 + slack, "solid at {near} m");
                    }
                }
            }
        }
    }
}
