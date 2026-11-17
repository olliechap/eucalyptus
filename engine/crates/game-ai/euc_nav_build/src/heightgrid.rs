//! A geometry source over a square grid of heights: terrain, or any other height field, as
//! ground for the bake. The grid is plain numbers, so whoever owns the height field fills
//! one in without navigation knowing its types.

use euc_math::{Aabb, Vec3};
use euc_nav::{AreaId, NavError};

use crate::{AreaVolume, NavGeometry, NavGeometrySource};

/// Most samples a grid may have along a side.
const MAX_RESOLUTION: u32 = 4097;

/// Ground as a square grid of heights, two triangles a quad.
///
/// Sample `(i, j)` is `i` steps along X and `j` along Z from the grid's minimum corner. A
/// quad splits along the diagonal from `(i + 1, j)` to `(i, j + 1)`, the split terrain
/// samples, collides and draws with, so the bake sees the surface everything else does.
#[derive(Clone, Debug, PartialEq)]
pub struct HeightGrid {
    origin: Vec3,
    spacing_m: f32,
    resolution: u32,
    heights: Vec<f32>,
    areas: Vec<AreaId>,
}

impl HeightGrid {
    /// `origin` is the grid's minimum corner in the bake's level-local metres, and its `y` is
    /// what `heights` are measured from. `heights` holds `resolution * resolution` values,
    /// row-major with Z as the row; `areas` holds one per quad, row-major, with
    /// [`AreaId::NULL`] where there is no ground (a hole).
    pub fn new(
        origin: Vec3,
        spacing_m: f32,
        resolution: u32,
        heights: Vec<f32>,
        areas: Vec<AreaId>,
    ) -> Result<HeightGrid, NavError> {
        let bad = |why: &str| Err(NavError::BadGeometry(format!("height grid: {why}")));
        if !(2..=MAX_RESOLUTION).contains(&resolution) {
            return bad("the resolution is not between 2 and 4097");
        }
        if !(spacing_m.is_finite() && spacing_m > 0.0) {
            return bad("the spacing is not positive");
        }
        if !(origin.x.is_finite() && origin.y.is_finite() && origin.z.is_finite()) {
            return bad("the origin is not finite");
        }
        let n = resolution as usize;
        if heights.len() != n * n {
            return bad("wrong number of heights");
        }
        if areas.len() != (n - 1) * (n - 1) {
            return bad("wrong number of quad areas");
        }
        if heights.iter().any(|h| !h.is_finite()) {
            return bad("a height is not finite");
        }
        if areas
            .iter()
            .any(|a| *a != AreaId::NULL && usize::from(a.0) >= AreaId::COUNT)
        {
            return bad("a quad's area is 64 or more");
        }
        Ok(HeightGrid {
            origin,
            spacing_m,
            resolution,
            heights,
            areas,
        })
    }

    /// Samples along a side.
    pub fn resolution(&self) -> u32 {
        self.resolution
    }

    fn corner(&self, i: usize, j: usize) -> Vec3 {
        let n = self.resolution as usize;
        Vec3::new(
            self.origin.x + i as f32 * self.spacing_m,
            self.origin.y + self.heights[j * n + i],
            self.origin.z + j as f32 * self.spacing_m,
        )
    }

    /// The quads along one axis whose span touches `[lo, hi]`, as a half-open range.
    fn span(&self, origin: f32, lo: f32, hi: f32) -> (usize, usize) {
        let quads = (self.resolution - 1) as f32;
        // A bound that lies on a grid line touches the quads on both sides of it.
        let first = ((lo - origin) / self.spacing_m).ceil() - 1.0;
        let last = ((hi - origin) / self.spacing_m).floor();
        // NaN bounds fail both comparisons and give an empty range.
        if !(last >= 0.0 && first < quads) {
            return (0, 0);
        }
        (first.max(0.0) as usize, last.min(quads - 1.0) as usize + 1)
    }
}

