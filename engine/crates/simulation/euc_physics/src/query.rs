//! Scene queries over an immutable snapshot of collider poses.
//!
//! [`crate::PhysicsWorld::query`] hands out an `Arc<SceneQuery>`. A snapshot is published after
//! every step and rebuilt on demand after bodies or colliders change, so queries work before the
//! first step and never see a half-finished step. Static colliders live in their own tree, which
//! is rebuilt only when statics change.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::Entity;
use euc_kernel::JobSystem;
use euc_math::{Quat, Vec3, WorldPos};
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::partitioning::{Bvh, BvhBuildStrategy};
use rapier3d::parry::query::{self as pq, Ray as PRay, ShapeCastOptions, ShapeCastStatus};
use rapier3d::parry::shape::{FeatureId, Shape, SharedShape};

use crate::capsule_pair;
use crate::convert::{m3, pose, v3};
use crate::types::{
    BodyHandle, BodyKind, ColliderHandle, CollisionLayer, LayerMask, PhysicsError,
    PhysicsMaterialId, ShapeRef,
};

/// A ray in world space. `dir` need not be unit length; it is normalised.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: WorldPos,
    pub dir: Vec3,
    pub max_dist: f32,
}

impl Ray {
    pub fn new(origin: WorldPos, dir: Vec3, max_dist: f32) -> Self {
        Self {
            origin,
            dir,
            max_dist,
        }
    }
}

/// Which colliders a query may hit.
///
/// Fields may be added: outside this crate, build one from [`QueryFilter::default`] and the
/// builder methods ([`Self::layers`], [`Self::exclude_body`], [`Self::only_body`] and the rest),
/// or set the public fields on a copy. A struct expression, even with `..base`, does not compile.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct QueryFilter {
    pub layers: LayerMask,
    /// Bodies to ignore, such as the querying character's own body.
    pub exclude: [Option<BodyHandle>; 4],
    /// Include trigger volumes.
    pub sensors: bool,
    /// Include solid colliders.
    pub solids: bool,
    /// When non-zero, only colliders whose `user_tag` shares a bit with this mask.
    pub any_tags: u32,
    /// Leave out the colliders a rewound view replaces: hit-relevant colliders on bodies that are
    /// not static (NETC-07). A projectile swept in a shooter's past sweeps the live world with
    /// this, and the rewound view for the rest.
    pub skip_rewound: bool,
    /// Only this body's colliders, when set.
    pub only: Option<BodyHandle>,
}

impl Default for QueryFilter {
    /// Every layer, solids only.
    fn default() -> Self {
        Self {
            layers: LayerMask::ALL,
            exclude: [None; 4],
            sensors: false,
            solids: true,
            any_tags: 0,
            skip_rewound: false,
            only: None,
        }
    }
}

impl QueryFilter {
    pub fn layers(mut self, layers: LayerMask) -> Self {
        self.layers = layers;
        self
    }

    /// Ignores `body`. Up to four bodies; a fifth replaces the last.
    pub fn exclude_body(mut self, body: BodyHandle) -> Self {
        let slot = self.exclude.iter().position(Option::is_none).unwrap_or(3);
        self.exclude[slot] = Some(body);
        self
    }

    pub fn with_sensors(mut self) -> Self {
        self.sensors = true;
        self
    }

    pub fn sensors_only(mut self) -> Self {
        self.sensors = true;
        self.solids = false;
        self
    }

    pub fn any_tags(mut self, tags: u32) -> Self {
        self.any_tags = tags;
        self
    }

    /// See [`Self::skip_rewound`].
    pub fn skip_rewound(mut self) -> Self {
        self.skip_rewound = true;
        self
    }

    /// See [`Self::only`].
    pub fn only_body(mut self, body: BodyHandle) -> Self {
        self.only = Some(body);
        self
    }

