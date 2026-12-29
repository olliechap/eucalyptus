//! Static collider batches (PHYS-06b): a cell's static colliders as one prebuilt unit.
//!
//! [`PreparedStaticBatch::prepare`] runs on any thread and touches no world. It builds the
//! batch's backend shapes, one backend compound per layer and material for its primitive and
//! convex parts (a cooked convex decomposition's hulls go into it too), a backend shape of its
//! own for each triangle mesh or height field part (a backend compound holds no composite
//! children), and the query tree over every part. [`crate::PhysicsWorld::insert_static_batch`]
//! then adds one fixed backend body with those colliders and one leaf to the world's top-level
//! static query tree: no work in proportion to the batch's parts. A batch marked destructible (PHYS-56) goes in
//! as pieces, a body for about every 64 children of a layer and material, in every region that holds a copy.
//!
//! A batch's query entries carry handles taken from the content hash of its bytes, so they are
//! known before the batch meets a world and are the same on every machine. The body's index is
//! `0x8000_0000 | h0` (the top bit marks a batch handle, which no backend arena reaches) with
//! generation `h1`; part `i`'s collider has the same index and generation `h1 + 1 + i`.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics_format::{
    canonical_static_batch, check_height_field, encode_static_batch, FormatError, HeightField,
    PartShape, StaticBatchData, StaticBatchPart,
};
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::shape::SharedShape;

use crate::ball_cast::entry_box;
use crate::convert::{rot, shared_shape};
use crate::cooked::{backend_shape, cell_materials, field_heights, field_shape, CookedShapeRef};
use crate::detect::{hash_of_field, hash_shorts, Shapes};
use crate::query::{QueryEntry, QueryTree};
use crate::region::{RegionGrid, RegionId, SEAM_MARGIN_M};
use crate::types::{
    unit_quat, BodyHandle, BodyKind, ColliderHandle, CollisionLayer, LayerMask, PhysicsError,
    PhysicsMaterialId, ShapeRef,
};
use crate::world::cover::Cover;

/// The top bit of a handle's index: a static batch's body or part (PHYS-06b).
pub(crate) const BATCH_INDEX_BIT: u32 = 0x8000_0000;

/// Whether a body or collider handle index names a static batch's body or part.
pub(crate) fn is_batch_index(index: u32) -> bool {
    index & BATCH_INDEX_BIT != 0
}

/// One backend collider of a batch, posed relative to the batch origin.
pub(crate) struct BatchCollider {
    pub shape: SharedShape,
    pub pose: Pose,
    pub layer: CollisionLayer,
    pub material: PhysicsMaterialId,
    /// Its materials by triangle or by cell, where it has them.
    pub cover: Option<Arc<Cover>>,
}

/// Most backend children in one piece of a compound a world has cut up ([`Cut`]).
const CUT_CHILDREN: usize = 64;

/// Where a part is among a batch's backend colliders: `count` children of a compound from
/// `first`, or with a `count` of 0 the whole collider.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PartPlace {
    pub collider: u32,
    pub first: u32,
    pub count: u32,
}

/// One of the batch's backend compounds in pieces of a few parts that lie close together
/// (PHYS-13a), for a world that has taken a part out of it: taking the next one out builds one
/// piece again, not the compound, and wakes only what lies near that piece.
pub(crate) struct Cut {
    /// Each piece's children, as indices into the compound's.
    pub pieces: Vec<(Vec<u32>, SharedShape)>,
    /// The piece each child is in.
    pub piece_of: Vec<u32>,
}

pub(crate) struct Prepared {
    pub origin: WorldPos,
    /// The point the query entries are posed from: the home region's origin on a grid; without
    /// one, the origin of the worlds it was prepared for.
    pub frame: WorldPos,
    pub grid: Option<RegionGrid>,
    pub home: RegionId,
    pub min: WorldPos,
    pub max: WorldPos,
    pub body: BodyHandle,
    pub parts: u32,
    pub layers: LayerMask,
    pub tree: Arc<QueryTree>,
    pub colliders: Vec<BatchCollider>,
    pub places: Vec<PartPlace>,
    /// The cooked hulls among the parts, each with its stored triangles, for in-house detection.
    pub hulls: Vec<(SharedShape, Arc<[[u16; 3]]>)>,
    /// The contact kernel's form of every collider's shape, and of the pieces in `cuts`, made here
    /// so that an insert only takes them over. One the kernel refuses is left out, and the insert
    /// that needs it says why.
    pub forms: Shapes,
    /// By backend collider, made when a world first takes a part out, or ahead of it by
    /// [`PreparedStaticBatch::prepare_part_removal`]. `None` for a collider that is one shape.
    cuts: OnceLock<Vec<Option<Cut>>>,
    pub memory: usize,
}