impl NavGeometrySource for HeightGrid {
    fn triangles(&self, bounds: Aabb, out: &mut NavGeometry) {
        let (lo, hi) = (bounds.min(), bounds.max());
        let (x0, x1) = self.span(self.origin.x, lo.x, hi.x);
        let (z0, z1) = self.span(self.origin.z, lo.z, hi.z);
        let q = (self.resolution - 1) as usize;
        for j in z0..z1 {
            for i in x0..x1 {
                let area = self.areas[j * q + i];
                if area == AreaId::NULL {
                    continue;
                }
                let (p00, p10) = (self.corner(i, j), self.corner(i + 1, j));
                let (p01, p11) = (self.corner(i, j + 1), self.corner(i + 1, j + 1));
                let low = p00.y.min(p10.y).min(p01.y).min(p11.y);
                let high = p00.y.max(p10.y).max(p01.y).max(p11.y);
                if low > hi.y || high < lo.y {
                    continue;
                }
                // Both wound to face up.
                out.add_triangle(p00, p01, p10, area);
                out.add_triangle(p10, p01, p11, area);
            }
        }
    }

    fn areas(&self, _bounds: Aabb, _out: &mut Vec<AreaVolume>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bake_level, NavBuildConfig, NavInput};
    use euc_math::WorldPos;
    use euc_nav::AgentProfile;

    const ROAD: AreaId = AreaId(5);

    fn splat(v: f32) -> Vec3 {
        Vec3::new(v, v, v)
    }

    fn bumps(i: usize, j: usize) -> f32 {
        // Gentle, walkable everywhere, and exact in f32.
        ((i * 7 + j * 13) % 5) as f32 * 0.0625
    }

    fn grid(n: usize) -> HeightGrid {
        let mut heights = Vec::new();
        for j in 0..n {
            for i in 0..n {
                heights.push(bumps(i, j));
            }
        }
        let mut areas = Vec::new();
        for _j in 0..n - 1 {
            for i in 0..n - 1 {
                areas.push(if (10..14).contains(&i) {
                    ROAD
                } else {
                    AreaId::WALKABLE
                });
            }
        }
        HeightGrid::new(Vec3::new(-8.0, 2.0, 4.0), 1.0, n as u32, heights, areas).unwrap()
    }

    fn everything() -> Aabb {
        Aabb::from_min_max(splat(-1000.0), splat(1000.0))
    }

    fn config() -> NavBuildConfig {
        NavBuildConfig {
            voxel_size_m: 0.25,
            tile_size_m: 16.0,
            ..NavBuildConfig::default()
        }
    }

    fn bytes(input: &NavInput) -> Vec<u8> {
        bake_level(input, WorldPos::ORIGIN, &AgentProfile::default(), &config())
            .unwrap()
            .into_mesh()
            .unwrap()
            .to_bytes()
    }

    #[test]
    fn height_grid_bakes_same_as_triangles() {
        let n = 25;
        let from_grid = NavInput::gather(&[&grid(n)], everything());
        let mut by_hand = NavInput::default();
        let p = |i: usize, j: usize| Vec3::new(i as f32 - 8.0, 2.0 + bumps(i, j), j as f32 + 4.0);
        for j in 0..n - 1 {
            for i in 0..n - 1 {
                let area = if (10..14).contains(&i) {
                    ROAD
                } else {
                    AreaId::WALKABLE
                };
                // The diagonal runs from (i + 1, j) to (i, j + 1).
                by_hand
                    .geometry
                    .add_triangle(p(i, j), p(i, j + 1), p(i + 1, j), area);
                by_hand
                    .geometry
                    .add_triangle(p(i + 1, j), p(i, j + 1), p(i + 1, j + 1), area);
            }
        }
        assert_eq!(from_grid.geometry, by_hand.geometry);
        // Every triangle faces up.
        let g = &from_grid.geometry;
        for t in &g.triangles {
            let [a, b, c] = t.map(|k| g.vertices[k as usize]);
            assert!((b - a).cross(c - a).y > 0.0);
        }
        let baked = bytes(&from_grid);
        assert_eq!(baked, bytes(&by_hand));
        // The road strip came through the bake as its own area.
        let mesh = euc_nav::NavMesh::from_bytes(&baked).unwrap();
        let roads = mesh
            .tiles()
            .flat_map(|t| t.polys().iter())
            .filter(|poly| poly.area == ROAD)
            .count();
        assert!(roads > 0);
    }

