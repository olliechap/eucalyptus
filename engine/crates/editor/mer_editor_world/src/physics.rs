//! A level in a physics world, for queries: surface snapping, drop to floor, paint placement,
//! measuring and the picking fallback.
//!
//! Every [`Collider`] becomes a static body at its actor's world transform. Primitive meshes
//! without a collider get an editor-only shape of their size, so placing onto something that
//! only draws still lands on it; these hits say `editor_only`. Mesh files take a box of their
//! bounds when the caller knows them ([`QueryOptions::mesh_bounds`]).
//!
//! The physics world keeps `f32` offsets from one origin, so the query world is built around
//! [`QueryOptions::origin`] (the camera, or the level's middle) and leaves out shapes further
//! than [`WorldPos::MAX_LOCAL_RANGE`] from it, listing them in [`LevelPhysics::skipped`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use mer_math::{Transform, Vec3, WorldPos};
use mer_physics::{
    BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, QueryFilter, SceneQuery,
    ShapeRef,
};

use crate::component::{Collider, ColliderShape, MeshShape, StaticMesh, COLLIDER, STATIC_MESH};
use crate::document::WorldDocument;
use crate::error::WorldEditorError;
use crate::math::{Ray, Vec3d, Xform};

/// What to build the query world from.
#[derive(Clone, Debug, Default)]
pub struct QueryOptions {
    /// Actors to leave out, such as the ones being dragged.
    pub skip: BTreeSet<u64>,
    /// Where the query world's origin goes; the middle of the level when `None`.
    pub origin: Option<Vec3d>,
    /// Local bounds (min, max) of mesh files by path, for meshes without a collider.
    pub mesh_bounds: BTreeMap<String, ([f64; 3], [f64; 3])>,
    /// Leave out the editor-only shapes of meshes without a collider.
    pub colliders_only: bool,
}

/// A ray's hit on the level.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceHit {
    pub guid: u64,
    pub position: Vec3d,
    pub normal: Vec3d,
    pub distance: f64,
    /// The collider's surface tag; empty for editor-only shapes.
    pub surface: String,
    /// The shape came from a mesh, not a collider.
    pub editor_only: bool,
}

struct Shape {
    guid: u64,
    surface: String,
    editor_only: bool,
}

/// A level's colliders in a physics world.
pub struct LevelPhysics {
    world: PhysicsWorld,
    query: Arc<SceneQuery>,
    shapes: Vec<Shape>,
    origin: Vec3d,
    /// Actors left out, with why.
    pub skipped: Vec<(u64, String)>,
    /// The document generation it was built from.
    pub generation: u64,
}

impl std::fmt::Debug for LevelPhysics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LevelPhysics")
            .field("shapes", &self.shapes.len())
            .field("origin", &self.origin)
            .field("skipped", &self.skipped.len())
            .finish()
    }
}

fn shape_for_collider(c: &Collider, scale: Vec3d) -> ShapeRef {
    let s = Vec3d::from_array(c.size).scale_by(scale_abs(scale));
    let half = |v: f64| (v * 0.5).max(0.005) as f32;
    match c.shape {
        ColliderShape::Box => ShapeRef::Box {
            half_extents: Vec3::new(half(s.x), half(s.y), half(s.z)),
        },
        ColliderShape::Sphere => ShapeRef::Sphere {
            radius: half(s.x.max(s.y).max(s.z)),
        },
        ColliderShape::Capsule => {
            let radius = half(s.x.max(s.z));
            ShapeRef::Capsule {
                half_height: (half(s.y) - radius).max(0.005),
                radius,
            }
        }
        ColliderShape::Cylinder => ShapeRef::Cylinder {
            half_height: half(s.y),
            radius: half(s.x.max(s.z)),
        },
    }
}

fn scale_abs(v: Vec3d) -> Vec3d {
    Vec3d::new(v.x.abs(), v.y.abs(), v.z.abs())
}

