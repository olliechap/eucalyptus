//! The step's contacts from the in-house kernel (PHYS-09c), behind an internal switch,
//! [`PhysicsWorldDesc::in_house_detection`](crate::PhysicsWorldDesc).
//!
//! The backend keeps its broad phase, its pairs, its solver and its events. It asks its query dispatcher
//! where the two shapes of each pair touch, and [`Detector`] is that dispatcher: it answers with
//! [`narrow::contacts`], and gives each point the impulses of the one it was last tick. Sensors and the
//! backend's own sweeps go to parry as before.
//!
//! **Shapes.** The kernel has its own form of each hull, mesh, height field and compound, made once when
//! a collider is registered and shared by every collider with the same content ([`Shapes`]).
//!
//! **From tick to tick.** Each pair keeps the pose it was last asked at and the patches it gave there. The
//! same pose gives the same contacts, so nothing is worked out again for a pair that has not moved.
//! Otherwise last tick's patches go back to the kernel, which tries the same ways out and the same points
//! first. Both live in the backend's contact pair, so a full snapshot has them and resimulates bit for bit.
//!
//! **Impulses.** A point takes the impulses of last tick's point of the same name, or failing that of the
//! nearest one left within [`CARRY`] on either body: over the rim of a table, or from one triangle to the
//! next, a point has another name in the same place.
//!
//! **Seams.** What lies beside the ground of a pair is in other pairs. `detect/beside.rs` has it (PHYS-09d).

mod beside;

pub(crate) use beside::{is_sent, note_unsent, Around, Judged};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, PoisonError, RwLock, Weak};

use euc_math::{Quat, Vec3};
use euc_physics_format::HeightField as CookedField;
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::query::details::{NormalConstraints, ShapeCastOptions};
use rapier3d::parry::query::{
    ClosestPoints, Contact, ContactManifold, ContactManifoldsWorkspace, DefaultQueryDispatcher,
    NonlinearRigidMotion, PersistentQueryDispatcher, QueryDispatcher, ShapeCastHit, TrackedContact,
    TypedWorkspaceData, Unsupported, WorkspaceData,
};
use rapier3d::parry::shape::{
    ConvexPolyhedron, HeightField, HeightFieldCellStatus, PackedFeatureId, Shape as Backend,
    SharedShape, TriMesh, TypedShape,
};
use rapier3d::prelude::{ContactData, ContactManifoldData};

use crate::convert::{m3, mquat, v3};
use crate::cooked::CookedShapeRef;
use crate::narrow::{
    contacts, Compound, FeatureId, Field, Hull, Mesh, Patch, Piece, Placement, Scratch, Shape,
};
use crate::pool::{Lent, Pool};
use crate::solve::Round;
use crate::types::PhysicsError;

/// How far a point may have moved on the body it moved less on and still be last tick's point under
/// another name, in metres.
const CARRY: f32 = 0.01;
/// The cosine of the least that a cylinder's axis leans from the normal when it rolls on its rim. Less, and it
/// stands on its face.
const ON_ITS_FACE: f32 = 0.95;
/// The least cosine between two patches' normals for a point of one to be a point of the other.
const SAME_SIDE: f32 = 0.9;

/// A collider's shape as the kernel has it. Cheap to clone.
#[derive(Clone)]
pub(crate) enum Form {
    Piece(Piece),
    Mesh(Arc<Mesh>),
    Field(Arc<Field>),
    Compound(Arc<Compound>),
}

impl Form {
    /// What is round of its part `part` where it touches along the unit `normal`, both in its own frame.
    pub fn round(&self, part: u32, normal: Vec3) -> Round {
        let (piece, up) = match self {
            Form::Piece(piece) => (piece, Vec3::Y),
            Form::Compound(c) => match c.piece(part) {
                Some(found) => found,
                None => return Round::default(),
            },
            Form::Mesh(_) | Form::Field(_) => return Round::default(),
        };
        let (radius, axis) = match piece {
            Piece::Sphere { radius } | Piece::Capsule { radius, .. } => (*radius, Vec3::ZERO),
            Piece::Cylinder { radius, .. } => (*radius, up),
            Piece::Box { .. } | Piece::Hull(_) => return Round::default(),
        };
        if axis.dot(normal).abs() > ON_ITS_FACE {
            return Round::default();
        }
        Round { radius, axis }
    }

