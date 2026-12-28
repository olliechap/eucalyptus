//! Scene queries over an immutable snapshot of collider poses.
//!
//! [`crate::PhysicsWorld::query`] hands out an `Arc<SceneQuery>`. A snapshot is published after
//! every step and rebuilt on demand after bodies or colliders change, so queries work before the
//! first step and never see a half-finished step. Static colliders live in their own tree, which
//! is rebuilt only when statics change.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use euc_ecs::Entity;
use euc_kernel::JobSystem;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::partitioning::{Bvh, BvhBuildStrategy, BvhNode, TraversalAction};
use rapier3d::parry::query::{
    self as pq, PointQuery as _, Ray as PRay, RayCast as _, ShapeCastOptions, ShapeCastStatus,
};
use rapier3d::parry::shape::{Capsule, FeatureId, HeightField, Shape, SharedShape};

use crate::ball_cast::{cast_field_ray, cast_ray, entry_box, RayCast, RayTouch};
use crate::capsule_pair;
use crate::convert::{m3, pose, v3};
use crate::local_frame::{band::seam, probe};
use crate::types::{
    BodyHandle, BodyKind, CharacterContact, CharacterContacts, ColliderHandle, CollisionLayer,
    LayerMask, PhysicsError, PhysicsMaterialId, ShapeRef, StaticBatchId,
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
    /// Leave out everything on a body that is not static: whatever moves, or may (GAME-77). A camera that flies
    /// through a scene with this is stopped by the level and not by a car that drives over it.
    pub static_only: bool,
    /// Only this body's colliders, when set.
    pub only: Option<BodyHandle>,
    /// The query is a character's own ([`Self::as_character`]). `None`, the default, sees every character: a shot, a
    /// camera and an aim query hit pawns that walk through each other.
    pub character: Option<CharacterQuery>,
}

/// What a character's own queries know of it ([`QueryFilter::as_character`], PHYS-37).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterQuery {
    pub contacts: CharacterContacts,
    /// How far soft characters may push this one in one [`crate::move_and_slide`], all of them together, in metres.
    pub soft_push_m: f32,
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
            static_only: false,
            only: None,
            character: None,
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

    /// See [`Self::static_only`].
    pub fn static_only(mut self) -> Self {
        self.static_only = true;
        self
    }

    /// See [`Self::only`].
    pub fn only_body(mut self, body: BodyHandle) -> Self {
        self.only = Some(body);
        self
    }

    /// The query is made by a character that meets others by `contacts` (PHYS-37): it hits only the characters that are
    /// solid to it. A move also lets the soft ones push it, by up to `soft_push_m` for all of them together; give 0 to
    /// every move but one when a tick makes several.
    pub fn as_character(mut self, contacts: CharacterContacts, soft_push_m: f32) -> Self {
        self.character = Some(CharacterQuery {
            contacts,
            soft_push_m,
        });
        self
    }

    /// How the query's character meets `e`: solid for what is not a character, or when the query is not one's.
    pub(crate) fn contact_with(&self, e: &QueryEntry) -> CharacterContact {
        match &self.character {
            Some(own) if e.character => own.contacts.with(e.contacts),
            _ => CharacterContact::Solid,
        }
    }

    pub(crate) fn passes(&self, e: &QueryEntry) -> bool {
        self.passes_any_contact(e) && self.contact_with(e) == CharacterContact::Solid
    }

    /// [`Self::passes`] whatever the character policy says of the pair.
    fn passes_any_contact(&self, e: &QueryEntry) -> bool {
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
        if self.static_only && e.kind != BodyKind::Static {
            return false;
        }
        if self.only.is_some_and(|b| b != e.body) {
            return false;
        }
        !self.exclude.contains(&Some(e.body))
    }
}

/// A hit's [`RayHit::part`] off a static batch: a loose collider.
pub const NO_PART: u32 = u32::MAX;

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
    /// The static batch part hit (PHYS-06b), or [`NO_PART`].
    pub part: u32,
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
    /// The static batch part hit (PHYS-06b), or [`NO_PART`].
    pub part: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlapHit {
    pub body: BodyHandle,
    pub collider: ColliderHandle,
    pub entity: Option<Entity>,
    pub user_tag: u32,
    pub sensor: bool,
    /// The static batch part (PHYS-06b), or [`NO_PART`].
    pub part: u32,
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
    /// World-space bounding box corners. A height field's box is a little larger than its shape: 1 mm and
    /// 4e-7 of its largest coordinate on each side (PHYS-59).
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

/// Whether every ray meets a height field by the exact ray, not parry's (PHYS-58). Off only under
/// the `test-faults` switch that shows what parry finds.
fn exact_field_rays() -> bool {
    #[cfg(feature = "test-faults")]
    {
        !crate::faults::exact_field_rays_off()
    }
    #[cfg(not(feature = "test-faults"))]
    {
        true
    }
}

/// The core segment's distance below which `core_contact` hands over to parry's general path:
/// both are exact from 1e-3 m to 0.1 m, and the handover sits in the middle of that range.
pub(crate) const CORE_HANDOVER: f32 = 1e-2;

/// The core gap above which the core query is exact at faces, edges and corners alike (PHYS-29,
/// D29 and Amendment 3 of `reviews/phys29-plan-review.md`): three times the smallest gap at which
/// every measured row met PHYS-24's bars against an independent `f64` reference
/// (`ci-logs/phys29-m4-epsilon.log`: cuboids 0.5 m to 5 km, a hull at the 10 m cap, hulls in a
/// compound, both round forms, a mesh triangle's face, edge and corner, offsets 0 and 500 m,
/// tilts 0 to 60°, 24 yaws, predictions 0.04 and 0.1). Every row passes at 1e-3; the first to
/// miss below it is the hull at the 10 m cap, 0.11° to 0.18° at 5e-4. A composite whose nearest
/// part's core is at least this far takes its parts' core results (D28); PHYS-30 is to use the
/// same constant for single shapes (D30).
pub(crate) const CORE_EXACT_GAP: f32 = 3e-3;

/// The core gap below which `core_contact` hands a single flat-faced shape over to parry's
/// whole-capsule query (PHYS-30, D30 of `reviews/phys29-plan-review.md`, E1 of
/// `reviews/phys30-plan-review.md`): `CORE_EXACT_GAP`, where the core is exact at faces, edges
/// and corners. Between it and `CORE_HANDOVER` the whole-capsule query was 5° to 89° off at an
/// edge or corner (`ci-logs/phys29-m1-mechanism.log`). A composite's PHYS-24 path below
/// `CORE_EXACT_GAP` (D28) passes `CORE_HANDOVER` down itself, so the shipped build reads no
/// switch here: the threshold is carried, not looked up, on the cuboid's hot path.
/// `CORE_HANDOVER`, as before PHYS-30, under the `test-faults` switch `phys30`, and whenever
/// PHYS-29 is off (`rebases()`: the `phys24`, `clip` and `rebase` switches imply `phys30`).
pub(crate) fn single_handover() -> f32 {
    #[cfg(feature = "test-faults")]
    if crate::faults::exact_handover_off() || !crate::local_frame::composite::rebases() {
        return CORE_HANDOVER;
    }
    CORE_EXACT_GAP
}

/// Whether `core_contact` hands a deep contact against `shape` over to parry's general path.
/// The rule: shapes with flat faces hand over, and every other shape stays on the core.
/// - Flat-faced: a cuboid, a convex hull, their rounded forms, a triangle, a triangle mesh, a
///   height field and a half-space. Against a box or hull the whole capsule's query is exact
///   once it is nearly its radius deep, where the segment's is not (`ci-logs/phys24-deep-rows.md`).
/// - A compound hands over when every part does: parry's query runs part by part, and a cooked
///   compound is made of convex hulls.
/// - Everything else stays on the core, so a shape type parry adds later is on the safe side.
///   That covers a ball, a cylinder and a cone: there the core is exact until its segment is
///   inside, and the whole capsule's query is no better (a level cylinder is 90° off at every
///   depth on it; `ci-logs/phys24-round-inside.txt`).
pub(crate) fn hands_over(shape: &dyn Shape) -> bool {
    use rapier3d::parry::shape::TypedShape as T;
    match shape.as_typed_shape() {
        T::Cuboid(_)
        | T::RoundCuboid(_)
        | T::ConvexPolyhedron(_)
        | T::RoundConvexPolyhedron(_)
        | T::Triangle(_)
        | T::RoundTriangle(_)
        | T::TriMesh(_)
        | T::HeightField(_)
        | T::HalfSpace(_) => true,
        T::Compound(c) => c.shapes().iter().all(|(_, part)| hands_over(&**part)),
        _ => false,
    }
}

/// Whether the character capsule's contacts are computed on its core segment (PHYS-24). Off
/// only under the `test-faults` switch that restores parry's general path for pin proofs.
fn core_query() -> bool {
    #[cfg(feature = "test-faults")]
    {
        !crate::faults::core_query_off()
    }
    #[cfg(not(feature = "test-faults"))]
    {
        true
    }
}

/// A capsule at `at` against `shape2` at `pose2`, measured on the capsule's core segment with
/// its radius as a margin, as parry's own manifold path does for round shapes
/// (`contact_manifold_pfm_pfm`): the segment is queried with `prediction + radius` through
/// parry's normal dispatch, then the radius is taken off `dist` and `point1` is moved by it
/// along `normal1`, onto the capsule's surface. GJK distance on the segment stays exact until
/// the segment itself enters the shape; parry's query on the whole capsule runs EPA on a curved
/// difference at any overlap and can be up to 90° off at a near touch (PHYS-24). Once the
/// segment is within `single_handover()` (`CORE_EXACT_GAP`, PHYS-30) of the shape (the capsule
/// nearly its radius deep), the whole capsule's query is used instead for a shape with flat
/// faces (`hands_over`): against a box or hull it is exact there, and the segment's is not. In world
/// space: `normal2` points out of `shape2`, towards the capsule. `None` beyond `prediction`.
///
/// The segment and radius are the capsule's own fields, which are what parry's
/// `as_polygonal_feature_map` returns for a capsule (a test holds them equal); its result is a
/// feature map, not a `Shape`, so it cannot go through the dispatch itself.
pub(crate) fn core_contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    shape2: &dyn Shape,
    prediction: f32,
) -> Option<pq::Contact> {
    let ask = || core_contact_within(at, capsule, pose2, shape2, prediction, single_handover());
    HANDED_OVER.set(false);
    // PHYS-31: where the query hands a flat-faced shape over to the whole capsule (its core
    // under `CORE_EXACT_GAP`, or inside), the `f64` band (`local_frame::band`) answers; a shape
    // it does not cover keeps the query's own result. The test is the core's own distance at
    // the handover, not the result's, which can be 0.3 m off there. The first look stops at the
    // handover: parry's query on the whole capsule, which allocates, is made only for a shape the
    // band does not cover (PHYS-49).
    let banded = exact_band() && hands_over(shape2);
    let probed = banded && probe::probes();
    let looking = probed.then(probe::Probe::start);
    let c = ask();
    drop(looking);
    if !banded {
        return c;
    }
    let handed_over = HANDED_OVER.get();
    // A lone triangle's segment query can also find nothing a few 1e-5 m off its edge (GJK on
    // two flat shapes; `phys31_rows`): the band, which measures it in `f64`, takes it too.
    let lost = c.is_none() && shape2.as_triangle().is_some();
    // A core wholly under a height field is clear of it, so no handover happens, and the core's
    // own result points down, through the world: a height field's front is its top, so the band
    // takes any result that points under it.
    let under = shape2.as_heightfield().is_some()
        && c.is_some_and(|c| c.normal2.dot(pose2.rotation * Vector::Y) < 0.0);
    if (handed_over || lost || under)
        && let Some(band) =
            crate::local_frame::band::band_contact(at, capsule, pose2, shape2, prediction)
    {
        #[cfg(feature = "test-faults")]
        crate::faults::count_band();
        return band;
    }
    if probed && handed_over {
        ask()
    } else {
        c
    }
}

thread_local! {
    /// Set when a query handed a flat-faced shape over to the whole capsule's query (its core
    /// within the handover distance of a part), for [`core_contact`]'s PHYS-31 band.
    static HANDED_OVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Notes a handover to the whole capsule's query for [`core_contact`] (PHYS-31).
pub(crate) fn note_handover() {
    HANDED_OVER.set(true);
}

/// Whether PHYS-31's band runs below `CORE_EXACT_GAP`. Off only under the `test-faults` token
/// `phys31`, and whenever PHYS-30's handover or PHYS-29's rebase is off (`phys30`, `phys24`,
/// `clip`, `rebase`), so each older token still shows the values it pinned.
fn exact_band() -> bool {
    #[cfg(feature = "test-faults")]
    if crate::faults::band_off()
        || crate::faults::exact_handover_off()
        || !crate::local_frame::composite::rebases()
    {
        return false;
    }
    true
}

/// [`core_contact`] with a single shape's handover given: `single_handover()` from a caller,
/// `CORE_HANDOVER` on a composite's PHYS-24 path (D28, E1), and passed on unchanged to a round
/// shape's inner shape and a compound's parts.
fn core_contact_within(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    shape2: &dyn Shape,
    prediction: f32,
    handover: f32,
) -> Option<pq::Contact> {
    // The handover distance is absolute: a capsule of radius 1 cm or less would hand over at a
    // shallow overlap and bring back EPA at a near touch. Only the character capsule (0.33 m)
    // comes here (PR #443's review, ruling 2).
    debug_assert!(capsule.radius > 4.0 * CORE_HANDOVER, "{capsule:?}");
    // A round cuboid or round hull is its inner shape with the border added to the capsule's
    // radius: parry's segment query against the round shape itself can return no contact with
    // the segment 1e-4 m from it (PR #443's recheck, `within_the_handover_the_push_is_along_the_face`),
    // and the inner shape then takes the clip or the hull frame. The points go back to each
    // shape's own surface.
    if crate::local_frame::clips() {
        let inner = if let Some(s) = shape2.as_round_cuboid() {
            Some((&s.inner_shape as &dyn Shape, s.border_radius))
        } else {
            shape2
                .as_round_convex_polyhedron()
                .map(|s| (&s.inner_shape as &dyn Shape, s.border_radius))
        };
        if let Some((inner, border)) = inner {
            let grown = Capsule {
                segment: capsule.segment,
                radius: capsule.radius + border,
            };
            let mut c = core_contact_within(at, &grown, pose2, inner, prediction, handover)?;
            c.point1 -= c.normal1 * border;
            c.point2 += c.normal2 * border;
            return Some(c);
        }
    }
    // A cuboid, alone or as a compound's part, on a sub-box near the capsule, and a hull in its
    // own frame built in `f64` (PHYS-24's Addenda 2 and 3): far support points and a rounded
    // relative pose cost GJK accuracy in `f32`.
    if let Some(b) = shape2.as_cuboid()
        && crate::local_frame::clips()
    {
        return crate::local_frame::cuboid_contact(at, capsule, pose2, b, prediction, handover);
    }
    // A triangle mesh, height field or compound: part by part in a frame centred on the query
    // (PHYS-29). Each part's core result while the nearest part's core is at least
    // `CORE_EXACT_GAP` away; nearer than that, or with the segment inside a part, PHYS-24's
    // composite path unchanged, with no rebase (D28). PHYS-24's whole-capsule query is wrong at
    // a part's edges and corners within its 1 cm band (`ci-logs/phys29-m1-mechanism.log`), and
    // the core is exact above `CORE_EXACT_GAP` there; below it the core can go through at a
    // shared vertex, so the composite keeps PHYS-24's result there (owned by PHYS-31).
    if crate::local_frame::composite::hands_over_by_composite() {
        if let Some(c) = crate::local_frame::composite_contact(
            at,
            capsule,
            pose2,
            shape2,
            prediction,
            f32::NEG_INFINITY,
        ) {
            return match c {
                Some(c) if c.dist + capsule.radius < CORE_EXACT_GAP => {
                    if probe::probing() {
                        return probe::noted();
                    }
                    crate::local_frame::composite::as_pr1(|| {
                        core_contact_within(at, capsule, pose2, shape2, prediction, CORE_HANDOVER)
                    })
                }
                c => c,
            };
        }
    } else if let Some(c) =
        crate::local_frame::composite_contact(at, capsule, pose2, shape2, prediction, CORE_HANDOVER)
    {
        return c;
    }
    if crate::local_frame::rebases(shape2) {
        return crate::local_frame::hull_contact(at, capsule, pose2, shape2, prediction, handover);
    }
    if let Some(parts) = shape2.as_compound()
        && crate::local_frame::clips()
        && parts
            .shapes()
            .iter()
            .any(|(_, s)| s.as_cuboid().is_some() || crate::local_frame::rebases(&**s))
    {
        // Part by part, the nearest contact; in part order on a tie, reporting the part's index
        // as `subshape2`, as parry's compound query does. A part whose bounds (the compound's
        // own, in its frame) miss the segment's, loosened by the radius, the prediction and a
        // millimetre for the frame change's rounding, cannot be within the prediction and is
        // skipped (PR #443's review, F4).
        let reach = capsule.radius + prediction + 1e-3;
        let to_local = pose2.inverse() * *at;
        let (a, b) = (to_local * capsule.segment.a, to_local * capsule.segment.b);
        let (lo, hi) = (
            a.min(b) - Vector::splat(reach),
            a.max(b) + Vector::splat(reach),
        );
        let mut best: Option<pq::Contact> = None;
        for (i, ((part_pose, part), bounds)) in parts.shapes().iter().zip(parts.aabbs()).enumerate()
        {
            if bounds.mins.cmpgt(hi).any() || bounds.maxs.cmplt(lo).any() {
                continue;
            }
            let pose = *pose2 * *part_pose;
            if let Some(c) = core_contact_within(at, capsule, &pose, &**part, prediction, handover)
                && best.is_none_or(|b| c.dist < b.dist)
            {
                best = Some(pq::Contact {
                    subshape2: i as u32,
                    ..c
                });
            }
        }
        return best;
    }
    let r = capsule.radius;
    let mut c = match probe::contact(at, &capsule.segment, pose2, shape2, prediction + r) {
        Ok(c) => c?,
        Err(probe::Overlap) => return probe::noted(),
    };
    // The capsule overlapping a cylinder whose axis is parallel to it (a level pawn and an
    // upright pillar): neither the segment's query nor the whole capsule's finds the shorter
    // way out once the segment is deep, and the exact answer is closed-form at any overlap
    // (PHYS-26).
    if c.dist < r
        && parallel_cylinders()
        && let Some(cyl) = shape2.as_cylinder()
        && let Some(exact) = parallel_cylinder_contact(at, capsule, pose2, cyl)
    {
        return Some(exact);
    }
    #[cfg(feature = "test-faults")]
    if c.dist < r {
        // The whole capsule overlaps: the general path reached EPA here.
        crate::faults::count_old_epa();
    }
    if c.dist < handover && hands_over(shape2) {
        if probe::probing() {
            return probe::noted();
        }
        note_handover();
        #[cfg(feature = "test-faults")]
        crate::faults::count_handover();
        // The segment is inside the shape, or within `CORE_EXACT_GAP` of it: GJK on the segment loses its
        // normal as it reaches the face (17.6° off 1e-5 m short of it) and EPA on the segment
        // against a polytope can push through the face (23 of 216 against a hull at 0.8 m),
        // where parry's general path on the whole capsule, overlapping by nearly its radius, is
        // exact (`ci-logs/phys24-deep-rows.md`, `phys24-handover-scan.txt`). A fixed
        // comparison on the core's own signed distance, with no band to flicker in.
        return counted(pq::contact(at, capsule, pose2, shape2, prediction))?;
    }
    c.dist -= r;
    c.point1 += c.normal1 * r;
    Some(c)
}

/// Whether a capsule overlapping a parallel cylinder takes the closed form (PHYS-26). Off only
/// under the `test-faults` switch that restores the core's segment query for pin proofs.
fn parallel_cylinders() -> bool {
    #[cfg(feature = "test-faults")]
    {
        !crate::faults::parallel_cylinder_off()
    }
    #[cfg(not(feature = "test-faults"))]
    {
        true
    }
}

/// A capsule at `at` against a cylinder at `pose2` whose axis is parallel to the capsule's
/// segment (within 1e-6 of the cosine), exactly; `None` when the axes are not parallel
/// (PHYS-26).
///
/// With parallel axes the two shapes' Minkowski difference is a cylinder of the cylinder's radius
/// and half-height plus the segment's half-length, grown by the capsule's radius, so the capsule
/// overlaps exactly when the offset between their centres lies inside it. Inside that inner
/// cylinder the shorter way out is sideways (along the line between the two axes) or along the
/// axis, whichever is shallower; in its rounded rim it is from the nearest point of the inner
/// cylinder. In world space, as [`core_contact`]: `normal2` points out of the cylinder.
fn parallel_cylinder_contact(
    at: &Pose,
    capsule: &Capsule,
    pose2: &Pose,
    cyl: &rapier3d::parry::shape::Cylinder,
) -> Option<pq::Contact> {
    let (a, b) = (*at * capsule.segment.a, *at * capsule.segment.b);
    let along = b - a;
    let len = along.length();
    let up = pose2.rotation * Vector::Y;
    if len > 0.0 && along.dot(up).abs() < len * (1.0 - 1e-6) {
        return None;
    }
    let centre = (a + b) * 0.5;
    let offset = centre - pose2.translation;
    let h = offset.dot(up);
    let side = offset - up * h;
    let d = side.length();
    // On the axis any side is as short: the cylinder's own +X, so the answer is deterministic.
    let n_side = if d > 1e-6 {
        side / d
    } else {
        pose2.rotation * Vector::X
    };
    let (radius, half) = (cyl.radius, cyl.half_height + len * 0.5);
    let n_up = if h >= 0.0 { up } else { -up };
    let (excess_side, excess_up) = (d - radius, h.abs() - half);
    let (normal, depth) = if excess_side <= 0.0 && excess_up <= 0.0 {
        if -excess_side <= -excess_up {
            (n_side, capsule.radius - excess_side)
        } else {
            (n_up, capsule.radius - excess_up)
        }
    } else {
        let (s, u) = (excess_side.max(0.0), excess_up.max(0.0));
        let gap = (s * s + u * u).sqrt();
        ((n_side * s + n_up * u) / gap, capsule.radius - gap)
    };
    // The cylinder's surface point nearest the capsule's axis, and the capsule's deepest point
    // a depth behind it along the normal.
    let point2 = pose2.translation
        + n_side * d.min(cyl.radius)
        + up * h.clamp(-cyl.half_height, cyl.half_height);
    let point2 = if normal == n_up {
        pose2.translation + n_side * d.min(cyl.radius) + n_up * cyl.half_height
    } else if normal == n_side {
        pose2.translation + n_side * cyl.radius + up * h.clamp(-cyl.half_height, cyl.half_height)
    } else {
        point2
    };
    Some(pq::Contact {
        point1: point2 - normal * depth,
        point2,
        normal1: -normal,
        normal2: normal,
        dist: -depth,
        subshape1: 0,
        subshape2: 0,
    })
}

/// Orders a query against a collider for two capsules whose segments meet: the query is first
/// when its own body (the filter's first excluded body) has the lower handle, or it has none.
/// The two are then pushed apart along `+X` and `-X` (PHYS-22, C4).
pub(crate) fn query_first(filter: &QueryFilter, other: BodyHandle) -> bool {
    filter.exclude[0].is_none_or(|own| own.to_bits() < other.to_bits())
}

/// `shape` at `at` against one collider: the surface distance and the unit push-out normal,
/// out of the collider towards the shape, or `None` beyond `prediction`. Three paths, in this
/// order: two capsules are measured from their segments, since parry's general path is wrong
/// for level pawns (PHYS-22); a capsule against anything else on its core segment
/// (`core_contact`, PHYS-24); any other shape (a ball) through parry unchanged.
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
    // The character capsule against anything that is not a capsule: on its core (PHYS-24).
    if core_query()
        && let Some(c1) = shape.as_capsule()
        && e.shape.as_capsule().is_none()
    {
        return core_contact(at, c1, &e.pose, &*e.shape, prediction)
            .map(|c| (c.dist, c.normal2.normalize_or_zero()));
    }
    // In world space; normal2 points out of the obstacle, towards the shape.
    counted(pq::contact(at, shape, &e.pose, &*e.shape, prediction))
        .flatten()
        .map(|c| (c.dist, c.normal2.normalize_or_zero()))
}