    fn passes(&self, e: &QueryEntry) -> bool {
        if !self.layers.contains(e.layer) {
            return false;
        }
        if e.sensor && !self.sensors || !e.sensor && !self.solids {
            return false;
        }
        if self.any_tags != 0 && e.user_tag & self.any_tags == 0 {
            return false;
        }
        if self.skip_rewound && e.hit_relevant && e.kind != BodyKind::Static {
            return false;
        }
        if self.only.is_some_and(|b| b != e.body) {
            return false;
        }
        !self.exclude.contains(&Some(e.body))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub position: WorldPos,
    pub normal: Vec3,
    pub distance: f32,
    pub body: BodyHandle,
    pub collider: ColliderHandle,
    pub entity: Option<Entity>,
    pub material: PhysicsMaterialId,
    /// The backend's feature id: a triangle index for meshes, a face, edge or vertex otherwise.
    pub feature: u32,
    pub user_tag: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepHit {
    /// The contact point on the surface that was hit.
    pub position: WorldPos,
    /// Unit normal of the hit surface, pointing towards the moving shape.
    pub normal: Vec3,
    /// How far the shape travels before it touches (or reaches the skin distance).
    pub distance: f32,
    pub body: BodyHandle,
    pub collider: ColliderHandle,
    pub entity: Option<Entity>,
    pub material: PhysicsMaterialId,
    pub user_tag: u32,
    /// The shape already overlapped (or was within the skin distance) at the start.
    pub penetrating: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlapHit {
    pub body: BodyHandle,
    pub collider: ColliderHandle,
    pub entity: Option<Entity>,
    pub user_tag: u32,
    pub sensor: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointHit {
    pub position: WorldPos,
    pub distance: f32,
    pub body: BodyHandle,
    pub collider: ColliderHandle,
    pub entity: Option<Entity>,
    pub user_tag: u32,
    /// The point is inside the collider; `distance` is 0.
    pub inside: bool,
}

/// What a query can learn about one collider without touching the live world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColliderInfo {
    pub body: BodyHandle,
    pub body_kind: BodyKind,
    pub entity: Option<Entity>,
    pub layer: CollisionLayer,
    pub sensor: bool,
    pub user_tag: u32,
    pub material: PhysicsMaterialId,
    pub position: WorldPos,
    pub rotation: Quat,
    /// World-space bounding box corners.
    pub min: WorldPos,
    pub max: WorldPos,
}

/// One triangle of a collider's surface, from [`SceneQuery::triangles`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColliderTriangle {
    pub collider: ColliderHandle,
    pub user_tag: u32,
    pub material: PhysicsMaterialId,
    pub sensor: bool,
    /// Corners relative to the origin the caller asked for.
    pub corners: [Vec3; 3],
}

/// Segments around a rounded shape when it is cut into triangles.
const ROUND_SEGMENTS: u32 = 16;

/// Whether two capsules are measured from their segments (PHYS-22). Off only under the
/// `test-faults` switch that restores parry's general path for pin proofs.
fn capsule_pairs() -> bool {
    #[cfg(feature = "test-faults")]
    {
        !crate::faults::capsule_pair_off()
    }
    #[cfg(not(feature = "test-faults"))]
    {
        true
    }
}

/// Orders a query against a collider for two capsules whose segments meet: the query is first
/// when its own body (the filter's first excluded body) has the lower handle, or it has none.
/// The two are then pushed apart along `+X` and `-X` (PHYS-22, C4).
fn query_first(filter: &QueryFilter, other: BodyHandle) -> bool {
    filter.exclude[0].is_none_or(|own| own.to_bits() < other.to_bits())
}

/// `shape` at `at` against one collider: the surface distance and the unit push-out normal,
/// out of the collider towards the shape, or `None` beyond `prediction`. Two capsules are
/// measured from their segments; parry's general path is wrong for level pawns (PHYS-22).
fn contact_pair(
    at: &Pose,
    shape: &dyn Shape,
    e: &QueryEntry,
    prediction: f32,
    filter: &QueryFilter,
) -> Option<(f32, Vector)> {
    if capsule_pairs()
        && let (Some(c1), Some(c2)) = (shape.as_capsule(), e.shape.as_capsule())
    {
        let first = query_first(filter, e.body);
        return capsule_pair::contact(at, c1, &e.pose, c2, prediction, first)
            .map(|c| (c.dist, c.normal));
    }
    // In world space; normal2 points out of the obstacle, towards the shape.
    match pq::contact(at, shape, &e.pose, &*e.shape, prediction) {
        Ok(Some(c)) => Some((c.dist, c.normal2.normalize_or_zero())),
        _ => None,
    }
}

/// A sweep's hit on one collider, in the query's frame.
struct PairHit {
    toi: f32,
    normal: Vector,
    point: Vector,
    subshape: u32,
    penetrating: bool,
}

/// `shape` swept from `start` along the unit `dir` into one collider. Two parallel capsules are
/// a ray against one capsule (PHYS-22); every other pair is parry's.
fn cast_pair(
    start: &Pose,
    dir: Vector,
    shape: &dyn Shape,
    e: &QueryEntry,
    opts: &ShapeCastOptions,
    filter: &QueryFilter,
) -> Option<PairHit> {
    if capsule_pairs()
        && let (Some(c1), Some(c2)) = (shape.as_capsule(), e.shape.as_capsule())
    {
        let first = query_first(filter, e.body);
        if let Some(hit) = capsule_pair::cast(start, dir, c1, &e.pose, c2, opts, first) {
            return hit.map(|h| PairHit {
                toi: h.toi,
                normal: h.normal,
                point: h.point,
                subshape: 0,
                penetrating: h.penetrating,
            });
        }
    }
    let hit =
        pq::cast_shapes(start, dir, shape, &e.pose, Vector::ZERO, &*e.shape, *opts).ok()??;
    Some(PairHit {
        toi: hit.time_of_impact,
        normal: (e.pose.rotation * hit.normal2).normalize_or_zero(),
        point: e.pose * hit.witness2,
        subshape: hit.subshape2,
        penetrating: hit.status == ShapeCastStatus::PenetratingOrWithinTargetDist,
    })
}

/// Calls `push` with every triangle of `shape` placed at `pose`, in the shape's own order.
fn shape_triangles(shape: &dyn Shape, pose: &Pose, push: &mut dyn FnMut([Vector; 3])) {
    use rapier3d::parry::shape::TypedShape as T;
    let mut mesh = |(vertices, indices): (Vec<Vector>, Vec<[u32; 3]>)| {
        for [a, b, c] in indices {
            let at = |i: u32| pose.transform_point(vertices[i as usize]);
            push([at(a), at(b), at(c)]);
        }
    };
    match shape.as_typed_shape() {
        T::Cuboid(s) => mesh(s.to_trimesh()),
        T::RoundCuboid(s) => mesh(s.inner_shape.to_trimesh()),
        T::Ball(s) => mesh(s.to_trimesh(ROUND_SEGMENTS, ROUND_SEGMENTS / 2)),
        T::Capsule(s) => mesh(s.to_trimesh(ROUND_SEGMENTS, ROUND_SEGMENTS / 2)),
        T::Cylinder(s) => mesh(s.to_trimesh(ROUND_SEGMENTS)),
        T::RoundCylinder(s) => mesh(s.inner_shape.to_trimesh(ROUND_SEGMENTS)),
        T::Cone(s) => mesh(s.to_trimesh(ROUND_SEGMENTS)),
        T::RoundCone(s) => mesh(s.inner_shape.to_trimesh(ROUND_SEGMENTS)),
        T::ConvexPolyhedron(s) => mesh(s.to_trimesh()),
        T::RoundConvexPolyhedron(s) => mesh(s.inner_shape.to_trimesh()),
        T::Voxels(s) => mesh(s.to_trimesh()),
        T::Triangle(t) => push([
            pose.transform_point(t.a),
            pose.transform_point(t.b),
            pose.transform_point(t.c),
        ]),
        T::RoundTriangle(t) => {
            let t = &t.inner_shape;
            push([
                pose.transform_point(t.a),
                pose.transform_point(t.b),
                pose.transform_point(t.c),
            ]);
        }
        T::TriMesh(s) => {
            for t in s.triangles() {
                push([
                    pose.transform_point(t.a),
                    pose.transform_point(t.b),
                    pose.transform_point(t.c),
                ]);
            }
        }
        T::HeightField(s) => {
            for t in s.triangles() {
                push([
                    pose.transform_point(t.a),
                    pose.transform_point(t.b),
                    pose.transform_point(t.c),
                ]);
            }
        }
        T::Compound(c) => {
            for (local, part) in c.shapes() {
                shape_triangles(&**part, &(*pose * *local), push);
            }
        }
        _ => {}
    }
}

/// What a contact the character controller depenetrates out of belongs to (ACHT-11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PushSource {
    /// Another character's own collider (`ColliderDesc::character`).
    Character,
    /// A kinematic body that is not a character: a door or platform the server moves.
    Mover,
    /// A static or dynamic body: level geometry, or a prop. A prop is not a mover: players
    /// place and shove props, so a push out of one stays the character's own motion.
    Static,
}

#[derive(Clone)]
pub(crate) struct QueryEntry {
    pub collider: ColliderHandle,
    pub body: BodyHandle,
    pub kind: BodyKind,
    pub entity: Option<Entity>,
    pub shape: SharedShape,
    pub pose: Pose,
    pub aabb: Aabb,
    pub layer: CollisionLayer,
    pub sensor: bool,
    pub user_tag: u32,
    pub material: PhysicsMaterialId,
    pub triangle_materials: Option<Arc<[PhysicsMaterialId]>>,
    /// Recorded for rewind (`ColliderDesc::hit_relevant`).
    pub hit_relevant: bool,
    /// A character's own collider (`ColliderDesc::character`).
    pub character: bool,
}

impl QueryEntry {
    /// The material of triangle `index`, or the collider's.
    fn material_of(&self, index: u32) -> PhysicsMaterialId {
        match &self.triangle_materials {
            Some(t) => t.get(index as usize).copied().unwrap_or(self.material),
            _ => self.material,
        }
    }
}

pub(crate) struct QueryTree {
    entries: Vec<QueryEntry>,
    bvh: Option<Arc<Bvh>>,
    /// A rewound view's hitboxes and removed cover, posed when a query reaches them (PHYS-19).
    rewound: Option<crate::rewind::RewoundEntries>,
    /// A rewound view's statics: the live static tree less the colliders changed after the view
    /// time, sorted (PHYS-20).
    masked: Option<(Arc<QueryTree>, Vec<ColliderHandle>)>,
}

/// Entries per leaf, for a coarse tree whose leaf bounds several entries (a rewind interval's
/// tree has one leaf per body): leaf `l` holds `items[starts[l]..starts[l + 1]]`.
#[derive(Default)]
pub(crate) struct LeafGroups {
    pub starts: Vec<u32>,
    pub items: Vec<u32>,
}

impl LeafGroups {
    pub(crate) fn memory_bytes(&self) -> usize {
        (self.starts.capacity() + self.items.capacity()) * std::mem::size_of::<u32>()
    }