    /// About how many bytes the form holds beyond its own size.
    fn memory_bytes(&self) -> usize {
        match self {
            Form::Piece(piece) => piece.memory_bytes(),
            Form::Mesh(mesh) => mesh.memory_bytes(),
            Form::Field(field) => field.memory_bytes(),
            Form::Compound(compound) => compound.memory_bytes(),
        }
    }

    fn shape(&self) -> Shape<'_> {
        match self {
            Form::Piece(piece) => Shape::Convex(piece.convex()),
            Form::Mesh(mesh) => Shape::Mesh(mesh),
            Form::Field(field) => Shape::Field(field),
            Form::Compound(compound) => Shape::Compound(compound),
        }
    }
}

/// A shape's content, hashed.
pub(crate) type Hash = [u8; 32];

#[derive(Clone)]
struct Known {
    /// Holds the backend shape's allocation, though not the shape, so its address stays this one's.
    backend: Weak<dyn Backend>,
    hash: Hash,
    form: Form,
}

#[derive(Default)]
struct Registry {
    /// By the address of the backend's shape.
    known: BTreeMap<usize, Known>,
    by_content: BTreeMap<Hash, Form>,
    /// How many may be known before those no collider has are looked for.
    sweep: usize,
}

impl Registry {
    /// Forgets the shapes no collider has any more, once there are twice as many as were left the
    /// last time.
    fn tidy(&mut self) {
        #[cfg(feature = "test-faults")]
        if crate::faults::forms_kept() {
            return;
        }
        if self.known.len() > self.sweep {
            self.known.retain(|_, k| k.backend.strong_count() > 0);
            let used: BTreeSet<Hash> = self.known.values().map(|k| k.hash).collect();
            self.by_content.retain(|hash, _| used.contains(hash));
            self.sweep = (2 * self.known.len()).max(64);
        }
    }
}

/// The kernel's form of every registered shape that has more to it than a size: one for a world, shared by
/// the regions of a grid.
#[derive(Default)]
pub(crate) struct Shapes(RwLock<Registry>);

fn address(shape: &dyn Backend) -> usize {
    std::ptr::from_ref(shape).cast::<()>() as usize
}

fn refused(what: &str, why: impl std::fmt::Debug) -> PhysicsError {
    PhysicsError::InvalidShape(format!("the contact kernel refused {what}: {why:?}"))
}

fn hash_of(kind: u8, parts: &mut dyn FnMut(&mut blake3::Hasher)) -> Hash {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[kind]);
    parts(&mut hasher);
    *hasher.finalize().as_bytes()
}

/// How many bytes [`hash_words`] gives the hash at once: as many as it works on side by side.
const HASH_BLOCK: usize = 16 * 1024;

/// The words' bytes, in blocks: a word at a time costs several times more.
fn hash_words(hasher: &mut blake3::Hasher, words: impl Iterator<Item = u32>) {
    let mut block = [0u8; HASH_BLOCK];
    let mut at = 0;
    for word in words {
        block[at..at + 4].copy_from_slice(&word.to_le_bytes());
        at += 4;
        if at == block.len() {
            hasher.update(&block);
            at = 0;
        }
    }
    hasher.update(&block[..at]);
}

/// [`hash_words`], for values of 16 bits.
pub(crate) fn hash_shorts(hasher: &mut blake3::Hasher, shorts: &[u16]) {
    let mut block = [0u8; HASH_BLOCK];
    for shorts in shorts.chunks(HASH_BLOCK / 2) {
        for (bytes, short) in block.as_chunks_mut().0.iter_mut().zip(shorts) {
            *bytes = short.to_le_bytes();
        }
        hasher.update(&block[..shorts.len() * 2]);
    }
}

fn hash_floats(hasher: &mut blake3::Hasher, floats: impl IntoIterator<Item = f32>) {
    hash_words(hasher, floats.into_iter().map(f32::to_bits));
}

fn hash_points(hasher: &mut blake3::Hasher, points: &[Vector]) {
    hasher.update(&(points.len() as u64).to_le_bytes());
    hash_floats(hasher, points.iter().flat_map(|p| [p.x, p.y, p.z]));
}

