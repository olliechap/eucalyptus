//! A geometry source over a physics snapshot: a level's nav bakes from what it collides with.

use euc_math::{Aabb, Vec3, WorldPos};
use euc_nav::AreaId;
use euc_physics::{ColliderTriangle, QueryFilter, SceneQuery};

use crate::{AreaVolume, NavGeometry, NavGeometrySource, NavLadder};

/// Solid colliders give triangles and trigger volumes give areas.
#[derive(Clone)]
pub struct PhysicsSource<'a> {
    pub query: &'a SceneQuery,
    /// The world position the bake's level-local metres are measured from.
    pub origin: WorldPos,
    /// Which solid colliders count; sensors never give triangles.
    pub filter: QueryFilter,
    /// A solid collider whose `user_tag` shares a bit with a mask gets that area; the first
    /// match wins, and the rest are walkable.
    pub tag_areas: Vec<(u32, AreaId)>,
    /// A trigger volume whose `user_tag` shares a bit with a mask marks its bounds with that
    /// area; the first match wins, and the rest are ignored.
    pub volume_tags: Vec<(u32, AreaId)>,
    /// A solid collider whose `user_tag` shares a bit with this mask is also a ladder, joined
    /// by a ladder link to the floors at its foot and top. Zero finds none.
    pub ladder_tags: u32,
}

impl<'a> PhysicsSource<'a> {
    /// Every solid collider, all walkable, measured from `origin`.
    pub fn new(query: &'a SceneQuery, origin: WorldPos) -> Self {
        Self {
            query,
            origin,
            filter: QueryFilter::default(),
            tag_areas: Vec::new(),
            volume_tags: Vec::new(),
            ladder_tags: 0,
        }
    }

    fn local(&self, p: WorldPos) -> Vec3 {
        let d = p.relative_to(self.origin);
        Vec3::new(d.x, d.y, d.z)
    }

    fn world(&self, bounds: Aabb) -> (WorldPos, WorldPos) {
        (
            self.origin.offset(bounds.min()),
            self.origin.offset(bounds.max()),
        )
    }

    fn area(map: &[(u32, AreaId)], tag: u32) -> Option<AreaId> {
        map.iter()
            .find(|(mask, _)| tag & mask != 0)
            .map(|&(_, area)| area)
    }
}

impl NavGeometrySource for PhysicsSource<'_> {
    fn triangles(&self, bounds: Aabb, out: &mut NavGeometry) {
        let (min, max) = self.world(bounds);
        let filter = QueryFilter {
            sensors: false,
            ..self.filter
        };
        let mut tris = Vec::new();
        self.query
            .triangles(min, max, self.origin, &filter, &mut tris);
        for t in tris {
            let area = Self::area(&self.tag_areas, t.user_tag).unwrap_or(AreaId::WALKABLE);
            let [a, b, c] = t.corners;
            out.add_triangle(a, b, c, area);
        }
    }

    fn areas(&self, bounds: Aabb, out: &mut Vec<AreaVolume>) {
        if self.volume_tags.is_empty() {
            return;
        }
        let (min, max) = self.world(bounds);
        let filter = QueryFilter::default().sensors_only();
        let mut tris: Vec<ColliderTriangle> = Vec::new();
        self.query
            .triangles(min, max, self.origin, &filter, &mut tris);
        // Triangles come in collider order, so each collider's run is contiguous.
        for run in tris.chunk_by(|a, b| a.collider == b.collider) {
            let Some(area) = Self::area(&self.volume_tags, run[0].user_tag) else {
                continue;
            };
            let Some(info) = self.query.collider_info(run[0].collider) else {
                continue;
            };
            out.push(AreaVolume {
                min: self.local(info.min),
                max: self.local(info.max),
                area,
            });
        }
    }

    fn ladders(&self, bounds: Aabb, out: &mut Vec<NavLadder>) {
        if self.ladder_tags == 0 {
            return;
        }
        let (min, max) = self.world(bounds);
        let filter = QueryFilter {
            sensors: false,
            ..self.filter
        };
        let mut tris: Vec<ColliderTriangle> = Vec::new();
        self.query
            .triangles(min, max, self.origin, &filter, &mut tris);
        for run in tris.chunk_by(|a, b| a.collider == b.collider) {
            if run[0].user_tag & self.ladder_tags == 0 {
                continue;
            }
            let Some(info) = self.query.collider_info(run[0].collider) else {
                continue;
            };
            out.push(NavLadder {
                min: self.local(info.min),
                max: self.local(info.max),
            });
        }
    }
}