/// The editor-only shape and its centre offset for a mesh without a collider.
fn shape_for_mesh(
    mesh: &StaticMesh,
    scale: Vec3d,
    bounds: &BTreeMap<String, ([f64; 3], [f64; 3])>,
) -> Option<(ShapeRef, Vec3d)> {
    let scale = scale_abs(scale);
    let size = Vec3d::from_array(mesh.size).scale_by(scale);
    let half = |v: f64| (v * 0.5).max(0.005) as f32;
    Some(match mesh.shape {
        MeshShape::Box => (
            ShapeRef::Box {
                half_extents: Vec3::new(half(size.x), half(size.y), half(size.z)),
            },
            Vec3d::ZERO,
        ),
        MeshShape::Plane => (
            ShapeRef::Box {
                half_extents: Vec3::new(half(size.x), 0.005, half(size.z)),
            },
            Vec3d::ZERO,
        ),
        MeshShape::Sphere => (
            ShapeRef::Sphere {
                radius: half(size.x.max(size.y).max(size.z)),
            },
            Vec3d::ZERO,
        ),
        MeshShape::Capsule => {
            let radius = half(size.x.max(size.z));
            (
                ShapeRef::Capsule {
                    half_height: (half(size.y) - radius).max(0.005),
                    radius,
                },
                Vec3d::ZERO,
            )
        }
        MeshShape::Cylinder => (
            ShapeRef::Cylinder {
                half_height: half(size.y),
                radius: half(size.x.max(size.z)),
            },
            Vec3d::ZERO,
        ),
        MeshShape::Asset => {
            let (lo, hi) = bounds.get(&mesh.asset)?;
            let lo = Vec3d::from_array(*lo).scale_by(scale);
            let hi = Vec3d::from_array(*hi).scale_by(scale);
            let extent = hi - lo;
            (
                ShapeRef::Box {
                    half_extents: Vec3::new(half(extent.x), half(extent.y), half(extent.z)),
                },
                (lo + hi) * 0.5,
            )
        }
    })
}

impl LevelPhysics {
    /// Builds the query world for `doc`.
    pub fn build(doc: &WorldDocument, options: &QueryOptions) -> Result<Self, WorldEditorError> {
        let worlds: Vec<(u64, Xform)> = doc
            .actors()
            .filter(|a| !options.skip.contains(&a.guid))
            .filter(|a| a.component(COLLIDER).is_some() || a.component(STATIC_MESH).is_some())
            .map(|a| (a.guid, doc.world_xform(a.guid)))
            .collect();
        let origin = options.origin.unwrap_or_else(|| {
            if worlds.is_empty() {
                Vec3d::ZERO
            } else {
                worlds
                    .iter()
                    .fold(Vec3d::ZERO, |sum, (_, xf)| sum + xf.position)
                    * (1.0 / worlds.len() as f64)
            }
        });
        let desc = PhysicsWorldDesc {
            origin: origin.to_world(),
            ..PhysicsWorldDesc::default()
        };
        let mut world =
            PhysicsWorld::new(desc).map_err(|e| WorldEditorError::Invalid(e.to_string()))?;
        let mut shapes = Vec::new();
        let mut skipped = Vec::new();
        let limit = f64::from(WorldPos::MAX_LOCAL_RANGE);
        for (guid, xf) in worlds {
            let Some(actor) = doc.actor(guid) else {
                continue;
            };
            let mut wanted: Vec<(ShapeRef, Vec3d, String, bool)> = Vec::new();
            if let Some(c) = actor.component(COLLIDER).and_then(Collider::from_value) {
                if !c.sensor {
                    let offset = Vec3d::from_array(c.offset).scale_by(xf.scale);
                    wanted.push((shape_for_collider(&c, xf.scale), offset, c.surface, false));
                }
            } else if !options.colliders_only {
                if let Some(mesh) = actor
                    .component(STATIC_MESH)
                    .and_then(StaticMesh::from_value)
                {
                    if let Some((shape, offset)) =
                        shape_for_mesh(&mesh, xf.scale, &options.mesh_bounds)
                    {
                        wanted.push((shape, offset, String::new(), true));
                    }
                }
            }
            if wanted.is_empty() {
                continue;
            }
            if xf.position.distance(origin) > limit {
                skipped.push((guid, "too far from the query origin".to_string()));
                continue;
            }
            let mut body = BodyDesc::new(BodyKind::Static, xf.position.to_world());
            body.rotation = xf.rotation.to_f32();
            let handle = match world.create_body(&body) {
                Ok(handle) => handle,
                Err(error) => {
                    skipped.push((guid, error.to_string()));
                    continue;
                }
            };
            for (shape, offset, surface, editor_only) in wanted {
                let mut collider = ColliderDesc::new(shape);
                collider.local = Transform {
                    translation: offset.to_f32(),
                    ..Transform::IDENTITY
                };
                collider.user_tag = shapes.len() as u32;
                match world.attach_collider(handle, &collider) {
                    Ok(_) => shapes.push(Shape {
                        guid,
                        surface,
                        editor_only,
                    }),
                    Err(error) => skipped.push((guid, error.to_string())),
                }
            }
        }
        let query = world.query();
        Ok(Self {
            world,
            query,
            shapes,
            origin,
            skipped,
            generation: doc.generation(),
        })
    }