fn hash_corners(hasher: &mut blake3::Hasher, corners: impl Iterator<Item = u32>) {
    hash_words(hasher, corners);
}

/// The hash of a height field given as values, by its surface: not its materials. It covers all
/// that [`field_form`] reads, and is never the hash [`Shapes::make`] gives the same surface.
pub(crate) fn hash_of_field(field: &CookedField, holes: Option<&[u32]>) -> Hash {
    hash_of(5, &mut |h| {
        hash_words(h, [field.rows, field.cols].into_iter());
        hash_floats(h, field.scale);
        hash_floats(h, [field.height_min, field.height_step]);
        hash_shorts(h, &field.heights);
        hash_words(h, holes.into_iter().flatten().copied());
    })
}

/// A shape that is only its sizes.
fn primitive(shape: &dyn Backend) -> Option<Piece> {
    match shape.as_typed_shape() {
        TypedShape::Ball(ball) => Some(Piece::Sphere {
            radius: ball.radius,
        }),
        TypedShape::Cuboid(cuboid) => Some(Piece::Box {
            half_extents: m3(cuboid.half_extents),
        }),
        TypedShape::Capsule(capsule) => {
            let (a, b) = (capsule.segment.a, capsule.segment.b);
            let is_ours = a == -b && b.x == 0.0 && b.z == 0.0 && b.y >= 0.0;
            is_ours.then_some(Piece::Capsule {
                half_height: b.y,
                radius: capsule.radius,
            })
        }
        TypedShape::Cylinder(cylinder) => Some(Piece::Cylinder {
            half_height: cylinder.half_height,
            radius: cylinder.radius,
        }),
        _ => None,
    }
}

/// Whether the kernel makes its own form of a shape.
fn has_form(shape: &dyn Backend) -> bool {
    matches!(
        shape.as_typed_shape(),
        TypedShape::ConvexPolyhedron(_)
            | TypedShape::TriMesh(_)
            | TypedShape::HeightField(_)
            | TypedShape::Compound(_)
    )
}

fn points(points: &[Vector]) -> Vec<Vec3> {
    points.iter().map(|p| m3(*p)).collect()
}

fn hull_form(
    hull: &ConvexPolyhedron,
    triangles: Option<&[[u16; 3]]>,
) -> Result<Form, PhysicsError> {
    let hull = match triangles {
        Some(triangles) => Hull::new(&points(hull.points()), triangles),
        // The backend has its triangles merged into faces, by a looser rule than the kernel's.
        None => {
            let (vertices, triangles) =
                rapier3d::parry::transformation::try_convex_hull(hull.points())
                    .map_err(|e| refused("a hull", e))?;
            let corners = |t: &[u32; 3]| t.map(|i| u16::try_from(i).unwrap_or(u16::MAX));
            let triangles: Vec<[u16; 3]> = triangles.iter().map(corners).collect();
            Hull::new(&points(&vertices), &triangles)
        }
    };
    let hull = hull.map_err(|e| refused("a hull", e))?;
    Ok(Form::Piece(Piece::Hull(Arc::new(hull))))
}

fn mesh_form(mesh: &TriMesh) -> Result<Form, PhysicsError> {
    let mesh = Mesh::from_content(&points(mesh.vertices()), mesh.indices());
    let mesh = mesh.map_err(|e| refused("a triangle mesh", e))?;
    Ok(Form::Mesh(Arc::new(mesh)))
}

/// A field's holes, a bit a cell and 32 to a word, row by row. `None` when it has none.
fn field_holes(field: &HeightField) -> Option<Vec<u32>> {
    let heights = field.heights();
    let (rows, cols) = (heights.nrows(), heights.ncols());
    let status = field.cells_statuses();
    let is_hole = |cell: usize| {
        let at = status[(cell / (cols - 1), cell % (cols - 1))];
        at.contains(HeightFieldCellStatus::CELL_REMOVED)
    };
    let cells = (rows - 1) * (cols - 1);
    (0..cells).any(is_hole).then(|| {
        let word = |w: usize| {
            (0..32).fold(0, |bits: u32, i| {
                let cell = w * 32 + i;
                bits | u32::from(cell < cells && is_hole(cell)) << i
            })
        };
        (0..cells.div_ceil(32)).map(word).collect()
    })
}