    /// The items leaf `leaf` holds.
    pub(crate) fn leaf(&self, leaf: u32) -> &[u32] {
        let l = leaf as usize;
        match (self.starts.get(l), self.starts.get(l + 1)) {
            (Some(a), Some(b)) => self.items.get(*a as usize..*b as usize).unwrap_or(&[]),
            _ => &[],
        }
    }
}

/// One of two iterators, so a tree's eager and rewound paths share one return type.
pub(crate) enum Either<A, B> {
    A(A),
    B(B),
}

impl<T, A: Iterator<Item = T>, B: Iterator<Item = T>> Iterator for Either<A, B> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        match self {
            Either::A(a) => a.next(),
            Either::B(b) => b.next(),
        }
    }
}

impl QueryTree {
    pub(crate) fn new(mut entries: Vec<QueryEntry>) -> Self {
        entries.sort_by_key(|e| e.collider);
        let bvh = if entries.is_empty() {
            None
        } else {
            Some(Arc::new(Bvh::from_iter(
                BvhBuildStrategy::Binned,
                entries.iter().enumerate().map(|(i, e)| (i, e.aabb)),
            )))
        };
        Self {
            entries,
            bvh,
            rewound: None,
            masked: None,
        }
    }

    /// `base`, a plain tree, without the colliders in `hidden` (sorted).
    pub(crate) fn masked(base: Arc<QueryTree>, hidden: Vec<ColliderHandle>) -> Self {
        Self {
            entries: Vec::new(),
            bvh: None,
            rewound: None,
            masked: Some((base, hidden)),
        }
    }