/// A static collider batch built and ready to insert: `Send + Sync`, cheap to clone, and
/// insertable into any number of worlds built with the grid (or no grid) it was prepared for.
#[derive(Clone)]
pub struct PreparedStaticBatch(
    pub(crate) Arc<Prepared>,
    /// Marked destructible ([`Self::destructible`]).
    bool,
);

impl std::fmt::Debug for PreparedStaticBatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedStaticBatch")
            .field("origin", &self.0.origin)
            .field("parts", &self.0.parts)
            .field("colliders", &self.0.colliders.len())
            .finish()
    }
}

fn bad(why: impl Into<String>) -> PhysicsError {
    PhysicsError::InvalidShape(format!("static batch: {}", why.into()))
}

/// One height field that is a static batch of its own, given as values
/// ([`PreparedStaticBatch::prepare_height_field`]): a tile of streamed ground, say.
#[derive(Clone, Debug, PartialEq)]
pub struct HeightFieldBatch {
    pub field: HeightField,
    /// Where the middle of the field is, at height 0. It is not turned.
    pub origin: WorldPos,
    pub layer: CollisionLayer,
    /// The material of the whole field, for hits and contacts, where it has none by cell.
    pub material: PhysicsMaterialId,
    /// On every query hit.
    pub user_tag: u32,
}

/// What a batch is built from, however it was given: checked, and with its backend shapes made.
struct Content {
    origin: WorldPos,
    /// Names the batch: its handles are taken from it.
    hash: [u8; 32],
    parts: Vec<StaticBatchPart>,
    shapes: Vec<MadeShape>,
    hulls: Vec<(SharedShape, Arc<[[u16; 3]]>)>,
    /// The forms of shapes that were made with the shape.
    forms: Shapes,
    /// About how many bytes the shapes hold.
    shape_bytes: usize,
}

/// A shape that [`PartShape::Cooked`] names, with its materials by triangle or by cell.
struct MadeShape {
    shape: SharedShape,
    materials: Option<Arc<[PhysicsMaterialId]>>,
}

impl Content {
    /// Decodes the shapes of a batch, whose hash is that of its file form.
    fn of_data(data: &StaticBatchData) -> Result<Content, PhysicsError> {
        let canon = canonical_static_batch(data).map_err(|e| bad(e.to_string()))?;
        if canon.parts.is_empty() {
            return Err(bad("no parts"));
        }
        let bytes = encode_static_batch(&canon).map_err(|e| bad(e.to_string()))?;
        let mut shapes = Vec::with_capacity(canon.shapes.len());
        let mut hulls = Vec::new();
        for (i, s) in canon.shapes.iter().enumerate() {
            let c = CookedShapeRef::decode(s).map_err(|e| bad(format!("shape {i}: {e}")))?;
            let shape = backend_shape(&c)?;
            crate::convert::check_caps(&*shape.0).map_err(|e| bad(format!("shape {i}: {e}")))?;
            hulls.extend(c.hull_triangles(&shape));
            let materials = c.entry_materials().cloned();
            shapes.push(MadeShape { shape, materials });
        }
        let [x, y, z] = canon.origin;
        Ok(Content {
            origin: WorldPos(DVec3::new(x, y, z)),
            hash: *blake3::hash(&bytes).as_bytes(),
            shape_bytes: canon.shapes.iter().map(Vec::len).sum(),
            parts: canon.parts,
            shapes,
            hulls,
            forms: Shapes::default(),
        })
    }