    /// How many shapes are in the query world.
    pub fn len(&self) -> usize {
        self.shapes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    pub fn origin(&self) -> Vec3d {
        self.origin
    }

    /// The physics world, for callers that need more than rays.
    pub fn world(&self) -> &PhysicsWorld {
        &self.world
    }

    /// The nearest hit along `ray` within `max_distance` metres.
    pub fn raycast(&self, ray: &Ray, max_distance: f64) -> Option<SurfaceHit> {
        self.raycast_filtered(ray, max_distance, &|_| true)
    }

    /// The nearest hit whose actor `keep` accepts.
    pub fn raycast_filtered(
        &self,
        ray: &Ray,
        max_distance: f64,
        keep: &dyn Fn(u64) -> bool,
    ) -> Option<SurfaceHit> {
        let dir = ray.dir.normalize_or_zero();
        if dir == Vec3d::ZERO || !ray.origin.is_finite() {
            return None;
        }
        // Start the physics ray near the query world when the camera is far from it.
        let mut start = 0.0;
        let to_origin = ray.origin.distance(self.origin);
        let limit = f64::from(WorldPos::MAX_LOCAL_RANGE) * 0.5;
        if to_origin > limit {
            let along = (self.origin - ray.origin).dot(dir);
            start = (along - limit).max(0.0);
        }
        let mut hits = Vec::new();
        let r = mer_physics::Ray::new(
            ray.at_dir(dir, start).to_world(),
            dir.to_f32(),
            (max_distance - start).clamp(0.0, f64::from(f32::MAX)) as f32,
        );
        self.query
            .raycast_all(&r, &QueryFilter::default(), &mut hits);
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        hits.into_iter().find_map(|hit| {
            let shape = self.shapes.get(hit.user_tag as usize)?;
            if !keep(shape.guid) {
                return None;
            }
            Some(SurfaceHit {
                guid: shape.guid,
                position: Vec3d::from_world(hit.position),
                normal: Vec3d::from_f32(hit.normal).normalize_or_zero(),
                distance: start + f64::from(hit.distance),
                surface: shape.surface.clone(),
                editor_only: shape.editor_only,
            })
        })
    }
}

impl Ray {
    fn at_dir(&self, dir: Vec3d, t: f64) -> Vec3d {
        self.origin + dir * t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::Actor;
    use crate::component::{MeshShape, Transform as T};

    #[test]
    fn rays_hit_colliders_and_bare_meshes() {
        let mut doc = WorldDocument::new("/nowhere");
        doc.insert(
            Actor::new(1, "Floor")
                .with_transform(T::at([0.0, 0.0, 0.0]))
                .with(
                    COLLIDER,
                    Collider::boxed([20.0, 0.2, 20.0], "concrete").to_value(),
                ),
        );
        doc.insert(
            Actor::new(2, "Crate")
                .with_transform(T::at([3.0, 0.6, 0.0]))
                .with(
                    STATIC_MESH,
                    StaticMesh::primitive(MeshShape::Box, [1.0, 1.0, 1.0]).to_value(),
                ),
        );
        let physics = LevelPhysics::build(&doc, &QueryOptions::default()).unwrap();
        assert_eq!(physics.len(), 2);
        let down = Ray::new(Vec3d::new(0.0, 10.0, 0.0), Vec3d::new(0.0, -1.0, 0.0));
        let hit = physics.raycast(&down, 100.0).unwrap();
        assert_eq!(hit.guid, 1);
        assert_eq!(hit.surface, "concrete");
        assert!((hit.position.y - 0.1).abs() < 1e-3, "{hit:?}");
        assert!(hit.normal.y > 0.99);
        let on_crate = Ray::new(Vec3d::new(3.0, 10.0, 0.0), Vec3d::new(0.0, -1.0, 0.0));
        let hit = physics.raycast(&on_crate, 100.0).unwrap();
        assert_eq!(hit.guid, 2);
        assert!(hit.editor_only);
        let skip = physics
            .raycast_filtered(&on_crate, 100.0, &|g| g != 2)
            .unwrap();
        assert_eq!(skip.guid, 1);
    }
}