    /// Whether this tree hides `collider` from the tree it masks.
    fn hides(hidden: &[ColliderHandle], collider: ColliderHandle) -> bool {
        hidden.binary_search(&collider).is_ok()
    }

    fn plain_by_aabb<'a>(&'a self, aabb: &'a Aabb) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        self.bvh
            .iter()
            .flat_map(move |bvh| bvh.intersect_aabb(aabb))
            .filter_map(move |i| self.entries.get(i as usize))
    }

    fn plain_by_ray<'a>(
        &'a self,
        ray: &'a PRay,
        max: f32,
    ) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        self.bvh
            .iter()
            .flat_map(move |bvh| bvh.leaves(move |node| node.cast_ray(ray, max) <= max))
            .filter_map(move |i| self.entries.get(i as usize))
    }

    /// A rewound view's tree: its entries are posed only when a query reaches them.
    pub(crate) fn rewound(entries: crate::rewind::RewoundEntries) -> Self {
        Self {
            entries: Vec::new(),
            bvh: None,
            rewound: Some(entries),
            masked: None,
        }
    }

    pub(crate) fn by_aabb<'a>(
        &'a self,
        aabb: &'a Aabb,
    ) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        match (&self.rewound, &self.masked) {
            (Some(r), _) => Either::A(r.by_aabb(aabb)),
            (None, Some((base, hidden))) => Either::B(Either::A(
                base.plain_by_aabb(aabb)
                    .filter(move |e| !Self::hides(hidden, e.collider)),
            )),
            (None, None) => Either::B(Either::B(self.plain_by_aabb(aabb))),
        }
    }

    pub(crate) fn by_ray<'a>(
        &'a self,
        ray: &'a PRay,
        max: f32,
    ) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        match (&self.rewound, &self.masked) {
            (Some(r), _) => Either::A(r.by_ray(ray, max)),
            (None, Some((base, hidden))) => Either::B(Either::A(
                base.plain_by_ray(ray, max)
                    .filter(move |e| !Self::hides(hidden, e.collider)),
            )),
            (None, None) => Either::B(Either::B(self.plain_by_ray(ray, max))),
        }
    }

    /// The entry of `collider`, if the tree holds it.
    pub(crate) fn find(&self, collider: ColliderHandle) -> Option<&QueryEntry> {
        if let Some((base, hidden)) = &self.masked {
            return base
                .find(collider)
                .filter(|_| !Self::hides(hidden, collider));
        }
        match &self.rewound {
            Some(r) => r.find(collider),
            None => self
                .entries
                .binary_search_by_key(&collider, |e| e.collider)
                .ok()
                .map(|i| &self.entries[i]),
        }
    }

    /// The entries a query can see. On a masked tree it does a `find` per hidden collider: for
    /// stats only, never a hot path.
    pub(crate) fn len(&self) -> usize {
        if let Some((base, hidden)) = &self.masked {
            let gone = hidden.iter().filter(|c| base.find(**c).is_some()).count();
            return base.len() - gone;
        }
        match &self.rewound {
            Some(r) => r.len(),
            None => self.entries.len(),
        }
    }
}

/// How a kinematic body moved during one step: from one pose to the next. Whatever rides the
/// body (a pawn on a lift or a trolley) moves with it by [`BodyMove::carry`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyMove {
    /// The body's origin before and after the step.
    pub from: WorldPos,
    pub to: WorldPos,
    /// The rotation it turned by during the step: the new rotation times the old one's inverse.
    pub turn: Quat,
}