    /// Makes the shape and the contact form of one field, whose heights are hashed once for the
    /// two of them. The hash is of the values, and never that of a file form.
    fn of_field(batch: HeightFieldBatch) -> Result<Content, PhysicsError> {
        let HeightFieldBatch {
            mut field,
            origin,
            layer,
            material,
            user_tag,
        } = batch;
        // As the file form has them: no negative zero, and no holes where there are none.
        let zero = |v: f32| if v == 0.0 { 0.0 } else { v };
        let at = [origin.0.x, origin.0.y, origin.0.z];
        let at = at.map(|v| if v == 0.0 { 0.0 } else { v });
        if !at.iter().all(|v| v.is_finite()) {
            return Err(bad(FormatError::NonFinite("batch origin").to_string()));
        }
        field.scale = field.scale.map(zero);
        (field.height_min, field.height_step) = (zero(field.height_min), zero(field.height_step));
        check_height_field(&field).map_err(|e| bad(format!("shape 0: {e}")))?;
        field.holes = field.holes.filter(|holes| holes.iter().any(|w| *w != 0));

        let surface = hash_of_field(&field, field.holes.as_deref());
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"euc_physics height field batch 1");
        hasher.update(&surface);
        for v in at {
            hasher.update(&v.to_le_bytes());
        }
        hasher.update(&[layer.index()]);
        hasher.update(&material.0.to_le_bytes());
        hasher.update(&user_tag.to_le_bytes());
        hash_shorts(&mut hasher, field.materials.as_deref().unwrap_or_default());

        let heights = field_heights(&field);
        let shape = field_shape(&field, &heights);
        crate::convert::check_caps(&*shape.0).map_err(|e| bad(format!("shape 0: {e}")))?;
        let materials = cell_materials(&field);
        let forms = Shapes::default();
        let shape_bytes = heights.len() * size_of::<f32>() + field.cells();
        if keeps_forms() {
            // One the kernel refuses is left out, as below.
            let _ = forms.add_field(&shape, surface, heights, field.holes.take());
        }
        let part = StaticBatchPart {
            shape: PartShape::Cooked(0),
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: material.0,
            layer: layer.index(),
            user_tag,
        };
        Ok(Content {
            origin: WorldPos(DVec3::new(at[0], at[1], at[2])),
            hash: *hasher.finalize().as_bytes(),
            parts: vec![part],
            shapes: vec![MadeShape { shape, materials }],
            hulls: Vec::new(),
            forms,
            shape_bytes,
        })
    }
}

/// What a part's shape is to the backend: a child of its layer's compound, several children
/// (a cooked convex decomposition), or a collider of its own.
enum Backend {
    Child(SharedShape),
    Children(Vec<(Pose, SharedShape)>),
    Own(SharedShape),
}

impl PreparedStaticBatch {
    /// Checks and builds a batch. `grid` is the region grid of the worlds it will go into, or
    /// `None` for worlds without one. On a grid the batch must lie within its home region's
    /// core plus [`SEAM_MARGIN_M`] on x and z (the home region is the one whose core holds the
    /// batch origin). Deterministic: the same data gives the same batch on any thread.
    ///
    /// Without a grid this is [`Self::prepare_at`] the default origin, `(0, 0, 0)`.
    pub fn prepare(
        data: &StaticBatchData,
        grid: Option<&RegionGrid>,
    ) -> Result<PreparedStaticBatch, PhysicsError> {
        Self::build(Content::of_data(data)?, grid, WorldPos::ORIGIN)
    }

    /// [`Self::prepare`], or without a grid [`Self::prepare_at`] `world_origin`, for one height
    /// field given as values. It is the same ground as a batch read from the field's bytes, in a
    /// part of the time, since no bytes are made. Its handles are others: a batch has one of the
    /// two everywhere, on every peer, and a world that is given both holds the ground twice.
    pub fn prepare_height_field(
        batch: HeightFieldBatch,
        grid: Option<&RegionGrid>,
        world_origin: WorldPos,
    ) -> Result<PreparedStaticBatch, PhysicsError> {
        finite_origin(world_origin)?;
        Self::build(Content::of_field(batch)?, grid, world_origin)
    }

    /// [`Self::prepare`] for worlds without a grid whose origin
    /// ([`crate::PhysicsWorldDesc::origin`]) is `world_origin`: the batch goes into them as it
    /// is. A world without a grid at another origin takes it too, but its insert moves every
    /// part first (PHYS-51), and the moved batch then answers with coarser rounding, so a grazing
    /// ray can differ: peers that must agree prepare for the same origin. The handles do not
    /// depend on `world_origin`.
    pub fn prepare_at(
        data: &StaticBatchData,
        world_origin: WorldPos,
    ) -> Result<PreparedStaticBatch, PhysicsError> {
        finite_origin(world_origin)?;
        Self::build(Content::of_data(data)?, None, world_origin)
    }

