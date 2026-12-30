//! Geometry sources: anything that can hand the builder collision triangles and area volumes
//! inside a box, so a level bakes from physics colliders, cooked meshes or terrain tiles
//! without the builder knowing their types.

use euc_math::{Aabb, Vec3};
use euc_nav::AreaId;

use crate::{AreaVolume, NavGeometry, NavInput, NavLadder, Obstacle};

/// Feeds a bake. Bounds and output are in the level-local metres the bake uses.
pub trait NavGeometrySource {
    /// Appends the walkable and blocking triangles that touch `bounds`.
    fn triangles(&self, bounds: Aabb, out: &mut NavGeometry);

    /// Appends the area volumes that touch `bounds`.
    fn areas(&self, bounds: Aabb, out: &mut Vec<AreaVolume>);

    /// Appends the ladders that touch `bounds`. Sources without ladders add none.
    fn ladders(&self, _bounds: Aabb, _out: &mut Vec<NavLadder>) {}

    /// Appends the obstacles that touch `bounds`. Sources without any add none.
    fn obstacles(&self, _bounds: Aabb, _out: &mut Vec<Obstacle>) {}
}

fn touches(bounds: Aabb, min: Vec3, max: Vec3) -> bool {
    let (lo, hi) = (bounds.min(), bounds.max());
    min.x <= hi.x
        && max.x >= lo.x
        && min.y <= hi.y
        && max.y >= lo.y
        && min.z <= hi.z
        && max.z >= lo.z
}

impl NavGeometry {
    /// Appends one triangle of `area`.
    pub fn add_triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, area: AreaId) {
        if self.areas.len() < self.triangles.len() {
            self.areas.resize(self.triangles.len(), AreaId::WALKABLE);
        }
        let base = self.vertices.len() as u32;
        self.vertices.extend([a, b, c]);
        self.triangles.push([base, base + 1, base + 2]);
        self.areas.push(area);
    }
}

impl NavGeometrySource for NavGeometry {
    fn triangles(&self, bounds: Aabb, out: &mut NavGeometry) {
        for (i, t) in self.triangles.iter().enumerate() {
            let Some(corners) = t
                .iter()
                .map(|&k| self.vertices.get(k as usize).copied())
                .collect::<Option<Vec<Vec3>>>()
            else {
                continue;
            };
            let (mut min, mut max) = (corners[0], corners[0]);
            for c in &corners[1..] {
                min = Vec3::new(min.x.min(c.x), min.y.min(c.y), min.z.min(c.z));
                max = Vec3::new(max.x.max(c.x), max.y.max(c.y), max.z.max(c.z));
            }
            if touches(bounds, min, max) {
                let area = self.areas.get(i).copied().unwrap_or(AreaId::WALKABLE);
                out.add_triangle(corners[0], corners[1], corners[2], area);
            }
        }
    }

    fn areas(&self, _bounds: Aabb, _out: &mut Vec<AreaVolume>) {}
}

impl NavGeometrySource for NavInput {
    fn triangles(&self, bounds: Aabb, out: &mut NavGeometry) {
        self.geometry.triangles(bounds, out);
    }

    fn areas(&self, bounds: Aabb, out: &mut Vec<AreaVolume>) {
        out.extend(
            self.volumes
                .iter()
                .filter(|v| touches(bounds, v.min, v.max)),
        );
    }

    fn ladders(&self, bounds: Aabb, out: &mut Vec<NavLadder>) {
        out.extend(
            self.ladders
                .iter()
                .filter(|l| touches(bounds, l.min, l.max)),
        );
    }

    fn obstacles(&self, bounds: Aabb, out: &mut Vec<Obstacle>) {
        self.obstacles.obstacles(bounds, out);
    }
}

/// Obstacles alone: a cell's trees and rocks, beside the ground they stand on.
impl NavGeometrySource for Vec<Obstacle> {
    fn triangles(&self, _bounds: Aabb, _out: &mut NavGeometry) {}

    fn areas(&self, _bounds: Aabb, _out: &mut Vec<AreaVolume>) {}

    fn obstacles(&self, bounds: Aabb, out: &mut Vec<Obstacle>) {
        out.extend(self.iter().filter(|o| {
            let ((x0, z0), (x1, z1)) = o.extent();
            let (base, top) = o.upright();
            // One that is not a number is kept, for the bake to refuse.
            o.problem().is_some()
                || touches(bounds, Vec3::new(x0, base, z0), Vec3::new(x1, top, z1))
        }));
    }
}

impl NavInput {
    /// The bake input for `bounds` from every source, in source order. Authored links are not
    /// part of a source; add them to the result.
    pub fn gather(sources: &[&dyn NavGeometrySource], bounds: Aabb) -> NavInput {
        let mut input = NavInput::default();
        for source in sources {
            source.triangles(bounds, &mut input.geometry);
            source.areas(bounds, &mut input.volumes);
            source.ladders(bounds, &mut input.ladders);
            source.obstacles(bounds, &mut input.obstacles);
        }
        input
    }
}