/// Pair queries parry refused (`Unsupported`) since the process started: see [`query_errors`].
static QUERY_ERRORS: AtomicU64 = AtomicU64::new(0);

/// How many pair queries parry has refused in this process (PHYS-28). A refused overlap test is
/// reported as an overlap; a refused contact or cast as no contact or no hit, as before, since
/// none is known to happen. Each is logged, the first and then at every power of two. A
/// diagnostic only: it is in no state hash and changes nothing a tick computes.
pub fn query_errors() -> u64 {
    QUERY_ERRORS.load(Ordering::Relaxed)
}

/// `result`'s value, or `None` after counting and logging its error.
pub(crate) fn counted<T>(result: Result<T, pq::Unsupported>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(_) => {
            let n = QUERY_ERRORS.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_power_of_two() {
                tracing::warn!("physics: parry refused a pair query as unsupported ({n} so far)");
            }
            None
        }
    }
}

/// Whether `shape` at `at` overlaps `shape2` at `pose2` (PHYS-28). A height field is tested
/// triangle by triangle under the shape's bounds, since parry has no test of a capsule, box,
/// hull or cylinder against one. A test parry refuses counts as an overlap, never a miss: the
/// step-up probe then reads the spot as blocked, the safe side.
fn overlaps(at: &Pose, shape: &dyn Shape, pose2: &Pose, shape2: &dyn Shape) -> bool {
    if let Some(field) = shape2.as_heightfield() {
        let local = shape.compute_aabb(&(pose2.inverse() * *at));
        let mut hit = false;
        field.map_elements_in_local_aabb(&local, &mut |_, triangle| {
            hit = hit || overlaps(at, shape, pose2, triangle);
        });
        return hit;
    }
    counted(pq::intersection_test(at, shape, pose2, shape2)).is_none_or(|i| i.intersecting)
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
    let hit = counted(pq::cast_shapes(
        start,
        dir,
        shape,
        &e.pose,
        Vector::ZERO,
        &*e.shape,
        *opts,
    ))??;
    Some(PairHit {
        toi: hit.time_of_impact,
        normal: (e.pose.rotation * hit.normal2).normalize_or_zero(),
        point: e.pose * hit.witness2,
        subshape: match e.shape.as_heightfield() {
            Some(field) if e.triangle_materials.is_some() => field_triangle(field, hit.witness2),
            _ => hit.subshape2,
        },
        penetrating: hit.status == ShapeCastStatus::PenetratingOrWithinTargetDist,
    })
}

/// The number of the triangle of `field` nearest to `point`, a point on it in its own frame, the
/// lowest on a tie: parry's sweep against a height field does not say which triangle it met.
fn field_triangle(field: &HeightField, point: Vector) -> u32 {
    let mut best: Option<(f32, u32)> = None;
    let near = Aabb::new(point, point).loosened(0.01);
    field.map_elements_in_local_aabb(&near, &mut |number, triangle| {
        let gap = triangle.distance_to_local_point(point, true);
        if best.is_none_or(|b| (gap, number) < b) {
            best = Some((gap, number));
        }
    });
    best.map_or_else(
        || {
            let (row, col) = field.closest_cell_at_point(point);
            (col * field.nrows() + row) as u32
        },
        |(_, number)| number,
    )
}

/// Calls `push` with every triangle of `shape` placed at `pose`, in the shape's own order, and its
/// number: its place in that order, but the backend's own number for a height field, whose holes
/// leave gaps.
fn shape_triangles(shape: &dyn Shape, pose: &Pose, push: &mut dyn FnMut(u32, [Vector; 3])) {
    let mut index = 0u32;
    let mut next = |corners: [Vector; 3]| {
        push(index, corners);
        index += 1;
    };
    use rapier3d::parry::shape::TypedShape as T;
    let mut mesh = |(vertices, indices): (Vec<Vector>, Vec<[u32; 3]>)| {
        for [a, b, c] in indices {
            let at = |i: u32| pose.transform_point(vertices[i as usize]);
            next([at(a), at(b), at(c)]);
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
        T::Triangle(t) => next([
            pose.transform_point(t.a),
            pose.transform_point(t.b),
            pose.transform_point(t.c),
        ]),
        T::RoundTriangle(t) => {
            let t = &t.inner_shape;
            next([
                pose.transform_point(t.a),
                pose.transform_point(t.b),
                pose.transform_point(t.c),
            ]);
        }
        T::TriMesh(s) => {
            for t in s.triangles() {
                next([
                    pose.transform_point(t.a),
                    pose.transform_point(t.b),
                    pose.transform_point(t.c),
                ]);
            }
        }
        T::HeightField(s) => {
            let (rows, cols) = (s.nrows(), s.ncols());
            for cell in 0..rows * cols {
                let (first, second) = s.triangles_at(cell % rows, cell / rows);
                for (t, number) in [(first, cell), (second, cell + rows * cols)] {
                    if let Some(t) = t {
                        let at = |p: Vector| pose.transform_point(p);
                        push(number as u32, [at(t.a), at(t.b), at(t.c)]);
                    }
                }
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
    /// Another character's that is soft to this one (PHYS-37).
    Soft,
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
    /// A mesh's materials by triangle, or a height field's by cell (TERR-03).
    pub triangle_materials: Option<Arc<[PhysicsMaterialId]>>,
    /// Recorded for rewind (`ColliderDesc::hit_relevant`).
    pub hit_relevant: bool,
    /// A character's own collider (`ColliderDesc::character`).
    pub character: bool,
    pub contacts: CharacterContacts,
    /// The part of a static batch this is (PHYS-06b), or [`NO_PART`] for a loose collider.
    pub part: u32,
}

impl QueryEntry {
    /// The material of triangle `index`, or the collider's. A height field has two triangles to
    /// a cell, and a back face to each, all numbered so that the remainder is the cell.
    pub(crate) fn material_of(&self, index: u32) -> PhysicsMaterialId {
        match &self.triangle_materials {
            Some(cells) if !cells.is_empty() && self.shape.as_heightfield().is_some() => {
                cells[index as usize % cells.len()]
            }
            Some(t) => t.get(index as usize).copied().unwrap_or(self.material),
            _ => self.material,
        }
    }
}

/// The material of a ray's hit on triangle `index` of a shape that is not a mesh: only a height
/// field has more than one.
fn field_material(e: &QueryEntry, index: u32) -> PhysicsMaterialId {
    if e.shape.as_heightfield().is_some() {
        e.material_of(index)
    } else {
        e.material
    }
}

pub(crate) struct QueryTree {
    entries: Vec<QueryEntry>,
    bvh: Option<Arc<Bvh>>,
    /// A world's statics with batches (PHYS-06b): the loose statics' tree and one prebuilt tree
    /// per static batch under a top-level tree of their bounds. Never nested.
    layered: Option<Layered>,
    /// A rewound view's hitboxes and removed cover, posed when a query reaches them (PHYS-19).
    rewound: Option<crate::rewind::RewoundEntries>,
    /// A rewound view's statics: the live static tree less the colliders changed after the view
    /// time, sorted (PHYS-20).
    masked: Option<(Arc<QueryTree>, Vec<ColliderHandle>)>,
    /// A plain tree less the entries taken out of it (PHYS-13a), whose hierarchy this tree
    /// shares in `bvh`; `entries` is empty.
    pruned: Option<Pruned>,
    /// A few entries without a hierarchy, each looked at by every query: the mover's view at a seam, filled
    /// again for each move in the room it has ([`Self::refill`], PHYS-52).
    is_flat: bool,
}

/// The plain tree a pruned tree shows, and a bit per entry that is gone from it.
struct Pruned {
    base: Arc<QueryTree>,
    gone: Vec<u64>,
    count: usize,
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

/// PHYS-39: parry's BVH leaf test, as `Bvh::intersect_aabb` makes it on a leaf built from a
/// box: every axis's minimum at or under the other's maximum and its maximum at or over the
/// other's minimum (a NaN fails it).
pub(crate) fn aabb_meets(a: &Aabb, b: &Aabb) -> bool {
    (0..3).all(|k| a.mins[k] <= b.maxs[k] && a.maxs[k] >= b.mins[k])
}

impl QueryTree {
    /// An empty flat tree.
    pub(crate) fn flat() -> Self {
        Self {
            entries: Vec::new(),
            bvh: None,
            layered: None,
            rewound: None,
            masked: None,
            pruned: None,
            is_flat: true,
        }
    }

    /// Puts what `fill` pushes in place of a flat tree's entries. Allocates only for more than it held before.
    pub(crate) fn refill(&mut self, fill: impl FnOnce(&mut Vec<QueryEntry>)) {
        debug_assert!(self.is_flat);
        self.entries.clear();
        fill(&mut self.entries);
        // The stable sort would allocate.
        self.entries.sort_unstable_by_key(|e| e.collider);
        debug_assert!(
            self.entries
                .windows(2)
                .all(|e| e[0].collider != e[1].collider),
            "a collider is in one region, so their order is the only one"
        );
    }

    /// A flat tree's entries; none of another's.
    fn flat_entries(&self) -> &[QueryEntry] {
        if self.is_flat {
            &self.entries
        } else {
            &[]
        }
    }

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
        count_leaves(entries.len());
        Self {
            entries,
            bvh,
            layered: None,
            rewound: None,
            masked: None,
            pruned: None,
            is_flat: false,
        }
    }

    /// The entries the tree's hierarchy names, gone ones included, and what says which are gone.
    fn stored(&self) -> (&[QueryEntry], Option<&Pruned>) {
        match &self.pruned {
            None => (&self.entries, None),
            Some(p) => (&p.base.entries, Some(p)),
        }
    }

    /// Entry `i` of the tree's own hierarchy, unless it is gone.
    #[inline]
    fn entry(&self, i: u32) -> Option<&QueryEntry> {
        match &self.pruned {
            None => self.entries.get(i as usize),
            Some(p) => {
                let gone = p.gone[i as usize / 64] >> (i % 64) & 1 == 1;
                (!gone).then(|| p.base.entries.get(i as usize)).flatten()
            }
        }
    }

    /// This tree's own live entries, in handle order.
    pub(crate) fn live(&self) -> impl Iterator<Item = &QueryEntry> + '_ {
        (0..self.stored().0.len() as u32).filter_map(|i| self.entry(i))
    }

    /// A plain or pruned tree without `colliders` (PHYS-13a): one bit per entry is copied and
    /// the hierarchy is shared, so it costs far less than a new tree. With `rebuild`, a tree
    /// that has lost more than half its entries is built again without them.
    pub(crate) fn without(self: &Arc<Self>, colliders: &[ColliderHandle], rebuild: bool) -> Self {
        let (base, mut gone, mut count) = match &self.pruned {
            None => (self, vec![0; self.entries.len().div_ceil(64)], 0),
            Some(p) => (&p.base, p.gone.clone(), p.count),
        };
        for c in colliders {
            if let Ok(i) = base.entries.binary_search_by_key(c, |e| e.collider)
                && gone[i / 64] >> (i % 64) & 1 == 0
            {
                gone[i / 64] |= 1 << (i % 64);
                count += 1;
            }
        }
        let pruned = Self {
            entries: Vec::new(),
            bvh: base.bvh.clone(),
            layered: None,
            rewound: None,
            masked: None,
            pruned: Some(Pruned {
                base: Arc::clone(base),
                gone,
                count,
            }),
            is_flat: false,
        };
        if rebuild && count * 2 > base.entries.len() {
            return Self::new(pruned.live().cloned().collect());
        }
        pruned
    }

    /// `base`, a plain tree, without the colliders in `hidden` (sorted).
    pub(crate) fn masked(base: Arc<QueryTree>, hidden: Vec<ColliderHandle>) -> Self {
        Self {
            entries: Vec::new(),
            bvh: None,
            layered: None,
            rewound: None,
            masked: Some((base, hidden)),
            pruned: None,
            is_flat: false,
        }
    }

    /// The loose statics' tree with the batches' layer (PHYS-06b). Costs nothing in the count
    /// of batches or their parts: the layer is shared.
    pub(crate) fn layered(loose: Arc<QueryTree>, batches: Arc<BatchLayer>) -> Self {
        Self {
            entries: Vec::new(),
            bvh: None,
            layered: Some(Layered { loose, batches }),
            rewound: None,
            masked: None,
            pruned: None,
            is_flat: false,
        }
    }

    /// The loose statics' tree under a layered tree.
    pub(crate) fn layers(&self) -> Option<&QueryTree> {
        self.layered.as_ref().map(|l| &*l.loose)
    }

    /// The batch trees whose bounds the ray enters within `max`.
    pub(crate) fn batches_on_ray<'a>(
        &'a self,
        ray: &'a PRay,
        max: f32,
    ) -> impl Iterator<Item = &'a QueryTree> + 'a {
        self.layered
            .iter()
            .flat_map(move |l| l.batches.on_ray(ray, max))
    }

    /// This plain tree with every entry moved by `shift` (a batch put into a world whose origin
    /// is not the frame it was prepared in).
    pub(crate) fn shifted(&self, shift: Vector) -> Self {
        let entries = self
            .entries
            .iter()
            .map(|e| {
                let mut e = e.clone();
                e.pose.translation += shift;
                e.aabb = entry_box(&*e.shape, &e.pose);
                e
            })
            .collect();
        Self::new(entries)
    }

    /// About how many bytes a plain tree holds: its entries and its hierarchy.
    pub(crate) fn memory_bytes(&self) -> usize {
        self.entries.len() * (std::mem::size_of::<QueryEntry>() + 2 * 64)
    }

    /// The box around every entry; `None` when the tree is empty. A masked tree gives its base's
    /// box and a rewound one the box of its whole interval and cover, both at least as large.
    pub(crate) fn bounds(&self) -> Option<Aabb> {
        match (&self.rewound, &self.masked) {
            (Some(r), _) => r.bounds(),
            (None, Some((base, _))) => base.bounds(),
            (None, None) => {
                let flat = self.flat_entries().iter().map(|e| e.aabb);
                let own = self.bvh.as_ref().map(|b| b.root_aabb());
                let own = own.or(flat.reduce(|a, b| a.merged(&b)));
                let layered = self
                    .layered
                    .as_ref()
                    .and_then(|l| merge(l.loose.bounds(), l.batches.bounds()));
                merge(own, layered)
            }
        }
    }

    /// Whether this tree hides `collider` from the tree it masks.
    fn hides(hidden: &[ColliderHandle], collider: ColliderHandle) -> bool {
        hidden.binary_search(&collider).is_ok()
    }

    /// The tree's own entries in `aabb`, not its layers'.
    fn own_by_aabb<'a>(&'a self, aabb: &'a Aabb) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        self.bvh
            .iter()
            .flat_map(move |bvh| bvh.intersect_aabb(aabb))
            .filter_map(move |i| self.entry(i))
            .chain(
                self.flat_entries()
                    .iter()
                    .filter(|e| aabb_meets(&e.aabb, aabb)),
            )
    }

    fn own_by_ray<'a>(
        &'a self,
        ray: &'a PRay,
        max: f32,
    ) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        self.bvh
            .iter()
            .flat_map(move |bvh| bvh.leaves(move |node| node.cast_ray(ray, max) <= max))
            .filter_map(move |i| self.entry(i))
            .chain(
                self.flat_entries()
                    .iter()
                    .filter(move |e| BvhNode::leaf(e.aabb, 0).cast_ray(ray, max) <= max),
            )
    }

    /// A plain or layered tree's entries in `aabb`: its own, then the loose statics', then each
    /// batch's whose bounds meet `aabb`.
    fn plain_by_aabb<'a>(&'a self, aabb: &'a Aabb) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        let layers = self.layered.iter().flat_map(move |l| {
            let batches = l
                .batches
                .in_aabb(aabb)
                .flat_map(move |b| b.own_by_aabb(aabb));
            l.loose.own_by_aabb(aabb).chain(batches)
        });
        self.own_by_aabb(aabb).chain(layers)
    }

    fn plain_by_ray<'a>(
        &'a self,
        ray: &'a PRay,
        max: f32,
    ) -> impl Iterator<Item = &'a QueryEntry> + 'a {
        let layers = self.layered.iter().flat_map(move |l| {
            let batches = self
                .batches_on_ray(ray, max)
                .flat_map(move |b| b.own_by_ray(ray, max));
            l.loose.own_by_ray(ray, max).chain(batches)
        });
        self.own_by_ray(ray, max).chain(layers)
    }

    /// A rewound view's tree: its entries are posed only when a query reaches them.
    pub(crate) fn rewound(entries: crate::rewind::RewoundEntries) -> Self {
        Self {
            entries: Vec::new(),
            bvh: None,
            layered: None,
            rewound: Some(entries),
            masked: None,
            pruned: None,
            is_flat: false,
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

    /// PHYS-39: every entry [`Self::by_aabb`] would give for `aabb`, pushed onto `out` with the
    /// tree's own lifetime, for the mover's per-call cache; `false`, with nothing pushed, on a
    /// rewound tree, whose entries are posed as a query reaches them. On a plain or masked tree
    /// the BVH's leaves are the entries' own boxes, so `by_aabb` gives exactly the entries whose
    /// `aabb` meets the query's on every axis, bounds included ([`aabb_meets`]), less the hidden
    /// ones.
    pub(crate) fn collect_by_aabb<'a>(
        &'a self,
        aabb: &Aabb,
        out: &mut Vec<&'a QueryEntry>,
    ) -> bool {
        if self.rewound.is_some() {
            return false;
        }
        let (tree, hidden): (&'a QueryTree, &'a [ColliderHandle]) = match &self.masked {
            Some((base, hidden)) => (&**base, hidden),
            None => (self, &[]),
        };
        if tree.rewound.is_some() || tree.masked.is_some() {
            return false;
        }
        let mut own = |t: &'a QueryTree| {
            // Never masked: a view of the past at a seam is posed when it is merged.
            out.extend(
                t.flat_entries()
                    .iter()
                    .filter(|e| aabb_meets(&e.aabb, aabb)),
            );
            if let Some(bvh) = &t.bvh {
                for i in bvh.intersect_aabb(aabb) {
                    if let Some(e) = t.entry(i)
                        && !Self::hides(hidden, e.collider)
                    {
                        out.push(e);
                    }
                }
            }
        };
        own(tree);
        if let Some(l) = &tree.layered {
            own(&l.loose);
            l.batches.each_in_aabb(aabb, own);
        }
        true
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

    /// A plain tree's hierarchy (`None` inside when it is empty), or `None` for a rewound or
    /// masked tree, whose entries only [`Self::by_ray`] and [`Self::by_aabb`] reach.
    pub(crate) fn plain_bvh(&self) -> Option<Option<&Bvh>> {
        match (&self.rewound, &self.masked, &self.layered) {
            (None, None, None) if !self.is_flat => Some(self.bvh.as_deref()),
            _ => None,
        }
    }

    /// The entry of `collider`, if the tree holds it.
    pub(crate) fn find(&self, collider: ColliderHandle) -> Option<&QueryEntry> {
        if let Some((base, hidden)) = &self.masked {
            return base
                .find(collider)
                .filter(|_| !Self::hides(hidden, collider));
        }
        if let Some(r) = &self.rewound {
            return r.find(collider);
        }
        fn own(t: &QueryTree, collider: ColliderHandle) -> Option<&QueryEntry> {
            let i = t
                .stored()
                .0
                .binary_search_by_key(&collider, |e| e.collider)
                .ok()?;
            t.entry(i as u32)
        }
        if let Some(e) = own(self, collider) {
            return Some(e);
        }
        let l = self.layered.as_ref()?;
        // A batch's parts share their handles' index, so it finds the batch.
        own(&l.loose, collider).or_else(|| {
            l.batches
                .with_index(collider.index())
                .find_map(|b| own(b, collider))
        })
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
            None => {
                let (own, pruned) = self.stored();
                own.len() - pruned.map_or(0, |p| p.count)
                    + self
                        .layered
                        .as_ref()
                        .map_or(0, |l| l.loose.len() + l.batches.parts())
            }
        }
    }
}