    fn build(
        content: Content,
        grid: Option<&RegionGrid>,
        world_origin: WorldPos,
    ) -> Result<PreparedStaticBatch, PhysicsError> {
        let Content {
            origin,
            hash: h,
            parts,
            shapes,
            hulls,
            forms,
            shape_bytes,
        } = content;
        let h0 = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
        let h1 = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
        let index = BATCH_INDEX_BIT | (h0 & !BATCH_INDEX_BIT);
        let body = BodyHandle::new(index, h1);

        let (frame, home) = match grid {
            Some(g) => {
                let home = g.region_of(origin);
                (g.origin(home), home)
            }
            None => (world_origin, RegionId::ZERO),
        };

        // The batch origin in the entries' frame, in f64.
        let at = origin.0;
        let fr = frame.0;
        let mut entries = Vec::with_capacity(parts.len());
        let mut groups: BTreeMap<(u8, u16), Vec<(Pose, SharedShape)>> = BTreeMap::new();
        let mut colliders: Vec<BatchCollider> = Vec::new();
        // Each part's place: its compound's key or its own collider's number, and its children.
        type LayerMaterial = (u8, u16);
        let mut places: Vec<(Option<LayerMaterial>, u32, u32)> = Vec::with_capacity(parts.len());
        let mut layers = LayerMask::NONE;
        for (i, p) in parts.iter().enumerate() {
            let what = |w: &str| format!("part {i}: {w}");
            let layer = CollisionLayer::new(p.layer).ok_or_else(|| bad(what("layer")))?;
            let material = PhysicsMaterialId(p.material);
            let [x, y, z, w] = p.rotation;
            let q = unit_quat("rotation", Quat { x, y, z, w })
                .map_err(|e| bad(what(&e.to_string())))?;
            let [tx, ty, tz] = p.translation;
            let local = Pose::from_parts(Vector::new(tx, ty, tz), rot(q));
            let (shape, backend, triangle_materials) = match p.shape {
                PartShape::Cooked(s) => {
                    let MadeShape { shape, materials } = &shapes[s as usize];
                    let backend = if let Some(compound) = shape.as_compound() {
                        Backend::Children(
                            compound
                                .shapes()
                                .iter()
                                .map(|(pose, child)| (local * *pose, child.clone()))
                                .collect(),
                        )
                    } else if shape.as_trimesh().is_some() || shape.as_heightfield().is_some() {
                        Backend::Own(shape.clone())
                    } else {
                        Backend::Child(shape.clone())
                    };
                    (shape.clone(), backend, materials.clone())
                }
                prim => {
                    let s =
                        shared_shape(&primitive(prim)).map_err(|e| bad(what(&e.to_string())))?;
                    (s.clone(), Backend::Child(s), None)
                }
            };
            let key = (p.layer, p.material);
            let first = groups.get(&key).map_or(0, |g| g.len() as u32);
            places.push(match &backend {
                Backend::Child(_) => (Some(key), first, 1),
                Backend::Children(c) => (Some(key), first, c.len() as u32),
                Backend::Own(_) => (None, colliders.len() as u32, 0),
            });
            match backend {
                Backend::Child(s) => groups
                    .entry((p.layer, p.material))
                    .or_default()
                    .push((local, s)),
                Backend::Children(c) => groups.entry((p.layer, p.material)).or_default().extend(c),
                Backend::Own(s) => colliders.push(BatchCollider {
                    cover: Cover::new(&s, triangle_materials.as_ref(), material),
                    shape: s,
                    pose: local,
                    layer,
                    material,
                }),
            }
            layers = layers.with(layer);
            // The part's pose in the entries' frame: the sum in f64, then rounded once.
            let t = DVec3::new(
                at.x - fr.x + f64::from(tx),
                at.y - fr.y + f64::from(ty),
                at.z - fr.z + f64::from(tz),
            );
            let pose = Pose::from_parts(Vector::new(t.x as f32, t.y as f32, t.z as f32), rot(q));
            let part = i as u32;
            entries.push(QueryEntry {
                collider: ColliderHandle::new(index, h1.wrapping_add(1).wrapping_add(part)),
                body,
                kind: BodyKind::Static,
                entity: None,
                aabb: entry_box(&*shape, &pose),
                shape,
                pose,
                layer,
                sensor: false,
                user_tag: p.user_tag,
                material,
                triangle_materials,
                hit_relevant: false,
                character: false,
                contacts: crate::CharacterContacts::default(),
                part,
            });
        }
        let numbers: BTreeMap<(u8, u16), u32> =
            groups.keys().zip(0..).map(|(k, i)| (*k, i)).collect();
        let places = places
            .into_iter()
            .map(|(key, first, count)| match key {
                Some(k) => PartPlace {
                    collider: numbers[&k],
                    first,
                    count,
                },
                None => PartPlace {
                    collider: numbers.len() as u32 + first,
                    first: 0,
                    count: 0,
                },
            })
            .collect();
        // One compound per layer and material, in that order, before the parts of their own.
        let mut compounds: Vec<BatchCollider> = groups
            .into_iter()
            .map(|((layer, material), shapes)| {
                let layer = CollisionLayer::new(layer).unwrap_or_default();
                let shape = if shapes.len() == 1 && shapes[0].0 == Pose::IDENTITY {
                    shapes[0].1.clone()
                } else {
                    SharedShape::compound(shapes)
                };
                BatchCollider {
                    shape,
                    pose: Pose::IDENTITY,
                    layer,
                    material: PhysicsMaterialId(material),
                    cover: None,
                }
            })
            .collect();
        compounds.append(&mut colliders);

        if keeps_forms() {
            for (hull, triangles) in &hulls {
                let _ = forms.add_hull(hull, triangles);
            }
            for c in &compounds {
                let _ = forms.add(&c.shape);
            }
        }

        let parts = entries.len() as u32;
        let tree = QueryTree::new(entries);
        let aabb = tree.bounds().ok_or_else(|| bad("no parts"))?;
        let min = frame.offset(Vec3::new(aabb.mins.x, aabb.mins.y, aabb.mins.z));
        let max = frame.offset(Vec3::new(aabb.maxs.x, aabb.maxs.y, aabb.maxs.z));
        if let Some(g) = grid {
            let (lo, hi) = g.bounds(home);
            let m = SEAM_MARGIN_M;
            let inside = min.0.x >= lo.0.x - m
                && max.0.x <= hi.0.x + m
                && min.0.z >= lo.0.z - m
                && max.0.z <= hi.0.z + m;
            if !inside {
                return Err(bad(format!(
                    "its bounds {min:?} to {max:?} leave region {home:?}'s core plus the \
                     {SEAM_MARGIN_M} m margin"
                )));
            }
        }
        let memory = std::mem::size_of::<Prepared>()
            + tree.memory_bytes()
            + compounds.len() * std::mem::size_of::<BatchCollider>()
            + shape_bytes
            // A compound's own hierarchy, about two nodes per child.
            + parts as usize * 2 * 64
            + hulls.iter().map(|(_, t)| std::mem::size_of_val(&**t)).sum::<usize>()
            + forms.memory_bytes();
        Ok(PreparedStaticBatch(
            Arc::new(Prepared {
                origin,
                frame,
                grid: grid.copied(),
                home,
                min,
                max,
                body,
                parts,
                layers,
                tree: Arc::new(tree),
                colliders: compounds,
                places,
                hulls,
                forms,
                cuts: OnceLock::new(),
                memory,
            }),
            false,
        ))
    }

