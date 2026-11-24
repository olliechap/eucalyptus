//! Collision with the scene off screen (VFX-20): particles with `CollideScene` collide with a
//! [`SceneField`], a top-down height field around the camera that the CPU fills from physics'
//! scene queries a few rays a frame and the simulation samples on the GPU.
//!
//! A cell holds the height of the highest surface a ray straight down its centre hits, so the
//! field answers "what does rain falling here land on": roofs, ground, bridges, but only the
//! first surface of each column. A particle collides when it crosses that height in a step, so
//! one that starts under a surface (indoors, under a bridge) is never lifted onto it.
//!
//! Physics is read through [`VfxCollisionQuery`] only; [`PhysicsCollision`] adapts one
//! `euc_physics::SceneQuery` snapshot to it. The depth buffer still handles what the camera sees
//! (`CollideDepth`); a global distance field from lighting would add sideways collision off
//! screen, and does not exist yet.

use std::sync::Arc;

use euc_math::{Vec3, WorldPos};
use euc_physics::{LayerMask, QueryFilter, Ray, SceneQuery};

/// Cells along each side of the field.
pub const SCENE_FIELD_CELLS: u32 = 64;
/// A cell's side in metres: the field covers 64 m around the camera.
pub const SCENE_FIELD_CELL_M: f32 = 1.0;
/// How far above the camera the rays start.
pub const SCENE_FIELD_TOP_M: f32 = 60.0;
/// How far down the rays reach.
pub const SCENE_FIELD_DEPTH_M: f32 = 200.0;
/// The texel value of a cell with no surface (or not yet cast): below anything a particle
/// reaches, so it never collides.
pub const NO_SURFACE: f32 = -1.0e30;

/// A ray for [`VfxCollisionQuery::raycast_batch`]. `dir` is unit length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxRay {
    pub origin: WorldPos,
    pub dir: Vec3,
    pub max_dist: f32,
}

/// Where a ray hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxRayHit {
    pub position: WorldPos,
    pub normal: Vec3,
    pub distance: f32,
}

/// Off-screen collision queries for particles (the module spec's sketch). A game hands one to
/// [`crate::Vfx::set_collision_query`]; [`PhysicsCollision`] is the usual one.
pub trait VfxCollisionQuery: Send + Sync {
    /// The closest hit of each ray, in order; `out` has one entry per ray.
    fn raycast_batch(&self, rays: &[VfxRay], out: &mut [Option<VfxRayHit>]);
}

/// [`VfxCollisionQuery`] over one physics snapshot: solid colliders on `layers`, never sensors.
/// A snapshot is immutable, so a game hands a new one when physics steps.
pub struct PhysicsCollision {
    scene: Arc<SceneQuery>,
    filter: QueryFilter,
}

impl PhysicsCollision {
    pub fn new(scene: Arc<SceneQuery>, layers: LayerMask) -> Self {
        Self {
            scene,
            filter: QueryFilter::default().layers(layers),
        }
    }
}

impl VfxCollisionQuery for PhysicsCollision {
    fn raycast_batch(&self, rays: &[VfxRay], out: &mut [Option<VfxRayHit>]) {
        for (ray, hit) in rays.iter().zip(out.iter_mut()) {
            let query = Ray::new(ray.origin, ray.dir, ray.max_dist);
            *hit = self.scene.raycast(&query, &self.filter).map(|h| VfxRayHit {
                position: h.position,
                normal: h.normal,
                distance: h.distance,
            });
        }
    }
}

/// A square of cells about the camera, each the height of the highest surface below it.
///
/// Cells are stored toroidally: world cell `(i, k)` lives in texel `(i mod n, k mod n)`, so when
/// the window moves one cell only the row or column that came in is cast again.
#[derive(Clone, Debug)]
pub struct SceneField {
    cells: u32,
    cell_m: f64,
    /// The window's first world cell on x and z; `None` before the first [`Self::recentre`].
    min: Option<[i64; 2]>,
    /// The height of the rays' start: the camera's plus [`SCENE_FIELD_TOP_M`].
    top: f64,
    /// Per texel: the surface's height, or none.
    heights: Vec<Option<f64>>,
    /// Per texel: whether it holds a cast for its current cell.
    fresh: Vec<bool>,
    /// Window offsets `(dx, dz)` nearest the centre first: the order cells are cast in.
    order: Vec<(u32, u32)>,
    /// Where in `order` the next refresh of fresh cells starts.
    cursor: usize,
    /// Texels written since [`Self::take_changed`].
    changed: bool,
}