/// [`QueryTree::layered`]'s layers.
struct Layered {
    loose: Arc<QueryTree>,
    batches: Arc<BatchLayer>,
}

/// What a leaf of a [`BatchLayer`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LeafKey {
    /// A static batch (PHYS-06b).
    Batch(StaticBatchId),
    /// Loose static colliders with a tree of their own (PHYS-13a), by the world's number for it.
    Group(u32),
}

/// A world's static batches' trees, and its static groups' (PHYS-13a), under one top-level tree
/// over their bounds (PHYS-06b). A world keeps it between queries and adds or takes away one
/// leaf per batch, so an insert builds no tree over the other batches or over any batch's parts.
#[derive(Clone, Default)]
pub(crate) struct BatchLayer {
    /// By leaf; a removed batch's leaf is reused, last freed first.
    trees: Vec<Option<Arc<QueryTree>>>,
    free: Vec<u32>,
    top: Bvh,
    leaves: BTreeMap<LeafKey, u32>,
    /// The handle indices in each leaf with the leaf: a batch's one, which its parts share, and
    /// every collider's of a group.
    by_index: BTreeSet<(u32, u32)>,
    parts: usize,
    /// The world's batch epoch this layer shows.
    pub epoch: u64,
}

impl BatchLayer {
    /// The handle indices to find `tree`'s entries by.
    fn indices(key: LeafKey, tree: &QueryTree) -> impl Iterator<Item = u32> + '_ {
        let most = match key {
            LeafKey::Batch(_) => 1,
            LeafKey::Group(_) => usize::MAX,
        };
        tree.stored()
            .0
            .iter()
            .take(most)
            .map(|e| e.collider.index())
    }

    /// Adds a tree as one leaf.
    pub(crate) fn insert(&mut self, key: LeafKey, tree: Arc<QueryTree>) {
        let aabb = tree
            .bounds()
            .unwrap_or_else(|| Aabb::new(Vector::ZERO, Vector::ZERO));
        self.parts += tree.len();
        let leaf = self.free.pop().unwrap_or(self.trees.len() as u32);
        self.by_index
            .extend(Self::indices(key, &tree).map(|i| (i, leaf)));
        if leaf as usize == self.trees.len() {
            self.trees.push(Some(tree));
        } else {
            self.trees[leaf as usize] = Some(tree);
        }
        self.top.insert(aabb, leaf);
        count_leaves(1);
        self.leaves.insert(key, leaf);
    }

    /// Takes a leaf away.
    pub(crate) fn remove(&mut self, key: LeafKey) {
        let Some(leaf) = self.leaves.remove(&key) else {
            return;
        };
        let Some(tree) = self.trees.get_mut(leaf as usize).and_then(Option::take) else {
            return;
        };
        self.parts -= tree.len();
        self.top.remove(leaf);
        self.free.push(leaf);
        for i in Self::indices(key, &tree) {
            self.by_index.remove(&(i, leaf));
        }
    }

    /// Puts `tree`, the leaf's own tree [`QueryTree::without`] some entries, in the place of the
    /// leaf's. One built again gets a leaf of its own size.
    pub(crate) fn prune(&mut self, key: LeafKey, tree: Arc<QueryTree>) {
        if tree.pruned.is_none() {
            self.remove(key);
            self.insert(key, tree);
        } else if let Some(leaf) = self.leaves.get(&key)
            && let Some(old) = self.trees.get_mut(*leaf as usize).and_then(Option::as_mut)
        {
            self.parts = self.parts + tree.len() - old.len();
            *old = tree;
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    fn parts(&self) -> usize {
        self.parts
    }

    fn bounds(&self) -> Option<Aabb> {
        (!self.is_empty()).then(|| self.top.root_aabb())
    }

    fn tree(&self, leaf: u32) -> Option<&QueryTree> {
        self.trees.get(leaf as usize).and_then(|t| t.as_deref())
    }

    fn in_aabb<'a>(&'a self, aabb: &'a Aabb) -> impl Iterator<Item = &'a QueryTree> + 'a {
        let top = (!self.is_empty()).then_some(&self.top);
        top.into_iter()
            .flat_map(move |t| t.intersect_aabb(aabb))
            .filter_map(move |l| self.tree(l))
    }

    fn each_in_aabb<'a>(&'a self, aabb: &Aabb, mut f: impl FnMut(&'a QueryTree)) {
        if self.is_empty() {
            return;
        }
        for l in self.top.intersect_aabb(aabb) {
            if let Some(t) = self.tree(l) {
                f(t);
            }
        }
    }

    fn on_ray<'a>(&'a self, ray: &'a PRay, max: f32) -> impl Iterator<Item = &'a QueryTree> + 'a {
        let top = (!self.is_empty()).then_some(&self.top);
        top.into_iter()
            .flat_map(move |t| t.leaves(move |node| node.cast_ray(ray, max) <= max))
            .filter_map(move |l| self.tree(l))
    }

    fn with_index(&self, index: u32) -> impl Iterator<Item = &QueryTree> + '_ {
        self.by_index
            .range((index, 0)..=(index, u32::MAX))
            .filter_map(move |(_, l)| self.tree(*l))
    }
}

fn merge(a: Option<Aabb>, b: Option<Aabb>) -> Option<Aabb> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.merged(&b)),
        (a, b) => a.or(b),
    }
}

/// Leaves built into query trees on this thread, for PHYS-06b's insert-cost test.
fn count_leaves(n: usize) {
    #[cfg(feature = "test-faults")]
    crate::faults::count_tree_leaves(n);
    #[cfg(not(feature = "test-faults"))]
    let _ = n;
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
        let angle = 2.0 * euc_math::det::atan2(self.turn.y, self.turn.w);
        if angle > std::f32::consts::PI {
            angle - std::f32::consts::TAU
        } else if angle <= -std::f32::consts::PI {
            angle + std::f32::consts::TAU
        } else {
            angle
        }
    }
}

/// The moves of a query with none, shared by every such query.
pub(crate) fn no_moves() -> Arc<BodyMoves> {
    static NONE: LazyLock<Arc<BodyMoves>> = LazyLock::new(Arc::default);
    Arc::clone(&NONE)
}

/// The kinematic bodies that moved in a step, in handle order.
#[derive(Default)]
pub(crate) struct BodyMoves(Vec<(BodyHandle, BodyMove)>);

impl BodyMoves {
    pub(crate) fn new(moves: &BTreeMap<BodyHandle, BodyMove>) -> Self {
        Self(moves.iter().map(|(b, m)| (*b, *m)).collect())
    }

    fn get(&self, body: BodyHandle) -> Option<BodyMove> {
        let i = self.0.binary_search_by_key(&body, |m| m.0).ok()?;
        Some(self.0[i].1)
    }

    /// Puts `moves` in place of these, in any order and with repeats. Allocates only for more than it held.
    pub(crate) fn refill(&mut self, moves: impl Iterator<Item = (BodyHandle, BodyMove)>) {
        self.0.clear();
        self.0.extend(moves);
        self.0.sort_unstable_by_key(|m| m.0);
        self.0.dedup_by_key(|m| m.0);
    }
}

/// A projectile's start as a Morton key of 1 m cells, for the batch order.
pub(crate) fn projectile_cell(local: Vec3) -> u64 {
    let cell = |v: f32| {
        if v.is_finite() {
            (v.clamp(-1_048_576.0, 1_048_575.0) + 1_048_576.0) as u32
        } else {
            0
        }
    };
    morton3(cell(local.x), cell(local.y), cell(local.z))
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
    /// The jobs batch's results in Morton order, reused between batches (PHYS-43).
    static PROJECTILE_SORTED: std::cell::RefCell<Vec<Option<SweepHit>>> =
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
    pub(crate) moves: Arc<BodyMoves>,
    pub(crate) batch_bucket: usize,
    /// A grid world's query (PHYS-06d): one part per region, each in its region's frame and
    /// with the region's own handles. The trees above are then empty, and every query runs on
    /// the parts and translates handles at its edges.
    pub(crate) regions: Option<Arc<crate::query_regions::RegionParts>>,
}

/// A shape built once for repeated sweeps ([`SceneQuery::sweep_statics`]).
#[derive(Clone)]
pub struct SweepShape(SharedShape);

impl std::fmt::Debug for SweepShape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SweepShape").finish_non_exhaustive()
    }
}

impl SweepShape {
    /// Builds `shape` once; refuses a shape with a non-positive or non-finite size.
    pub fn new(shape: &ShapeRef) -> Result<Self, PhysicsError> {
        crate::convert::shared_shape(shape).map(Self)
    }

    /// Moves this shape from `from` (rotation `rot`) along `dir` up to `dist` against `other`
    /// standing at `at` (rotation `at_rot`), outside any scene, and returns the distance to the
    /// first contact (NETC-42: a led proxy stops at the client's own character, which is not a
    /// collider). A start in contact that moves away from or along `other` is not a hit; one
    /// that moves into it is a hit at 0. Allocates nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn cast_against(
        &self,
        from: WorldPos,
        rot: Quat,
        dir: Vec3,
        dist: f32,
        other: &SweepShape,
        at: WorldPos,
        at_rot: Quat,
    ) -> Option<f32> {
        let dir = v3(dir).normalize_or_zero();
        if dir == Vector::ZERO || !dist.is_finite() || dist < 0.0 {
            return None;
        }
        // Relative to `from`, in f32: the two are a few metres apart.
        let start = pose(Vec3::ZERO, rot);
        let target = pose(at.relative_to(from), at_rot);
        let opts = ShapeCastOptions {
            max_time_of_impact: dist,
            target_distance: 0.0,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        let hit = pq::cast_shapes(
            &start,
            dir,
            &*self.0,
            &target,
            Vector::ZERO,
            &*other.0,
            opts,
        )
        .ok()??;
        Some(hit.time_of_impact)
    }
}

/// Options for crate-internal sweeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SweepOptions {
    /// Report a hit when the shape comes within this distance. Character controllers keep a
    /// small skin so they never rest exactly on a surface.
    pub skin: f32,
    /// When false, a start in contact that moves away (or along) the surface is not a hit.
    pub stop_at_penetration: bool,
    /// Only static colliders (NETC-46's extrapolation sweep).
    pub statics_only: bool,
    /// A ball swept exactly in `f64` (PHYS-27, `ball_cast`) where the target's shape allows:
    /// projectile sweeps and [`SceneQuery::sweep_ball`] only.
    pub exact_ball: bool,
}