impl BodyMove {
    pub(crate) fn new(
        from: WorldPos,
        from_rotation: Quat,
        to: WorldPos,
        to_rotation: Quat,
    ) -> Self {
        let a = from_rotation.inverse();
        let b = to_rotation;
        // b * a, normalised.
        let turn = Quat {
            x: b.w * a.x + b.x * a.w + b.y * a.z - b.z * a.y,
            y: b.w * a.y - b.x * a.z + b.y * a.w + b.z * a.x,
            z: b.w * a.z + b.x * a.y - b.y * a.x + b.z * a.w,
            w: b.w * a.w - b.x * a.x - b.y * a.y - b.z * a.z,
        };
        let len = (turn.x * turn.x + turn.y * turn.y + turn.z * turn.z + turn.w * turn.w).sqrt();
        let turn = if len > 1e-6 && len.is_finite() {
            Quat {
                x: turn.x / len,
                y: turn.y / len,
                z: turn.z / len,
                w: turn.w / len,
            }
        } else {
            Quat::IDENTITY
        };
        Self { from, to, turn }
    }

    /// Where a point fixed to the body before the step is after it.
    pub fn carry(&self, point: WorldPos) -> WorldPos {
        self.to
            .offset(self.turn.rotate(point.relative_to(self.from)))
    }

    /// How far the body turned about +Y, in radians, in (-pi, pi]: the twist part of
    /// [`Self::turn`], which a standing rider's facing follows.
    pub fn yaw(&self) -> f32 {
        let angle = 2.0 * self.turn.y.atan2(self.turn.w);
        if angle > std::f32::consts::PI {
            angle - std::f32::consts::TAU
        } else if angle <= -std::f32::consts::PI {
            angle + std::f32::consts::TAU
        } else {
            angle
        }
    }
}

/// A projectile for [`SceneQuery::sweep_projectiles`]: a ball (or a point, radius 0) that moves
/// `velocity * dt` from `from` this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projectile {
    pub from: WorldPos,
    pub velocity: Vec3,
    pub radius: f32,
    pub dt: f32,
}

impl Projectile {
    /// Where it ends the tick if nothing stops it.
    pub fn to(&self) -> WorldPos {
        self.from.offset(self.velocity * self.dt)
    }
}

thread_local! {
    /// Morton keys and input indices, reused between batches so a warm batch does not allocate.
    static PROJECTILE_ORDER: std::cell::RefCell<Vec<(u64, u32)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Interleaves the low 21 bits of each coordinate, so nearby points get nearby keys.
fn morton3(x: u32, y: u32, z: u32) -> u64 {
    fn spread(v: u32) -> u64 {
        let mut v = u64::from(v) & 0x1f_ffff;
        v = (v | v << 32) & 0x001f_0000_0000_ffff;
        v = (v | v << 16) & 0x001f_0000_ff00_00ff;
        v = (v | v << 8) & 0x100f_00f0_0f00_f00f;
        v = (v | v << 4) & 0x10c3_0c30_c30c_30c3;
        v = (v | v << 2) & 0x1249_2492_4924_9249;
        v
    }
    spread(x) | spread(y) << 1 | spread(z) << 2
}

/// An immutable view of every collider at one tick. Cheap to clone; safe to share across jobs.
#[derive(Clone)]
pub struct SceneQuery {
    pub(crate) origin: WorldPos,
    pub(crate) tick: u64,
    pub(crate) statics: Arc<QueryTree>,
    pub(crate) dynamics: Arc<QueryTree>,
    /// Kinematic bodies that moved in the step this snapshot follows.
    pub(crate) moves: Arc<BTreeMap<BodyHandle, BodyMove>>,
    pub(crate) batch_bucket: usize,
}

/// Options for crate-internal sweeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SweepOptions {
    /// Report a hit when the shape comes within this distance. Character controllers keep a
    /// small skin so they never rest exactly on a surface.
    pub skin: f32,
    /// When false, a start in contact that moves away (or along) the surface is not a hit.
    pub stop_at_penetration: bool,
}

impl Default for SweepOptions {
    fn default() -> Self {
        Self {
            skin: 0.0,
            stop_at_penetration: true,
        }
    }
}

impl SceneQuery {
    /// The world origin that local `f32` coordinates are relative to.
    pub fn origin(&self) -> WorldPos {
        self.origin
    }

    /// The tick this snapshot was published at.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// How `body` moved in the step this snapshot follows, when it is a kinematic body that
    /// moved. Static bodies, dynamic bodies and kinematic bodies that kept still give `None`.
    pub fn body_move(&self, body: BodyHandle) -> Option<BodyMove> {
        self.moves.get(&body).copied()
    }

    pub fn collider_count(&self) -> usize {
        self.statics.len() + self.dynamics.len()
    }

    pub(crate) fn local(&self, p: WorldPos) -> Vector {
        v3(p.relative_to(self.origin))
    }

    pub(crate) fn world(&self, v: Vector) -> WorldPos {
        self.origin.offset(m3(v))
    }

    fn trees(&self) -> [&QueryTree; 2] {
        [&self.statics, &self.dynamics]
    }