impl SceneField {
    pub fn new(cells: u32, cell_m: f32) -> Self {
        let cells = cells.max(1);
        let n = (cells * cells) as usize;
        let centre = (cells as f64 - 1.0) * 0.5;
        let mut order: Vec<(u32, u32)> = (0..cells)
            .flat_map(|z| (0..cells).map(move |x| (x, z)))
            .collect();
        order.sort_by(|a, b| {
            let d = |p: &(u32, u32)| (p.0 as f64 - centre).powi(2) + (p.1 as f64 - centre).powi(2);
            d(a).total_cmp(&d(b))
                .then(a.1.cmp(&b.1))
                .then(a.0.cmp(&b.0))
        });
        Self {
            cells,
            cell_m: cell_m.max(1e-3) as f64,
            min: None,
            top: 0.0,
            heights: vec![None; n],
            fresh: vec![false; n],
            order,
            cursor: 0,
            changed: true,
        }
    }

    pub fn cells(&self) -> u32 {
        self.cells
    }

    pub fn cell_m(&self) -> f32 {
        self.cell_m as f32
    }

    /// The window's first world cell on x and z, once placed.
    pub fn min_cell(&self) -> Option<[i64; 2]> {
        self.min
    }

    /// The texel of the window's first cell: where the GPU starts counting.
    pub fn texel_offset(&self) -> [u32; 2] {
        let n = self.cells as i64;
        self.min.map_or([0, 0], |m| {
            [m[0].rem_euclid(n) as u32, m[1].rem_euclid(n) as u32]
        })
    }

    /// Centres the window on `camera`'s cell. Cells that come into the window go stale; the
    /// rays' start follows the camera's height.
    pub fn recentre(&mut self, camera: WorldPos) {
        let half = (self.cells / 2) as i64;
        let cell = |v: f64| (v / self.cell_m).floor() as i64;
        let min = [cell(camera.0.x) - half, cell(camera.0.z) - half];
        self.top = camera.0.y + SCENE_FIELD_TOP_M as f64;
        let Some(old) = self.min.replace(min) else {
            self.fresh.fill(false);
            self.heights.fill(None);
            self.changed = true;
            return;
        };
        if old == min {
            return;
        }
        let n = self.cells as i64;
        // The world cell a texel holds for a window starting at `m`.
        let world = |m: i64, t: i64| m + (t - m).rem_euclid(n);
        for tz in 0..n {
            for tx in 0..n {
                if world(old[0], tx) != world(min[0], tx) || world(old[1], tz) != world(min[1], tz)
                {
                    let i = (tz * n + tx) as usize;
                    self.fresh[i] = false;
                    self.heights[i] = None;
                    self.changed = true;
                }
            }
        }
    }

    /// Casts up to `budget` rays: stale cells nearest the camera first, then fresh cells in turn
    /// from the centre out, so a still camera keeps seeing bodies that move. Returns the rays
    /// cast.
    pub fn refresh(&mut self, query: &dyn VfxCollisionQuery, budget: u32) -> u32 {
        let Some(min) = self.min else { return 0 };
        let budget = budget as usize;
        let n = self.cells as i64;
        let texel = |dx: u32, dz: u32| {
            let (x, z) = (min[0] + dx as i64, min[1] + dz as i64);
            (z.rem_euclid(n) * n + x.rem_euclid(n)) as usize
        };
        let mut picked: Vec<(usize, u32, u32)> = Vec::new();
        for &(dx, dz) in &self.order {
            if picked.len() >= budget {
                break;
            }
            if !self.fresh[texel(dx, dz)] {
                picked.push((texel(dx, dz), dx, dz));
            }
        }
        let len = self.order.len();
        let mut walked = 0;
        while picked.len() < budget && walked < len {
            let (dx, dz) = self.order[self.cursor % len];
            self.cursor = (self.cursor + 1) % len;
            walked += 1;
            let t = texel(dx, dz);
            if !picked.iter().any(|p| p.0 == t) {
                picked.push((t, dx, dz));
            }
        }
        if picked.is_empty() {
            return 0;
        }
        let rays: Vec<VfxRay> = picked
            .iter()
            .map(|&(_, dx, dz)| {
                let x = (min[0] + dx as i64) as f64 + 0.5;
                let z = (min[1] + dz as i64) as f64 + 0.5;
                VfxRay {
                    origin: WorldPos(euc_math::DVec3::new(
                        x * self.cell_m,
                        self.top,
                        z * self.cell_m,
                    )),
                    dir: Vec3::new(0.0, -1.0, 0.0),
                    max_dist: SCENE_FIELD_DEPTH_M,
                }
            })
            .collect();
        let mut hits = vec![None; rays.len()];
        query.raycast_batch(&rays, &mut hits);
        for (&(t, ..), hit) in picked.iter().zip(hits) {
            let height = hit.map(|h| h.position.0.y);
            if self.heights[t] != height || !self.fresh[t] {
                self.changed = true;
            }
            self.heights[t] = height;
            self.fresh[t] = true;
        }
        rays.len() as u32
    }