impl Default for SweepOptions {
    fn default() -> Self {
        Self {
            skin: 0.0,
            stop_at_penetration: true,
            statics_only: false,
            exact_ball: false,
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
        if let Some(r) = &self.regions {
            return r.body_move(body);
        }
        self.moves.get(body)
    }

    pub fn collider_count(&self) -> usize {
        if let Some(r) = &self.regions {
            return r.collider_count();
        }
        self.statics.len() + self.dynamics.len()
    }

    pub(crate) fn local(&self, p: WorldPos) -> Vector {
        v3(p.relative_to(self.origin))
    }

    pub(crate) fn world(&self, v: Vector) -> WorldPos {
        self.origin.offset(m3(v))
    }

    /// Whether a rewound view's hitboxes or removed cover have a collider of `body`.
    pub(crate) fn holds_past_body(&self, body: BodyHandle) -> bool {
        self.dynamics
            .rewound
            .as_ref()
            .is_some_and(|r| r.holds_body(body))
    }

    pub(crate) fn trees(&self) -> [&QueryTree; 2] {
        [&self.statics, &self.dynamics]
    }

    fn entry(&self, collider: ColliderHandle) -> Option<&QueryEntry> {
        self.trees().into_iter().find_map(|t| t.find(collider))
    }

    /// Body, layer, tag and pose of a collider in this snapshot.
    pub fn collider_info(&self, collider: ColliderHandle) -> Option<ColliderInfo> {
        if let Some(r) = &self.regions {
            return r.collider_info(collider);
        }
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

    /// [`Self::ray_hit`] in `f64` (PHYS-55, `ball_cast`) where the shape allows.
    fn exact_ray_hit(&self, e: &QueryEntry, ray: &PRay, max: f32) -> Option<RayHit> {
        if !crate::ball_cast::exact_balls() {
            return self.ray_hit(e, ray, max);
        }
        let hit = match cast_ray(ray.origin, ray.dir, max, &e.pose, &*e.shape) {
            RayCast::Hit(hit) => hit,
            RayCast::Miss => return None,
            RayCast::Unsupported => return self.ray_hit(e, ray, max),
        };
        Some(if e.shape.as_heightfield().is_some() {
            self.field_hit(e, ray, max, &hit)
        } else {
            self.exact_hit(e, ray, max, &hit)
        })
    }

    /// [`Self::exact_hit`] with its point in `f64`: a distance's `f32` rounding would put it off the
    /// field after a long ray, and a ray cast on from there would not start on the field (PHYS-58).
    fn field_hit(&self, e: &QueryEntry, ray: &PRay, max: f32, hit: &RayTouch) -> RayHit {
        let v = DVec3::new(ray.dir.x.into(), ray.dir.y.into(), ray.dir.z.into());
        let along = hit.t / v.length();
        let from = self.world(ray.origin).0;
        RayHit {
            position: WorldPos(DVec3::new(
                from.x + v.x * along,
                from.y + v.y * along,
                from.z + v.z * along,
            )),
            ..self.exact_hit(e, ray, max, hit)
        }
    }

    fn exact_hit(&self, e: &QueryEntry, ray: &PRay, max: f32, hit: &RayTouch) -> RayHit {
        let (feature, material) = if e.shape.as_trimesh().is_some() {
            (hit.sub, e.material_of(hit.sub))
        } else {
            // A height field's cells have materials of their own; the feature stays its face.
            (hit.feature, field_material(e, hit.sub))
        };
        let distance = (hit.t as f32).min(max);
        RayHit {
            position: self.world(ray.point_at(distance)),
            normal: Vec3::new(hit.n[0] as f32, hit.n[1] as f32, hit.n[2] as f32),
            distance,
            body: e.body,
            collider: e.collider,
            entity: e.entity,
            material,
            feature,
            user_tag: e.user_tag,
            part: e.part,
        }
    }

    /// parry's ray, but for a height field, which every ray meets by the exact one (PHYS-58):
    /// parry's slips between two cells or triangles.
    fn ray_hit(&self, e: &QueryEntry, ray: &PRay, max: f32) -> Option<RayHit> {
        if let Some(field) = e.shape.as_heightfield().filter(|_| exact_field_rays()) {
            let hit = cast_field_ray(ray.origin, ray.dir, max, &e.pose, field)?;
            return Some(self.field_hit(e, ray, max, &hit));
        }
        let hit = e.shape.cast_ray_and_get_normal(&e.pose, ray, max, true)?;
        // A mesh reports the triangle it hit; other shapes their face, edge or vertex.
        let (feature, material) = if e.shape.as_trimesh().is_some() {
            (hit.subshape, e.material_of(hit.subshape))
        } else {
            let feature = match hit.feature {
                FeatureId::Vertex(i) | FeatureId::Edge(i) | FeatureId::Face(i) => i,
                _ => 0,
            };
            (feature, field_material(e, hit.subshape))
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
            part: e.part,
        })
    }

    /// The closest hit along the ray. Ties go to the lower collider handle.
    ///
    /// A height field is met in closed form in `f64`, the lines between its cells and triangles
    /// included (PHYS-58). A ray that starts on its top, such as at the [`RayHit::position`] of
    /// another, and leaves it is not stopped where it starts. "On its top" reaches a millionth of
    /// the start's largest coordinate, 2 mm at 2 km from the origin (of the region, in a world with
    /// regions): a ray up from that little under the surface passes through it too. Whether a ray
    /// down from the surface itself meets it at 0 m or not at all is unspecified: start it above.
    ///
    /// A ray meets a height field up to 4e-7 of the field's largest coordinate past its outer edge, 0.8 mm
    /// at 2 km, so that none slips between two tiles side by side (PHYS-59).
    /// In a world with regions the coordinate is from the region's origin.
    pub fn raycast(&self, ray: &Ray, filter: &QueryFilter) -> Option<RayHit> {
        self.cast_ray(ray, filter, false)
    }

    /// [`Self::raycast`] exact on a shape of any size (PHYS-55): a box, hull, ball, capsule, mesh,
    /// height field or compound of those is met in closed form in `f64`, where [`Self::raycast`]
    /// loses precision with the shape's size. A cylinder or cone is met as `raycast` meets it. Ties
    /// go to the lower collider handle. Allocates nothing. Costs more than `raycast` on a mesh, more
    /// so the longer the ray's way over it; it is for short rays that carry something, such as a
    /// wheel's. A height field is met as `raycast` meets it, a start on it included.
    pub fn raycast_exact(&self, ray: &Ray, filter: &QueryFilter) -> Option<RayHit> {
        self.cast_ray(ray, filter, true)
    }

    pub(crate) fn cast_ray(&self, ray: &Ray, filter: &QueryFilter, exact: bool) -> Option<RayHit> {
        if let Some(parts) = &self.regions {
            return parts.raycast(ray, filter, exact);
        }
        let (r, max) = self.local_ray(ray)?;
        let mut best: Option<RayHit> = None;
        let consider = |e: &QueryEntry, best: &mut Option<RayHit>| {
            if !filter.passes(e) {
                return;
            }
            let hit = if exact {
                self.exact_ray_hit(e, &r, max)
            } else {
                self.ray_hit(e, &r, max)
            };
            if let Some(hit) = hit {
                let better = match best {
                    None => true,
                    Some(b) => {
                        (hit.distance, hit.collider.to_bits()) < (b.distance, b.collider.to_bits())
                    }
                };
                if better {
                    *best = Some(hit);
                }
            }
        };
        // The largest coordinate of the ray's origin in the physics frame, for the prune's
        // margin below.
        let reach = r.origin.abs().max_element();
        let walk = |tree: &QueryTree, best: &mut Option<RayHit>| match tree.plain_bvh() {
            // A plain tree is walked directly, and a node whose box the ray enters beyond
            // the best hit so far is skipped (BEH-23): nothing in it can be nearer. A tie with
            // the best (where the lower handle wins) must never be skipped for rounding. The
            // rounding is in space, not in the distance: a node's box is the shape's pose
            // plus or minus its half extents, rounded to an ulp of its coordinates, while the
            // hit's own distance is computed in the shape's frame. A face shifted by `e`
            // moves the entry distance by `e / |dir|` on the entry axis, and a ray running
            // nearly along a face enters it with `|dir|` as small as it likes, so no margin
            // on the distance alone covers it. So the node's box is grown by the margin `g`
            // in space, and the ray is cast to `best + g`. Any box the ray reaches within
            // that has coordinates of at most `reach + best`, so its rounding is a few ulp of
            // that, about 4e-7 of it; `g` is 4e-6 of `reach + best + 1 m`, ten times that
            // (4 mm at 1 km, 4 um at the origin), whatever the ray's angle. The result is the
            // nearest hit, ties to the lower handle, as the full walk gives
            // (`the_pruned_ray_walk_is_the_full_walk`).
            //
            // The full walk's own test (the box entered within `max`) comes first, so this
            // walk visits a subset of the nodes the full walk visits and finds the same hit.
            // The grown box is cast only for a node the plain test puts beyond the bound.
            Some(Some(bvh)) => bvh.traverse(|node| {
                let entry = node.cast_ray(&r, max);
                if entry > max {
                    return TraversalAction::Prune;
                }
                if let Some(b) = best.as_ref() {
                    let g = (reach + b.distance + 1.0) * 4e-6;
                    let bound = (b.distance + g).min(max);
                    if entry > bound
                        && node
                            .aabb()
                            .loosened(g)
                            .cast_local_ray(&r, bound, true)
                            .is_none()
                    {
                        return TraversalAction::Prune;
                    }
                }
                if let Some(e) = node.leaf_data().and_then(|i| tree.entry(i)) {
                    consider(e, best);
                }
                TraversalAction::Continue
            }),
            Some(None) => {}
            None => {
                for e in tree.by_ray(&r, max) {
                    consider(e, best);
                }
            }
        };
        for tree in self.trees() {
            // A layered tree (PHYS-06b) walks each layer the same way: the loose statics, then
            // each batch whose bounds the ray enters.
            match tree.layers() {
                Some(loose) => {
                    walk(loose, &mut best);
                    for b in tree.batches_on_ray(&r, max) {
                        walk(b, &mut best);
                    }
                }
                None => walk(tree, &mut best),
            }
        }
        best
    }

    /// Every hit along the ray, nearest first.
    pub fn raycast_all(&self, ray: &Ray, filter: &QueryFilter, out: &mut Vec<RayHit>) {
        out.clear();
        if let Some(parts) = &self.regions {
            return parts.raycast_all(ray, filter, out);
        }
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
                // As `raycast` breaks a tie, also where a handle's slot was used again.
                .then(a.collider.to_bits().cmp(&b.collider.to_bits()))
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
        self.batch_raycast_by(jobs, rays, |_| *filter, out);
    }

    /// [`Self::batch_raycast`] with a filter for each ray: ray `i` is cast with `filter(i)`, so
    /// one batch can hold rays that each pass through their own caster's body (BEH-23). On a
    /// pool reserved for `rays.len().div_ceil(physics.batch_ray_bucket)` parts the batch
    /// allocates nothing (KERN-31).
    pub fn batch_raycast_by(
        &self,
        jobs: &JobSystem,
        rays: &[Ray],
        filter: impl Fn(usize) -> QueryFilter + Sync,
        out: &mut [Option<RayHit>],
    ) {
        let n = rays.len().min(out.len());
        out[n..].fill(None);
        // Each job writes its own part of `out` in place, so the batch allocates nothing for its
        // data, and on a reserved pool nothing for its jobs either (KERN-31).
        jobs.parallel_chunks_mut(&mut out[..n], self.batch_bucket(), |offset, part| {
            for (k, slot) in part.iter_mut().enumerate() {
                *slot = self.raycast(&rays[offset + k], &filter(offset + k));
            }
        });
    }

    /// Rays per job in [`Self::batch_raycast`]: `physics.batch_ray_bucket`, at least 1.
    pub fn batch_bucket(&self) -> usize {
        self.batch_bucket.max(1)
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
                order.push((self.projectile_key(p.from), i as u32));
            }
            order.sort_unstable();
            for &(_, i) in order.iter() {
                out[i as usize] = self.sweep_projectile(&batch[i as usize], filter);
            }
        });
    }

    /// [`Self::sweep_projectiles`] on kernel jobs, as [`Self::batch_raycast`] runs rays (PHYS-36):
    /// the batch in Morton order, cut into chunks of the world's batch bucket, one job each.
    /// Each projectile's result is its own sweep's, so `out` equals the serial batch's at any
    /// worker count. The order and the results in that order are kept per thread and each job
    /// writes its own part of them, so a warm batch allocates nothing for its data beyond
    /// `out`'s own growth: only the pool's two allocations a job and one a scope (PHYS-43).
    pub fn sweep_projectiles_on(
        &self,
        jobs: &JobSystem,
        batch: &[Projectile],
        filter: &QueryFilter,
        out: &mut Vec<Option<SweepHit>>,
    ) {
        out.clear();
        out.resize(batch.len(), None);
        // The buffers are taken out of the thread-locals for the batch and put back after, so no
        // borrow is held across the scope's wait: the wait helps run any queued job of the pool on
        // this thread, which may sweep another batch here (PHYS-43 review, S3). Warm, the take and
        // the return move the vectors and allocate nothing.
        let mut order = PROJECTILE_ORDER.with(|o| std::mem::take(&mut *o.borrow_mut()));
        let mut sorted = PROJECTILE_SORTED.with(|s| std::mem::take(&mut *s.borrow_mut()));
        order.clear();
        for (i, p) in batch.iter().enumerate() {
            order.push((self.projectile_key(p.from), i as u32));
        }
        order.sort_unstable();
        sorted.clear();
        sorted.resize(batch.len(), None);
        {
            let order = &order;
            jobs.parallel_chunks_mut(&mut sorted[..], self.batch_bucket.max(1), |offset, part| {
                for (k, slot) in part.iter_mut().enumerate() {
                    let i = order[offset + k].1 as usize;
                    *slot = self.sweep_projectile(&batch[i], filter);
                }
            });
        }
        for (&(_, i), hit) in order.iter().zip(sorted.iter()) {
            out[i as usize] = *hit;
        }
        // A nested batch on this thread may have put its own buffers back meanwhile: keep the
        // larger, so the next warm batch still finds its capacity.
        PROJECTILE_ORDER.with(|o| {
            let mut o = o.borrow_mut();
            if o.capacity() < order.capacity() {
                *o = order;
            }
        });
        PROJECTILE_SORTED.with(|s| {
            let mut s = s.borrow_mut();
            if s.capacity() < sorted.capacity() {
                *s = sorted;
            }
        });
    }

    /// The Morton key a projectile batch is ordered by: its start's cell from the world's origin,
    /// or on a grid world from the grid's anchor. It sets the order a batch runs in and never a
    /// result.
    fn projectile_key(&self, from: WorldPos) -> u64 {
        match &self.regions {
            Some(parts) => parts.projectile_key(from),
            None => projectile_cell(from.relative_to(self.origin)),
        }
    }

    /// An empty query at `origin`: no colliders. The empty tree and moves are the process's own,
    /// so it allocates nothing.
    pub(crate) fn empty(origin: WorldPos, tick: u64, batch_bucket: usize) -> Self {
        static NONE: LazyLock<Arc<QueryTree>> =
            LazyLock::new(|| Arc::new(QueryTree::new(Vec::new())));
        let none = Arc::clone(&NONE);
        SceneQuery {
            origin,
            tick,
            statics: Arc::clone(&none),
            dynamics: none,
            moves: no_moves(),
            batch_bucket,
            regions: None,
        }
    }

    /// The box around every collider in this query, in its frame; `None` when it holds none.
    pub(crate) fn bounds(&self) -> Option<Aabb> {
        match (self.statics.bounds(), self.dynamics.bounds()) {
            (Some(a), Some(b)) => Some(a.merged(&b)),
            (a, b) => a.or(b),
        }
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
                part: hit.part,
                penetrating: hit.distance <= 0.0,
            });
        }
        self.sweep_ball(p.radius, p.from, dir, dist, filter)
    }

    /// Moves a ball from `from` along `dir` up to `dist` and reports its first hit, exact on a
    /// shape of any size (PHYS-55): what [`Self::sweep_projectile`] does for a move given as a
    /// direction and a length. [`Self::sweep`] of a sphere loses precision with the size of the
    /// shape it meets. A ball that starts touching is a hit at 0, `penetrating`, along the way out
    /// of the nearest point. A cylinder, a cone or a compound with one is met as `sweep` meets it.
    /// Allocates nothing.
    pub fn sweep_ball(
        &self,
        radius: f32,
        from: WorldPos,
        dir: Vec3,
        dist: f32,
        filter: &QueryFilter,
    ) -> Option<SweepHit> {
        if !(radius.is_finite() && radius > 0.0) {
            return None;
        }
        let ball = rapier3d::parry::shape::Ball::new(radius);
        let options = SweepOptions {
            exact_ball: true,
            ..SweepOptions::default()
        };
        self.sweep_shape(&ball, from, Quat::IDENTITY, dir, dist, filter, options)
            .ok()
            .flatten()
    }

    /// Moves `shape` from `from` along `dir` up to `dist` and reports the first hit. A sphere
    /// sweep allocates nothing.
    pub fn sweep(
        &self,
        shape: &ShapeRef,
        from: WorldPos,
        rot: Quat,
        dir: Vec3,
        dist: f32,
        filter: &QueryFilter,
    ) -> Option<SweepHit> {
        // A sphere is built on the stack: the cameras sweep one every frame, and a presented
        // frame allocates nothing (GAME-52). The same ball the shared shape would hold.
        if let ShapeRef::Sphere { radius } = *shape {
            if !(radius.is_finite() && radius > 0.0) {
                return None;
            }
            let ball = rapier3d::parry::shape::Ball::new(radius);
            return self
                .sweep_shape(&ball, from, rot, dir, dist, filter, SweepOptions::default())
                .ok()
                .flatten();
        }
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

    /// Moves a shape built once ([`SweepShape`]) from `from` along `dir` up to `dist` against
    /// static colliders only, and reports the first hit (NETC-46: a remote entity's
    /// extrapolation stops short of level geometry). A start in contact that moves away from or
    /// along the surface is not a hit, so a shape resting on the ground slides over it.
    /// Allocates nothing.
    pub fn sweep_statics(
        &self,
        shape: &SweepShape,
        from: WorldPos,
        rot: Quat,
        dir: Vec3,
        dist: f32,
        filter: &QueryFilter,
    ) -> Option<SweepHit> {
        self.sweep_shape(
            &*shape.0,
            from,
            rot,
            dir,
            dist,
            filter,
            SweepOptions {
                statics_only: true,
                stop_at_penetration: false,
                ..SweepOptions::default()
            },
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
        if let Some(parts) = &self.regions {
            return Ok(parts.sweep(shape, from, rotation, dir, dist, filter, options));
        }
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
        // Culling (PHYS-36): each candidate's earliest possible contact is where the ray from
        // the shape's bounding-sphere centre enters the candidate's box grown by that sphere's
        // radius and the skin; a contact can come no sooner. Candidates are cast nearest entry
        // first, and once the best contact is nearer than the next entry the rest cannot beat
        // it, so the result is the one casting every candidate gives.
        let sphere = shape.compute_bounding_sphere(start);
        let grow = sphere.radius() + options.skin + 1e-3;
        let axis = PRay::new(sphere.center(), dir);
        let trees = self.trees();
        let trees = if options.statics_only {
            &trees[..1]
        } else {
            &trees[..]
        };
        // Up to `SWEEP_SORTED` candidates are kept on the stack and cast nearest first; past
        // that, every candidate is cast in tree order, still skipping those whose entry is past
        // the best contact so far. Either way nothing is allocated.
        const SWEEP_SORTED: usize = 64;
        let mut sorted: [(f32, Option<&QueryEntry>); SWEEP_SORTED] = [(0.0, None); SWEEP_SORTED];
        let mut count = 0;
        let mut overflow = false;
        let entry_of = |e: &QueryEntry| {
            e.aabb
                .loosened(grow)
                .cast_local_ray(&axis, dist + grow, true)
        };
        for tree in trees {
            for e in tree.by_aabb(&swept) {
                if !filter.passes(e) {
                    continue;
                }
                let Some(entry) = entry_of(e) else {
                    continue;
                };
                if count == SWEEP_SORTED {
                    overflow = true;
                    break;
                }
                sorted[count] = (entry, Some(e));
                count += 1;
            }
        }
        let mut best: Option<(f32, ColliderHandle, SweepHit)> = None;
        // PHYS-27, PHYS-55: a ball swept exactly where the target's shape allows.
        let exact = options
            .exact_ball
            .then(|| shape.as_ball())
            .flatten()
            .filter(|_| crate::ball_cast::exact_balls());
        let pair = |e: &QueryEntry| {
            if let Some(ball) = exact {
                use crate::ball_cast::{cast, Cast};
                let f = |v: [f64; 3]| Vector::new(v[0] as f32, v[1] as f32, v[2] as f32);
                match cast(
                    start.translation,
                    dir,
                    dist,
                    ball.radius + options.skin,
                    &e.pose,
                    &*e.shape,
                ) {
                    Cast::Hit(t) => {
                        return Some(PairHit {
                            toi: (t.t as f32).min(dist),
                            normal: f(t.n),
                            point: f(t.p),
                            subshape: t.sub,
                            penetrating: t.pen,
                        });
                    }
                    Cast::Miss => return None,
                    Cast::Unsupported => {}
                }
            }
            cast_pair(start, dir, shape, e, &opts, filter)
        };
        let consider =
            |entry: f32, e: &QueryEntry, best: &mut Option<(f32, ColliderHandle, SweepHit)>| {
                if best.as_ref().is_some_and(|(toi, _, _)| entry > *toi) {
                    return;
                }
                let Some(hit) = pair(e) else {
                    return;
                };
                let better = match &*best {
                    None => true,
                    Some((toi, c, _)) => (hit.toi, e.collider.to_bits()) < (*toi, c.to_bits()),
                };
                if better {
                    *best = Some((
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
                            part: e.part,
                            penetrating: hit.penetrating,
                        },
                    ));
                }
            };
        if overflow {
            for tree in trees {
                for e in tree.by_aabb(&swept) {
                    if filter.passes(e)
                        && let Some(entry) = entry_of(e)
                    {
                        consider(entry, e, &mut best);
                    }
                }
            }
        } else {
            let sorted = &mut sorted[..count];
            sorted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            for &(entry, e) in sorted.iter() {
                if best.as_ref().is_some_and(|(toi, _, _)| entry > *toi) {
                    break;
                }
                if let Some(e) = e {
                    consider(entry, e, &mut best);
                }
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
        if let Some(parts) = &self.regions {
            return parts.overlap(&*shape, at, rot, filter, out);
        }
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
                if overlaps(at, shape, &e.pose, &*e.shape) {
                    out.push(OverlapHit {
                        body: e.body,
                        collider: e.collider,
                        entity: e.entity,
                        user_tag: e.user_tag,
                        part: e.part,
                        sensor: e.sensor,
                    });
                }
            }
        }
        out.sort_by_key(|h| h.collider);
    }

    /// Penetration depth and push-out normal of `shape` against solids and soft characters, deepest first, into
    /// `out` (cleared first), so a caller that keeps the buffer allocates nothing.
    pub(crate) fn contacts_local(
        &self,
        shape: &dyn Shape,
        at: &Pose,
        prediction: f32,
        filter: &QueryFilter,
        out: &mut Vec<(f32, Vector, ColliderHandle, PushSource)>,
    ) {
        #[cfg(feature = "test-faults")]
        crate::faults::count_contact_query();
        let aabb = shape.compute_aabb(at).loosened(prediction);
        out.clear();
        self.gather_contacts(shape, at, (prediction, &aabb), filter, &[], out);
        // A core inside a static solid is rare. Its push may lead into another beside it (PHYS-48).
        if let Some(capsule) = shape.as_capsule()
            && out.iter().any(|(dist, _, _, source)| {
                *source == PushSource::Static && *dist < seam::FLUSH as f32 - capsule.radius
            })
            && exact_band()
            && core_query()
        {
            // A sheet just past the capsule is one that a push must not go through (PHYS-50). Most pushes end near.
            let wide = aabb.loosened(seam::BEYOND);
            let mut owners = self.statics_about(&aabb, &wide, filter).map(|s| s.0);
            let first = owners.next();
            // One alone keeps its own answer.
            if owners.all(|owner| Some(owner) == first) {
                out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
                return;
            }
            let mut has_sheets = self.statics_about(&aabb, &wide, filter);
            let has_sheets = has_sheets.any(|s| seam::is_sheet(s.2));
            // How far the solids push says how far to look for sheets, and those may push farther.
            let solids = self.statics_about(&aabb, &aabb, filter);
            let mut seams = seam::pushes(at, capsule, prediction, None, solids);
            let mut reach = has_sheets.then(|| seams.reach());
            while let Some(beyond) = reach {
                seams.keep();
                let wide = aabb.loosened(beyond);
                let statics = self.statics_about(&aabb, &wide, filter);
                seams = seam::pushes(at, capsule, prediction, Some(beyond), statics);
                reach = Some(seams.reach()).filter(|r| *r > beyond);
            }
            if !seams.pushes.is_empty() {
                out.clear();
                self.gather_contacts(shape, at, (prediction, &aabb), filter, &seams.taken, out);
                let pushes = seams.pushes.iter();
                out.extend(pushes.map(|&(dist, n, c)| (dist, n, c, PushSource::Static)));
            }
            seams.keep();
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    }

    /// The static colliders in the box, and the meshes and height fields in the wide one, for [`seam::pushes`].
    fn statics_about<'a>(
        &'a self,
        aabb: &'a Aabb,
        wide: &'a Aabb,
        filter: &'a QueryFilter,
    ) -> impl Iterator<Item = ((ColliderHandle, u32), &'a Pose, &'a dyn Shape)> + 'a {
        let near = self.trees().into_iter().flat_map(move |t| t.by_aabb(wide));
        near.filter(|e| e.kind == BodyKind::Static && !e.character)
            .filter(move |e| filter.passes(e))
            .filter(move |e| seam::is_sheet(&*e.shape) || aabb_meets(&e.aabb, aabb))
            .map(|e| ((e.collider, e.part), &e.pose, &*e.shape))
    }

    /// Adds the contact with each collider in the box, but for the static ones in `taken`.
    fn gather_contacts(
        &self,
        shape: &dyn Shape,
        at: &Pose,
        (prediction, aabb): (f32, &Aabb),
        filter: &QueryFilter,
        taken: &[seam::Owner],
        out: &mut Vec<(f32, Vector, ColliderHandle, PushSource)>,
    ) {
        for tree in self.trees() {
            for e in tree.by_aabb(aabb) {
                if !filter.passes_any_contact(e) || taken.contains(&Some((e.collider, e.part))) {
                    continue;
                }
                let contact = filter.contact_with(e);
                if contact == CharacterContact::PassThrough {
                    continue;
                }
                if let Some((dist, n)) = contact_pair(at, shape, e, prediction, filter) {
                    let source = if contact == CharacterContact::Soft {
                        PushSource::Soft
                    } else if e.character {
                        PushSource::Character
                    } else if e.kind == BodyKind::Kinematic {
                        PushSource::Mover
                    } else {
                        PushSource::Static
                    };
                    // Soft characters are pushed apart sideways only; two with one right over the other along X.
                    let mut n = n;
                    if source == PushSource::Soft {
                        n = crate::character::flat_unit(n);
                        if n == Vector::ZERO {
                            n = capsule_pair::stacked_normal(query_first(filter, e.body));
                        }
                    }
                    out.push((dist, n, e.collider, source));
                }
            }
        }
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
        if let Some(parts) = &self.regions {
            return parts.triangles(min, max, origin, filter, out);
        }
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
            let mut push = |index: u32, corners: [Vector; 3]| {
                let lo = corners[0].min(corners[1]).min(corners[2]);
                let hi = corners[0].max(corners[1]).max(corners[2]);
                let material = e.material_of(index);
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
        if let Some(parts) = &self.regions {
            return parts.closest_point(at, max_dist, filter);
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

#[cfg(test)]
mod core_tests {
    //! PHYS-24: the character capsule's contact on its core segment, against the rows of
    //! `ci-logs/phys22-measure.md` and the ruling's added rows (`reviews/phys24-plan-review.md`).
    use super::*;
    use rapier3d::math::Rotation;
    use rapier3d::parry::query::PointQuery;
    use rapier3d::parry::shape::{
        Ball, ConvexPolyhedron, Cuboid, Cylinder, HeightField, RoundCuboid, RoundShape, TriMesh,
        Triangle,
    };
    use rapier3d::parry::utils::Array2;

    const R: f32 = 0.35;
    const HH: f32 = 0.55;
    const SKIN: f32 = 0.02;
    /// Depenetration's query: the capsule shrunk by the skin, with twice the skin as prediction.
    const WANT: f32 = 2.0 * SKIN;
    const DEPTHS: [f32; 5] = [-0.03, 0.001, 0.01, 0.08, 0.25];
    const NEAR: [f32; 5] = [0.0001, 0.0005, 0.001, 0.002, 0.005];

    fn inner() -> Capsule {
        Capsule::new_y(HH, R - SKIN)
    }

    fn yaw(a: f32) -> Rotation {
        Rotation::from_rotation_y(a)
    }

    /// The worst normal (degrees) and distance (metres) error over a set of cases, and how many
    /// gave no contact.
    #[derive(Default, Debug)]
    struct Worst {
        cases: usize,
        none: usize,
        deg: f32,
        dist: f32,
    }

    impl Worst {
        fn add(&mut self, got: Option<pq::Contact>, n: Vector, d: f32) {
            self.cases += 1;
            let Some(c) = got else {
                self.none += 1;
                return;
            };
            let deg = c
                .normal2
                .normalize_or_zero()
                .dot(n)
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees();
            self.deg = self.deg.max(deg);
            self.dist = self.dist.max((c.dist - d).abs());
        }

        /// Within 0.1° and 0.1 mm, with a contact in every case (PHYS-24's C10).
        fn exact(&self, label: &str) {
            assert!(
                self.cases > 0 && self.none == 0 && self.deg <= 0.1 && self.dist <= 1e-4,
                "{label}: {self:?}"
            );
        }
    }

    fn core(at: &Pose, shape2: &dyn Shape, pose2: &Pose) -> Option<pq::Contact> {
        core_contact(at, &inner(), pose2, shape2, WANT)
    }

    /// A wall whose −X face is `depth` into the inner capsule, yawed about it, at three offsets
    /// along the face (the measurement's wall rows).
    fn wall(shape: &dyn Shape, half_x: f32, extra: Vector, depths: &[f32]) -> Worst {
        let mut w = Worst::default();
        for &depth in depths {
            for deg in (0..360).step_by(5) {
                for slide in [0.0f32, 0.37, -0.81] {
                    let rot = yaw((deg as f32).to_radians());
                    let face = (R - SKIN) - depth;
                    let pose = Pose::from_parts(
                        rot * (Vector::new(face + half_x, 0.0, slide) + extra),
                        rot,
                    );
                    w.add(
                        core(&Pose::IDENTITY, shape, &pose),
                        rot * -Vector::X,
                        -depth,
                    );
                }
            }
        }
        w
    }

    /// A round shape level with the capsule at every 5° around it, `depth` into it.
    fn around(shape: &dyn Shape, reach: f32, depths: &[f32]) -> Worst {
        let mut w = Worst::default();
        for &depth in depths {
            for deg in (0..360).step_by(5) {
                let a = (deg as f32).to_radians();
                let h = Vector::new(a.cos(), 0.0, a.sin()) * (reach - depth);
                w.add(
                    core(&Pose::IDENTITY, shape, &Pose::from_translation(h)),
                    -h.normalize(),
                    -depth,
                );
            }
        }
        w
    }

    #[test]
    fn a_compound_reports_its_nearest_part_and_that_parts_index() {
        // PR #443's review, F4: two hulls and a cuboid in a compound. The result is the minimum
        // over the parts queried alone, bit for bit, with the part's index as `subshape2`; on an
        // exact tie (parts 0 and 2 are the same hull at the same pose) the lower index wins.
        // PHYS-24's loop composes each part's pose in `f32`, as this reference does; PHYS-29's
        // rebase composes it in `f64`, and its own tests cover that path.
        let was = crate::faults::set_rebase_off(true);
        use rapier3d::parry::shape::{Compound, SharedShape};
        let hull = || {
            SharedShape::new(
                ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(1.0, 2.0, 1.0)))
                    .unwrap(),
            )
        };
        let parts = vec![
            (Pose::from_translation(Vector::new(-1.5, 0.0, 0.0)), hull()),
            (
                Pose::from_translation(Vector::new(1.5, 0.0, 0.0)),
                SharedShape::cuboid(1.0, 2.0, 1.0),
            ),
            (Pose::from_translation(Vector::new(-1.5, 0.0, 0.0)), hull()),
        ];
        let compound = Compound::new(parts.clone());
        let pose2 = Pose::from_parts(Vector::new(30.0, 1.0, -12.0), yaw(0.4));
        let capsule = inner();
        let mut seed = 0x0f4u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let (mut seen, mut ties) = ([0u32; 3], 0);
        for _ in 0..2_000 {
            let local = Vector::new(next() * 8.0 - 4.0, next() * 3.0 - 1.5, next() * 4.0 - 2.0);
            let at = Pose::from_parts(pose2 * local, yaw(next() * std::f32::consts::TAU));
            let got = core_contact(&at, &capsule, &pose2, &compound, WANT);
            let mut want: Option<(usize, pq::Contact)> = None;
            for (i, (part_pose, part)) in parts.iter().enumerate() {
                if let Some(c) = core_contact(&at, &capsule, &(pose2 * *part_pose), &**part, WANT)
                    && want.is_none_or(|(_, b)| c.dist < b.dist)
                {
                    want = Some((i, c));
                }
            }
            match (got, want) {
                (None, None) => {}
                (Some(g), Some((i, w))) => {
                    assert_eq!(g.subshape2, i as u32);
                    assert_eq!(
                        (g.dist.to_bits(), g.point1, g.point2, g.normal1, g.normal2),
                        (w.dist.to_bits(), w.point1, w.point2, w.normal1, w.normal2)
                    );
                    seen[i] += 1;
                    ties += u32::from(i == 0);
                }
                (g, w) => panic!("{local:?}: {g:?} against {w:?}"),
            }
        }
        // Both kinds of part are reached, and every hull-side contact (an exact tie between
        // parts 0 and 2) went to part 0.
        assert!(
            seen[0] > 100 && seen[1] > 100 && seen[2] == 0,
            "{seen:?} {ties}"
        );
        crate::faults::set_rebase_off(was);
    }

    fn box_points(half: Vector) -> Vec<Vector> {
        let mut p = Vec::new();
        for x in [-1.0, 1.0] {
            for y in [-1.0, 1.0] {
                for z in [-1.0, 1.0] {
                    p.push(Vector::new(x, y, z) * half);
                }
            }
        }
        p
    }

    fn wall_mesh(scale_y: f32) -> TriMesh {
        let s = Vector::new(1.0, scale_y, 1.0);
        TriMesh::new(
            vec![
                Vector::new(0.0, -HH, -2.0) * s,
                Vector::new(0.0, HH, -2.0) * s,
                Vector::new(0.0, HH, 2.0) * s,
                Vector::new(0.0, -HH, 2.0) * s,
            ],
            vec![[0, 1, 2], [0, 2, 3]],
        )
        .unwrap()
    }

    #[test]
    fn every_measured_wall_row_is_exact_on_the_core() {
        let hx = 0.5;
        let tall = Cuboid::new(Vector::new(hx, 2.0, 2.0));
        let flush = Cuboid::new(Vector::new(hx, HH, 2.0));
        for (label, w) in [
            (
                "cuboid, edges at the segment ends",
                wall(&flush, hx, Vector::ZERO, &DEPTHS),
            ),
            ("cuboid, tall", wall(&tall, hx, Vector::ZERO, &DEPTHS)),
            (
                "cuboid, tall, 0.1 to 5 mm",
                wall(&tall, hx, Vector::ZERO, &NEAR),
            ),
            (
                "convex hull (box), tall, 0.1 to 5 mm",
                wall(
                    &ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(hx, 2.0, 2.0)))
                        .unwrap(),
                    hx,
                    Vector::ZERO,
                    &NEAR,
                ),
            ),
            (
                "cuboid, top 0.3 m below the segment top",
                wall(&flush, hx, Vector::new(0.0, -0.3, 0.0), &DEPTHS),
            ),
            (
                "convex hull (box), edges at the segment ends",
                wall(
                    &ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(hx, HH, 2.0)))
                        .unwrap(),
                    hx,
                    Vector::ZERO,
                    &DEPTHS,
                ),
            ),
            (
                "scaled convex hull (unit box scaled)",
                wall(
                    &ConvexPolyhedron::from_convex_hull(&box_points(Vector::ONE))
                        .unwrap()
                        .scaled(Vector::new(hx, HH, 2.0))
                        .unwrap(),
                    hx,
                    Vector::ZERO,
                    &DEPTHS,
                ),
            ),
            (
                "triangle, top edge at the segment top",
                wall(
                    &Triangle::new(
                        Vector::new(0.0, -HH, -2.0),
                        Vector::new(0.0, HH, 3.0),
                        Vector::new(0.0, -HH, -3.0),
                    ),
                    0.0,
                    Vector::ZERO,
                    &DEPTHS,
                ),
            ),
            (
                "trimesh wall, edges at the segment ends",
                wall(&wall_mesh(1.0), 0.0, Vector::ZERO, &DEPTHS),
            ),
            (
                "trimesh wall, tall",
                wall(&wall_mesh(4.0), 0.0, Vector::ZERO, &DEPTHS),
            ),
        ] {
            w.exact(label);
        }
    }

    #[test]
    fn the_level_cylinder_is_exact_on_the_core() {
        // PHYS-23, closed by PHYS-24 (C6): parry's general path had 152 of 360 wrong.
        around(&Cylinder::new(HH, R), 2.0 * R - SKIN, &DEPTHS).exact("cylinder, level");
        around(&Cylinder::new(HH + 0.5, R), 2.0 * R - SKIN, &DEPTHS)
            .exact("cylinder, 0.5 m taller");
    }

    #[test]
    fn floors_are_exact_on_the_core() {
        let spots = [
            (0.0f32, 0.0f32),
            (0.5, 0.0),
            (0.0, 0.5),
            (0.25, 0.75),
            (1.0, 1.0),
            (0.13, 0.41),
        ];
        let hf = HeightField::new(Array2::repeat(9, 9, 0.0), Vector::new(8.0, 1.0, 8.0));
        let mesh = TriMesh::new(
            vec![
                Vector::new(-4.0, 0.0, -4.0),
                Vector::new(4.0, 0.0, -4.0),
                Vector::new(4.0, 0.0, 4.0),
                Vector::new(-4.0, 0.0, 4.0),
            ],
            vec![[0, 2, 1], [0, 3, 2]],
        )
        .unwrap();
        let cub = Cuboid::new(Vector::new(4.0, 0.5, 4.0));
        let floors: [(&str, &dyn Shape, Pose); 3] = [
            ("height field", &hf, Pose::IDENTITY),
            ("trimesh floor", &mesh, Pose::IDENTITY),
            (
                "cuboid floor",
                &cub,
                Pose::from_translation(Vector::new(0.0, -0.5, 0.0)),
            ),
        ];
        for (label, shape, pose) in floors {
            let mut w = Worst::default();
            for depth in DEPTHS {
                for (x, z) in spots {
                    let at = Pose::from_translation(Vector::new(x, HH + (R - SKIN) - depth, z));
                    w.add(core(&at, shape, &pose), Vector::Y, -depth);
                }
            }
            w.exact(label);
        }
    }

    #[test]
    fn round_shapes_are_exact_on_the_core() {
        // C4: the other shape's own rounding is kept; only the query's margin is stripped.
        around(&Ball::new(0.4), R - SKIN + 0.4, &DEPTHS).exact("ball");
        let rc = RoundCuboid {
            inner_shape: Cuboid::new(Vector::new(0.4, 2.0, 2.0)),
            border_radius: 0.05,
        };
        // A round cuboid's face, approached along its axes and diagonals' faces: walls.
        wall(&rc, 0.45, Vector::ZERO, &DEPTHS).exact("round cuboid");
        let rh = RoundShape {
            inner_shape: ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(
                0.4, 2.0, 2.0,
            )))
            .unwrap(),
            border_radius: 0.05,
        };
        wall(&rh, 0.45, Vector::ZERO, &DEPTHS).exact("rounded convex hull");
    }

    /// The core query alone, without the fallback past the radius: for the deep table only.
    fn core_only(at: &Pose, shape2: &dyn Shape, pose2: &Pose) -> Option<pq::Contact> {
        let c = inner();
        let mut k = pq::contact(at, &c.segment, pose2, shape2, WANT + c.radius).ok()??;
        k.dist -= c.radius;
        k.point1 += k.normal1 * c.radius;
        Some(k)
    }

    fn general(at: &Pose, shape2: &dyn Shape, pose2: &Pose) -> Option<pq::Contact> {
        pq::contact(at, &inner(), pose2, shape2, WANT).ok()?
    }

    type Query = fn(&Pose, &dyn Shape, &Pose) -> Option<pq::Contact>;

    /// One deep row (C5): a tall wall `depth` into the capsule at 72 yaws and 3 offsets. How
    /// many pushed through the face rather than out of it, and the worst normal (degrees off
    /// the face) and depth error (metres) over the rest.
    #[derive(Debug, Default)]
    struct Deep {
        cases: usize,
        none: usize,
        through: usize,
        deg: f32,
        dist: f32,
    }

    fn deep(query: Query, shape: &dyn Shape, half_x: f32, depth: f32) -> Deep {
        let mut d = Deep::default();
        for deg in (0..360).step_by(5) {
            for slide in [0.0f32, 0.37, -0.81] {
                let rot = yaw((deg as f32).to_radians());
                let face = (R - SKIN) - depth;
                let pose = Pose::from_parts(rot * Vector::new(face + half_x, 0.0, slide), rot);
                let out = rot * -Vector::X;
                d.cases += 1;
                let Some(c) = query(&Pose::IDENTITY, shape, &pose) else {
                    d.none += 1;
                    continue;
                };
                let n = c.normal2.normalize_or_zero();
                assert!(c.dist.is_finite() && n.is_finite(), "{depth}: {c:?}");
                if n.dot(out) <= 0.0 {
                    d.through += 1;
                } else {
                    d.deg = d.deg.max(n.dot(out).clamp(-1.0, 1.0).acos().to_degrees());
                    d.dist = d.dist.max((c.dist + depth).abs());
                }
            }
        }
        d
    }

    fn walls() -> [(&'static str, Box<dyn Shape>, f32); 4] {
        let hx = 0.5;
        [
            (
                "cuboid",
                Box::new(Cuboid::new(Vector::new(hx, 2.0, 2.0))),
                hx,
            ),
            (
                "hull",
                Box::new(
                    ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(hx, 2.0, 2.0)))
                        .unwrap(),
                ),
                hx,
            ),
            // Not clipped or rebased: its handover is `core_contact`'s own, not `core_steps`'s.
            ("trimesh wall", Box::new(wall_mesh(4.0)), 0.0),
            // Through its inner cuboid with the border added to the radius, on the clipped path
            // (`core_contact`'s round-shape route).
            (
                "round cuboid",
                Box::new(RoundCuboid {
                    inner_shape: Cuboid::new(Vector::new(hx - 0.05, 2.0, 2.0)),
                    border_radius: 0.05,
                }),
                hx,
            ),
        ]
    }

    #[test]
    fn deeper_than_the_radius_still_pushes_out_along_the_face() {
        // C5, as amended at review: once the segment is inside a box or hull, EPA on the segment
        // against the polytope pushes through the face (up to 23 of 216), so the whole capsule's
        // query takes over there, which is exact. Printed for the evidence:
        // `cargo test -p euc_physics --lib deeper_than -- --nocapture`.
        println!("| shape, depth | cases | core alone: through | core alone: worst ° | general: through | general: worst ° | PHYS-24: through | PHYS-24: worst ° | PHYS-24: worst m |");
        for depth in [0.35f32, 0.5, 0.8] {
            for (label, shape, half_x) in walls() {
                let (a, g, p) = (
                    deep(core_only, &*shape, half_x, depth),
                    deep(general, &*shape, half_x, depth),
                    deep(core, &*shape, half_x, depth),
                );
                println!(
                    "| {label}, {depth} m | {} | {} | {:.2} | {} | {:.2} | {} | {:.2} | {:.4} |",
                    p.cases, a.through, a.deg, g.through, g.deg, p.through, p.deg, p.dist
                );
                if label == "trimesh wall" {
                    // A thin two-sided wall: past the radius both paths push out through its far
                    // side, as on main. Not PHYS-24's to fix.
                    assert_eq!(
                        (p.through, p.none),
                        (g.through, g.none),
                        "{label} at {depth}: {p:?} {g:?}"
                    );
                } else {
                    assert!(
                        p.none == 0 && p.through == 0 && p.deg <= 0.1 && p.dist <= 1e-4,
                        "{label} at {depth}: {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn within_the_handover_the_push_is_along_the_face() {
        // PR #443's review, F9: the handover itself. With the segment within 1e-3 m of the face,
        // on either side, the core alone loses the face's normal (17.6° on a cuboid, 180° on a
        // hull, `ci-logs/phys24-handover-scan.txt`); the whole capsule's query does not. Covers
        // `core_steps`' handover (cuboid, hull) and `core_contact`'s own (round cuboid). PHYS-30's
        // rows just under its threshold, `CORE_EXACT_GAP` less 1e-5, 1e-4 and 1e-3 (E4(a) of
        // `reviews/phys30-plan-review.md`), where the whole capsule's query now takes over.
        for core_distance in [
            CORE_EXACT_GAP - 1e-5,
            CORE_EXACT_GAP - 1e-4,
            CORE_EXACT_GAP - 1e-3,
            1e-3f32,
            1e-4,
            3e-5,
            1e-5,
            -1e-5,
            -1e-4,
            -1e-3,
        ] {
            let round_hull: Box<dyn Shape> = Box::new(RoundShape {
                inner_shape: ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(
                    0.45, 2.0, 2.0,
                )))
                .unwrap(),
                border_radius: 0.05,
            });
            for (label, shape, half_x) in
                walls().into_iter().chain([("round hull", round_hull, 0.5)])
            {
                if label == "trimesh wall" {
                    continue;
                }
                let p = deep(core, &*shape, half_x, R - SKIN - core_distance);
                assert!(
                    p.none == 0 && p.through == 0 && p.deg <= 0.1,
                    "{label} at core distance {core_distance}: {p:?}"
                );
            }
        }
    }

    #[test]
    fn the_two_paths_agree_where_one_hands_over_to_the_other() {
        // At the handover, where the core's distance crosses `single_handover()`, the core and the
        // whole capsule's query agree within the C10 tolerance, so a pawn crossing it sees no
        // jump in its push.
        let r = R - SKIN - single_handover();
        let rc = RoundCuboid {
            inner_shape: Cuboid::new(Vector::new(0.45, 2.0, 2.0)),
            border_radius: 0.05,
        };
        for eps in [1e-4f32, 1e-3] {
            for depth in [r - eps, r + eps] {
                for (label, shape, half_x) in walls().into_iter().take(2).chain([(
                    "round cuboid",
                    Box::new(rc) as Box<dyn Shape>,
                    0.5,
                )]) {
                    for deg in (0..360).step_by(5) {
                        let rot = yaw((deg as f32).to_radians());
                        let pose = Pose::from_parts(
                            rot * Vector::new(R - SKIN - depth + half_x, 0.0, 0.37),
                            rot,
                        );
                        let (a, g) = (
                            core_only(&Pose::IDENTITY, &*shape, &pose).unwrap(),
                            general(&Pose::IDENTITY, &*shape, &pose).unwrap(),
                        );
                        let off = a
                            .normal2
                            .normalize_or_zero()
                            .dot(g.normal2.normalize_or_zero())
                            .clamp(-1.0, 1.0)
                            .acos()
                            .to_degrees();
                        assert!(
                            off <= 0.1 && (a.dist - g.dist).abs() <= 1e-4,
                            "{label} at {depth}, {deg}°: {a:?} {g:?}"
                        );
                    }
                }
                // A cylinder never hands over (`hands_over`): its contact there is the core's, exact.
                let cyl = Cylinder::new(HH, R);
                for deg in (0..360).step_by(5) {
                    let a = (deg as f32).to_radians();
                    let h = Vector::new(a.cos(), 0.0, a.sin()) * (R - SKIN + R - depth);
                    let c = core(&Pose::IDENTITY, &cyl, &Pose::from_translation(h)).unwrap();
                    let off = c
                        .normal2
                        .normalize_or_zero()
                        .dot(-h.normalize())
                        .clamp(-1.0, 1.0)
                        .acos()
                        .to_degrees();
                    assert!(
                        off <= 0.1 && (c.dist + depth).abs() <= 1e-4,
                        "cylinder at {depth}, {deg}°: {c:?}"
                    );
                }
            }
        }
    }

    /// A level ball, cylinder or cone `depth` into the capsule at 72 yaws, from the side, on
    /// `query`: the cases whose push points the wrong way. The right way is the shorter way out,
    /// along the line between the two axes (a level pawn never leaves through a top or bottom
    /// here), which is through the far side once the capsule's axis is past the other's.
    fn round_wrong_way(query: Query, shape: &dyn Shape, reach: f32, depth: f32) -> (usize, usize) {
        let (mut wrong, mut none) = (0, 0);
        for d in (0..360).step_by(5) {
            let a = (d as f32).to_radians();
            let radial = Vector::new(a.cos(), 0.0, a.sin());
            let other = radial * (reach - depth);
            // Out of the other shape towards the capsule's axis, horizontally.
            let out = if reach - depth > 0.0 { -radial } else { radial };
            match query(&Pose::IDENTITY, shape, &Pose::from_translation(other)) {
                None => none += 1,
                Some(c) => {
                    let n = c.normal2.normalize_or_zero();
                    assert!(c.dist.is_finite() && n.is_finite(), "{depth}: {c:?}");
                    if n.dot(out).clamp(-1.0, 1.0).acos().to_degrees() > 5.0 {
                        wrong += 1;
                    }
                }
            }
        }
        (wrong, none)
    }

    #[test]
    fn a_level_cylinder_with_the_segment_inside_pushes_the_shorter_way() {
        // Past the capsule's radius, with its core segment inside a level upright cylinder, the
        // push is the shorter way out at every yaw on the core (PHYS-26). Parry's general path is
        // still wrong there, pinned as PHYS-24 measured it (`ci-logs/phys24-round-inside.txt`),
        // which is why the core takes the closed form. A ball is exact on both.
        let r = R - SKIN;
        let cyl = Cylinder::new(HH, R);
        let ball = Ball::new(0.5);
        let mut cyl_rows = Vec::new();
        for depth in [0.35f32, 0.5, 0.8] {
            let core_row = round_wrong_way(core, &cyl, r + R, depth);
            let general_row = round_wrong_way(general, &cyl, r + R, depth);
            cyl_rows.push((depth, core_row, general_row));
            assert_eq!(
                round_wrong_way(core, &ball, r + 0.5, depth),
                (0, 0),
                "ball at {depth}"
            );
            assert_eq!(
                round_wrong_way(general, &ball, r + 0.5, depth),
                (0, 0),
                "ball at {depth}"
            );
        }
        // (depth, (wrong, none) on the core, the same on parry's general path), of 72; wrong is
        // more than 5° off the shorter way out. PHYS-24's core rows were 45, 15 and 17.
        assert_eq!(
            cyl_rows,
            vec![
                (0.35, (0, 0), (14, 0)),
                (0.5, (0, 0), (9, 0)),
                (0.8, (0, 0), (11, 0)),
            ]
        );
    }

    #[test]
    fn a_parallel_cylinder_is_exact_through_its_side_top_and_rim() {
        // The capsule (segment half-length HH, radius r) against an upright cylinder (half-height
        // 0.4, radius 0.6), axes parallel, at offsets through every region of their Minkowski
        // difference: the side, the top and bottom, the rounded rim, and on the axis. The
        // expected push is worked out by hand from that difference (PHYS-26), and the core
        // matches it within 1e-5 m and 0.01°, under a yaw and a tilt of both.
        let r = R - SKIN;
        let cyl = Cylinder::new(0.4, 0.6);
        let half = 0.4 + HH;
        // (offset across, offset along the axis) to (depth, normal across, normal along).
        type Case = ((f32, f32), (f32, f32, f32));
        let cases: [Case; 7] = [
            ((0.5, 0.0), (r + 0.1, 1.0, 0.0)),
            ((0.0, half - 0.1), (r + 0.1, 0.0, 1.0)),
            ((0.2, -(half - 0.05)), (r + 0.05, 0.0, -1.0)),
            ((0.0, 0.0), (r + 0.6, 1.0, 0.0)),
            (
                (0.6 + 0.1, half + 0.1),
                (r - 0.1 * 2f32.sqrt(), 0.5f32.sqrt(), 0.5f32.sqrt()),
            ),
            ((0.6 + 0.2, 0.3), (r - 0.2, 1.0, 0.0)),
            ((0.1, half + 0.2), (r - 0.2, 0.0, 1.0)),
        ];
        let tilt = Rotation::from_rotation_z(0.3);
        for deg in (0..360).step_by(30) {
            let turn = tilt * yaw((deg as f32).to_radians());
            let (across, up) = (turn * Vector::X, turn * Vector::Y);
            for ((x, y), (depth, nx, ny)) in cases {
                let at = Pose::from_parts(Vector::new(3.0, -2.0, 1.0), turn);
                let pose2 = Pose::from_parts(at.translation - across * x - up * y, turn);
                let c = core(&at, &cyl, &pose2).expect("they overlap");
                let want = across * nx + up * ny;
                // atan2 of the cross and dot products: acos near 1 is coarse in `f32`.
                let off = c
                    .normal2
                    .cross(want)
                    .length()
                    .atan2(c.normal2.dot(want))
                    .to_degrees();
                assert!(
                    (c.dist + depth).abs() <= 1e-5 && off <= 0.01,
                    "({x}, {y}) at {deg}°: {c:?}, want depth {depth} along {want:?}"
                );
            }
        }
    }

    /// The full character capsule (radius 0.35) a gap `g` from a flat surface tilted `tilt`
    /// from the floor (0°) to a wall (90°), at a coordinate offset: the core query's distance
    /// error and normal error, worst over 24 yaws and 3 offsets along the surface. For PHYS-25
    /// PR B's mover, which rests on this number (addendum §5).
    fn accuracy(
        shape: &dyn Shape,
        surface: Pose,
        tilt: f32,
        gap: f32,
        offset: Vector,
    ) -> (f32, f32) {
        accuracy_on(shape, surface, tilt, gap, offset, false)
    }

    /// As [`accuracy`], on parry's general path for the whole capsule when `general`.
    fn accuracy_on(
        shape: &dyn Shape,
        surface: Pose,
        tilt: f32,
        gap: f32,
        offset: Vector,
        general: bool,
    ) -> (f32, f32) {
        let capsule = Capsule::new_y(HH, R);
        let (mut dist, mut deg) = (0.0f32, 0.0f32);
        for k in 0..24 {
            for along in [0.0f32, 0.37, -0.81] {
                let yaw_r = yaw(k as f32 * std::f32::consts::TAU / 24.0);
                let tilt_r = Rotation::from_rotation_z(-tilt);
                // The surface's normal is local +Y turned by the tilt then the yaw.
                let rot = yaw_r * tilt_r;
                let n = rot * Vector::Y;
                let side = rot * Vector::Z;
                // The capsule's nearest point to a tilted plane is on a sphere at a segment end.
                let reach = R + HH * n.dot(Vector::Y).abs();
                let at = offset + n * (reach + gap) + side * along;
                let pose2 =
                    Pose::from_parts(offset + rot * surface.translation, rot * surface.rotation);
                let c = if general {
                    pq::contact(
                        &Pose::from_translation(at),
                        &capsule,
                        &pose2,
                        shape,
                        2.0 * SKIN + 1e-3,
                    )
                    .ok()
                    .flatten()
                } else {
                    core_contact(
                        &Pose::from_translation(at),
                        &capsule,
                        &pose2,
                        shape,
                        2.0 * SKIN + 1e-3,
                    )
                };
                // A missed contact counts as an infinite error.
                let Some(c) = c else {
                    dist = f32::INFINITY;
                    continue;
                };
                // The exact gap of the f32 poses the query was given, in f64: the error measured
                // is the query's, not the rounding of the test's own positions far from 0.
                let nn = pose2.rotation * Vector::Y;
                let d64 = |v: Vector| [f64::from(v.x), f64::from(v.y), f64::from(v.z)];
                let (a, p0, n64) = (d64(at), d64(pose2.translation), d64(nn));
                let len = (n64[0] * n64[0] + n64[1] * n64[1] + n64[2] * n64[2]).sqrt();
                // The face is local y = -surface.y in the shape's frame (0.5 above a slab's centre).
                let along: f64 = (0..3).map(|i| (a[i] - p0[i]) * n64[i] / len).sum::<f64>()
                    + f64::from(surface.translation.y);
                let exact = along - f64::from(R) - f64::from(HH) * (n64[1] / len).abs();
                dist = dist.max((f64::from(c.dist) - exact).abs() as f32);
                deg = deg.max(
                    c.normal2
                        .normalize_or_zero()
                        .dot(n)
                        .clamp(-1.0, 1.0)
                        .acos()
                        .to_degrees(),
                );
            }
        }
        (dist, deg)
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib distance_accuracy -- --ignored --nocapture"]
    fn distance_accuracy_in_the_band() {
        const TAU: f32 = 1e-4;
        let gaps = [
            0.0,
            TAU,
            SKIN - 2.0 * TAU,
            SKIN - TAU,
            SKIN,
            SKIN + TAU,
            1.5 * SKIN,
            2.0 * SKIN,
        ];
        // Each surface's top face is local y = 0 through its pose's origin.
        let cuboid = Cuboid::new(Vector::new(5.0, 0.5, 5.0));
        let hull =
            ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(5.0, 0.5, 5.0))).unwrap();
        let mesh = TriMesh::new(
            vec![
                Vector::new(-5.0, 0.0, -5.0),
                Vector::new(5.0, 0.0, -5.0),
                Vector::new(5.0, 0.0, 5.0),
                Vector::new(-5.0, 0.0, 5.0),
            ],
            vec![[0, 2, 1], [0, 3, 2]],
        )
        .unwrap();
        let hf = HeightField::new(Array2::repeat(11, 11, 0.0), Vector::new(10.0, 1.0, 10.0));
        let below = Pose::from_translation(Vector::new(0.0, -0.5, 0.0));
        let shapes: [(&str, &dyn Shape, Pose); 4] = [
            ("cuboid", &cuboid, below),
            ("hull", &hull, below),
            ("trimesh", &mesh, Pose::IDENTITY),
            ("height field", &hf, Pose::IDENTITY),
        ];
        println!("| surface | offset | tilt | worst |dist error| over gaps 0 to 2 skin (m) | worst in the band skin-2tau to skin+tau (m) | worst normal (deg) |");
        println!("|---|---|---|---|---|---|");
        for offset in [0.0f32, 100.0, 1000.0] {
            let o = Vector::new(offset, 0.0, offset);
            for (label, shape, surface) in shapes {
                for tilt_deg in [0.0f32, 15.0, 30.0, 45.0, 60.0, 75.0, 90.0] {
                    let tilt = tilt_deg.to_radians();
                    let (mut all, mut band, mut deg) = (0.0f32, 0.0f32, 0.0f32);
                    for g in gaps {
                        let (d, n) = accuracy(shape, surface, tilt, g, o);
                        all = all.max(d);
                        if (SKIN - 2.0 * TAU..=SKIN + TAU).contains(&g) {
                            band = band.max(d);
                        }
                        deg = deg.max(n);
                    }
                    println!("| {label} | {offset} m | {tilt_deg}° | {all:.2e} | {band:.2e} | {deg:.3} |");
                }
            }
        }
    }

    #[test]
    #[ignore = "a measurement: cargo test -p euc_physics --lib distance_accuracy -- --ignored --nocapture"]
    fn distance_accuracy_by_surface_size() {
        // The same grading as above, with the surface's half-size swept: GJK works on the
        // shapes' support points in `f32`, and a face's far corners are as far away as the
        // surface is big, so the error grows with the surface (`ci-logs/phys24-distance-accuracy.md`).
        const TAU: f32 = 1e-4;
        let gaps = [
            0.0,
            TAU,
            SKIN - 2.0 * TAU,
            SKIN - TAU,
            SKIN,
            SKIN + TAU,
            1.5 * SKIN,
            2.0 * SKIN,
        ];
        println!("| surface | half-size (m) | core: worst |dist error| over gaps 0 to 2 skin (m) | core: in the band (m) | core: worst normal (deg) | general path: worst |dist error| (m) | general path: worst normal (deg) |");
        println!("|---|---|---|---|---|---|---|");
        for half in [5.0f32, 20.0, 50.0, 100.0, 250.0, 500.0, 1000.0] {
            let cuboid = Cuboid::new(Vector::new(half, 0.5, half));
            let hull =
                ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(half, 0.5, half)))
                    .unwrap();
            let mesh = TriMesh::new(
                vec![
                    Vector::new(-half, 0.0, -half),
                    Vector::new(half, 0.0, -half),
                    Vector::new(half, 0.0, half),
                    Vector::new(-half, 0.0, half),
                ],
                vec![[0, 2, 1], [0, 3, 2]],
            )
            .unwrap();
            let hf = HeightField::new(
                Array2::repeat(11, 11, 0.0),
                Vector::new(2.0 * half, 1.0, 2.0 * half),
            );
            let below = Pose::from_translation(Vector::new(0.0, -0.5, 0.0));
            let shapes: [(&str, &dyn Shape, Pose); 4] = [
                ("cuboid", &cuboid, below),
                ("hull", &hull, below),
                ("trimesh", &mesh, Pose::IDENTITY),
                ("height field", &hf, Pose::IDENTITY),
            ];
            for (label, shape, surface) in shapes {
                let (mut all, mut band, mut deg) = (0.0f32, 0.0f32, 0.0f32);
                let (mut gen_all, mut gen_deg) = (0.0f32, 0.0f32);
                for tilt_deg in [0.0f32, 15.0, 30.0, 45.0, 60.0, 75.0, 90.0] {
                    for g in gaps {
                        let (d, n) = accuracy_on(
                            shape,
                            surface,
                            tilt_deg.to_radians(),
                            g,
                            Vector::ZERO,
                            true,
                        );
                        gen_all = gen_all.max(d);
                        gen_deg = gen_deg.max(n);
                        let (d, n) =
                            accuracy(shape, surface, tilt_deg.to_radians(), g, Vector::ZERO);
                        all = all.max(d);
                        if (SKIN - 2.0 * TAU..=SKIN + TAU).contains(&g) {
                            band = band.max(d);
                        }
                        deg = deg.max(n);
                    }
                }
                println!("| {label} | {half} | {all:.2e} | {band:.2e} | {deg:.3} | {gen_all:.2e} | {gen_deg:.3} |");
            }
        }
    }

    #[test]
    fn canary_parrys_cast_is_still_off_near_its_target() {
        // The cast/mover addendum (2026-11-15, `reviews/phys24-plan-review.md` §5): parry's
        // shape cast starting within about 2e-3 m of its target is not exact. The full capsule a
        // skin from a 10 m cuboid wall, cast 0.1 m at 1° into it with target `skin − τ`: the
        // exact time of impact is τ / sin 1° = 0.0057 m; parry gives 0.0160 m (in the C5
        // harness's scene, 0.0011 m with a normal 76° off). It pins parry's wrong value on
        // purpose: a parry bump that moves it fails here and gets looked at, and if the cast is
        // fixed PHYS-25's mover can be revisited.
        let tau = 1e-4f32;
        let wall = Cuboid::new(Vector::new(5.0, 0.5, 5.0));
        let pose2 = Pose::from_parts(
            Vector::new(-0.5, 0.0, 0.0),
            Rotation::from_rotation_z(-std::f32::consts::FRAC_PI_2),
        );
        let a = 1f32.to_radians();
        let dir = Vector::new(-a.sin(), 0.0, a.cos());
        let opts = ShapeCastOptions {
            max_time_of_impact: 0.1,
            target_distance: SKIN - tau,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        let at = Pose::from_translation(Vector::new(R + SKIN, 0.0, 0.0));
        let hit = pq::cast_shapes(
            &at,
            dir,
            &Capsule::new_y(HH, R),
            &pose2,
            Vector::ZERO,
            &wall,
            opts,
        )
        .unwrap();
        let exact = tau / a.sin();
        let h = hit.expect("the cast reaches the wall");
        let off = (h.time_of_impact - exact).abs();
        assert!(
            off > 1e-3,
            "the cast addendum: parry's near-target cast is now within {off} m: {h:?}"
        );
    }

    /// The configurations of `ci-logs/phys22-measure.md`'s near-touch rows (a tall cuboid or a
    /// hull box wall 0.1 to 5 mm into the shrunk capsule depenetration queries) where parry's
    /// general path is more than 1° off: (wall pose, the wall's normal).
    fn general_path_failures(shape: &dyn Shape) -> Vec<(Pose, Vector)> {
        let mut out = Vec::new();
        for depth in NEAR {
            for deg in (0..360).step_by(5) {
                for slide in [0.0f32, 0.37, -0.81] {
                    let rot = yaw((deg as f32).to_radians());
                    let pose = Pose::from_parts(
                        rot * Vector::new((R - SKIN) - depth + 0.5, 0.0, slide),
                        rot,
                    );
                    let face = rot * -Vector::X;
                    if let Some(c) = general(&Pose::IDENTITY, shape, &pose)
                        && c.normal2
                            .normalize_or_zero()
                            .dot(face)
                            .clamp(-1.0, 1.0)
                            .acos()
                            .to_degrees()
                            > 1.0
                    {
                        out.push((pose, face));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn a_pawn_walking_along_a_wall_at_a_near_touch_is_never_pushed_up() {
        // The original symptom, through `move_and_slide`: at every configuration where parry's
        // general path is off (14 against a tall cuboid, 68 against a hull box; PHYS-22's
        // measurement), a pawn walking along the wall moves along it with no push upwards. The
        // general path (`faults::set_core_query_off`) pushes up to 4 cm upwards there.
        use crate::{
            BodyDesc, CharacterShape, ColliderDesc, MoveSettings, PhysicsWorld, PhysicsWorldDesc,
            ShapeRef,
        };
        use euc_math::{DVec3, Quat as EQuat, Vec3 as EVec3};
        let hull_shape =
            ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(0.5, 2.0, 2.0))).unwrap();
        let cases = [
            (
                ShapeRef::cuboid(EVec3::new(0.5, 2.0, 2.0)),
                general_path_failures(&Cuboid::new(Vector::new(0.5, 2.0, 2.0))),
                14,
            ),
            (
                ShapeRef::ConvexHull {
                    points: box_points(Vector::new(0.5, 2.0, 2.0))
                        .iter()
                        .map(|p| EVec3::new(p.x, p.y, p.z))
                        .collect(),
                },
                general_path_failures(&hull_shape),
                68,
            ),
        ];
        let shape = CharacterShape::default();
        let (mut up_now, mut up_before) = (0.0f32, 0.0f32);
        for (wall, failures, count) in cases {
            assert_eq!(failures.len(), count, "{wall:?}");
            for (pose, face) in failures {
                let mut world = PhysicsWorld::new(PhysicsWorldDesc {
                    deterministic: true,
                    ..PhysicsWorldDesc::default()
                })
                .unwrap();
                let q = pose.rotation;
                let body = world
                    .create_body(&BodyDesc {
                        rotation: EQuat::from_axis_angle(
                            EVec3::new(0.0, 1.0, 0.0),
                            2.0 * q.y.atan2(q.w),
                        ),
                        ..BodyDesc::fixed(WorldPos(DVec3::new(
                            f64::from(pose.translation.x),
                            f64::from(pose.translation.y),
                            f64::from(pose.translation.z),
                        )))
                    })
                    .unwrap();
                world
                    .attach_collider(body, &ColliderDesc::new(wall.clone()))
                    .unwrap();
                let query = world.query();
                // The capsule's centre at the origin, as in the measurement.
                let foot = WorldPos(DVec3::new(0.0, -f64::from(shape.center_height()), 0.0));
                let along = face.cross(Vector::Y) * 0.05;
                let walk = |off: bool| {
                    let was = crate::faults::set_core_query_off(off);
                    let r = crate::move_and_slide(
                        &query,
                        &shape,
                        foot,
                        EVec3::new(along.x, along.y, along.z),
                        &MoveSettings::default(),
                        &QueryFilter::default(),
                    );
                    crate::faults::set_core_query_off(was);
                    r
                };
                let now = walk(false);
                assert!(
                    now.displacement.y.abs() <= 1e-4,
                    "{wall:?} at {pose:?}: {now:?}"
                );
                up_now = up_now.max(now.displacement.y.abs());
                up_before = up_before.max(walk(true).displacement.y);
            }
        }
        assert!(
            up_now <= 1e-4 && up_before > 0.01,
            "now {up_now}, before PHYS-24 {up_before}"
        );
    }

    /// A seeded sweep of core contacts against `shapes` in turn, at depths on both sides of the
    /// radius and of `single_handover()` (both paths), hashed bit for bit: the distance, both
    /// normals and both witness points.
    fn seeded_core_hash(shapes: &[(Box<dyn Shape>, f32)]) -> String {
        let mut seed = 0x0024_c0e5u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let (mut h, mut deep_side, mut shallow_side) = (blake3::Hasher::new(), 0, 0);
        let (mut handed_over, mut on_core) = (0, 0);
        for i in 0..2_000 {
            let (shape, half_x) = &shapes[i % shapes.len()];
            let depth = next() * 0.8 - 0.03;
            let rot = yaw(next() * std::f32::consts::TAU);
            let at = Pose::from_translation(Vector::new(
                next() * 100.0 - 50.0,
                next() * 5.0,
                next() * 100.0 - 50.0,
            ));
            let pose = Pose::from_parts(
                at.translation
                    + rot * Vector::new((R - SKIN) - depth + half_x, next() - 0.5, next() - 0.5),
                rot,
            );
            if depth > R - SKIN {
                deep_side += 1;
            } else {
                shallow_side += 1;
            }
            if (R - SKIN) - depth < single_handover() {
                handed_over += 1;
            } else {
                on_core += 1;
            }
            if let Some(c) = core(&at, &**shape, &pose) {
                for v in [
                    c.dist,
                    c.normal1.x,
                    c.normal1.y,
                    c.normal1.z,
                    c.normal2.x,
                    c.normal2.y,
                    c.normal2.z,
                    c.point1.x,
                    c.point1.y,
                    c.point1.z,
                    c.point2.x,
                    c.point2.y,
                    c.point2.z,
                ] {
                    h.update(&v.to_bits().to_le_bytes());
                }
            }
        }
        assert!(
            deep_side > 300 && shallow_side > 300 && handed_over > 300 && on_core > 300,
            "{deep_side} {shallow_side} {handed_over} {on_core}"
        );
        h.finalize().to_hex().to_string()
    }

    #[test]
    fn the_core_results_hash_the_same_on_every_build() {
        // Determinism: a box, a hull, a round cuboid and a cylinder, no composite, so PHYS-29's
        // rebase must leave it as it is (PR #443's delta review, G5).
        let shapes: [(Box<dyn Shape>, f32); 4] = [
            (Box::new(Cuboid::new(Vector::new(0.5, 2.0, 2.0))), 0.5),
            (
                Box::new(
                    ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(0.5, 2.0, 2.0)))
                        .unwrap(),
                ),
                0.5,
            ),
            (
                Box::new(RoundCuboid {
                    inner_shape: Cuboid::new(Vector::new(0.45, 2.0, 2.0)),
                    border_radius: 0.05,
                }),
                0.5,
            ),
            (Box::new(Cylinder::new(HH, 0.5)), 0.5),
        ];
        // PHYS-29's moved hull support map (D6) moved it; with `hullshift` off it is PHYS-24's.
        // PHYS-30's handover at `CORE_EXACT_GAP` moved it again; with `phys30` off it is PHYS-29's.
        // PHYS-26's closed form for the upright cylinder moved it again (below).
        // PHYS-31's band below `CORE_EXACT_GAP` moved it again; with `phys31` off it is the
        // value before (56e02747…), and each older token below is as it was.
        assert_eq!(
            seeded_core_hash(&shapes),
            "c3e674ccad3e7fbd98ec81ddd0086adca0ef8b867ff81b7f976e85f50d8f81bc"
        );
        #[cfg(feature = "test-faults")]
        {
            let _band = crate::faults::band_off_guard();
            assert_eq!(
                seeded_core_hash(&shapes),
                "56e02747073b5775f1cdb4983601d039e322c58a9323018dfd5dfe9bbc0faa02"
            );
            // PHYS-26's closed form for the cylinder moved it; with `phys26` off it is PHYS-30's.
            let was26 = crate::faults::set_parallel_cylinder_off(true);
            assert_eq!(
                seeded_core_hash(&shapes),
                "c68535c624733bddb10f78615f901aca53cbfe62eef9e7e6f754c64cb56ebe56"
            );
            let was30 = crate::faults::set_exact_handover_off(true);
            let phys29 = seeded_core_hash(&shapes);
            let was = crate::faults::set_hullshift_off(true);
            let before = seeded_core_hash(&shapes);
            crate::faults::set_hullshift_off(was);
            crate::faults::set_exact_handover_off(was30);
            crate::faults::set_parallel_cylinder_off(was26);
            assert_eq!(
                phys29,
                "dc93207221ff4341445270a0610f62af971b2386db2702d81c2b0a7d962d7468"
            );
            assert_eq!(
                before,
                "94257fbf8274ce68e75614735b9429ceacf14d9f56ac107e502b47cf5a2a801d"
            );
        }
    }

    #[test]
    fn the_trimesh_core_hash_the_same_on_every_build() {
        // A trimesh wall alone: it takes `core_contact`'s own handover, which no accuracy test
        // can tell apart (both sides of it are exact there). The one existing pin PHYS-29 moves
        // (PR #443's delta review, G5; PHYS-29's D10 and D25): under `rebase`, `triclip` and
        // `handover`, recorded with each token off in turn; with `rebase` off it is PHYS-24's.
        let shapes: [(Box<dyn Shape>, f32); 1] = [(Box::new(wall_mesh(4.0)), 0.0)];
        // PHYS-31's band moved it; with `phys31` off it is the value before (0bb74a5b…).
        assert_eq!(
            seeded_core_hash(&shapes),
            "8cfb180c51ebbd0dd7b3dd0cc2d724e97b3c2eaaf6e94c457b716788fff259de"
        );
        #[cfg(feature = "test-faults")]
        {
            let _band = crate::faults::band_off_guard();
            assert_eq!(
                seeded_core_hash(&shapes),
                "0bb74a5b4cbcb05d1f5a22ce11142b35e6b59afa77e2ef934b4a43e417209405"
            );
            let off = |set: fn(bool) -> bool| {
                let was = set(true);
                let h = seeded_core_hash(&shapes);
                set(was);
                h
            };
            assert_eq!(
                off(crate::faults::set_handover_off),
                "b0e4c6161e7d4b9b854d184075c5ecde1241a53cc9bb0a4b4d40ce606a2aed61"
            );
            assert_eq!(
                off(crate::faults::set_triclip_off),
                "7739e2a1a99f6ae0ff77920bf28fb8c2ac3807d955aff09354bb20147dc08a40"
            );
            assert_eq!(
                off(crate::faults::set_hullshift_off),
                "0bb74a5b4cbcb05d1f5a22ce11142b35e6b59afa77e2ef934b4a43e417209405"
            );
            assert_eq!(
                off(crate::faults::set_rebase_off),
                "69107c8acaf4468aaa51455821120ba1eab48354fa87f5561d2c7a92d38b56dc"
            );
        }
    }

    /// PHYS-29's composite scene (`reviews/phys29-plan-review.md`, D1 and D10): a 2 m grid patch
    /// 500 m from its own origin, a height field of 50 m cells, a two-triangle mesh with 1.5 km
    /// edges, and a compound whose cuboid and hull parts sit 300 m from its origin (the hull's
    /// points 20 m from the part's own). 2,000 seeded upright capsules over them, from 5 cm
    /// clear to 25 cm deep, each shape at `offset` in x and z plus up to 50 m: the bits of every
    /// contact, with its part index.
    fn composite_scene_hash(offset: f32) -> String {
        use rapier3d::parry::shape::{Compound, SharedShape};
        let grid = {
            let (n, cell, at) = (10u32, 2.0f32, Vector::new(300.0, 0.0, -400.0));
            let mut v = Vec::new();
            for i in 0..=n {
                for j in 0..=n {
                    let x = -10.0 + j as f32 * cell;
                    let z = -10.0 + i as f32 * cell;
                    v.push(Vector::new(at.x + x, 0.0, at.z + z));
                }
            }
            let mut t = Vec::new();
            let id = |i: u32, j: u32| i * (n + 1) + j;
            for i in 0..n {
                for j in 0..n {
                    t.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                    t.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
                }
            }
            TriMesh::new(v, t).unwrap()
        };
        let field = HeightField::new(Array2::repeat(11, 11, 0.0), Vector::new(500.0, 1.0, 500.0));
        let s = 1500.0 / (2.0 * std::f32::consts::SQRT_2);
        let big = TriMesh::new(
            vec![
                Vector::new(-s, 0.0, -s),
                Vector::new(s, 0.0, -s),
                Vector::new(s, 0.0, s),
                Vector::new(-s, 0.0, s),
            ],
            vec![[0, 2, 1], [0, 3, 2]],
        )
        .unwrap();
        let hull_points: Vec<Vector> = box_points(Vector::new(2.0, 0.5, 2.0))
            .into_iter()
            .map(|p| p + Vector::new(20.0, -0.5, 0.0))
            .collect();
        let compound = Compound::new(vec![
            (
                Pose::from_translation(Vector::new(290.0, -0.5, 0.0)),
                SharedShape::cuboid(5.0, 0.5, 5.0),
            ),
            (
                Pose::from_parts(Vector::new(300.0, 0.0, 0.0), yaw(0.3)),
                SharedShape::convex_hull(&hull_points).unwrap(),
            ),
        ]);
        // Each shape with points on its top face, in its own frame.
        let shapes: [(&dyn Shape, [Vector; 2]); 4] = [
            (
                &grid,
                [
                    Vector::new(300.37, 0.0, -400.81),
                    Vector::new(302.0, 0.0, -398.0),
                ],
            ),
            (
                &field,
                [Vector::new(100.0, 0.0, 60.0), Vector::new(-37.0, 0.0, 81.0)],
            ),
            (
                &big,
                [
                    Vector::new(37.0, 0.0, -81.0),
                    Vector::new(-300.0, 0.0, 200.0),
                ],
            ),
            (
                &compound,
                [
                    Vector::new(290.0, 0.0, 1.0),
                    Pose::from_parts(Vector::new(300.0, 0.0, 0.0), yaw(0.3))
                        * Vector::new(20.5, 0.0, 0.5),
                ],
            ),
        ];
        let mut seed = 0x0029_c0e5u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let mut h = blake3::Hasher::new();
        let mut contacts = 0;
        for i in 0..2_000 {
            let (shape, points) = shapes[i % shapes.len()];
            let p = points[(i / shapes.len()) % 2];
            let depth = next() * 0.3 - 0.05;
            let rot = yaw(next() * std::f32::consts::TAU);
            let pose = Pose::from_parts(
                Vector::new(
                    offset + next() * 100.0 - 50.0,
                    next() * 5.0,
                    offset + next() * 100.0 - 50.0,
                ),
                rot,
            );
            let slide = Vector::new(next() - 0.5, 0.0, next() - 0.5);
            let at = Pose::from_translation(
                pose * (p + slide) + Vector::new(0.0, HH + (R - SKIN) - depth, 0.0),
            );
            if let Some(c) = core(&at, shape, &pose) {
                contacts += 1;
                h.update(&c.subshape2.to_le_bytes());
                for v in [
                    c.dist,
                    c.normal1.x,
                    c.normal1.y,
                    c.normal1.z,
                    c.normal2.x,
                    c.normal2.y,
                    c.normal2.z,
                    c.point1.x,
                    c.point1.y,
                    c.point1.z,
                    c.point2.x,
                    c.point2.y,
                    c.point2.z,
                ] {
                    h.update(&v.to_bits().to_le_bytes());
                }
            }
        }
        assert!(contacts > 1_500, "{contacts}");
        h.finalize().to_hex().to_string()
    }

    #[test]
    fn the_composite_scene_hashes_the_same_on_every_build() {
        // PHYS-29's new pin (D10), at the world offsets of S5. With each switch off it is the
        // value before that change; with `rebase` off, PHYS-24's (246e61f8, the same scene
        // run there), bit for bit at every offset (D1).
        let pins = [
            (
                0.0,
                "90e562873286ec48d491899419982101486df7d77074be24db8d9e0d3195707f",
                "bf99b696fae6a7b601f68d9dec0b05f1408e2e3f953c11e248a2e0332e4fdcf9",
                "db4d8a6cb03a00891b959c860c1c7144304ed0dddb4758b1cd3efb6efce489f0",
                "354e3af83ea161a40caa4e28be87724eb397fac20807b543c2497813ed12e344",
            ),
            (
                100.0,
                "38a8383f783797f288907735de8793b17067f4f21d4b65e7da2c13c152244b1a",
                "db9f62672ed7edabaa808d4d405bd52f6435b445c54f7923da7e2525472810db",
                "d0fbdaabd7a95aaf1e3ff24980f9ea146b2eed2dd92264d49c27265abe2fc678",
                "ae64dd864318e9e6dbbe7149d6674ea28c6a7d2cce23f7b04789a6bb1efd6ad9",
            ),
            (
                1000.0,
                "78df5017104e59ced425432a2be0f60f7de2df8f0e42c95bfd1c48e8808e6732",
                "37644e133ed301a3e5deb2cbc00e5b43767240127c4c618fa53a3dc27b5cbd3a",
                "c20ee08e6b6eae83a80d887d1f675ba104b50beef3ab41a0900f380914acd3f4",
                "8bf152433454e6425042be623a843c3adc142512a274f412950b8cd910fb37ac",
            ),
        ];
        for (offset, on, _no_triclip, _no_hullshift, _before) in pins {
            assert_eq!(composite_scene_hash(offset), on, "at {offset} m");
            #[cfg(feature = "test-faults")]
            for (off, want) in [
                (
                    crate::faults::set_triclip_off as fn(bool) -> bool,
                    _no_triclip,
                ),
                (crate::faults::set_hullshift_off, _no_hullshift),
                (crate::faults::set_rebase_off, _before),
            ] {
                let was = off(true);
                let got = composite_scene_hash(offset);
                off(was);
                assert_eq!(got, want, "at {offset} m");
            }
        }
    }

    #[test]
    fn a_contact_at_the_bands_edge_is_kept() {
        // C1: whether a contact is reported does not change by moving the radius into the
        // prediction: at the edge, ±1e-4.
        let tall = Cuboid::new(Vector::new(0.5, 2.0, 2.0));
        for (gap, reported) in [(WANT - 1e-4, true), (WANT + 1e-4, false)] {
            for deg in (0..360).step_by(5) {
                let rot = yaw((deg as f32).to_radians());
                let pose =
                    Pose::from_parts(rot * Vector::new((R - SKIN) + gap + 0.5, 0.0, 0.0), rot);
                let general = pq::contact(&Pose::IDENTITY, &inner(), &pose, &tall, WANT).unwrap();
                let c = core(&Pose::IDENTITY, &tall, &pose);
                assert_eq!(c.is_some(), reported, "{gap} at {deg}°");
                assert_eq!(general.is_some(), reported, "{gap} at {deg}°");
            }
        }
    }

    #[test]
    fn the_witness_points_lie_on_both_surfaces() {
        // C2: the core's witness is on the segment; the capsule's is the radius further out.
        let tall = Cuboid::new(Vector::new(0.5, 2.0, 2.0));
        // A round cuboid and a round hull go through their inner shape with the border added to
        // the radius: the witnesses go back to the capsule and out to the rounded surface (PR
        // #443's delta review, G1), at every depth and one past the border.
        let border = 0.05;
        let inner_box = Cuboid::new(Vector::new(0.5 - border, 2.0, 2.0));
        let inner_hull =
            ConvexPolyhedron::from_convex_hull(&box_points(Vector::new(0.5 - border, 2.0, 2.0)))
                .unwrap();
        let rc = RoundCuboid {
            inner_shape: inner_box,
            border_radius: border,
        };
        let rh = RoundShape {
            inner_shape: inner_hull.clone(),
            border_radius: border,
        };
        let rounds: [(&str, &dyn Shape, &dyn PointQuery); 2] = [
            ("round cuboid", &rc, &inner_box),
            ("round hull", &rh, &inner_hull),
        ];
        for (label, shape, inner_shape) in rounds {
            for depth in DEPTHS.into_iter().chain([R - SKIN + 2.0 * border]) {
                for deg in (0..360).step_by(5) {
                    let rot = yaw((deg as f32).to_radians());
                    let pose = Pose::from_parts(
                        rot * Vector::new((R - SKIN) - depth + 0.5, 0.1, 0.37),
                        rot,
                    );
                    let c = core(&Pose::IDENTITY, shape, &pose).unwrap();
                    let on_capsule =
                        inner().segment.distance_to_local_point(c.point1, true) - (R - SKIN);
                    assert!(
                        on_capsule.abs() <= 1e-5,
                        "{label}, {depth} at {deg}°: {on_capsule}"
                    );
                    let local = pose.inverse_transform_point(c.point2);
                    let off = inner_shape.distance_to_local_point(local, true) - border;
                    assert!(
                        off.abs() <= 1e-5,
                        "{label}, {depth} at {deg}°: {local:?} {off}"
                    );
                }
            }
        }
        for depth in DEPTHS {
            for deg in (0..360).step_by(5) {
                let rot = yaw((deg as f32).to_radians());
                let pose =
                    Pose::from_parts(rot * Vector::new((R - SKIN) - depth + 0.5, 0.1, 0.37), rot);
                let c = core(&Pose::IDENTITY, &tall, &pose).unwrap();
                let on_capsule =
                    inner().segment.distance_to_local_point(c.point1, true) - (R - SKIN);
                assert!(on_capsule.abs() <= 1e-5, "{depth} at {deg}°: {on_capsule}");
                let local = pose.inverse_transform_point(c.point2);
                let on_box = (local.x.abs() - 0.5)
                    .abs()
                    .min((local.y.abs() - 2.0).abs())
                    .min((local.z.abs() - 2.0).abs());
                assert!(on_box <= 1e-5, "{depth} at {deg}°: {local:?}");
            }
        }
    }

    #[test]
    fn every_engine_shape_is_placed_in_one_group() {
        // A new `ShapeRef` or cooked shape kind fails to compile here until it is placed: flat
        // faces hand over past the radius, everything else stays on the core.
        use crate::ShapeRef as S;
        use euc_math::Vec3 as V;
        let group = |s: &S| -> bool {
            match s {
                S::Box { .. }
                | S::ConvexHull { .. }
                | S::TriMesh { .. }
                | S::HeightField { .. } => true,
                S::Sphere { .. } | S::Capsule { .. } | S::Cylinder { .. } => false,
                S::Cooked(c) => match c.shape() {
                    euc_physics_format::CookedShape::Convex(_)
                    | euc_physics_format::CookedShape::Compound(_)
                    | euc_physics_format::CookedShape::TriMesh(_)
                    | euc_physics_format::CookedShape::HeightField(_) => true,
                },
            }
        };
        let shapes = [
            S::cuboid(V::new(1.0, 1.0, 1.0)),
            S::ConvexHull {
                points: box_points(Vector::ONE)
                    .iter()
                    .map(|p| V::new(p.x, p.y, p.z))
                    .collect(),
            },
            S::TriMesh {
                vertices: vec![
                    V::new(0.0, 0.0, 0.0),
                    V::new(1.0, 0.0, 0.0),
                    V::new(0.0, 0.0, 1.0),
                ],
                indices: vec![[0, 2, 1]],
            },
            S::HeightField {
                rows: 3,
                cols: 3,
                heights: vec![0.0; 9],
                scale: V::new(4.0, 1.0, 4.0),
            },
            S::sphere(0.5),
            S::capsule(0.5, 0.3),
            S::Cylinder {
                half_height: 0.5,
                radius: 0.3,
            },
        ];
        for s in &shapes {
            let built = crate::convert::shared_shape(s).unwrap();
            assert_eq!(hands_over(&*built), group(s), "{s:?}");
            // PHYS-29's D19(c) and Amendment 3: no shape becomes a half-space (parry's contact
            // with one second takes the pose the wrong way round) or a lone triangle (not
            // rebased; it lost 0.6° at 500 m in `ci-logs/phys29-m4-epsilon.log`). The cooked
            // kinds are checked in `cooked.rs`.
            use rapier3d::parry::shape::TypedShape as T;
            assert!(
                !matches!(
                    built.as_typed_shape(),
                    T::HalfSpace(_) | T::Triangle(_) | T::RoundTriangle(_)
                ),
                "{s:?}"
            );
        }
        // Parry's own shapes the rule names, built directly.
        let rc = RoundCuboid {
            inner_shape: Cuboid::new(Vector::ONE),
            border_radius: 0.05,
        };
        assert!(hands_over(&rc));
        let parts = vec![
            (Pose::IDENTITY, SharedShape::cuboid(1.0, 1.0, 1.0)),
            (
                Pose::from_translation(Vector::X * 3.0),
                SharedShape::convex_hull(&box_points(Vector::ONE)).unwrap(),
            ),
        ];
        assert!(hands_over(&*SharedShape::compound(parts.clone())));
        let mut mixed = parts;
        mixed.push((
            Pose::from_translation(Vector::Z * 3.0),
            SharedShape::ball(0.5),
        ));
        assert!(!hands_over(&*SharedShape::compound(mixed)));
        assert!(!hands_over(&rapier3d::parry::shape::Cone::new(0.5, 0.3)));
    }

    #[test]
    fn the_core_and_margin_are_the_ones_parry_uses() {
        // C1: `as_polygonal_feature_map` gives the capsule's segment and radius.
        let c = inner();
        let (_, r) = c.as_polygonal_feature_map().unwrap();
        assert_eq!(r, c.radius);
    }

    #[test]
    fn canary_parrys_whole_capsule_contact_is_still_off_at_a_near_touch() {
        // It pins parry's wrong result on purpose: a parry bump that moves it fails here and gets
        // looked at, and if the general path is fixed PHYS-24 can be revisited.
        let tall = Cuboid::new(Vector::new(0.5, 2.0, 2.0));
        let mut worst = 0.0f32;
        for deg in (0..360).step_by(5) {
            for slide in [0.0f32, 0.37, -0.81] {
                let rot = yaw((deg as f32).to_radians());
                let pose =
                    Pose::from_parts(rot * Vector::new((R - SKIN) - 0.001 + 0.5, 0.0, slide), rot);
                if let Some(c) = pq::contact(&Pose::IDENTITY, &inner(), &pose, &tall, WANT).unwrap()
                {
                    let off = c
                        .normal2
                        .normalize_or_zero()
                        .dot(rot * -Vector::X)
                        .clamp(-1.0, 1.0)
                        .acos();
                    worst = worst.max(off.to_degrees());
                }
            }
        }
        assert!(
            worst > 10.0,
            "PHYS-24: parry's general path is now within {worst}° at 1 mm"
        );
    }

    /// D25's composite floors: a 1 m grid mesh with a vertex shared by six triangles at the
    /// spot (0, 0), a height field of 1 m cells with the same vertex, and two flush cuboid parts
    /// with their seam there; each with its top at y = 0 and `offset` added.
    fn shared_feature_floors(offset: Vector) -> Vec<(&'static str, Box<dyn Shape>, Pose)> {
        use rapier3d::parry::shape::{Compound, SharedShape};
        let mut v = Vec::new();
        for i in 0..=6 {
            for j in 0..=6 {
                v.push(Vector::new(-3.0 + j as f32, 0.0, -3.0 + i as f32));
            }
        }
        let id = |i: u32, j: u32| i * 7 + j;
        let mut t = Vec::new();
        for i in 0..6 {
            for j in 0..6 {
                t.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                t.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            }
        }
        let at = Pose::from_translation(offset);
        vec![
            ("trimesh", Box::new(TriMesh::new(v, t).unwrap()), at),
            (
                "height field",
                Box::new(HeightField::new(
                    Array2::repeat(7, 7, 0.0),
                    Vector::new(6.0, 1.0, 6.0),
                )),
                at,
            ),
            (
                "compound",
                Box::new(Compound::new(vec![
                    (
                        Pose::from_translation(Vector::new(-1.25, -0.5, 0.0)),
                        SharedShape::cuboid(1.25, 0.5, 2.5),
                    ),
                    (
                        Pose::from_translation(Vector::new(1.25, -0.5, 0.0)),
                        SharedShape::cuboid(1.25, 0.5, 2.5),
                    ),
                ])),
                at,
            ),
        ]
    }

    /// The capsule over `spot` (relative to the floor's offset) with the lowest end of its core
    /// `gap` above the top, at tilts 0, 30 and 60° and 24 yaws.
    fn over_spot(offset: Vector, spot: Vector, gap: f32) -> impl Iterator<Item = Pose> {
        [0.0f32, 30.0, 60.0].into_iter().flat_map(move |tilt| {
            (0..24).map(move |k| {
                let rot = yaw(k as f32 * std::f32::consts::TAU / 24.0)
                    * Rotation::from_rotation_z(tilt.to_radians());
                Pose::from_parts(
                    offset + spot + Vector::Y * (HH * tilt.to_radians().cos() + gap),
                    rot,
                )
            })
        })
    }

    const SPOTS: [(&str, Vector); 3] = [
        ("shared feature", Vector::new(0.0, 0.0, 0.0)),
        ("face", Vector::new(0.37, 0.0, -0.81)),
        ("face 2", Vector::new(1.2, 0.0, 0.3)),
    ];

    #[test]
    fn composite_rows_near_shared_features_are_exact() {
        // PHYS-29's D22 and D25 rows: at a core gap of `CORE_EXACT_GAP` and more, every spot
        // (the vertex of six, the height field's vertex, the compound's seam, two face spots)
        // at offsets 0 and 500 m meets PHYS-24's bars: the normal straight up within 0.1° (the
        // floor is flat, so that is exact whatever the f32 placement), the distance within
        // 2e-7 m of the gap less the radius. PHYS-24's whole-capsule handover was 5° to 67° off
        // here within 1 cm (`ci-logs/phys29-d14-trace.log`).
        let mut failed = Vec::new();
        for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
            for (label, shape, pose2) in shared_feature_floors(offset) {
                // Just above `CORE_EXACT_GAP`: exactly at it, a case whose core distance rounds under
                // it takes PHYS-24's path, as at any threshold.
                for gap in [1e-1f32, 3e-2, 1e-2, 5e-3, CORE_EXACT_GAP * 1.01] {
                    for (spot_label, spot) in SPOTS {
                        let (mut deg, mut dist) = (0.0f32, 0.0f32);
                        for at in over_spot(offset, spot, gap) {
                            let Some(c) = core(&at, &*shape, &pose2) else {
                                failed.push(format!("{label} {spot_label} {gap}: none"));
                                continue;
                            };
                            let n = c.normal2.normalize_or_zero();
                            deg = deg.max(n.y.clamp(-1.0, 1.0).acos().to_degrees());
                            dist = dist.max((c.dist - (gap - (R - SKIN))).abs());
                        }
                        if deg > 0.1 || dist > 2e-7 {
                            failed.push(format!(
                                "{label} {spot_label} gap {gap} offset {}: {deg}°, {dist} m",
                                offset.length()
                            ));
                        }
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn below_a_sheet_the_contact_is_finite_deterministic_and_along_the_face() {
        // D17 (#466's F2): the core's low end under a sheet, the segment crossing it, at
        // −1e-5, −1e-3, −1 cm and −r/2, tilts 0, 30 and 60°, 24 yaws, at the shared feature and
        // two face spots, offsets 0 and 500 m: a one-triangle mesh, the 1 m grid mesh and the
        // height field. Below `CORE_EXACT_GAP` these take PHYS-24's composite path (D28), so this
        // records main's behaviour under the bar: finite, the same bits on a second query, the
        // normal within 0.1° of ±the face normal, and |distance| at most r + |h| (+ 1e-5). A
        // sheet has no inside, so which side the push goes to is a recorded limit, printed. The
        // angle bar is reported per row, not asserted: on the grid mesh and the height field it
        // is broken by main's path (up to 90° at the shared vertex and deeper than 1 cm), which
        // is PHYS-31's input (`ci-logs/phys29-d17-below-a-sheet.log`).
        // With PHYS-31's band off this is the record of the rule before it; the band's own bar is
        // `phys31_rows::below_a_sheet_the_push_is_never_through`.
        #[cfg(feature = "test-faults")]
        let _band = crate::faults::band_off_guard();
        let r = R - SKIN;
        let mut failed = Vec::new();
        let (mut up, mut down) = (0usize, 0usize);
        let mut bar = std::collections::BTreeMap::new();
        for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
            let mut floors: Vec<(&str, Box<dyn Shape>, Pose)> = shared_feature_floors(offset)
                .into_iter()
                .filter(|(label, ..)| *label != "compound")
                .collect();
            floors.push((
                "one triangle",
                Box::new(
                    TriMesh::new(
                        vec![
                            Vector::new(-6.0, 0.0, -4.0),
                            Vector::new(0.0, 0.0, 8.0),
                            Vector::new(6.0, 0.0, -4.0),
                        ],
                        vec![[0, 1, 2]],
                    )
                    .unwrap(),
                ),
                Pose::from_translation(offset),
            ));
            for (label, shape, pose2) in &floors {
                for h in [-1e-5f32, -1e-3, -1e-2, -r / 2.0] {
                    for (spot_label, spot) in SPOTS {
                        for at in over_spot(offset, spot, h) {
                            let case =
                                format!("{label} {spot_label} h {h} offset {}", offset.length());
                            let Some(c) = core(&at, &**shape, pose2) else {
                                failed.push(format!("{case}: none"));
                                continue;
                            };
                            let again = core(&at, &**shape, pose2).unwrap();
                            // And it is main's result (PHYS-24's composite path), bit for bit.
                            #[cfg(feature = "test-faults")]
                            {
                                let was = crate::faults::set_rebase_off(true);
                                let main = core(&at, &**shape, pose2);
                                crate::faults::set_rebase_off(was);
                                let main = main.map(|m| {
                                    (m.dist.to_bits(), m.normal2.to_array().map(f32::to_bits))
                                });
                                if main
                                    != Some((
                                        c.dist.to_bits(),
                                        c.normal2.to_array().map(f32::to_bits),
                                    ))
                                {
                                    failed.push(format!("{case}: not main's result"));
                                }
                            }
                            let n = c.normal2.normalize_or_zero();
                            let deg = n.y.abs().clamp(-1.0, 1.0).acos().to_degrees();
                            if !(c.dist.is_finite() && n.is_finite())
                                || c.dist.to_bits() != again.dist.to_bits()
                                || c.normal2.to_array().map(f32::to_bits)
                                    != again.normal2.to_array().map(f32::to_bits)
                            {
                                failed.push(format!("{case}: not finite or not deterministic"));
                            }
                            let key = format!(
                                "{label:13} {spot_label:14} h {h:<9} {:>3} m",
                                offset.length() as u32
                            );
                            let e = bar.entry(key).or_insert((0usize, 0usize, 0.0f32, 0.0f32));
                            e.0 += 1;
                            if deg > 0.1 || c.dist.abs() > r + h.abs() + 1e-5 {
                                e.1 += 1;
                            }
                            e.2 = e.2.max(deg);
                            e.3 = e.3.max(c.dist.abs() - (r + h.abs()));
                            if n.y > 0.0 {
                                up += 1;
                            } else {
                                down += 1;
                            }
                        }
                    }
                }
            }
        }
        println!("below a sheet: {up} pushed up (out of the face's top), {down} down");
        println!("floor         spot           h           offset | cases | over the bar | worst angle off ±face (°) | worst |dist| over r + |h| (m)");
        for (k, (n, over, deg, ex)) in &bar {
            println!("{k} | {n} | {over} | {deg:.3} | {ex:.3e}");
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[cfg(feature = "test-faults")]
    #[test]
    fn below_the_exact_gap_a_composite_is_phys24s_bit_for_bit() {
        // With PHYS-31's band off: the band now answers below `CORE_EXACT_GAP`.
        let _band = crate::faults::band_off_guard();
        // D28's attribution: with the nearest part's core under `CORE_EXACT_GAP`, a composite's
        // contact is PHYS-24's composite path exactly (here: with PHYS-29's rebase switched off,
        // which is main's), at the shared features and faces, at 0 and 500 m, and with the
        // compound's parts entered. Bit for bit: distance, normals, points and part index.
        let bits = |c: Option<pq::Contact>| {
            c.map(|c| {
                (
                    c.dist.to_bits(),
                    [c.normal1, c.normal2, c.point1, c.point2]
                        .map(|v| v.to_array().map(f32::to_bits)),
                    c.subshape1,
                    c.subshape2,
                )
            })
        };
        let mut cases = 0;
        for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
            for (label, shape, pose2) in shared_feature_floors(offset) {
                let mut gaps = vec![2.9e-3f32, 1e-3, 1e-4, 3e-5, 1e-5, 1e-6, 0.0];
                if label == "compound" {
                    gaps.extend([-1e-5f32, -1e-3, -1e-2, -(R - SKIN) / 2.0]);
                }
                for gap in gaps {
                    for (spot_label, spot) in SPOTS {
                        for at in over_spot(offset, spot, gap) {
                            let now = core(&at, &*shape, &pose2);
                            let was = crate::faults::set_rebase_off(true);
                            let pr1 = core(&at, &*shape, &pose2);
                            crate::faults::set_rebase_off(was);
                            assert_eq!(
                                bits(now),
                                bits(pr1),
                                "{label} {spot_label} {gap} {offset:?}"
                            );
                            cases += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 2 * 3 * 72 * (7 * 3) + 2 * 72 * 3 * 4);
    }

    /// D25's shared-feature rows for the composite pins: the floors of
    /// `shared_feature_floors` at `offset`, every spot, gaps from 1 cm through `CORE_EXACT_GAP`
    /// to 1e-5 (and the compound's parts entered), tilts 0, 30, 60 at 8 yaws: the bits of
    /// every contact with its part index.
    fn shared_feature_hash(offset: Vector) -> String {
        let mut h = blake3::Hasher::new();
        for (label, shape, pose2) in shared_feature_floors(offset) {
            let mut gaps = vec![1e-2f32, 5e-3, CORE_EXACT_GAP * 1.01, 1e-3, 1e-4, 1e-5];
            if label == "compound" {
                gaps.extend([-1e-3f32, -(R - SKIN) / 2.0]);
            }
            for gap in gaps {
                for (_, spot) in SPOTS {
                    for at in over_spot(offset, spot, gap).step_by(3) {
                        let Some(c) = core(&at, &*shape, &pose2) else {
                            h.update(b"none");
                            continue;
                        };
                        h.update(&c.subshape2.to_le_bytes());
                        h.update(&c.dist.to_bits().to_le_bytes());
                        for v in [c.normal1, c.normal2, c.point1, c.point2] {
                            for x in v.to_array() {
                                h.update(&x.to_bits().to_le_bytes());
                            }
                        }
                    }
                }
            }
        }
        h.finalize().to_hex().to_string()
    }

    #[test]
    fn the_shared_feature_rows_hash_the_same_on_every_build() {
        // PHYS-29's D25 pin. Only `handover` (D28) moves it among PHYS-29's switches (the
        // floors' triangles lie inside the clip box, and there are no hulls); with `rebase` off
        // it is PHYS-24's (246e61f8, the same rows run there).
        let pins = [
            (
                Vector::ZERO,
                "2a13b0a2b9a060f78283134ceb4edbd636eac433de63d1f39bdaaf465998f90b",
                "ef7a9665e0d002564db41a8b338ea8276c0d3f4a326c0a64079e1f698694eec8",
                "6db762aec171c1fcdebd822f7d8bef606c618f704990156ede439daeb471901f",
            ),
            (
                Vector::new(400.0, 0.0, -300.0),
                "6fe7c1d8f145beca8323438742c9e6594627555b1b2ca9077b5a03667ecea406",
                "3274c488ba4669ce5884d29b305114eae373bc62d72a9342ffcc81db65f224e6",
                "272f0fa7785a79a8287f5174a9d2e904e746cec6a461d2f002f58a7f5c824349",
            ),
        ];
        // PHYS-31's band below `CORE_EXACT_GAP` moved both; with `phys31` off they are the values
        // before, and each of PHYS-29's tokens is as it was.
        let band = [
            "616f983d6c1b3c7212655ba724ded84e9092bd5195ad21abaf4ff152245015a3",
            "4a45389043b3ab09fd67523ef814273e38c3cc65e46af622a8540f5083554e68",
        ];
        for ((offset, on, _no_handover, _before), band) in pins.into_iter().zip(band) {
            assert_eq!(shared_feature_hash(offset), band, "at {offset}");
            #[cfg(feature = "test-faults")]
            let _band = crate::faults::band_off_guard();
            #[cfg(feature = "test-faults")]
            assert_eq!(shared_feature_hash(offset), on, "at {offset}");
            #[cfg(feature = "test-faults")]
            for (off, want) in [
                (
                    crate::faults::set_handover_off as fn(bool) -> bool,
                    _no_handover,
                ),
                (crate::faults::set_triclip_off, on),
                (crate::faults::set_hullshift_off, on),
                (crate::faults::set_rebase_off, _before),
            ] {
                let was = off(true);
                let got = shared_feature_hash(offset);
                off(was);
                assert_eq!(got, want, "at {offset}");
            }
        }
    }

    /// PHYS-31: the capsule's contact with each floor at `gaps` over every spot, with its worst
    /// normal off straight up (°) and worst |dist − (gap − r)| (m), per floor.
    fn band_floor_rows(
        floors: &[(&'static str, Box<dyn Shape>, Pose)],
        offset: Vector,
        gaps: &[f32],
        failed: &mut Vec<String>,
        dist_bar: f32,
    ) {
        let r = R - SKIN;
        for (label, shape, pose2) in floors {
            for &gap in gaps {
                for (spot_label, spot) in SPOTS {
                    let (mut deg, mut dist, mut none) = (0.0f32, 0.0f32, 0u32);
                    for at in over_spot(offset, spot, gap) {
                        let Some(c) = core(&at, &**shape, pose2) else {
                            none += 1;
                            continue;
                        };
                        let again = core(&at, &**shape, pose2).unwrap();
                        if c.dist.to_bits() != again.dist.to_bits()
                            || c.normal2.to_array().map(f32::to_bits)
                                != again.normal2.to_array().map(f32::to_bits)
                        {
                            failed.push(format!("{label} {spot_label} {gap}: not deterministic"));
                        }
                        let n = c.normal2.normalize_or_zero();
                        if !(c.dist.is_finite() && n.is_finite()) {
                            failed.push(format!("{label} {spot_label} {gap}: not finite"));
                            continue;
                        }
                        // Never through: the push is out of the floor's top.
                        let off = if n.y > 0.0 {
                            n.y.clamp(-1.0, 1.0).acos().to_degrees()
                        } else {
                            180.0
                        };
                        deg = deg.max(off);
                        dist = dist.max((c.dist - (gap - r)).abs());
                    }
                    if none > 0 || deg > 0.1 || dist > dist_bar {
                        failed.push(format!(
                            "{label} {spot_label} gap {gap} offset {}: {none} none, {deg}°, {dist} m",
                            offset.length()
                        ));
                    }
                }
            }
        }
    }

    #[test]
    fn below_the_exact_gap_composite_rows_are_exact() {
        // PHYS-31 (D23): PHYS-29's shared-feature rows (a 1 m grid mesh, a height field, a
        // two-cuboid compound; the vertex of six, the height field's vertex, the seam, two face
        // spots; offsets 0 and 500 m; tilts 0, 30 and 60° at 24 yaws) below `CORE_EXACT_GAP` to
        // 1e-5 m, at PR 1's bars: the normal straight up within 0.1°, the distance within 2e-7 m.
        let mut failed = Vec::new();
        for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
            let floors = shared_feature_floors(offset);
            band_floor_rows(
                &floors,
                offset,
                &[CORE_EXACT_GAP * 0.99, 1e-3, 3e-4, 1e-4, 3e-5, 1e-5],
                &mut failed,
                2e-7,
            );
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    /// The floors of [`shared_feature_floors`] that are sheets, and a one-triangle mesh.
    fn sheets(offset: Vector) -> Vec<(&'static str, Box<dyn Shape>, Pose)> {
        let mut floors: Vec<(&str, Box<dyn Shape>, Pose)> = shared_feature_floors(offset)
            .into_iter()
            .filter(|(label, ..)| *label != "compound")
            .collect();
        floors.push((
            "one triangle",
            Box::new(
                TriMesh::new(
                    vec![
                        Vector::new(-6.0, 0.0, -4.0),
                        Vector::new(0.0, 0.0, 8.0),
                        Vector::new(6.0, 0.0, -4.0),
                    ],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            ),
            Pose::from_translation(offset),
        ));
        floors
    }

    #[test]
    fn below_a_sheet_the_push_is_never_through() {
        // PHYS-31 (D17, Amendment 5): the core's low end under a sheet, the segment crossing it,
        // at −1e-5, −1e-3, −1 cm and −r/2, at every spot, tilts 0, 30 and 60° at 24 yaws, offsets
        // 0 and 500 m: the push is straight up out of the sheet's top (within 0.1°), by the
        // depth (the distance within 1e-6 m of h − r), finite and the same on a second query.
        // The rule before it pushed down through the sheet in some of these.
        let r = R - SKIN;
        let mut failed = Vec::new();
        for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
            band_floor_rows(
                &sheets(offset),
                offset,
                &[-1e-5, -1e-3, -1e-2, -r / 2.0],
                &mut failed,
                1e-6,
            );
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn a_segment_wholly_under_a_height_field_is_pushed_up() {
        // A height field's front is its top: a core wholly under it (its top end 5 cm below the
        // surface, upright) is pushed up by its whole depth, never down.
        let r = R - SKIN;
        for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
            let floors = shared_feature_floors(offset);
            let (_, field, pose2) = floors.iter().find(|(l, ..)| *l == "height field").unwrap();
            let gap = -(2.0 * HH + 0.05);
            for (spot_label, spot) in SPOTS {
                for at in over_spot(offset, spot, gap).take(24) {
                    let c = core(&at, &**field, pose2).expect("a contact");
                    let n = c.normal2.normalize_or_zero();
                    assert!(n.y > 0.9999, "{spot_label}: {n:?}");
                    assert!(
                        (c.dist - (gap - r)).abs() < 1e-5,
                        "{spot_label}: {}",
                        c.dist
                    );
                }
            }
        }
    }

    #[test]
    fn a_compound_entered_at_its_seam_is_pushed_out_of_its_top() {
        // PHYS-31 (D14's seam rows): the two-cuboid compound entered at its seam and at two face
        // spots, at −1e-5, −1e-3, −1 cm and −r/2, every tilt and yaw, offsets 0 and 500 m: the
        // push clears both parts at once, straight up out of the top, never sideways into the
        // neighbour (1 to 33 of 72 went through before).
        let r = R - SKIN;
        let mut failed = Vec::new();
        for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
            let floors: Vec<_> = shared_feature_floors(offset)
                .into_iter()
                .filter(|(label, ..)| *label == "compound")
                .collect();
            band_floor_rows(
                &floors,
                offset,
                &[-1e-5, -1e-3, -1e-2, -r / 2.0],
                &mut failed,
                1e-6,
            );
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn a_segment_inside_a_single_solid_leaves_by_the_nearest_face() {
        // PHYS-31: a cuboid and its hull, 4 × 1 × 4 m, entered from the top over a face spot by
        // 1e-5 m to r/2 at every tilt and yaw, offsets 0 and 500 m: the push is straight up out of
        // the top by the depth, never through the bottom or out of a far side.
        let r = R - SKIN;
        let half = Vector::new(2.0, 0.5, 2.0);
        let mut failed = Vec::new();
        for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
            let at = Pose::from_translation(offset + Vector::new(0.0, -half.y, 0.0));
            let floors: Vec<(&'static str, Box<dyn Shape>, Pose)> = vec![
                ("cuboid", Box::new(Cuboid::new(half)), at),
                (
                    "hull",
                    Box::new(ConvexPolyhedron::from_convex_hull(&box_points(half)).unwrap()),
                    at,
                ),
            ];
            band_floor_rows(
                &floors,
                offset,
                &[-1e-5, -1e-3, -1e-2, -r / 2.0],
                &mut failed,
                1e-6,
            );
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[cfg(feature = "test-faults")]
    #[test]
    fn the_band_answers_below_the_exact_gap_and_nowhere_else() {
        // PHYS-31's path and confinement: over every floor, sheet and solid above, the band
        // answers at core gaps under `CORE_EXACT_GAP` and inside, and never at or above it; there
        // every result is bit for bit the one with the band off.
        let r = R - SKIN;
        let bits = |c: Option<pq::Contact>| {
            c.map(|c| {
                (
                    c.dist.to_bits(),
                    [c.normal1, c.normal2, c.point1, c.point2]
                        .map(|v| v.to_array().map(f32::to_bits)),
                    c.subshape2,
                )
            })
        };
        let half = Vector::new(2.0, 0.5, 2.0);
        let (mut below, mut above) = (0u32, 0u32);
        for offset in [Vector::ZERO, Vector::new(400.0, 0.0, -300.0)] {
            let mut floors = shared_feature_floors(offset);
            floors.extend(
                sheets(offset)
                    .into_iter()
                    .filter(|(l, ..)| *l == "one triangle"),
            );
            let at = Pose::from_translation(offset + Vector::new(0.0, -half.y, 0.0));
            floors.push(("cuboid", Box::new(Cuboid::new(half)), at));
            floors.push((
                "hull",
                Box::new(ConvexPolyhedron::from_convex_hull(&box_points(half)).unwrap()),
                at,
            ));
            for (label, shape, pose2) in &floors {
                for gap in [-r / 2.0, -1e-3, 1e-4, CORE_EXACT_GAP * 0.99] {
                    for (_, spot) in SPOTS {
                        for at in over_spot(offset, spot, gap).step_by(5) {
                            let n = crate::faults::bands();
                            let _ = core(&at, &**shape, pose2);
                            assert!(crate::faults::bands() > n, "{label} {gap}");
                            below += 1;
                        }
                    }
                }
                for gap in [CORE_EXACT_GAP * 1.01, 5e-3, 1e-2, 0.1, r] {
                    for (_, spot) in SPOTS {
                        for at in over_spot(offset, spot, gap).step_by(5) {
                            let n = crate::faults::bands();
                            let on = core(&at, &**shape, pose2);
                            assert_eq!(crate::faults::bands(), n, "{label} {gap}");
                            let off = {
                                let _band = crate::faults::band_off_guard();
                                core(&at, &**shape, pose2)
                            };
                            assert_eq!(bits(on), bits(off), "{label} {gap}");
                            above += 1;
                        }
                    }
                }
            }
        }
        assert!(below > 1000 && above > 1000, "{below} {above}");
    }
}