    fn entry(&self, collider: ColliderHandle) -> Option<&QueryEntry> {
        self.trees().into_iter().find_map(|t| t.find(collider))
    }

    /// Body, layer, tag and pose of a collider in this snapshot.
    pub fn collider_info(&self, collider: ColliderHandle) -> Option<ColliderInfo> {
        self.entry(collider).map(|e| ColliderInfo {
            body: e.body,
            body_kind: e.kind,
            entity: e.entity,
            layer: e.layer,
            sensor: e.sensor,
            user_tag: e.user_tag,
            material: e.material,
            position: self.world(e.pose.translation),
            rotation: crate::convert::mquat(e.pose.rotation),
            min: self.world(e.aabb.mins),
            max: self.world(e.aabb.maxs),
        })
    }

    fn local_ray(&self, ray: &Ray) -> Option<(PRay, f32)> {
        let dir = ray.dir.normalize_or_zero();
        let finite = ray.origin.0.x.is_finite()
            && ray.origin.0.y.is_finite()
            && ray.origin.0.z.is_finite()
            && ray.max_dist.is_finite();
        if !finite || ray.max_dist < 0.0 || dir.length() < 0.5 {
            return None;
        }
        Some((PRay::new(self.local(ray.origin), v3(dir)), ray.max_dist))
    }

    fn ray_hit(&self, e: &QueryEntry, ray: &PRay, max: f32) -> Option<RayHit> {
        let hit = e.shape.cast_ray_and_get_normal(&e.pose, ray, max, true)?;
        // A mesh reports the triangle it hit; other shapes their face, edge or vertex.
        let (feature, material) = if e.shape.as_trimesh().is_some() {
            (hit.subshape, e.material_of(hit.subshape))
        } else {
            let feature = match hit.feature {
                FeatureId::Vertex(i) | FeatureId::Edge(i) | FeatureId::Face(i) => i,
                _ => 0,
            };
            (feature, e.material)
        };
        Some(RayHit {
            position: self.world(ray.point_at(hit.time_of_impact)),
            normal: m3(hit.normal),
            distance: hit.time_of_impact,
            body: e.body,
            collider: e.collider,
            entity: e.entity,
            material,
            feature,
            user_tag: e.user_tag,
        })
    }

    /// The closest hit along the ray. Ties go to the lower collider handle.
    pub fn raycast(&self, ray: &Ray, filter: &QueryFilter) -> Option<RayHit> {
        let (r, max) = self.local_ray(ray)?;
        let mut best: Option<RayHit> = None;
        for tree in self.trees() {
            for e in tree.by_ray(&r, max) {
                if !filter.passes(e) {
                    continue;
                }
                if let Some(hit) = self.ray_hit(e, &r, max) {
                    let better = match &best {
                        None => true,
                        Some(b) => {
                            (hit.distance, hit.collider.to_bits())
                                < (b.distance, b.collider.to_bits())
                        }
                    };
                    if better {
                        best = Some(hit);
                    }
                }
            }
        }
        best
    }