    /// The batch's bounds in world space.
    pub fn bounds(&self) -> (WorldPos, WorldPos) {
        (self.0.min, self.0.max)
    }

    /// About how many bytes the prepared batch holds: its query tree, its backend shapes and
    /// the cooked shapes' bytes.
    pub fn memory_bytes(&self) -> usize {
        self.0.memory
    }

    /// How many parts the batch has.
    pub fn parts(&self) -> u32 {
        self.0.parts
    }

    /// The handle every query hit on this batch names as its body.
    pub fn body(&self) -> BodyHandle {
        self.0.body
    }

    /// The collider handle a query hit on part `part` names.
    pub fn part_collider(&self, part: u32) -> ColliderHandle {
        let b = self.0.body;
        ColliderHandle::new(b.index(), b.generation().wrapping_add(1).wrapping_add(part))
    }

    /// Makes ready for parts to be taken out of the batch in a world (PHYS-13a), on any thread:
    /// a cell's staging step calls it for a batch with destructible parts. Without it the first
    /// [`crate::PhysicsWorld::replace_static_with_compound`] on a part does the same work, in
    /// proportion to the batch's parts, and says so in the log of a development build. It takes about as much
    /// memory again as the batch's backend compounds. [`Self::destructible`] does more of it ahead of the cut.
    pub fn prepare_part_removal(&self) {
        self.cuts();
    }