/// A field's heights, row by row.
fn field_heights(field: &HeightField) -> Vec<f32> {
    let heights = field.heights();
    let (rows, cols) = (heights.nrows(), heights.ncols());
    let by_row = (0..rows * cols).map(|i| heights[(i / cols, i % cols)]);
    by_row.collect()
}

fn field_form(
    field: &HeightField,
    heights: Vec<f32>,
    holes: Option<Vec<u32>>,
) -> Result<Form, PhysicsError> {
    let (rows, cols) = (field.heights().nrows(), field.heights().ncols());
    let size = m3(field.scale());
    let field = Field::new(rows as u32, cols as u32, heights, size, holes);
    let field = field.map_err(|e| refused("a height field", e))?;
    Ok(Form::Field(Arc::new(field)))
}

impl Shapes {
    fn get(&self, shape: &dyn Backend) -> Option<Form> {
        let registry = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let known = registry.known.get(&address(shape))?;
        Some(known.form.clone())
    }

    /// Registers a cooked shape, its hulls by the triangles they were cooked with.
    pub fn add_cooked(
        &self,
        cooked: &CookedShapeRef,
        shape: &SharedShape,
    ) -> Result<(), PhysicsError> {
        if self.get(&*shape.0).is_some() {
            return Ok(());
        }
        for (hull, triangles) in cooked.hull_triangles(shape) {
            self.add_hull(&hull, &triangles)?;
        }
        self.add(shape)
    }

    /// Registers a cooked hull.
    pub fn add_hull(
        &self,
        shape: &SharedShape,
        triangles: &[[u16; 3]],
    ) -> Result<(), PhysicsError> {
        self.add_with(shape, Some(triangles)).map(|_| ())
    }

    /// Registers a shape, unless it is one that is only its sizes.
    pub fn add(&self, shape: &SharedShape) -> Result<(), PhysicsError> {
        self.add_with(shape, None).map(|_| ())
    }

    fn add_with(
        &self,
        shape: &SharedShape,
        triangles: Option<&[[u16; 3]]>,
    ) -> Result<Option<(Hash, Form)>, PhysicsError> {
        if !has_form(&*shape.0) {
            return Ok(None);
        }
        let at = address(&*shape.0);
        {
            let registry = self.0.read().unwrap_or_else(PoisonError::into_inner);
            if let Some(known) = registry.known.get(&at) {
                return Ok(Some((known.hash, known.form.clone())));
            }
        }
        let Some((hash, form)) = self.make(&*shape.0, triangles)? else {
            return Ok(None);
        };
        Ok(Some((hash, self.keep(shape, hash, form))))
    }

    /// Registers a height field whose content has been hashed already ([`hash_of_field`]), so
    /// that nobody reads it again. `heights` are `shape`'s, row by row.
    pub fn add_field(
        &self,
        shape: &SharedShape,
        hash: Hash,
        heights: Vec<f32>,
        holes: Option<Vec<u32>>,
    ) -> Result<(), PhysicsError> {
        let Some(field) = shape.as_heightfield() else {
            return self.add(shape);
        };
        if let Some((hash, form)) = self.of_content(hash, || field_form(field, heights, holes))? {
            self.keep(shape, hash, form);
        }
        Ok(())
    }

    fn keep(&self, shape: &SharedShape, hash: Hash, form: Form) -> Form {
        let mut registry = self.0.write().unwrap_or_else(PoisonError::into_inner);
        let registry = &mut *registry;
        let form = registry.by_content.entry(hash).or_insert(form).clone();
        registry.known.insert(
            address(&*shape.0),
            Known {
                backend: Arc::downgrade(&shape.0),
                hash,
                form: form.clone(),
            },
        );
        registry.tidy();
        form
    }

    /// About how many bytes the forms hold, each counted once.
    pub fn memory_bytes(&self) -> usize {
        let registry = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let each = std::mem::size_of::<Known>() + std::mem::size_of::<Form>();
        let forms = registry.by_content.values().map(Form::memory_bytes);
        registry.known.len() * each + forms.sum::<usize>()
    }

    /// How many shapes, and how many different ones, are known.
    #[cfg(feature = "test-faults")]
    pub fn counts(&self) -> (usize, usize) {
        let registry = self.0.read().unwrap_or_else(PoisonError::into_inner);
        (registry.known.len(), registry.by_content.len())
    }