    #[test]
    fn only_quads_in_bounds_are_emitted() {
        let g = grid(25);
        let count = |min: Vec3, max: Vec3| {
            let mut out = NavGeometry::default();
            g.triangles(Aabb::from_min_max(min, max), &mut out);
            out.triangles.len()
        };
        assert_eq!(count(splat(-1000.0), splat(1000.0)), 24 * 24 * 2);
        // A box inside one quad gives that quad.
        assert_eq!(
            count(Vec3::new(-7.75, 0.0, 4.25), Vec3::new(-7.5, 5.0, 4.5)),
            2
        );
        // A box that touches a grid line gives the quads on both sides of it.
        assert_eq!(
            count(Vec3::new(-7.0, 0.0, 4.25), Vec3::new(-7.0, 5.0, 4.5)),
            4
        );
        // Beside, above and below the grid there is nothing.
        assert_eq!(
            count(Vec3::new(-50.0, 0.0, 0.0), Vec3::new(-8.5, 5.0, 40.0)),
            0
        );
        assert_eq!(
            count(Vec3::new(16.5, 0.0, 0.0), Vec3::new(40.0, 5.0, 40.0)),
            0
        );
        assert_eq!(
            count(Vec3::new(-50.0, 3.0, 0.0), Vec3::new(50.0, 9.0, 40.0)),
            0
        );
        assert_eq!(
            count(Vec3::new(-50.0, -9.0, 0.0), Vec3::new(50.0, 1.5, 40.0)),
            0
        );
        assert_eq!(
            count(splat(f32::NAN), splat(f32::NAN)),
            0,
            "NaN bounds select nothing"
        );
    }

    #[test]
    fn null_quads_give_no_triangles() {
        let heights = vec![0.0; 9];
        let areas = vec![AreaId::WALKABLE, AreaId::NULL, AreaId::NULL, ROAD];
        let g = HeightGrid::new(Vec3::ZERO, 2.0, 3, heights, areas).unwrap();
        let mut out = NavGeometry::default();
        g.triangles(everything(), &mut out);
        assert_eq!(out.triangles.len(), 4);
        assert_eq!(
            out.areas,
            vec![AreaId::WALKABLE, AreaId::WALKABLE, ROAD, ROAD]
        );
        // The second pair is the quad at (1, 1).
        assert_eq!(out.vertices[6], Vec3::new(2.0, 0.0, 2.0));
        let mut volumes = Vec::new();
        g.areas(everything(), &mut volumes);
        assert!(volumes.is_empty());
    }

    #[test]
    fn bad_grids_are_refused() {
        let ok = |res: u32| {
            let n = res as usize;
            (
                vec![0.0f32; n * n],
                vec![AreaId::WALKABLE; (n - 1) * (n - 1)],
            )
        };
        let new = HeightGrid::new;
        let (h, a) = ok(3);
        assert!(new(Vec3::ZERO, 1.0, 3, h.clone(), a.clone()).is_ok());
        assert!(new(Vec3::ZERO, 0.0, 3, h.clone(), a.clone()).is_err());
        assert!(new(Vec3::ZERO, f32::NAN, 3, h.clone(), a.clone()).is_err());
        assert!(new(
            Vec3::new(0.0, f32::INFINITY, 0.0),
            1.0,
            3,
            h.clone(),
            a.clone()
        )
        .is_err());
        assert!(new(Vec3::ZERO, 1.0, 4, h.clone(), a.clone()).is_err());
        assert!(new(Vec3::ZERO, 1.0, 3, h.clone(), a[..3].to_vec()).is_err());
        assert!(new(Vec3::ZERO, 1.0, 1, vec![0.0], Vec::new()).is_err());
        assert!(new(Vec3::ZERO, 1.0, 5000, Vec::new(), Vec::new()).is_err());
        let mut nan = h.clone();
        nan[4] = f32::NAN;
        assert!(new(Vec3::ZERO, 1.0, 3, nan, a.clone()).is_err());
        let mut big = a.clone();
        big[0] = AreaId(64);
        assert!(matches!(
            new(Vec3::ZERO, 1.0, 3, h, big),
            Err(NavError::BadGeometry(_))
        ));
    }
}