    /// The batch marked destructible (PHYS-56), on any thread: it does [`Self::prepare_part_removal`]'s work, and
    /// a world takes the batch in as the pieces that a cut needs, from the start. So the first part taken from
    /// it costs what a later one does and wakes only what is near, where a batch not marked has its compounds
    /// swapped for their pieces on that tick. The insert costs more, by its pieces: one for about every 64
    /// parts of a layer and material.
    ///
    /// The backend solves contacts with pieces a little differently from contacts with one compound, so peers
    /// that must agree mark the same batches. The handles are the same either way.
    #[must_use]
    pub fn destructible(self) -> Self {
        self.prepare_part_removal();
        Self(self.0, true)
    }

    /// Whether [`Self::destructible`] marked the batch.
    pub fn is_destructible(&self) -> bool {
        self.1
    }

    /// Whether [`Self::prepare_part_removal`], or a part taken out, has done that work.
    pub(crate) fn is_ready_to_cut(&self) -> bool {
        self.0.cuts.get().is_some()
    }

    /// Each backend compound in pieces. The same batch gives the same pieces on any thread.
    pub(crate) fn cuts(&self) -> &[Option<Cut>] {
        self.0.cuts.get_or_init(|| {
            let mut parts: Vec<Vec<(u32, u32)>> = vec![Vec::new(); self.0.colliders.len()];
            for p in self.0.places.iter().filter(|p| p.count > 0) {
                parts[p.collider as usize].push((p.first, p.count));
            }
            let colliders = self.0.colliders.iter().zip(&parts);
            let cuts: Vec<Option<Cut>> = colliders.map(|(c, parts)| cut(&c.shape, parts)).collect();
            if keeps_forms() {
                for (_, piece) in cuts.iter().flatten().flat_map(|cut| &cut.pieces) {
                    let _ = self.0.forms.add(piece);
                }
            }
            cuts
        })
    }

    /// The part a collider handle names, if it is one of this batch's.
    pub(crate) fn part_of(&self, collider: ColliderHandle) -> Option<u32> {
        let b = self.0.body;
        let part = collider
            .generation()
            .wrapping_sub(b.generation().wrapping_add(1));
        (collider.index() == b.index() && part < self.0.parts).then_some(part)
    }

    /// Whether this batch's handles and another's could name the same part: the same index
    /// and overlapping generation runs. Identical content always does.
    pub(crate) fn clashes(&self, other: &Prepared) -> bool {
        let (a, b) = (&*self.0, other);
        if a.body.index() != b.body.index() {
            return false;
        }
        // Each run is `generation ..= generation + parts`, wrapping.
        let within = |start: u32, len: u32, x: u32| x.wrapping_sub(start) <= len;
        within(a.body.generation(), a.parts, b.body.generation())
            || within(b.body.generation(), b.parts, a.body.generation())
    }

    /// The batch's query tree posed for a world whose origin is `origin`: shared when that is
    /// the frame it was prepared in, otherwise moved (a cost in its parts, only for a world
    /// without a grid at another origin than the one it was prepared for).
    pub(crate) fn tree_for(&self, origin: WorldPos) -> Arc<QueryTree> {
        if origin == self.0.frame {
            return Arc::clone(&self.0.tree);
        }
        let d = self.0.frame.0;
        let o = origin.0;
        let shift = Vector::new((d.x - o.x) as f32, (d.y - o.y) as f32, (d.z - o.z) as f32);
        Arc::new(self.0.tree.shifted(shift))
    }
}