    fn of_content(
        &self,
        hash: Hash,
        make: impl FnOnce() -> Result<Form, PhysicsError>,
    ) -> Result<Option<(Hash, Form)>, PhysicsError> {
        let registry = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let form = registry.by_content.get(&hash).cloned();
        drop(registry);
        let make = || {
            #[cfg(feature = "test-faults")]
            crate::faults::count_contact_form();
            make()
        };
        Ok(Some((hash, form.map_or_else(make, Ok)?)))
    }

    /// The kernel's form of a shape and the hash of what it is made from, or `None` when it has none.
    fn make(
        &self,
        shape: &dyn Backend,
        triangles: Option<&[[u16; 3]]>,
    ) -> Result<Option<(Hash, Form)>, PhysicsError> {
        match shape.as_typed_shape() {
            TypedShape::ConvexPolyhedron(hull) => {
                let hash = hash_of(triangles.is_some().into(), &mut |h| {
                    hash_points(h, hull.points());
                    let corners = triangles.into_iter().flatten().flatten();
                    hash_corners(h, corners.map(|i| u32::from(*i)));
                });
                self.of_content(hash, || hull_form(hull, triangles))
            }
            TypedShape::TriMesh(mesh) => {
                let hash = hash_of(2, &mut |h| {
                    hash_points(h, mesh.vertices());
                    hash_corners(h, mesh.indices().iter().flatten().copied());
                });
                self.of_content(hash, || mesh_form(mesh))
            }
            TypedShape::HeightField(field) => {
                let (heights, scale) = (field.heights(), field.scale());
                let holes = field_holes(field);
                let hash = hash_of(3, &mut |h| {
                    hash_corners(
                        h,
                        [heights.nrows() as u32, heights.ncols() as u32].into_iter(),
                    );
                    hash_floats(h, [scale.x, scale.y, scale.z]);
                    // The backend keeps them column by column, which is as good an order.
                    hash_floats(h, heights.data().iter().copied());
                    hash_corners(h, holes.iter().flatten().copied());
                });
                self.of_content(hash, || field_form(field, field_heights(field), holes))
            }
            TypedShape::Compound(compound) => {
                let mut hasher = blake3::Hasher::new();
                hasher.update(&[4]);
                let mut pieces = Vec::with_capacity(compound.shapes().len());
                for (at, child) in compound.shapes() {
                    let (t, r) = (at.translation, at.rotation);
                    hash_floats(&mut hasher, [t.x, t.y, t.z, r.x, r.y, r.z, r.w]);
                    let piece = match primitive(&*child.0) {
                        Some(piece) => {
                            hash_size(&mut hasher, &piece);
                            piece
                        }
                        None => match self.add_with(child, None)? {
                            Some((hash, Form::Piece(piece))) => {
                                hasher.update(&hash);
                                piece
                            }
                            _ => return Ok(None),
                        },
                    };
                    pieces.push((placed(at), piece));
                }
                self.of_content(*hasher.finalize().as_bytes(), || {
                    let compound = Compound::new(pieces);
                    let compound = compound.map_err(|e| refused("a compound", e))?;
                    Ok(Form::Compound(Arc::new(compound)))
                })
            }
            _ => Ok(None),
        }
    }

    /// Takes in what another has registered: a world, for a snapshot of it restored here, or a
    /// prepared static batch. No form is made.
    pub fn absorb(&self, other: &Shapes) {
        // Never both locks at once: two worlds may be taking in each other.
        let theirs: Vec<(usize, Known)> = {
            let other = other.0.read().unwrap_or_else(PoisonError::into_inner);
            other.known.iter().map(|(at, k)| (*at, k.clone())).collect()
        };
        let mut registry = self.0.write().unwrap_or_else(PoisonError::into_inner);
        let registry = &mut *registry;
        for (at, mut known) in theirs {
            registry.known.entry(at).or_insert_with(|| {
                let form = registry.by_content.entry(known.hash);
                known.form = form.or_insert_with(|| known.form.clone()).clone();
                known
            });
        }
        registry.tidy();
    }