    /// The surface height under `at`, when the window holds its cell and a ray found one.
    pub fn height(&self, at: WorldPos) -> Option<f64> {
        let min = self.min?;
        let n = self.cells as i64;
        let cell = |v: f64| (v / self.cell_m).floor() as i64;
        let (x, z) = (cell(at.0.x), cell(at.0.z));
        if x < min[0] || z < min[1] || x >= min[0] + n || z >= min[1] + n {
            return None;
        }
        let t = (z.rem_euclid(n) * n + x.rem_euclid(n)) as usize;
        if !self.fresh[t] {
            return None;
        }
        self.heights[t]
    }

    /// Cells that hold a surface.
    pub fn surfaces(&self) -> u32 {
        self.heights
            .iter()
            .zip(&self.fresh)
            .filter(|(h, f)| **f && h.is_some())
            .count() as u32
    }

    /// Whether a texel changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// The texels as the GPU reads them: heights relative to `origin_y`, [`NO_SURFACE`] for
    /// none, row by row in z.
    pub fn texels(&self, origin_y: f64) -> Vec<f32> {
        self.heights
            .iter()
            .zip(&self.fresh)
            .map(|(h, f)| match (f, h) {
                (true, Some(h)) => (h - origin_y) as f32,
                _ => NO_SURFACE,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;
    use std::sync::Mutex;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    /// A flat floor at y = 0 with a roof at y = 5 over x in [0, 4), counting rays.
    #[derive(Default)]
    struct Roof {
        cast: Mutex<Vec<WorldPos>>,
    }

    impl VfxCollisionQuery for Roof {
        fn raycast_batch(&self, rays: &[VfxRay], out: &mut [Option<VfxRayHit>]) {
            let mut cast = self.cast.lock().unwrap();
            for (ray, hit) in rays.iter().zip(out.iter_mut()) {
                cast.push(ray.origin);
                let x = ray.origin.0.x;
                let y = if (0.0..4.0).contains(&x) { 5.0 } else { 0.0 };
                *hit = Some(VfxRayHit {
                    position: at(x, y, ray.origin.0.z),
                    normal: Vec3::new(0.0, 1.0, 0.0),
                    distance: (ray.origin.0.y - y) as f32,
                });
            }
        }
    }

    #[test]
    fn stale_cells_fill_nearest_first_within_the_budget() {
        let roof = Roof::default();
        let mut field = SceneField::new(8, 1.0);
        assert_eq!(field.refresh(&roof, 10), 0, "not placed yet");
        field.recentre(at(0.5, 2.0, 0.5));
        assert_eq!(field.min_cell(), Some([-4, -4]));
        assert_eq!(field.refresh(&roof, 4), 4);
        // The four cells about the centre, rays from 60 m above the camera.
        let cast = roof.cast.lock().unwrap().clone();
        for origin in &cast {
            assert!((origin.0.x - 0.0).abs() <= 1.0 && (origin.0.z - 0.0).abs() <= 1.0);
            assert_eq!(origin.0.y, 62.0);
        }
        assert_eq!(field.height(at(0.2, 0.0, 0.7)), Some(5.0));
        assert_eq!(field.height(at(-0.2, 0.0, -0.2)), Some(0.0));
        // Not cast yet, or outside the window.
        assert_eq!(field.height(at(3.5, 0.0, 3.5)), None);
        assert_eq!(field.height(at(40.0, 0.0, 0.0)), None);
        assert_eq!(field.refresh(&roof, 100), 64, "every cell, once each");
        assert_eq!(field.surfaces(), 64);
        assert_eq!(field.height(at(3.5, 0.0, 3.5)), Some(5.0));
        assert_eq!(field.height(at(-4.0, 0.0, -4.0)), Some(0.0));
        assert_eq!(field.height(at(-4.01, 0.0, 0.0)), None);
        // Fresh cells are refreshed in turn.
        roof.cast.lock().unwrap().clear();
        assert_eq!(field.refresh(&roof, 5), 5);
    }

    #[test]
    fn moving_one_cell_recasts_one_row() {
        let roof = Roof::default();
        let mut field = SceneField::new(8, 1.0);
        field.recentre(at(0.5, 0.0, 0.5));
        field.refresh(&roof, 64);
        assert!(field.take_changed());
        let before = field.texels(0.0);
        // One cell along +x: the column at x = 4 comes in where x = -4 was.
        field.recentre(at(1.5, 0.0, 0.5));
        assert_eq!(field.min_cell(), Some([-3, -4]));
        assert_eq!(field.surfaces(), 56);
        assert_eq!(field.height(at(4.5, 0.0, 0.0)), None);
        assert_eq!(field.height(at(3.5, 0.0, 0.0)), Some(5.0));
        roof.cast.lock().unwrap().clear();
        assert_eq!(field.refresh(&roof, 8), 8);
        let cast = roof.cast.lock().unwrap().clone();
        assert!(cast.iter().all(|o| o.0.x == 4.5), "{cast:?}");
        assert_eq!(field.surfaces(), 64);
        // Every other texel kept its value.
        let after = field.texels(0.0);
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        assert!(changed <= 8);
        assert_eq!(field.texel_offset(), [5, 4]);
        // Heights are relative to the origin's height.
        assert!(field.texels(2.0).contains(&3.0));
        // A jump re-casts everything.
        field.recentre(at(100.5, 0.0, 0.5));
        assert_eq!(field.surfaces(), 0);
    }

    #[test]
    fn physics_rays_hit_solids_and_pass_sensors() {
        use euc_physics::{BodyDesc, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, ShapeRef};
        let mut world = PhysicsWorld::new(PhysicsWorldDesc::default()).unwrap();
        let solid = world
            .create_body(&BodyDesc::fixed(at(0.0, 2.0, 0.0)))
            .unwrap();
        world
            .attach_collider(
                solid,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 0.5, 1.0))),
            )
            .unwrap();
        let trigger = world
            .create_body(&BodyDesc::fixed(at(0.0, 6.0, 0.0)))
            .unwrap();
        world
            .attach_collider(
                trigger,
                &ColliderDesc {
                    sensor: true,
                    ..ColliderDesc::new(ShapeRef::cuboid(Vec3::new(1.0, 0.5, 1.0)))
                },
            )
            .unwrap();
        let query = PhysicsCollision::new(world.query(), LayerMask::ALL);
        let down = |x: f64| VfxRay {
            origin: at(x, 10.0, 0.0),
            dir: Vec3::new(0.0, -1.0, 0.0),
            max_dist: 20.0,
        };
        let mut out = [None; 2];
        query.raycast_batch(&[down(0.5), down(5.0)], &mut out);
        // Through the sensor, onto the solid's top at y = 2.5; nothing beside it.
        let hit = out[0].expect("a hit");
        assert!((hit.position.0.y - 2.5).abs() < 1e-4, "{hit:?}");
        assert!((hit.distance - 7.5).abs() < 1e-4);
        assert!(hit.normal.y > 0.99);
        assert_eq!(out[1], None);
    }

    #[test]
    fn negative_cells_wrap_into_the_texture() {
        let roof = Roof::default();
        let mut field = SceneField::new(4, 0.5);
        field.recentre(at(-10.1, 0.0, -3.3));
        field.refresh(&roof, 16);
        let [x0, z0] = field.min_cell().unwrap();
        assert_eq!([x0, z0], [-23, -9]);
        assert_eq!(field.texel_offset(), [1, 3]);
        for dz in 0..4 {
            for dx in 0..4 {
                let p = at(
                    (x0 + dx) as f64 * 0.5 + 0.25,
                    0.0,
                    (z0 + dz) as f64 * 0.5 + 0.25,
                );
                assert_eq!(field.height(p), Some(0.0));
            }
        }
    }
}