/// A compound in pieces: its parts (first child and count each) in the order of a Morton curve
/// through their middles, cut every [`CUT_CHILDREN`] children. A part is never cut.
fn cut(shape: &SharedShape, parts: &[(u32, u32)]) -> Option<Cut> {
    let compound = shape.as_compound()?;
    let children = compound.shapes();
    let whole = compound.local_aabb();
    let size = whole.extents();
    let middle = |first: u32, count: u32| {
        let mut b = Aabb::new_invalid();
        for a in &compound.aabbs()[first as usize..(first + count) as usize] {
            b.merge(a);
        }
        let at = b.center() - whole.mins;
        [at.x / size.x, at.y / size.y, at.z / size.z]
    };
    let mut order: Vec<(u32, u32, u32)> = parts
        .iter()
        .map(|&(first, count)| {
            let mut key = 0;
            for (axis, t) in middle(first, count).into_iter().enumerate() {
                // Ten bits an axis; a flat axis (0 / 0) counts for nothing.
                let t = (t * 1023.0).clamp(0.0, 1023.0) as u32;
                key |= (0..10).fold(0, |k, b| k | (t >> b & 1) << (3 * b + axis));
            }
            (key, first, count)
        })
        .collect();
    order.sort_unstable();
    let mut pieces: Vec<Vec<u32>> = vec![Vec::new()];
    for (_, first, count) in order {
        let last = pieces.last_mut().expect("starts with one");
        if !last.is_empty() && last.len() + count as usize > CUT_CHILDREN {
            pieces.push(Vec::new());
        }
        let last = pieces.last_mut().expect("starts with one");
        last.extend(first..first + count);
    }
    let mut piece_of = vec![0; children.len()];
    let pieces = pieces
        .into_iter()
        .zip(0..)
        .map(|(mut list, n)| {
            list.sort_unstable();
            for i in &list {
                piece_of[*i as usize] = n;
            }
            let shape =
                SharedShape::compound(list.iter().map(|i| children[*i as usize].clone()).collect());
            (list, shape)
        })
        .collect();
    Some(Cut { pieces, piece_of })
}

fn finite_origin(world_origin: WorldPos) -> Result<(), PhysicsError> {
    let o = world_origin.0;
    if !(o.x.is_finite() && o.y.is_finite() && o.z.is_finite()) {
        return Err(bad("the world origin is not finite"));
    }
    Ok(())
}

/// Whether a batch brings its contact forms (PHYS-84): always, but for a test's control.
fn keeps_forms() -> bool {
    #[cfg(feature = "test-faults")]
    {
        !crate::faults::batch_forms_off()
    }
    #[cfg(not(feature = "test-faults"))]
    {
        true
    }
}

/// A primitive part's shape as a [`ShapeRef`].
fn primitive(shape: PartShape) -> ShapeRef {
    match shape {
        PartShape::Ball(radius) => ShapeRef::Sphere { radius },
        PartShape::Cuboid([x, y, z]) => ShapeRef::Box {
            half_extents: Vec3::new(x, y, z),
        },
        PartShape::Capsule {
            half_height,
            radius,
        } => ShapeRef::Capsule {
            half_height,
            radius,
        },
        PartShape::Cylinder {
            half_height,
            radius,
        } => ShapeRef::Cylinder {
            half_height,
            radius,
        },
        PartShape::Cooked(_) => unreachable!("a cooked part is not a primitive"),
    }
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn ok<T: Send + Sync>() {}
    ok::<PreparedStaticBatch>();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(n: usize) -> StaticBatchData {
        StaticBatchData {
            origin: [10.0, 0.0, -5.0],
            shapes: Vec::new(),
            parts: (0..n)
                .map(|i| StaticBatchPart {
                    shape: PartShape::Cuboid([0.5, 0.5, 0.5]),
                    translation: [i as f32 * 2.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    material: (i % 3) as u16,
                    layer: (i % 2) as u8,
                    user_tag: i as u32,
                })
                .collect(),
        }
    }

    #[test]
    fn groups_by_layer_and_material() {
        let b = PreparedStaticBatch::prepare(&data(12), None).unwrap();
        assert_eq!(b.0.colliders.len(), 6);
        assert_eq!(b.parts(), 12);
        assert!(is_batch_index(b.body().index()));
        let (min, max) = b.bounds();
        assert!((min.0.x - 9.5).abs() < 1e-5 && (max.0.x - 32.5).abs() < 1e-5);
    }

    #[test]
    fn same_content_clashes() {
        let a = PreparedStaticBatch::prepare(&data(4), None).unwrap();
        let b = PreparedStaticBatch::prepare(&data(4), None).unwrap();
        assert!(a.clashes(&b.0));
        assert_eq!(a.body(), b.body());
        let c = PreparedStaticBatch::prepare(&data(5), None).unwrap();
        assert!(!a.clashes(&c.0));
    }
}