    /// The form of a collider's shape.
    fn form(&self, shape: &dyn Backend) -> Option<Form> {
        if let Some(piece) = primitive(shape) {
            return Some(Form::Piece(piece));
        }
        if !has_form(shape) {
            return None;
        }
        // Every collider's shape is registered before it is stepped. One that was not is made here for
        // its pair alone.
        let known = self.get(shape);
        debug_assert!(known.is_some(), "a collider's shape was not registered");
        known.or_else(|| Some(self.make(shape, None).ok()??.1))
    }
}

fn hash_size(hasher: &mut blake3::Hasher, piece: &Piece) {
    let (kind, size) = match piece {
        Piece::Sphere { radius } => (0, [*radius, 0.0, 0.0]),
        Piece::Capsule {
            half_height,
            radius,
        } => (1, [*half_height, *radius, 0.0]),
        Piece::Box { half_extents: h } => (2, [h.x, h.y, h.z]),
        Piece::Cylinder {
            half_height,
            radius,
        } => (3, [*half_height, *radius, 0.0]),
        Piece::Hull(_) => (4, [0.0; 3]),
    };
    hasher.update(&[kind]);
    hash_floats(hasher, size);
}

const HERE: Placement = Placement {
    position: Vec3::ZERO,
    rotation: Quat::IDENTITY,
};

fn placed(at: &Pose) -> Placement {
    Placement {
        position: m3(at.translation),
        rotation: mquat(at.rotation),
    }
}

/// What a pair of colliders keeps from tick to tick, in the backend's contact pair.
#[derive(Clone)]
struct Pair {
    forms: [Form; 2],
    /// Where B was from A, and how far ahead was looked, when the patches were found.
    asked: Option<(Pose, f32)>,
    /// One for each of the backend's manifolds, point by point.
    patches: Vec<Patch>,
}

impl WorkspaceData for Pair {
    fn as_typed_workspace_data(&self) -> TypedWorkspaceData<'_> {
        TypedWorkspaceData::Custom
    }

    fn clone_dyn(&self) -> Box<dyn WorkspaceData> {
        Box::new(self.clone())
    }
}

/// A point of last tick.
#[derive(Clone, Copy)]
struct Old {
    name: ([u32; 2], [FeatureId; 2]),
    normal: Vec3,
    on_a: Vec3,
    on_b: Vec3,
    data: ContactData,
    taken: bool,
}

/// What one job needs to find contacts.
pub(crate) struct Work {
    scratch: Scratch,
    old: Vec<Old>,
    /// The points that no point of last tick has the name of, by manifold and place in it.
    unnamed: Vec<(u32, u32)>,
    beside: beside::Beside,
}

impl Work {
    fn new() -> Work {
        Work {
            scratch: Scratch::new(),
            old: Vec::new(),
            unnamed: Vec::new(),
            beside: beside::Beside::default(),
        }
    }
}

/// The backend's query dispatcher for a world on in-house detection.
pub(crate) struct Detector {
    shapes: Arc<Shapes>,
    around: RwLock<beside::Around>,
    works: Pool<Work>,
}

pub(crate) type Manifold = ContactManifold<ContactManifoldData, ContactData>;

impl Detector {
    pub fn new(shapes: Arc<Shapes>) -> Detector {
        Detector {
            shapes,
            around: RwLock::default(),
            works: Pool::default(),
        }
    }

    pub fn shapes(&self) -> &Arc<Shapes> {
        &self.shapes
    }

    pub fn form(&self, shape: &dyn Backend) -> Option<Form> {
        self.shapes.form(shape)
    }

    pub fn work(&self) -> Lent<'_, Work> {
        self.works.lend(Work::new)
    }

    /// Where two shapes touch, the second at `pos12` from the first and all in the first's frame. `patches` are
    /// last tick's in and this one's out.
    pub fn find(
        work: &mut Work,
        forms: &[Form; 2],
        pos12: &Pose,
        prediction: f32,
        last: &[Patch],
        patches: &mut Vec<Patch>,
    ) {
        let [a, b] = [0, 1].map(|s| forms[s].shape());
        let there = placed(pos12);
        let found = contacts(&a, &HERE, &b, &there, prediction, last, &mut work.scratch);
        patches.clear();
        patches.extend_from_slice(found);
    }

    /// The overlaps parted since the world was made whose push may not have been the least there was.
    pub fn unproven(&self) -> u64 {
        let mut count = 0;
        self.works.each(|w| count += w.scratch.unproven().count);
        count
    }
}