    /// Every hit along the ray, nearest first.
    pub fn raycast_all(&self, ray: &Ray, filter: &QueryFilter, out: &mut Vec<RayHit>) {
        out.clear();
        let Some((r, max)) = self.local_ray(ray) else {
            return;
        };
        for tree in self.trees() {
            for e in tree.by_ray(&r, max) {
                if filter.passes(e) {
                    out.extend(self.ray_hit(e, &r, max));
                }
            }
        }
        out.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.collider.cmp(&b.collider))
        });
    }

    /// Many rays at once on kernel jobs, `physics.batch_ray_bucket` rays per job. Results are
    /// written in input order and do not depend on the worker count. Slots past `rays.len()`
    /// are set to `None`.
    pub fn batch_raycast(
        &self,
        jobs: &JobSystem,
        rays: &[Ray],
        filter: &QueryFilter,
        out: &mut [Option<RayHit>],
    ) {
        let view = Arc::new(self.clone());
        let filter = *filter;
        let items: Vec<Ray> = rays.iter().copied().take(out.len()).collect();
        let results = jobs.for_each_chunk(items, self.batch_bucket.max(1), false, move |chunk| {
            chunk
                .iter()
                .map(|ray| view.raycast(ray, &filter))
                .collect::<Vec<_>>()
        });
        for (slot, value) in out
            .iter_mut()
            .zip(results.into_iter().map(Some).chain(std::iter::repeat(None)))
        {
            *slot = value.flatten();
        }
    }

    /// Sweeps every projectile along its whole move this tick and reports its first hit, or
    /// `None`. A ray (radius 0) or ball cast covers the full segment, so a thin wall stops a
    /// projectile at any speed. `out` is cleared and filled in input order; internally the batch
    /// runs in Morton order of the start points, for locality in the trees. Bad input (non-finite
    /// values, negative radius or dt) gives `None`. After the first batch of a size on a thread,
    /// this allocates nothing beyond `out`'s own growth.
    pub fn sweep_projectiles(
        &self,
        batch: &[Projectile],
        filter: &QueryFilter,
        out: &mut Vec<Option<SweepHit>>,
    ) {
        out.clear();
        out.resize(batch.len(), None);
        PROJECTILE_ORDER.with(|order| {
            let mut order = order.borrow_mut();
            order.clear();
            for (i, p) in batch.iter().enumerate() {
                let local = p.from.relative_to(self.origin);
                let cell = |v: f32| {
                    if v.is_finite() {
                        (v.clamp(-1_048_576.0, 1_048_575.0) + 1_048_576.0) as u32
                    } else {
                        0
                    }
                };
                order.push((
                    morton3(cell(local.x), cell(local.y), cell(local.z)),
                    i as u32,
                ));
            }
            order.sort_unstable();
            for &(_, i) in order.iter() {
                out[i as usize] = self.sweep_projectile(&batch[i as usize], filter);
            }
        });
    }

    /// One projectile of [`Self::sweep_projectiles`].
    pub fn sweep_projectile(&self, p: &Projectile, filter: &QueryFilter) -> Option<SweepHit> {
        let step = p.velocity * p.dt;
        let dist = step.length();
        let ok = p.radius.is_finite()
            && p.radius >= 0.0
            && p.dt.is_finite()
            && p.dt >= 0.0
            && dist.is_finite();
        if !ok || dist <= 0.0 {
            return None;
        }
        let dir = step * (1.0 / dist);
        if p.radius == 0.0 {
            let hit = self.raycast(&Ray::new(p.from, dir, dist), filter)?;
            return Some(SweepHit {
                position: hit.position,
                normal: hit.normal,
                distance: hit.distance,
                body: hit.body,
                collider: hit.collider,
                entity: hit.entity,
                material: hit.material,
                user_tag: hit.user_tag,
                penetrating: hit.distance <= 0.0,
            });
        }
        let ball = rapier3d::parry::shape::Ball::new(p.radius);
        let start = pose(p.from.relative_to(self.origin), Quat::IDENTITY);
        self.sweep_local(
            &ball,
            &start,
            v3(dir),
            dist,
            filter,
            SweepOptions::default(),
        )
    }

    /// Moves `shape` from `from` along `dir` up to `dist` and reports the first hit.
    pub fn sweep(
        &self,
        shape: &ShapeRef,
        from: WorldPos,
        rot: Quat,
        dir: Vec3,
        dist: f32,
        filter: &QueryFilter,
    ) -> Option<SweepHit> {
        let shape = crate::convert::shared_shape(shape).ok()?;
        self.sweep_shape(
            &*shape,
            from,
            rot,
            dir,
            dist,
            filter,
            SweepOptions::default(),
        )
        .ok()
        .flatten()
    }

    /// Like [`Self::sweep`] for a shape built once by the caller, with a skin distance.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sweep_shape(
        &self,
        shape: &dyn Shape,
        from: WorldPos,
        rotation: Quat,
        dir: Vec3,
        dist: f32,
        filter: &QueryFilter,
        options: SweepOptions,
    ) -> Result<Option<SweepHit>, PhysicsError> {
        let start = pose(from.relative_to(self.origin), rotation);
        Ok(self.sweep_local(shape, &start, v3(dir), dist, filter, options))
    }

    pub(crate) fn sweep_local(
        &self,
        shape: &dyn Shape,
        start: &Pose,
        dir: Vector,
        dist: f32,
        filter: &QueryFilter,
        options: SweepOptions,
    ) -> Option<SweepHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vector::ZERO || !dist.is_finite() || dist < 0.0 {
            return None;
        }
        let end = Pose::from_parts(start.translation + dir * dist, start.rotation);
        let swept = shape
            .compute_aabb(start)
            .merged(&shape.compute_aabb(&end))
            .loosened(options.skin + 1e-3);
        let opts = ShapeCastOptions {
            max_time_of_impact: dist,
            target_distance: options.skin,
            stop_at_penetration: options.stop_at_penetration,
            compute_impact_geometry_on_penetration: true,
        };
        let mut best: Option<(f32, ColliderHandle, SweepHit)> = None;
        for tree in self.trees() {
            for e in tree.by_aabb(&swept) {
                if !filter.passes(e) {
                    continue;
                }
                let Some(hit) = cast_pair(start, dir, shape, e, &opts, filter) else {
                    continue;
                };
                let better = match &best {
                    None => true,
                    Some((toi, c, _)) => (hit.toi, e.collider.to_bits()) < (*toi, c.to_bits()),
                };
                if !better {
                    continue;
                }
                best = Some((
                    hit.toi,
                    e.collider,
                    SweepHit {
                        position: self.world(hit.point),
                        normal: m3(hit.normal),
                        distance: hit.toi,
                        body: e.body,
                        collider: e.collider,
                        entity: e.entity,
                        material: e.material_of(hit.subshape),
                        user_tag: e.user_tag,
                        penetrating: hit.penetrating,
                    },
                ));
            }
        }
        best.map(|(_, _, hit)| hit)
    }

    /// Colliders that overlap `shape` at `at`, in collider-handle order.
    pub fn overlap(
        &self,
        shape: &ShapeRef,
        at: WorldPos,
        rot: Quat,
        filter: &QueryFilter,
        out: &mut Vec<OverlapHit>,
    ) {
        out.clear();
        let Ok(shape) = crate::convert::shared_shape(shape) else {
            return;
        };
        let p = pose(at.relative_to(self.origin), rot);
        self.overlap_local(&*shape, &p, filter, out);
    }

    pub(crate) fn overlap_local(
        &self,
        shape: &dyn Shape,
        at: &Pose,
        filter: &QueryFilter,
        out: &mut Vec<OverlapHit>,
    ) {
        out.clear();
        let aabb = shape.compute_aabb(at);
        for tree in self.trees() {
            for e in tree.by_aabb(&aabb) {
                if !filter.passes(e) {
                    continue;
                }
                let hit = pq::intersection_test(at, shape, &e.pose, &*e.shape);
                if hit.is_ok_and(|h| h.intersecting) {
                    out.push(OverlapHit {
                        body: e.body,
                        collider: e.collider,
                        entity: e.entity,
                        user_tag: e.user_tag,
                        sensor: e.sensor,
                    });
                }
            }
        }
        out.sort_by_key(|h| h.collider);
    }

    /// Penetration depth and push-out normal of `shape` against solids, deepest first.
    pub(crate) fn contacts_local(
        &self,
        shape: &dyn Shape,
        at: &Pose,
        prediction: f32,
        filter: &QueryFilter,
    ) -> Vec<(f32, Vector, ColliderHandle, PushSource)> {
        #[cfg(feature = "test-faults")]
        crate::faults::count_contact_query();
        let aabb = shape.compute_aabb(at).loosened(prediction);
        let mut out = Vec::new();
        for tree in self.trees() {
            for e in tree.by_aabb(&aabb) {
                if !filter.passes(e) {
                    continue;
                }
                if let Some((dist, n)) = contact_pair(at, shape, e, prediction, filter) {
                    let source = if e.character {
                        PushSource::Character
                    } else if e.kind == BodyKind::Kinematic {
                        PushSource::Mover
                    } else {
                        PushSource::Static
                    };
                    out.push((dist, n, e.collider, source));
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
        out
    }

    /// Every collider surface in the box `min`..`max` as triangles, relative to `origin`, in
    /// collider-handle order. Rounded shapes give a tessellation, compound shapes their parts,
    /// and meshes and height fields only the triangles whose bounds touch the box. Half-spaces,
    /// segments and polylines have no area and give nothing. Navigation bakes from this.
    pub fn triangles(
        &self,
        min: WorldPos,
        max: WorldPos,
        origin: WorldPos,
        filter: &QueryFilter,
        out: &mut Vec<ColliderTriangle>,
    ) {
        out.clear();
        let bounds = Aabb::new(self.local(min), self.local(max));
        let mut entries: Vec<&QueryEntry> = self
            .trees()
            .into_iter()
            .flat_map(|t| t.by_aabb(&bounds))
            .filter(|e| filter.passes(e))
            .collect();
        entries.sort_by_key(|e| e.collider);
        let shift = v3(self.origin.relative_to(origin));
        for e in entries {
            let mut index = 0u32;
            let mut push = |corners: [Vector; 3]| {
                let lo = corners[0].min(corners[1]).min(corners[2]);
                let hi = corners[0].max(corners[1]).max(corners[2]);
                let material = e.material_of(index);
                index += 1;
                if bounds.intersects(&Aabb::new(lo, hi)) {
                    out.push(ColliderTriangle {
                        collider: e.collider,
                        user_tag: e.user_tag,
                        material,
                        sensor: e.sensor,
                        corners: corners.map(|c| m3(c + shift)),
                    });
                }
            };
            shape_triangles(&*e.shape, &e.pose, &mut push);
        }
    }

    /// The nearest point on any collider within `max_dist` of `at`.
    pub fn closest_point(
        &self,
        at: WorldPos,
        max_dist: f32,
        filter: &QueryFilter,
    ) -> Option<PointHit> {
        if !max_dist.is_finite() || max_dist < 0.0 {
            return None;
        }
        let p = self.local(at);
        if !p.is_finite() {
            return None;
        }
        let aabb = Aabb::new(p, p).loosened(max_dist);
        let mut best: Option<PointHit> = None;
        for tree in self.trees() {
            for e in tree.by_aabb(&aabb) {
                if !filter.passes(e) {
                    continue;
                }
                let proj = e.shape.project_point(&e.pose, p, true);
                let distance = if proj.is_inside {
                    0.0
                } else {
                    proj.point.distance(p)
                };
                if distance > max_dist {
                    continue;
                }
                let better = match &best {
                    None => true,
                    Some(b) => {
                        (distance, e.collider.to_bits()) < (b.distance, b.collider.to_bits())
                    }
                };
                if better {
                    best = Some(PointHit {
                        position: self.world(proj.point),
                        distance,
                        body: e.body,
                        collider: e.collider,
                        entity: e.entity,
                        user_tag: e.user_tag,
                        inside: proj.is_inside,
                    });
                }
            }
        }
        best
    }
}