impl Pair {
    fn update(
        &mut self,
        pos12: &Pose,
        prediction: f32,
        manifolds: &mut Vec<Manifold>,
        work: &mut Work,
    ) {
        for manifold in manifolds.iter_mut() {
            beside::forget(manifold);
        }
        if self.asked == Some((*pos12, prediction)) {
            return;
        }
        self.asked = Some((*pos12, prediction));
        work.old.clear();
        for (patch, manifold) in self.patches.iter().zip(manifolds.iter()) {
            for (p, point) in patch.points().iter().zip(&manifold.points) {
                work.old.push(Old {
                    name: (p.parts, p.point.feature),
                    normal: patch.normal,
                    on_a: p.point.on_a,
                    on_b: p.point.on_b,
                    data: point.data,
                    taken: false,
                });
            }
        }
        let [a, b] = [0, 1].map(|s| self.forms[s].shape());
        let there = placed(pos12);
        let scratch = &mut work.scratch;
        let patches = contacts(&a, &HERE, &b, &there, prediction, &self.patches, scratch);
        manifolds.truncate(patches.len());
        for (i, patch) in patches.iter().enumerate() {
            // Named by the point nearest or deepest: what is there is what it grips by on the backend's step (PHYS-83).
            let nearest =
                (patch.points().iter()).min_by(|p, q| p.point.gap.total_cmp(&q.point.gap));
            let parts = nearest.map_or([0; 2], |p| p.parts);
            if i == manifolds.len() {
                manifolds.push(Manifold::with_data(
                    parts[0],
                    parts[1],
                    ContactManifoldData::default(),
                ));
            }
            let manifold = &mut manifolds[i];
            (manifold.subshape1, manifold.subshape2) = (parts[0], parts[1]);
            manifold.local_n1 = v3(patch.normal);
            manifold.local_n2 = pos12.rotation.inverse() * -manifold.local_n1;
            manifold.points.clear();
            manifold.points.extend(patch.points().iter().map(|p| {
                let (on_a, on_b) = (v3(p.point.on_a), v3(p.point.on_b));
                let unknown = PackedFeatureId::UNKNOWN;
                TrackedContact::new(on_a, on_b, unknown, unknown, p.point.gap)
            }));
        }
        self.patches.clear();
        self.patches.extend_from_slice(patches);
        self.carry(manifolds, work);
    }

    /// Gives each point the impulses of the point it was last tick.
    fn carry(&self, manifolds: &mut [Manifold], work: &mut Work) {
        let Work { old, unnamed, .. } = work;
        if old.is_empty() {
            return;
        }
        old.sort_unstable_by(|p, q| {
            let place = |o: &Old| [o.on_a.x, o.on_a.y, o.on_a.z].map(f32::to_bits);
            p.name.cmp(&q.name).then(place(p).cmp(&place(q)))
        });
        unnamed.clear();
        for (i, (patch, manifold)) in self.patches.iter().zip(manifolds.iter_mut()).enumerate() {
            for (j, (p, point)) in patch.points().iter().zip(&mut manifold.points).enumerate() {
                let name = (p.parts, p.point.feature);
                let first = old.partition_point(|o| o.name < name);
                let mut same = old[first..].iter_mut().take_while(|o| o.name == name);
                match same.find(|o| !o.taken && o.normal.dot(patch.normal) >= SAME_SIDE) {
                    Some(o) => {
                        o.taken = true;
                        point.data = o.data;
                    }
                    None => unnamed.push((i as u32, j as u32)),
                }
            }
        }
        for (i, j) in unnamed.iter().map(|(i, j)| (*i as usize, *j as usize)) {
            let (patch, point) = (&self.patches[i], &mut manifolds[i].points[j]);
            let p = &patch.points()[j].point;
            let mut nearest: Option<(f32, &mut Old)> = None;
            for o in old.iter_mut().filter(|o| !o.taken) {
                let moved = (o.on_a - p.on_a).length().min((o.on_b - p.on_b).length());
                if moved <= nearest.as_ref().map_or(CARRY, |n| n.0)
                    && o.normal.dot(patch.normal) >= SAME_SIDE
                {
                    nearest = Some((moved, o));
                }
            }
            if let Some((_, o)) = nearest {
                o.taken = true;
                point.data = o.data;
            }
        }
    }
}

/// What the backend holds: the world's [`Detector`].
pub(crate) struct Dispatcher(pub Arc<Detector>);

impl PersistentQueryDispatcher<ContactManifoldData, ContactData> for Dispatcher {
    fn contact_manifolds(
        &self,
        pos12: &Pose,
        g1: &dyn Backend,
        g2: &dyn Backend,
        prediction: f32,
        manifolds: &mut Vec<Manifold>,
        workspace: &mut Option<ContactManifoldsWorkspace>,
    ) -> Result<(), Unsupported> {
        let kept = workspace.as_mut().and_then(|w| w.0.downcast_mut::<Pair>());
        if kept.is_none() {
            let forms = (self.0.shapes.form(g1), self.0.shapes.form(g2));
            let (Some(a), Some(b)) = forms else {
                return DefaultQueryDispatcher
                    .contact_manifolds(pos12, g1, g2, prediction, manifolds, workspace);
            };
            manifolds.clear();
            *workspace = Some(ContactManifoldsWorkspace::from(Pair {
                forms: [a, b],
                asked: None,
                patches: Vec::new(),
            }));
        }
        if let Some(pair) = workspace.as_mut().and_then(|w| w.0.downcast_mut::<Pair>()) {
            let mut work = self.0.work();
            pair.update(pos12, prediction, manifolds, &mut work);
        }
        Ok(())
    }

    fn contact_manifold_convex_convex(
        &self,
        pos12: &Pose,
        g1: &dyn Backend,
        g2: &dyn Backend,
        normal_constraints1: Option<&dyn NormalConstraints>,
        normal_constraints2: Option<&dyn NormalConstraints>,
        prediction: f32,
        manifold: &mut Manifold,
    ) -> Result<(), Unsupported> {
        DefaultQueryDispatcher.contact_manifold_convex_convex(
            pos12,
            g1,
            g2,
            normal_constraints1,
            normal_constraints2,
            prediction,
            manifold,
        )
    }
}

/// Everything but the step's contacts is parry's.
impl QueryDispatcher for Dispatcher {
    fn intersection_test(
        &self,
        pos12: &Pose,
        g1: &dyn Backend,
        g2: &dyn Backend,
    ) -> Result<rapier3d::parry::query::ShapeIntersection, Unsupported> {
        DefaultQueryDispatcher.intersection_test(pos12, g1, g2)
    }

    fn distance(
        &self,
        pos12: &Pose,
        g1: &dyn Backend,
        g2: &dyn Backend,
    ) -> Result<rapier3d::parry::query::ShapeDistance, Unsupported> {
        DefaultQueryDispatcher.distance(pos12, g1, g2)
    }

    fn contact(
        &self,
        pos12: &Pose,
        g1: &dyn Backend,
        g2: &dyn Backend,
        prediction: f32,
    ) -> Result<Option<Contact>, Unsupported> {
        DefaultQueryDispatcher.contact(pos12, g1, g2, prediction)
    }

    fn closest_points(
        &self,
        pos12: &Pose,
        g1: &dyn Backend,
        g2: &dyn Backend,
        max_dist: f32,
    ) -> Result<ClosestPoints, Unsupported> {
        DefaultQueryDispatcher.closest_points(pos12, g1, g2, max_dist)
    }

    fn cast_shapes(
        &self,
        pos12: &Pose,
        local_vel12: Vector,
        g1: &dyn Backend,
        g2: &dyn Backend,
        options: ShapeCastOptions,
    ) -> Result<Option<ShapeCastHit>, Unsupported> {
        DefaultQueryDispatcher.cast_shapes(pos12, local_vel12, g1, g2, options)
    }

    fn cast_shapes_nonlinear(
        &self,
        motion1: &NonlinearRigidMotion,
        g1: &dyn Backend,
        motion2: &NonlinearRigidMotion,
        g2: &dyn Backend,
        start_time: f32,
        end_time: f32,
        stop_at_penetration: bool,
    ) -> Result<Option<ShapeCastHit>, Unsupported> {
        DefaultQueryDispatcher.cast_shapes_nonlinear(
            motion1,
            g1,
            motion2,
            g2,
            start_time,
            end_time,
            stop_at_penetration,
        )
    }
}

#[cfg(test)]
mod tests;
