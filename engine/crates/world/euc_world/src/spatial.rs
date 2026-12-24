//! The spatial index: a loose quadtree of entity bounds, and the coarse queries over it
//! ([`SpatialQuery`]).
//!
//! The tree is the cell grid of [`GridDesc`] again, a few levels finer: an entry goes to the one
//! cell [`GridDesc::assign`] gives its bounds, and a node exists for every cell that holds an
//! entry or has one below it. A query walks down from the top-level cells and skips every node
//! whose loose bounds miss the query, so it costs what is near the query, not what is in the
//! world.
//!
//! Nodes live in one pooled `Vec`, top-level nodes in a sorted `Vec`, and the place of each
//! entity in a `Vec` indexed by [`Entity::index`]. No hash container is used anywhere, and no
//! result depends on the order entries were added in: every entity list a query returns is
//! sorted by [`Entity::to_bits`].

use euc_ecs::Entity;
use euc_math::{DAabb, DVec3, WorldPos};

use crate::{CellId, GridDesc, WorldError};

/// Which kinds of entity a query wants, and which kinds an entry is: 32 bits a game gives its
/// own meaning. An entry matches a filter when they share a bit.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct QueryMask(pub u32);

impl QueryMask {
    /// Matches every entry that has any bit set; as an entry's mask, matched by every filter
    /// but [`QueryMask::NONE`].
    pub const ALL: QueryMask = QueryMask(u32::MAX);
    /// Matches nothing.
    pub const NONE: QueryMask = QueryMask(0);

    /// The mask with only bit `n` set (`n` is taken modulo 32).
    pub const fn bit(n: u32) -> QueryMask {
        QueryMask(1 << (n % 32))
    }

    /// True when the two masks share a bit.
    pub const fn matches(self, filter: QueryMask) -> bool {
        self.0 & filter.0 != 0
    }

    /// The bits of both.
    pub const fn union(self, rhs: QueryMask) -> QueryMask {
        QueryMask(self.0 | rhs.0)
    }
}

/// A plane in world space. A point `p` is on the inner side when `normal · p + d >= 0`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct WorldPlane {
    pub normal: DVec3,
    pub d: f64,
}

impl WorldPlane {
    /// The plane through `point` whose inner side is the side `normal` points to. `normal`
    /// need not be unit length.
    pub fn from_point_normal(point: WorldPos, normal: DVec3) -> WorldPlane {
        WorldPlane {
            normal,
            d: -dot(normal, point.0),
        }
    }

    /// `normal · p + d`: positive on the inner side, and a distance in metres when `normal` is
    /// unit length.
    pub fn signed_distance(self, p: WorldPos) -> f64 {
        dot(self.normal, p.0) + self.d
    }
}

/// A convex view volume in world space: six planes whose inner sides face each other.
///
/// `euc_math` has no frustum type, and one built from a view-projection matrix would be in a
/// local `f32` frame, so the partition takes planes in `f64` world space. The order of the
/// planes does not matter to a query.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct WorldFrustum {
    pub planes: [WorldPlane; 6],
}

impl WorldFrustum {
    /// A perspective view volume: from `eye` along `forward`, `fov_y_rad` tall and
    /// `aspect` (width over height) wide, between `near_m` and `far_m`. `forward` and `up` need
    /// not be unit length but must not be parallel.
    pub fn perspective(
        eye: WorldPos,
        forward: DVec3,
        up: DVec3,
        fov_y_rad: f64,
        aspect: f64,
        near_m: f64,
        far_m: f64,
    ) -> WorldFrustum {
        let f = normalised(forward);
        let r = normalised(cross(f, up));
        let u = cross(r, f);
        let tan_y = euc_math::det::tan_f64(fov_y_rad * 0.5);
        let tan_x = tan_y * aspect;
        let at = |t: f64| WorldPos(add(eye.0, scale(f, t)));
        // A side plane holds the eye; its normal is the forward axis tilted towards the centre.
        let side = |axis: DVec3, tan: f64| {
            WorldPlane::from_point_normal(eye, add(f, scale(axis, tan.recip())))
        };
        WorldFrustum {
            planes: [
                side(r, tan_x),
                side(scale(r, -1.0), tan_x),
                side(u, tan_y),
                side(scale(u, -1.0), tan_y),
                WorldPlane::from_point_normal(at(near_m), f),
                WorldPlane::from_point_normal(at(far_m), scale(f, -1.0)),
            ],
        }
    }

    /// True when `bounds` may touch the volume: false only when the whole box is on the outer
    /// side of one plane. This is the usual conservative test, so a box just outside a corner
    /// of the volume can pass; no box that touches the volume fails.
    pub fn intersects(&self, bounds: DAabb) -> bool {
        box_touches(&self.planes, bounds)
    }
}

/// Whether `bounds` may touch the volume inside `planes`: false only when the whole box is on
/// the outer side of one of them.
pub(crate) fn box_touches(planes: &[WorldPlane], bounds: DAabb) -> bool {
    planes.iter().all(|plane| {
        // The corner of the box furthest along the normal.
        let pick = |n: f64, lo: f64, hi: f64| if n >= 0.0 { hi } else { lo };
        let n = plane.normal;
        let corner = DVec3::new(
            pick(n.x, bounds.min.0.x, bounds.max.0.x),
            pick(n.y, bounds.min.0.y, bounds.max.0.y),
            pick(n.z, bounds.min.0.z, bounds.max.0.z),
        );
        dot(n, corner) + plane.d >= 0.0
    })
}

pub(crate) fn dot(a: DVec3, b: DVec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

pub(crate) fn cross(a: DVec3, b: DVec3) -> DVec3 {
    DVec3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

pub(crate) fn add(a: DVec3, b: DVec3) -> DVec3 {
    DVec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

pub(crate) fn scale(a: DVec3, s: f64) -> DVec3 {
    DVec3::new(a.x * s, a.y * s, a.z * s)
}

fn normalised(a: DVec3) -> DVec3 {
    scale(a, a.length().recip())
}

/// Squared distance from `p` to the nearest point of `bounds`; 0 when `p` is inside or on it.
///
/// Growing the box never raises the result, even after rounding, so a node whose loose bounds
/// fail a distance test cannot hold an entry that passes it.
pub fn distance_squared_to_bounds(p: WorldPos, bounds: DAabb) -> f64 {
    let axis = |v: f64, lo: f64, hi: f64| {
        let d = (lo - v).max(v - hi).max(0.0);
        d * d
    };
    axis(p.0.x, bounds.min.0.x, bounds.max.0.x)
        + axis(p.0.y, bounds.min.0.y, bounds.max.0.y)
        + axis(p.0.z, bounds.min.0.z, bounds.max.0.z)
}

/// One cell a ray passes through ([`SpatialQuery::cells_along_ray`]).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CellRayHit {
    pub cell: CellId,
    /// Distance along the ray, in metres, at which it enters the cell's bounds.
    pub enter_m: f64,
    /// Distance at which it leaves them, or the ray's end.
    pub exit_m: f64,
}

/// Coarse spatial queries over cells and entity bounds. Precise geometry queries go to
/// `euc_physics`.
///
/// Every query clears `out` before it writes. Entity lists are sorted by [`Entity::to_bits`]
/// and hold each entity once, so the same entries give the same list whatever order they were
/// added, moved or removed in. A query with a non-finite position, radius or bound, or a box
/// whose `min` exceeds its `max`, returns nothing.
///
/// The module spec's `interior_at`, `portals` and `portal_openness` (WPART-15) and
/// `cell_membership` (WPART-17) are not on the trait yet: each arrives with the work package
/// that can answer it.
pub trait SpatialQuery: Send + Sync {
    /// The slab-0 cell of `level` that holds `pos`, clamped like [`CellId::from_world`].
    fn cell_at(&self, pos: WorldPos, level: u8) -> CellId;

    /// Every cell of every level of the world's grid whose bounds overlap or touch `bounds` on
    /// the ground plane, in [`CellId`] order (level, then `y`, then `x`). For one level use
    /// [`GridDesc::cell_range`], which does not allocate. Once the manifest is joined to the
    /// index this narrows to the cells the world has content for.
    fn cells_overlapping(&self, bounds: DAabb, out: &mut Vec<CellId>);

    /// Entities matching `filter` whose bounds overlap or touch the sphere.
    fn entities_in_sphere(
        &self,
        centre: WorldPos,
        radius_m: f32,
        filter: QueryMask,
        out: &mut Vec<Entity>,
    );

    /// Entities matching `filter` whose bounds overlap or touch `bounds`.
    fn entities_in_box(&self, bounds: DAabb, filter: QueryMask, out: &mut Vec<Entity>);

    /// Entities matching `filter` whose bounds pass [`WorldFrustum::intersects`].
    fn entities_in_frustum(&self, frustum: &WorldFrustum, filter: QueryMask, out: &mut Vec<Entity>);

    /// The entity matching `filter` whose bounds are nearest to `pos`
    /// ([`distance_squared_to_bounds`]), if one is within `max_dist_m`. Of several at the same
    /// distance, the one with the lowest [`Entity::to_bits`].
    fn nearest(&self, pos: WorldPos, filter: QueryMask, max_dist_m: f32) -> Option<Entity>;

    /// The slab-0 cells of `level` whose bounds the ray passes through, in order along it,
    /// from `origin` for `max_dist_m` metres in direction `dir` (any length but zero). The
    /// ray is clipped to the world's bounds; a ray that misses the world gives nothing.
    fn cells_along_ray(
        &self,
        origin: WorldPos,
        dir: DVec3,
        max_dist_m: f64,
        level: u8,
        out: &mut Vec<CellRayHit>,
    );
}

/// One entry of a [`SpatialIndex`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SpatialEntry {
    pub entity: Entity,
    pub bounds: DAabb,
    pub mask: QueryMask,
}

/// Sizes of a [`SpatialIndex`], for budgets and tests.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SpatialIndexStats {
    /// Entries in the index.
    pub entities: u32,
    /// Tree nodes in use: cells that hold an entry or have one below them.
    pub nodes: u32,
    /// Entries no cell can hold (larger than a top-level cell, outside the world, or with
    /// non-finite bounds). Every query tests each of them.
    pub outliers: u32,
    /// Times any of the index's buffers has grown since it was made. It stops rising once the
    /// buffers fit the working set: inserts, moves and removals then allocate nothing.
    pub grows: u64,
}

const NIL: u32 = u32::MAX;
/// `Place::node` of an entry in the outlier list.
const OUTLIER: u32 = u32::MAX - 1;
/// Deepest walk: three waiting siblings per level and the node in hand.
const STACK: usize = 3 * (CellId::MAX_LEVEL as usize + 1) + 1;

#[derive(Clone, Copy)]
struct Item {
    bounds: DAabb,
    entity: Entity,
}

/// The entries of one node. Masks are apart from bounds so a filtered query reads four bytes
/// for each entry it does not want, not a cache line.
#[derive(Default)]
struct Bucket {
    masks: Vec<QueryMask>,
    items: Vec<Item>,
}

impl Bucket {
    fn push(&mut self, item: Item, mask: QueryMask, grows: &mut u64) -> usize {
        push_counted(&mut self.masks, mask, grows);
        push_counted(&mut self.items, item, grows);
        self.items.len() - 1
    }

    /// Removes the entry at `slot`; the last entry takes its place and is returned.
    fn swap_remove(&mut self, slot: usize) -> Option<Entity> {
        self.masks.swap_remove(slot);
        self.items.swap_remove(slot);
        self.items.get(slot).map(|item| item.entity)
    }

    fn clear(&mut self) {
        self.masks.clear();
        self.items.clear();
    }

    /// The entries whose mask matches `filter`.
    fn matching(&self, filter: QueryMask) -> impl Iterator<Item = &Item> {
        self.masks
            .iter()
            .zip(&self.items)
            .filter(move |(mask, _)| mask.matches(filter))
            .map(|(_, item)| item)
    }
}

struct Node {
    cell: CellId,
    parent: u32,
    /// In [`CellId::children`] order: `(y & 1) << 1 | (x & 1)`.
    children: [u32; 4],
    /// Entries in this node and every node below it.
    subtree: u32,
    bucket: Bucket,
}

/// Where an entity's entry is. `generation` 0 is "none": no live [`Entity`] has it.
#[derive(Clone, Copy)]
struct Place {
    generation: u32,
    node: u32,
    slot: u32,
}

const NO_PLACE: Place = Place {
    generation: 0,
    node: NIL,
    slot: 0,
};

/// Loose quadtree of entity bounds, updated one entry at a time.
///
/// Each entry is an [`Entity`], its world bounds and a [`QueryMask`]. The index does not read
/// the ECS: whoever owns the entities calls [`insert`](Self::insert) when one becomes active,
/// [`update`](Self::update) when it moves and [`remove`](Self::remove) when it goes.
///
/// The tree's grid is the world's grid with its leaves halved `subdivisions` times (32 m leaves
/// under 128 m cells by default), because a streaming cell is far too coarse a bucket for a
/// query a few metres across.
pub struct SpatialIndex {
    grid: GridDesc,
    index_grid: GridDesc,
    loose: LooseGrid,
    nodes: Vec<Node>,
    /// Unused nodes whose entry list has no buffer, and those whose list has one. A node
    /// that will hold entries is taken from the second first, so a moving entity reuses the
    /// buffer of the node it left.
    free_bare: Vec<u32>,
    free_roomy: Vec<u32>,
    /// Top-level nodes, sorted by cell.
    roots: Vec<(CellId, u32)>,
    /// Indexed by [`Entity::index`].
    places: Vec<Place>,
    outliers: Bucket,
    len: u32,
    live_nodes: u32,
    grows: u64,
}

fn push_counted<T>(v: &mut Vec<T>, value: T, grows: &mut u64) {
    if v.len() == v.capacity() {
        *grows += 1;
    }
    v.push(value);
}

fn child_slot(cell: CellId) -> usize {
    (((cell.y() & 1) << 1) | (cell.x() & 1)) as usize
}

/// What a walk needs of the tree's grid to work out a node's loose bounds from its cell
/// coordinates: [`CellId::loose_bounds`] for slab 0 with the per-level sizes worked out once,
/// which is most of what a query does at a node.
#[derive(Clone, Copy)]
struct LooseGrid {
    /// Cell size by level.
    size: [f64; CellId::MAX_LEVEL as usize + 1],
    half_extent: f64,
}

impl LooseGrid {
    fn new(grid: &GridDesc) -> LooseGrid {
        let mut size = [0.0; CellId::MAX_LEVEL as usize + 1];
        for (level, size) in size.iter_mut().enumerate() {
            *size = grid.cell_size_m(level as u8);
        }
        LooseGrid {
            size,
            half_extent: grid.world_half_extent_m,
        }
    }

    /// The same value as `CellId::new(level, x, y, 0).loose_bounds(grid)`, operation for
    /// operation: entries are placed by that function, so a walk must test against exactly
    /// those bounds.
    fn bounds(&self, level: u8, x: u32, y: u32) -> DAabb {
        let size = self.size[usize::from(level)];
        let pad = size * 0.5;
        let min_x = f64::from(x) * size - self.half_extent;
        let min_z = f64::from(y) * size - self.half_extent;
        let v = GridDesc::VERTICAL_HALF_EXTENT_M;
        DAabb {
            min: WorldPos(DVec3::new(min_x - pad, -v, min_z - pad)),
            max: WorldPos(DVec3::new(min_x + size + pad, v, min_z + size + pad)),
        }
    }

    fn of(&self, cell: CellId) -> DAabb {
        self.bounds(cell.level(), cell.x(), cell.y())
    }

    /// The loose bounds of the child of `cell` in `slot` ([`child_slot`]). `cell` is above
    /// level 0.
    fn of_child(&self, cell: CellId, slot: usize) -> DAabb {
        let slot = slot as u32;
        self.bounds(
            cell.level() - 1,
            (cell.x() << 1) | (slot & 1),
            (cell.y() << 1) | (slot >> 1),
        )
    }
}

impl SpatialIndex {
    /// Times the index halves the world's leaf cell by default: 2, so 32 m under 128 m.
    pub const DEFAULT_SUBDIVISIONS: u8 = 2;

    /// An empty index over the world's `grid`, with [`Self::DEFAULT_SUBDIVISIONS`].
    pub fn new(grid: GridDesc) -> Result<SpatialIndex, WorldError> {
        Self::with_subdivisions(grid, Self::DEFAULT_SUBDIVISIONS)
    }

    /// An empty index whose leaves are the world's leaf cells halved `subdivisions` times.
    /// The count is lowered to what a [`CellId`] can hold (16 levels, 2^27 leaves per side).
    /// Fails when `grid` is not valid.
    pub fn with_subdivisions(grid: GridDesc, subdivisions: u8) -> Result<SpatialIndex, WorldError> {
        grid.validate()?;
        let extra = subdivisions
            .min(GridDesc::MAX_LEVELS - grid.levels)
            .min(GridDesc::MAX_SIZE_LOG2 - grid.size_log2());
        let index_grid = GridDesc::new(
            grid.leaf_size_m / (1u64 << extra) as f64,
            grid.levels + extra,
            grid.size_log2() + extra,
            grid.slab_height_m,
        )?;
        Ok(SpatialIndex {
            grid,
            loose: LooseGrid::new(&index_grid),
            index_grid,
            nodes: Vec::new(),
            free_bare: Vec::new(),
            free_roomy: Vec::new(),
            roots: Vec::new(),
            places: Vec::new(),
            outliers: Bucket::default(),
            len: 0,
            live_nodes: 0,
            grows: 0,
        })
    }

    /// The world's grid: what [`SpatialQuery::cell_at`] and the other cell queries answer in.
    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    /// The finer grid the tree is built on. Its level `n + subdivisions` is the world's level
    /// `n`.
    pub fn index_grid(&self) -> &GridDesc {
        &self.index_grid
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn stats(&self) -> SpatialIndexStats {
        SpatialIndexStats {
            entities: self.len,
            nodes: self.live_nodes,
            outliers: self.outliers.items.len() as u32,
            grows: self.grows,
        }
    }

    /// Makes room for entities with an [`Entity::index`] below `entities` and for `nodes` tree
    /// nodes, so filling the index allocates less. Node entry lists still grow as they fill.
    pub fn reserve(&mut self, entities: usize, nodes: usize) {
        if self.places.len() < entities {
            self.places.resize(entities, NO_PLACE);
        }
        let unused = self.free_bare.len() + self.free_roomy.len();
        self.nodes.reserve(nodes.saturating_sub(unused));
        self.free_bare
            .reserve(nodes.saturating_sub(self.free_bare.len()));
        self.free_roomy
            .reserve(nodes.saturating_sub(self.free_roomy.len()));
    }

    /// Removes every entry and keeps the buffers.
    pub fn clear(&mut self) {
        self.free_bare.clear();
        self.free_roomy.clear();
        for (i, node) in self.nodes.iter_mut().enumerate().rev() {
            node.bucket.clear();
            node.subtree = 0;
            node.children = [NIL; 4];
            node.parent = NIL;
            let free = if node.bucket.items.capacity() == 0 {
                &mut self.free_bare
            } else {
                &mut self.free_roomy
            };
            push_counted(free, i as u32, &mut self.grows);
        }
        self.roots.clear();
        self.places.fill(NO_PLACE);
        self.outliers.clear();
        self.len = 0;
        self.live_nodes = 0;
    }

    fn place_of(&self, entity: Entity) -> Option<Place> {
        let place = *self.places.get(entity.index() as usize)?;
        (place.generation == entity.generation()).then_some(place)
    }

    fn bucket(&self, place: Place) -> &Bucket {
        if place.node == OUTLIER {
            &self.outliers
        } else {
            &self.nodes[place.node as usize].bucket
        }
    }

    fn bucket_mut(&mut self, place: Place) -> &mut Bucket {
        if place.node == OUTLIER {
            &mut self.outliers
        } else {
            &mut self.nodes[place.node as usize].bucket
        }
    }

    pub fn contains(&self, entity: Entity) -> bool {
        self.place_of(entity).is_some()
    }

    /// The entry of `entity`, if it has one.
    pub fn get(&self, entity: Entity) -> Option<SpatialEntry> {
        let place = self.place_of(entity)?;
        let bucket = self.bucket(place);
        let slot = place.slot as usize;
        Some(SpatialEntry {
            entity,
            bounds: bucket.items[slot].bounds,
            mask: bucket.masks[slot],
        })
    }

    /// Adds `entity`, or replaces its bounds and mask when it is already in. Returns true when
    /// it was not in before. `bounds.min` must not exceed `bounds.max`.
    ///
    /// An entry left behind by an earlier entity with the same index (a despawned entity
    /// whose slot the ECS reused) is replaced.
    pub fn insert(&mut self, entity: Entity, bounds: DAabb, mask: QueryMask) -> bool {
        if self.place_of(entity).is_some() {
            self.update(entity, bounds);
            self.set_mask(entity, mask);
            return false;
        }
        let index = entity.index() as usize;
        if let Some(stale) = self.places.get(index).copied() {
            if stale.generation != 0 {
                self.detach(stale);
                self.len -= 1;
            }
        } else {
            if index >= self.places.capacity() {
                self.grows += 1;
            }
            self.places.resize(index + 1, NO_PLACE);
        }
        self.attach(Item { bounds, entity }, mask);
        self.len += 1;
        true
    }

    /// Moves `entity` to `bounds`. Returns false when it is not in the index. An entry that
    /// stays in its cell is rewritten in place.
    pub fn update(&mut self, entity: Entity, bounds: DAabb) -> bool {
        let Some(place) = self.place_of(entity) else {
            return false;
        };
        let assigned = self.index_grid.assign(bounds);
        let stays = if place.node == OUTLIER {
            !assigned.contained
        } else {
            assigned.contained && self.nodes[place.node as usize].cell == assigned.cell
        };
        let slot = place.slot as usize;
        if stays {
            self.bucket_mut(place).items[slot].bounds = bounds;
        } else {
            let mask = self.bucket(place).masks[slot];
            self.detach(place);
            self.attach(Item { bounds, entity }, mask);
        }
        true
    }

    /// Changes the mask of `entity`. Returns false when it is not in the index.
    pub fn set_mask(&mut self, entity: Entity, mask: QueryMask) -> bool {
        let Some(place) = self.place_of(entity) else {
            return false;
        };
        self.bucket_mut(place).masks[place.slot as usize] = mask;
        true
    }

    /// Removes `entity`. Returns false when it was not in the index.
    pub fn remove(&mut self, entity: Entity) -> bool {
        let Some(place) = self.place_of(entity) else {
            return false;
        };
        self.detach(place);
        self.places[entity.index() as usize] = NO_PLACE;
        self.len -= 1;
        true
    }

    /// Puts `item` in the cell its bounds are assigned and records its place.
    fn attach(&mut self, item: Item, mask: QueryMask) {
        let assigned = self.index_grid.assign(item.bounds);
        let (node, slot) = if assigned.contained {
            let node = self.node_for(assigned.cell);
            let bucket = &mut self.nodes[node as usize].bucket;
            (node, bucket.push(item, mask, &mut self.grows))
        } else {
            (OUTLIER, self.outliers.push(item, mask, &mut self.grows))
        };
        self.places[item.entity.index() as usize] = Place {
            generation: item.entity.generation(),
            node,
            slot: slot as u32,
        };
    }

    /// Takes the entry at `place` out of its list. The caller clears or rewrites its place.
    fn detach(&mut self, place: Place) {
        if let Some(moved) = self.bucket_mut(place).swap_remove(place.slot as usize) {
            self.places[moved.index() as usize].slot = place.slot;
        }
        if place.node == OUTLIER {
            return;
        }
        // One entry fewer in this node and each one above; a node left with none is freed.
        let mut at = place.node;
        while at != NIL {
            let node = &mut self.nodes[at as usize];
            node.subtree -= 1;
            let (parent, cell, empty) = (node.parent, node.cell, node.subtree == 0);
            if empty {
                node.parent = NIL;
                let free = if node.bucket.items.capacity() == 0 {
                    &mut self.free_bare
                } else {
                    &mut self.free_roomy
                };
                push_counted(free, at, &mut self.grows);
                self.live_nodes -= 1;
                if parent == NIL {
                    if let Ok(i) = self.roots.binary_search_by_key(&cell, |r| r.0) {
                        self.roots.remove(i);
                    }
                } else {
                    self.nodes[parent as usize].children[child_slot(cell)] = NIL;
                }
            }
            at = parent;
        }
    }

    /// A node for `cell`. `holds_entries` says whether an entry is about to go in it.
    fn new_node(&mut self, cell: CellId, parent: u32, holds_entries: bool) -> u32 {
        self.live_nodes += 1;
        let (first, second) = if holds_entries {
            (&mut self.free_roomy, &mut self.free_bare)
        } else {
            (&mut self.free_bare, &mut self.free_roomy)
        };
        if let Some(i) = first.pop().or_else(|| second.pop()) {
            let node = &mut self.nodes[i as usize];
            node.cell = cell;
            node.parent = parent;
            return i;
        }
        push_counted(
            &mut self.nodes,
            Node {
                cell,
                parent,
                children: [NIL; 4],
                subtree: 0,
                bucket: Bucket::default(),
            },
            &mut self.grows,
        );
        (self.nodes.len() - 1) as u32
    }

    /// The node of `cell`, made with the nodes above it when missing, with one entry counted
    /// in it and in each node above.
    fn node_for(&mut self, cell: CellId) -> u32 {
        let top = self.index_grid.top_level();
        let level = cell.level();
        // The cell of `l` above `cell` (or `cell` itself).
        let ancestor = |l: u8| {
            let shift = u32::from(l - level);
            CellId::new(l, cell.x() >> shift, cell.y() >> shift, 0)
                .expect("an ancestor's fields fit when the cell's do")
        };
        let root_cell = ancestor(top);
        let mut at = match self.roots.binary_search_by_key(&root_cell, |r| r.0) {
            Ok(i) => self.roots[i].1,
            Err(i) => {
                let node = self.new_node(root_cell, NIL, level == top);
                if self.roots.len() == self.roots.capacity() {
                    self.grows += 1;
                }
                self.roots.insert(i, (root_cell, node));
                node
            }
        };
        self.nodes[at as usize].subtree += 1;
        for l in (level..top).rev() {
            let below = ancestor(l);
            let slot = child_slot(below);
            let mut child = self.nodes[at as usize].children[slot];
            if child == NIL {
                child = self.new_node(below, at, l == level);
                self.nodes[at as usize].children[slot] = child;
            }
            self.nodes[child as usize].subtree += 1;
            at = child;
        }
        at
    }

    /// Calls `visit` with the entries of every node that passes `node_test`, which is given
    /// a node's loose bounds and must pass every node that could hold a wanted entry. `near`,
    /// when given, is a box that every wanted entry touches; it picks the top-level cells to
    /// start from.
    fn walk(
        &self,
        near: Option<DAabb>,
        mut node_test: impl FnMut(DAabb) -> bool,
        mut visit: impl FnMut(&Bucket),
    ) {
        visit(&self.outliers);
        let grid = &self.index_grid;
        let top = grid.top_level();
        let loose = &self.loose;
        let mut walk_root = |cell: CellId, root: u32| {
            if !node_test(loose.of(cell)) {
                return;
            }
            // Every node on the stack has passed the test.
            let mut stack = [NIL; STACK];
            let mut depth = 1;
            stack[0] = root;
            while depth > 0 {
                depth -= 1;
                let node = &self.nodes[stack[depth] as usize];
                visit(&node.bucket);
                if node.cell.level() == 0 {
                    continue;
                }
                for (slot, &child) in node.children.iter().enumerate() {
                    // A child's bounds come from its parent's cell, so a child the query
                    // misses is never read. Written without a branch on the test: which
                    // children a query touches is close to random.
                    let wanted = node_test(loose.of_child(node.cell, slot));
                    stack[depth] = child;
                    depth += usize::from((child != NIL) & wanted);
                }
            }
        };
        // An entry's root holds its centre, so it is within half a top-level cell of anything
        // the entry touches; a whole cell of margin leaves rounding no say.
        let range = near.map(|b| {
            let pad = grid.cell_size_m(top);
            grid.cell_range(
                top,
                DAabb {
                    min: WorldPos(DVec3::new(b.min.0.x - pad, b.min.0.y, b.min.0.z - pad)),
                    max: WorldPos(DVec3::new(b.max.0.x + pad, b.max.0.y, b.max.0.z + pad)),
                },
            )
        });
        match range {
            Some(range) if range.len() < self.roots.len() => {
                for cell in range {
                    if let Ok(i) = self.roots.binary_search_by_key(&cell, |r| r.0) {
                        walk_root(cell, self.roots[i].1);
                    }
                }
            }
            _ => {
                for &(cell, root) in &self.roots {
                    walk_root(cell, root);
                }
            }
        }
    }

    /// The entities matching `filter` whose bounds pass `test`, sorted. `test` must pass the
    /// loose bounds of every node that holds a passing entry.
    fn collect(
        &self,
        near: Option<DAabb>,
        filter: QueryMask,
        out: &mut Vec<Entity>,
        test: impl Fn(DAabb) -> bool,
    ) {
        // Which entries match is close to random, so the bounds test is not a branch: it
        // writes its candidate and steps on only when the candidate passes. Hits are kept as
        // bits because plain integers sort fastest.
        const BATCH: usize = 64;
        const SORT_BUFFER: usize = 256;
        let mut hits = [0u64; SORT_BUFFER];
        let mut hit_count = 0;
        // Set once the hits no longer fit the buffer and have gone to `out` unsorted.
        let mut spilled = false;
        let entity = |bits: u64| Entity::from_bits(bits).expect("bits of a live entity");
        self.walk(near, &test, |bucket| {
            for (masks, items) in bucket.masks.chunks(BATCH).zip(bucket.items.chunks(BATCH)) {
                if hit_count + BATCH > SORT_BUFFER {
                    out.extend(hits[..hit_count].iter().map(|&bits| entity(bits)));
                    hit_count = 0;
                    spilled = true;
                }
                // One bit per entry whose mask matches.
                let mut wanted = 0u64;
                for (i, mask) in masks.iter().enumerate() {
                    wanted |= u64::from(mask.matches(filter)) << i;
                }
                while wanted != 0 {
                    let item = &items[wanted.trailing_zeros() as usize];
                    wanted &= wanted - 1;
                    hits[hit_count] = item.entity.to_bits();
                    hit_count += usize::from(test(item.bounds));
                }
            }
        });
        if spilled {
            out.extend(hits[..hit_count].iter().map(|&bits| entity(bits)));
            out.sort_unstable_by_key(|e| e.to_bits());
        } else {
            hits[..hit_count].sort_unstable();
            out.extend(hits[..hit_count].iter().map(|&bits| entity(bits)));
        }
    }
}

fn finite(v: DVec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

impl SpatialQuery for SpatialIndex {
    fn cell_at(&self, pos: WorldPos, level: u8) -> CellId {
        CellId::from_world(pos, level, &self.grid)
    }

    fn cells_overlapping(&self, bounds: DAabb, out: &mut Vec<CellId>) {
        out.clear();
        for level in 0..self.grid.levels {
            out.extend(self.grid.cell_range(level, bounds));
        }
    }

    fn entities_in_sphere(
        &self,
        centre: WorldPos,
        radius_m: f32,
        filter: QueryMask,
        out: &mut Vec<Entity>,
    ) {
        out.clear();
        if !(finite(centre.0) && radius_m.is_finite() && radius_m >= 0.0) {
            return;
        }
        let r = f64::from(radius_m);
        let near = DAabb::from_center_half_extents(centre, DVec3::new(r, r, r));
        let r2 = r * r;
        self.collect(Some(near), filter, out, |b| {
            distance_squared_to_bounds(centre, b) <= r2
        });
    }

    fn entities_in_box(&self, bounds: DAabb, filter: QueryMask, out: &mut Vec<Entity>) {
        out.clear();
        let (lo, hi) = (bounds.min.0, bounds.max.0);
        let ordered = lo.x <= hi.x && lo.y <= hi.y && lo.z <= hi.z;
        if !(finite(lo) && finite(hi) && ordered) {
            return;
        }
        // `DAabb::intersects`, without a branch between the comparisons.
        self.collect(Some(bounds), filter, out, |b| {
            (b.min.0.x <= hi.x)
                & (b.max.0.x >= lo.x)
                & (b.min.0.y <= hi.y)
                & (b.max.0.y >= lo.y)
                & (b.min.0.z <= hi.z)
                & (b.max.0.z >= lo.z)
        });
    }

    fn entities_in_frustum(
        &self,
        frustum: &WorldFrustum,
        filter: QueryMask,
        out: &mut Vec<Entity>,
    ) {
        out.clear();
        if !frustum
            .planes
            .iter()
            .all(|p| finite(p.normal) && p.d.is_finite())
        {
            return;
        }
        self.collect(None, filter, out, |b| frustum.intersects(b));
    }

    fn nearest(&self, pos: WorldPos, filter: QueryMask, max_dist_m: f32) -> Option<Entity> {
        if !(finite(pos.0) && max_dist_m.is_finite() && max_dist_m >= 0.0) {
            return None;
        }
        let max = f64::from(max_dist_m);
        // The best so far: squared distance, then entity bits. Starting at the limit with the
        // highest bits lets one comparison do for "within range" and "better than the best".
        let mut best = (max * max, u64::MAX);
        let mut found = None;
        let mut offer = |bucket: &Bucket, best: &mut (f64, u64)| {
            for item in bucket.matching(filter) {
                let d2 = distance_squared_to_bounds(pos, item.bounds);
                let bits = item.entity.to_bits();
                if d2 < best.0 || (d2 == best.0 && bits <= best.1) {
                    *best = (d2, bits);
                    found = Some(item.entity);
                }
            }
        };
        offer(&self.outliers, &mut best);
        let loose = &self.loose;
        // Roots nearest first, so the first walk usually sets a tight limit for the rest.
        // A node as far as the best so far can still hold a tie with a lower entity, so only
        // nodes strictly further are skipped.
        let mut stack = [(NIL, 0.0f64); STACK];
        let mut done: Option<(f64, CellId)> = None;
        loop {
            // The next root in (distance, cell) order. Selection keeps this allocation-free;
            // the root list is short.
            let mut next: Option<(f64, CellId, u32)> = None;
            for &(cell, root) in &self.roots {
                let d2 = distance_squared_to_bounds(pos, loose.of(cell));
                let after = done.is_none_or(|done| (d2, cell) > done);
                if after && next.is_none_or(|n| (d2, cell) < (n.0, n.1)) {
                    next = Some((d2, cell, root));
                }
            }
            let Some((root_d2, cell, root)) = next else {
                break;
            };
            if root_d2 > best.0 {
                break;
            }
            done = Some((root_d2, cell));
            let mut depth = 1;
            stack[0] = (root, root_d2);
            while depth > 0 {
                depth -= 1;
                let (at, d2) = stack[depth];
                if d2 > best.0 {
                    continue;
                }
                let node = &self.nodes[at as usize];
                offer(&node.bucket, &mut best);
                // Push the children furthest first, so the nearest is looked at next.
                let mut kids = [(NIL, f64::INFINITY); 4];
                let mut count = 0;
                for (slot, &child) in node.children.iter().enumerate() {
                    if child == NIL {
                        continue;
                    }
                    let d2 = distance_squared_to_bounds(pos, loose.of_child(node.cell, slot));
                    if d2 <= best.0 {
                        kids[count] = (child, d2);
                        count += 1;
                    }
                }
                kids[..count].sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
                stack[depth..depth + count].copy_from_slice(&kids[..count]);
                depth += count;
            }
        }
        found
    }

    fn cells_along_ray(
        &self,
        origin: WorldPos,
        dir: DVec3,
        max_dist_m: f64,
        level: u8,
        out: &mut Vec<CellRayHit>,
    ) {
        out.clear();
        let grid = &self.grid;
        let length = dir.length();
        if !(finite(origin.0) && finite(dir) && length > 0.0 && length.is_finite()) {
            return;
        }
        if max_dist_m.is_nan() || max_dist_m < 0.0 || level > grid.top_level() {
            return;
        }
        let d = scale(dir, length.recip());
        let o = origin.0;
        // Clip to the world's bounds: the span of the ray inside all three slabs.
        let world = grid.world_bounds();
        let (mut t0, mut t1) = (0.0f64, max_dist_m);
        for (o, d, lo, hi) in [
            (o.x, d.x, world.min.0.x, world.max.0.x),
            (o.y, d.y, world.min.0.y, world.max.0.y),
            (o.z, d.z, world.min.0.z, world.max.0.z),
        ] {
            if d == 0.0 {
                if o < lo || o > hi {
                    return;
                }
            } else {
                let (a, b) = ((lo - o) / d, (hi - o) / d);
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
        }
        if t0 > t1 {
            return;
        }
        let size = grid.cell_size_m(level);
        let half = grid.world_half_extent_m;
        let last = i64::from(grid.cells_per_side(level)) - 1;
        let start = CellId::from_world(WorldPos(add(o, scale(d, t0))), level, grid);
        let (mut x, mut y) = (i64::from(start.x()), i64::from(start.y()));
        let mut enter = t0;
        // Distance along the ray to the edge of cell `i` it is heading for, from the cell's
        // index each time, so error does not build up along a long ray.
        let edge = |i: i64, o: f64, d: f64| {
            if d > 0.0 {
                (((i + 1) as f64 * size - half) - o) / d
            } else if d < 0.0 {
                ((i as f64 * size - half) - o) / d
            } else {
                f64::INFINITY
            }
        };
        loop {
            let (tx, tz) = (edge(x, o.x, d.x), edge(y, o.z, d.z));
            // Rounding can put an edge a hair behind the entry point; a cell never ends
            // before it starts.
            let exit = tx.min(tz).min(t1).max(enter);
            let cell = CellId::new(level, x as u32, y as u32, 0)
                .expect("cell indices stay inside the grid");
            out.push(CellRayHit {
                cell,
                enter_m: enter,
                exit_m: exit,
            });
            if exit >= t1 {
                break;
            }
            if tx <= exit {
                x += if d.x > 0.0 { 1 } else { -1 };
            }
            if tz <= exit {
                y += if d.z > 0.0 { 1 } else { -1 };
            }
            if x < 0 || x > last || y < 0 || y > last {
                break;
            }
            enter = exit;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn cube(c: [f64; 3], half: f64) -> DAabb {
        DAabb::from_center_half_extents(pos(c[0], c[1], c[2]), DVec3::new(half, half, half))
    }

    fn entity(index: u32) -> Entity {
        Entity::from_bits((1u64 << 32) | u64::from(index)).unwrap()
    }

    fn index() -> SpatialIndex {
        SpatialIndex::new(GridDesc::default()).unwrap()
    }

    fn indices(out: &[Entity]) -> Vec<u32> {
        out.iter().map(|e| e.index()).collect()
    }

    #[test]
    fn query_mask_matches_on_a_shared_bit() {
        let a = QueryMask::bit(0);
        let b = QueryMask::bit(5);
        assert!(a.matches(a));
        assert!(!a.matches(b));
        assert!(a.union(b).matches(b));
        assert!(a.matches(QueryMask::ALL));
        assert!(!a.matches(QueryMask::NONE));
        assert!(!QueryMask::NONE.matches(QueryMask::ALL));
        assert_eq!(QueryMask::bit(33), QueryMask::bit(1));
    }

    #[test]
    fn the_index_grid_is_the_world_grid_subdivided() {
        let world = GridDesc::default();
        let idx = index();
        assert_eq!(*idx.grid(), world);
        let fine = idx.index_grid();
        assert_eq!(fine.leaf_size_m, 32.0);
        assert_eq!(fine.levels, 10);
        assert_eq!(fine.world_half_extent_m, world.world_half_extent_m);
        assert_eq!(fine.cell_size_m(2), world.cell_size_m(0));
        assert_eq!(fine.cell_size_m(fine.top_level()), 16_384.0);
        // No subdivision: the tree is the world's grid.
        let same = SpatialIndex::with_subdivisions(world, 0).unwrap();
        assert_eq!(*same.index_grid(), world);
        // A grid at the limits of CellId takes fewer subdivisions than asked.
        let full = GridDesc::new(1.0, 16, 27, 64.0).unwrap();
        assert_eq!(*SpatialIndex::new(full).unwrap().index_grid(), full);
        let deep = GridDesc::new(128.0, 15, 20, 64.0).unwrap();
        let idx = SpatialIndex::with_subdivisions(deep, 200).unwrap();
        assert_eq!(idx.index_grid().levels, 16);
        assert_eq!(idx.index_grid().leaf_size_m, 64.0);
        // An invalid grid is refused.
        let bad = GridDesc {
            levels: 0,
            ..GridDesc::default()
        };
        assert!(matches!(
            SpatialIndex::new(bad),
            Err(WorldError::BadGrid(_))
        ));
    }

    #[test]
    fn the_walk_uses_the_bounds_entries_are_placed_by() {
        for grid in [
            GridDesc::default(),
            GridDesc::new(100.0, 4, 5, 50.0).unwrap(),
            GridDesc::new(0.3, 16, 27, 64.0).unwrap(),
        ] {
            let loose = LooseGrid::new(&grid);
            for level in 0..grid.levels {
                let last = grid.cells_per_side(level) - 1;
                for (x, y) in [
                    (0, 0),
                    (last, 0),
                    (1, last),
                    (last / 3, last / 2),
                    (last, last),
                ] {
                    let cell = CellId::new(level, x, y, 0).unwrap();
                    assert_eq!(loose.of(cell), cell.loose_bounds(&grid), "{cell}");
                    for (slot, child) in cell.children().enumerate() {
                        assert_eq!(child_slot(child), slot);
                        assert_eq!(loose.of_child(cell, slot), child.loose_bounds(&grid));
                    }
                }
            }
        }
    }

    #[test]
    fn insert_get_update_and_remove_keep_one_entry_per_entity() {
        let mut idx = index();
        assert!(idx.is_empty());
        let a = entity(3);
        assert!(idx.insert(a, cube([10.0, 0.0, 10.0], 1.0), QueryMask::bit(0)));
        assert_eq!(idx.len(), 1);
        assert!(idx.contains(a));
        assert_eq!(
            idx.get(a),
            Some(SpatialEntry {
                entity: a,
                bounds: cube([10.0, 0.0, 10.0], 1.0),
                mask: QueryMask::bit(0),
            })
        );
        // Inserting again replaces bounds and mask.
        assert!(!idx.insert(a, cube([500.0, 0.0, 10.0], 2.0), QueryMask::bit(1)));
        assert_eq!(idx.len(), 1);
        assert_eq!(idx.get(a).unwrap().bounds, cube([500.0, 0.0, 10.0], 2.0));
        assert_eq!(idx.get(a).unwrap().mask, QueryMask::bit(1));
        // A move keeps the mask.
        assert!(idx.update(a, cube([-9_000.0, 5.0, 77.0], 2.0)));
        assert_eq!(idx.get(a).unwrap().mask, QueryMask::bit(1));
        assert!(idx.set_mask(a, QueryMask::bit(2)));
        let mut out = Vec::new();
        idx.entities_in_sphere(pos(-9_000.0, 5.0, 77.0), 1.0, QueryMask::bit(2), &mut out);
        assert_eq!(out, [a]);
        idx.entities_in_sphere(pos(500.0, 0.0, 10.0), 50.0, QueryMask::ALL, &mut out);
        assert!(out.is_empty());
        // Unknown entities.
        let b = entity(4);
        assert!(!idx.update(b, cube([0.0; 3], 1.0)));
        assert!(!idx.set_mask(b, QueryMask::ALL));
        assert!(!idx.remove(b));
        assert_eq!(idx.get(b), None);
        assert!(idx.remove(a));
        assert!(!idx.remove(a));
        assert!(idx.is_empty());
        assert_eq!(idx.stats().nodes, 0);
    }

    #[test]
    fn a_reused_entity_index_replaces_the_stale_entry() {
        let mut idx = index();
        let old = entity(7);
        let new = Entity::from_bits((2u64 << 32) | 7).unwrap();
        idx.insert(old, cube([0.0; 3], 1.0), QueryMask::ALL);
        assert!(!idx.contains(new));
        assert!(!idx.remove(new));
        assert!(idx.insert(new, cube([300.0, 0.0, 0.0], 1.0), QueryMask::ALL));
        assert_eq!(idx.len(), 1);
        assert!(!idx.contains(old));
        let mut out = Vec::new();
        idx.entities_in_box(cube([0.0; 3], 1_000.0), QueryMask::ALL, &mut out);
        assert_eq!(out, [new]);
    }

    #[test]
    fn nodes_follow_the_entries() {
        let mut idx = index();
        let a = entity(1);
        // A 2 m prop sits in a 32 m leaf: one node per level, 10 in all.
        idx.insert(a, cube([8.0, 0.0, 8.0], 1.0), QueryMask::ALL);
        assert_eq!(idx.stats().nodes, 10);
        // A second prop in the next leaf shares every node but the leaf.
        idx.insert(entity(2), cube([40.0, 0.0, 8.0], 1.0), QueryMask::ALL);
        assert_eq!(idx.stats().nodes, 11);
        // A building 100 m across sits two levels up, on a node already there.
        idx.insert(entity(3), cube([64.0, 0.0, 64.0], 50.0), QueryMask::ALL);
        assert_eq!(idx.stats().nodes, 11);
        // Moving inside the leaf changes no node; moving far away re-makes the chain.
        idx.update(a, cube([9.0, 0.0, 9.0], 1.0));
        assert_eq!(idx.stats().nodes, 11);
        idx.update(a, cube([40_000.0, 0.0, 40_000.0], 1.0));
        assert_eq!(idx.stats().nodes, 10 + 10);
        idx.remove(a);
        idx.remove(entity(2));
        // The building keeps its node and the seven above it.
        assert_eq!(idx.stats().nodes, 8);
        idx.clear();
        assert_eq!(idx.stats().nodes, 0);
        assert!(idx.is_empty());
        assert!(!idx.contains(entity(3)));
        idx.insert(entity(3), cube([64.0, 0.0, 64.0], 50.0), QueryMask::ALL);
        assert_eq!(idx.stats().nodes, 8);
    }

    #[test]
    fn sphere_query_returns_bounds_that_touch_the_sphere() {
        let mut idx = index();
        // Centres along X, 1 m cubes.
        for (i, x) in [0.0, 10.0, 49.0, 50.5, 52.0, -30.0].into_iter().enumerate() {
            idx.insert(entity(i as u32), cube([x, 0.0, 0.0], 0.5), QueryMask::ALL);
        }
        let mut out = vec![entity(99)];
        idx.entities_in_sphere(pos(0.0, 0.0, 0.0), 50.0, QueryMask::ALL, &mut out);
        // 50.5 ± 0.5 touches the sphere at exactly 50 m; 52 does not. `out` was cleared.
        assert_eq!(indices(&out), [0, 1, 2, 3, 5]);
        // Height counts.
        idx.entities_in_sphere(pos(0.0, 60.0, 0.0), 50.0, QueryMask::ALL, &mut out);
        assert!(out.is_empty());
        // A zero radius is a point query.
        idx.entities_in_sphere(pos(10.2, 0.1, -0.3), 0.0, QueryMask::ALL, &mut out);
        assert_eq!(indices(&out), [1]);
        // Bad input gives nothing.
        idx.entities_in_sphere(pos(0.0, 0.0, 0.0), -1.0, QueryMask::ALL, &mut out);
        assert!(out.is_empty());
        idx.entities_in_sphere(pos(0.0, 0.0, 0.0), f32::NAN, QueryMask::ALL, &mut out);
        assert!(out.is_empty());
        idx.entities_in_sphere(pos(f64::NAN, 0.0, 0.0), 50.0, QueryMask::ALL, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn queries_filter_by_mask() {
        let mut idx = index();
        let (car, person) = (QueryMask::bit(0), QueryMask::bit(1));
        idx.insert(entity(0), cube([1.0, 0.0, 0.0], 0.5), car);
        idx.insert(entity(1), cube([2.0, 0.0, 0.0], 0.5), person);
        idx.insert(entity(2), cube([3.0, 0.0, 0.0], 0.5), car.union(person));
        idx.insert(entity(3), cube([4.0, 0.0, 0.0], 0.5), QueryMask::NONE);
        let mut out = Vec::new();
        let all = cube([0.0; 3], 10.0);
        idx.entities_in_box(all, car, &mut out);
        assert_eq!(indices(&out), [0, 2]);
        idx.entities_in_box(all, person, &mut out);
        assert_eq!(indices(&out), [1, 2]);
        idx.entities_in_box(all, QueryMask::ALL, &mut out);
        assert_eq!(indices(&out), [0, 1, 2]);
        idx.entities_in_box(all, QueryMask::NONE, &mut out);
        assert!(out.is_empty());
        assert_eq!(
            idx.nearest(pos(0.0, 0.0, 0.0), person, 100.0),
            Some(entity(1))
        );
        assert_eq!(
            idx.nearest(pos(0.0, 0.0, 0.0), QueryMask::bit(9), 100.0),
            None
        );
    }

    #[test]
    fn box_query_counts_touching_bounds() {
        let mut idx = index();
        idx.insert(entity(0), cube([0.0, 0.0, 0.0], 1.0), QueryMask::ALL);
        idx.insert(entity(1), cube([3.0, 0.0, 0.0], 1.0), QueryMask::ALL);
        idx.insert(entity(2), cube([3.0, 5.0, 0.0], 1.0), QueryMask::ALL);
        let mut out = Vec::new();
        let query = DAabb {
            min: pos(1.0, -1.0, -1.0),
            max: pos(2.0, 1.0, 1.0),
        };
        // Both boxes on the ground touch the query's faces; the one above does not.
        idx.entities_in_box(query, QueryMask::ALL, &mut out);
        assert_eq!(indices(&out), [0, 1]);
        let nan = DAabb {
            min: pos(f64::NAN, 0.0, 0.0),
            max: pos(1.0, 1.0, 1.0),
        };
        idx.entities_in_box(nan, QueryMask::ALL, &mut out);
        assert!(out.is_empty());
        let inverted = DAabb {
            min: pos(2.0, -1.0, -1.0),
            max: pos(-2.0, 1.0, 1.0),
        };
        idx.entities_in_box(inverted, QueryMask::ALL, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn entries_of_every_size_are_found_across_cell_edges() {
        let mut idx = index();
        // Across the world origin, where cell edges of every level meet.
        idx.insert(entity(0), cube([0.0, 0.0, 0.0], 0.25), QueryMask::ALL);
        idx.insert(entity(1), cube([0.0, 0.0, 0.0], 40.0), QueryMask::ALL);
        idx.insert(entity(2), cube([0.0, 0.0, 0.0], 3_000.0), QueryMask::ALL);
        idx.insert(entity(3), cube([-7.9, 0.0, 8.1], 0.2), QueryMask::ALL);
        let mut out = Vec::new();
        // A small query in the next leaf over still finds the entry whose box reaches in.
        idx.entities_in_sphere(pos(0.2, 0.0, 0.2), 0.1, QueryMask::ALL, &mut out);
        assert_eq!(indices(&out), [0, 1, 2]);
        idx.entities_in_sphere(pos(-2_999.0, 0.0, 2_999.0), 0.5, QueryMask::ALL, &mut out);
        assert_eq!(indices(&out), [2]);
        idx.entities_in_box(cube([-8.0, 0.0, 8.0], 0.1), QueryMask::ALL, &mut out);
        assert_eq!(indices(&out), [1, 2, 3]);
    }

    #[test]
    fn entries_no_cell_can_hold_are_still_found() {
        let mut idx = index();
        let world = entity(0);
        let outside = entity(1);
        let high = entity(2);
        // Wider than a 16 km top-level cell; outside the world; above the world's height.
        idx.insert(world, cube([0.0, 0.0, 0.0], 30_000.0), QueryMask::ALL);
        idx.insert(outside, cube([90_000.0, 0.0, 0.0], 1.0), QueryMask::ALL);
        idx.insert(high, cube([5.0, 2.0e6, 5.0], 1.0), QueryMask::ALL);
        assert_eq!(idx.stats().outliers, 3);
        assert_eq!(idx.stats().nodes, 0);
        let mut out = Vec::new();
        idx.entities_in_sphere(pos(20_000.0, 0.0, -20_000.0), 1.0, QueryMask::ALL, &mut out);
        assert_eq!(out, [world]);
        idx.entities_in_box(cube([90_000.0, 0.0, 0.0], 5.0), QueryMask::ALL, &mut out);
        assert_eq!(out, [outside]);
        assert_eq!(
            idx.nearest(pos(5.0, 1.9e6, 5.0), QueryMask::bit(3), 2.0e5),
            Some(high)
        );
        // An outlier that moves into the world joins the tree, and back.
        idx.update(outside, cube([60_000.0, 0.0, 0.0], 1.0));
        assert_eq!(idx.stats().outliers, 2);
        assert_eq!(idx.stats().nodes, 10);
        idx.entities_in_sphere(pos(60_000.0, 0.0, 0.0), 2.0, QueryMask::ALL, &mut out);
        assert_eq!(out, [outside]);
        idx.entities_in_box(
            cube([45_000.0, 0.0, 0.0], 15_000.0),
            QueryMask::ALL,
            &mut out,
        );
        assert_eq!(out, [world, outside]);
        idx.update(outside, cube([90_000.0, 0.0, 0.0], 1.0));
        assert_eq!(idx.stats().outliers, 3);
        assert_eq!(idx.stats().nodes, 0);
        idx.remove(world);
        assert_eq!(idx.get(high).unwrap().bounds, cube([5.0, 2.0e6, 5.0], 1.0));
        assert_eq!(idx.get(outside).unwrap().entity, outside);
        // Non-finite bounds are kept, and no query returns them.
        let nan = entity(3);
        idx.insert(
            nan,
            DAabb {
                min: pos(f64::NAN, 0.0, 0.0),
                max: pos(f64::NAN, 1.0, 1.0),
            },
            QueryMask::ALL,
        );
        idx.entities_in_box(cube([0.0; 3], 1.0e9), QueryMask::ALL, &mut out);
        assert_eq!(out, [outside, high]);
        assert!(idx.remove(nan));
    }

    #[test]
    fn frustum_query_returns_what_the_view_volume_touches() {
        let mut idx = index();
        // Looking along +X from the origin, 90 degrees, 1 m to 1,000 m.
        let frustum = WorldFrustum::perspective(
            WorldPos::ORIGIN,
            DVec3::new(1.0, 0.0, 0.0),
            DVec3::new(0.0, 1.0, 0.0),
            std::f64::consts::FRAC_PI_2,
            1.0,
            1.0,
            1_000.0,
        );
        let ahead = entity(0);
        let behind = entity(1);
        let beyond = entity(2);
        let left = entity(3);
        let edge = entity(4);
        let near = entity(5);
        idx.insert(ahead, cube([100.0, 0.0, 0.0], 1.0), QueryMask::ALL);
        idx.insert(behind, cube([-100.0, 0.0, 0.0], 1.0), QueryMask::ALL);
        idx.insert(beyond, cube([1_100.0, 0.0, 0.0], 1.0), QueryMask::ALL);
        // 45 degrees each side: at x = 100 the volume reaches z = ±100.
        idx.insert(left, cube([100.0, 0.0, 150.0], 1.0), QueryMask::ALL);
        idx.insert(edge, cube([100.0, 0.0, -100.5], 1.0), QueryMask::ALL);
        idx.insert(near, cube([0.2, 0.0, 0.0], 0.1), QueryMask::ALL);
        let mut out = Vec::new();
        idx.entities_in_frustum(&frustum, QueryMask::ALL, &mut out);
        assert_eq!(out, [ahead, edge]);
        assert!(frustum.intersects(cube([500.0, 400.0, -400.0], 1.0)));
        assert!(!frustum.intersects(cube([500.0, 600.0, 0.0], 1.0)));
        // A plane's signed distance is in metres for a unit normal.
        let plane = WorldPlane::from_point_normal(pos(0.0, 5.0, 0.0), DVec3::new(0.0, 1.0, 0.0));
        assert_eq!(plane.signed_distance(pos(3.0, 7.5, -2.0)), 2.5);
        // A frustum with a non-finite plane returns nothing.
        let mut broken = frustum;
        broken.planes[0].d = f64::NAN;
        idx.entities_in_frustum(&broken, QueryMask::ALL, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn nearest_picks_the_closest_bounds_within_range() {
        let mut idx = index();
        assert_eq!(idx.nearest(WorldPos::ORIGIN, QueryMask::ALL, 1.0e6), None);
        idx.insert(entity(5), cube([10.0, 0.0, 0.0], 1.0), QueryMask::ALL);
        idx.insert(entity(6), cube([0.0, 0.0, -300.0], 1.0), QueryMask::ALL);
        idx.insert(
            entity(7),
            cube([5_000.0, 0.0, 5_000.0], 1.0),
            QueryMask::ALL,
        );
        let near = |idx: &SpatialIndex, x: f64, z: f64, max: f32| {
            idx.nearest(pos(x, 0.0, z), QueryMask::ALL, max)
        };
        assert_eq!(near(&idx, 0.0, 0.0, 1_000.0), Some(entity(5)));
        assert_eq!(near(&idx, 0.0, -200.0, 1_000.0), Some(entity(6)));
        assert_eq!(near(&idx, 4_000.0, 4_000.0, 10_000.0), Some(entity(7)));
        // The distance is to the bounds, not the centre: 9 m to the face, in range at exactly 9.
        assert_eq!(near(&idx, 0.0, 0.0, 9.0), Some(entity(5)));
        assert_eq!(near(&idx, 0.0, 0.0, 8.9), None);
        // Inside the bounds the distance is zero.
        assert_eq!(near(&idx, 10.5, 0.5, 0.0), Some(entity(5)));
        assert_eq!(near(&idx, 0.0, 0.0, -1.0), None);
        assert_eq!(near(&idx, f64::NAN, 0.0, 10.0), None);
        // A large entry far up the tree wins when it is nearer.
        idx.insert(
            entity(8),
            cube([0.0, 0.0, 2_000.0], 1_990.0),
            QueryMask::ALL,
        );
        assert_eq!(near(&idx, 0.0, 5.0, 1_000.0), Some(entity(8)));
    }

    #[test]
    fn nearest_breaks_ties_by_the_lowest_entity() {
        // Four boxes at the same distance, added in two orders.
        let places = [
            [10.0, 0.0, 0.0],
            [-10.0, 0.0, 0.0],
            [0.0, 0.0, 10.0],
            [0.0, 0.0, -10.0],
        ];
        for order in [[0usize, 1, 2, 3], [3, 2, 1, 0], [2, 0, 3, 1]] {
            let mut idx = index();
            for i in order {
                idx.insert(entity(20 + i as u32), cube(places[i], 1.0), QueryMask::ALL);
            }
            assert_eq!(
                idx.nearest(WorldPos::ORIGIN, QueryMask::ALL, 9.0),
                Some(entity(20))
            );
            // Overlapping boxes are all at distance zero.
            idx.insert(entity(11), cube([0.0; 3], 500.0), QueryMask::ALL);
            idx.insert(entity(12), cube([0.0; 3], 2.0), QueryMask::ALL);
            assert_eq!(
                idx.nearest(WorldPos::ORIGIN, QueryMask::ALL, 0.0),
                Some(entity(11))
            );
        }
    }

    #[test]
    fn cell_at_and_cells_overlapping_answer_in_the_world_grid() {
        let idx = index();
        let grid = GridDesc::default();
        let p = pos(300.0, 9.0, -1.0);
        assert_eq!(idx.cell_at(p, 0), CellId::from_world(p, 0, &grid));
        assert_eq!(idx.cell_at(p, 0).to_string(), "L0:514,511");
        assert_eq!(idx.cell_at(p, 99).level(), 7);
        let mut out = vec![CellId::from_bits(0)];
        let query = DAabb {
            min: pos(1.0, 0.0, 1.0),
            max: pos(200.0, 0.0, 2.0),
        };
        idx.cells_overlapping(query, &mut out);
        // Two leaves, then one cell of each of the seven levels above.
        assert_eq!(out.len(), 9);
        assert_eq!(out[0].to_string(), "L0:512,512");
        assert_eq!(out[1].to_string(), "L0:513,512");
        assert_eq!(out[8].to_string(), "L7:4,4");
        assert!(out.windows(2).all(|w| w[0] < w[1]));
        for cell in &out {
            assert!(cell.bounds(&grid).intersects(query));
        }
        let miss = cube([1.0e6, 0.0, 0.0], 1.0);
        idx.cells_overlapping(miss, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn a_ray_lists_the_cells_it_crosses_in_order() {
        let idx = index();
        let mut out = Vec::new();
        let cells = |out: &[CellRayHit]| -> Vec<String> {
            out.iter().map(|h| h.cell.to_string()).collect()
        };
        // Along +X from the middle of a leaf, 300 m: three leaves.
        idx.cells_along_ray(
            pos(64.0, 10.0, 64.0),
            DVec3::new(5.0, 0.0, 0.0),
            300.0,
            0,
            &mut out,
        );
        assert_eq!(cells(&out), ["L0:512,512", "L0:513,512", "L0:514,512"]);
        assert_eq!(
            out.iter()
                .map(|h| (h.enter_m, h.exit_m))
                .collect::<Vec<_>>(),
            [(0.0, 64.0), (64.0, 192.0), (192.0, 300.0)]
        );
        // The other way, along -Z.
        idx.cells_along_ray(
            pos(64.0, 0.0, 64.0),
            DVec3::new(0.0, 0.0, -1.0),
            100.0,
            0,
            &mut out,
        );
        assert_eq!(cells(&out), ["L0:512,512", "L0:512,511"]);
        // A diagonal through a corner steps both ways at once.
        idx.cells_along_ray(
            pos(64.0, 0.0, 64.0),
            DVec3::new(1.0, 0.0, 1.0),
            120.0,
            0,
            &mut out,
        );
        assert_eq!(cells(&out), ["L0:512,512", "L0:513,513"]);
        // Straight down stays in one cell; the same ray at level 2.
        idx.cells_along_ray(
            pos(64.0, 500.0, 64.0),
            DVec3::new(0.0, -1.0, 0.0),
            1_000.0,
            2,
            &mut out,
        );
        assert_eq!(cells(&out), ["L2:128,128"]);
        assert_eq!((out[0].enter_m, out[0].exit_m), (0.0, 1_000.0));
        // From outside the world: clipped to where it enters, and stopped where it leaves.
        idx.cells_along_ray(
            pos(-70_000.0, 0.0, 10.0),
            DVec3::new(1.0, 0.0, 0.0),
            1.0e9,
            7,
            &mut out,
        );
        assert_eq!(out.len(), 8);
        assert_eq!(out[0].cell.to_string(), "L7:0,4");
        assert_eq!(out[0].enter_m, 70_000.0 - 65_536.0);
        assert_eq!(out[7].cell.to_string(), "L7:7,4");
        assert_eq!(out[7].exit_m, 70_000.0 + 65_536.0);
        // Misses and bad input.
        for (origin, dir, dist, level) in [
            (
                pos(-70_000.0, 0.0, 10.0),
                DVec3::new(-1.0, 0.0, 0.0),
                1.0e9,
                0,
            ),
            (
                pos(-70_000.0, 0.0, 10.0),
                DVec3::new(1.0, 0.0, 0.0),
                100.0,
                0,
            ),
            (pos(0.0, 0.0, 0.0), DVec3::new(0.0, 0.0, 0.0), 100.0, 0),
            (pos(0.0, 0.0, 0.0), DVec3::new(f64::NAN, 0.0, 0.0), 100.0, 0),
            (pos(0.0, 0.0, 0.0), DVec3::new(1.0, 0.0, 0.0), -1.0, 0),
            (pos(0.0, 0.0, 0.0), DVec3::new(1.0, 0.0, 0.0), f64::NAN, 0),
            (pos(0.0, 0.0, 0.0), DVec3::new(1.0, 0.0, 0.0), 100.0, 8),
            (
                pos(f64::INFINITY, 0.0, 0.0),
                DVec3::new(1.0, 0.0, 0.0),
                100.0,
                0,
            ),
        ] {
            idx.cells_along_ray(origin, dir, dist, level, &mut out);
            assert!(out.is_empty(), "{origin:?} {dir:?} {dist} {level}");
        }
    }

    #[test]
    fn moves_in_a_warm_index_grow_no_buffer() {
        let mut idx = index();
        let spot = |i: u32, step: u32| {
            // Each entity walks around its own block of four leaves.
            let phase = f64::from((i + step) % 4);
            cube(
                [
                    f64::from(i % 20) * 80.0 + (phase % 2.0) * 32.0,
                    0.0,
                    f64::from(i / 20) * 80.0 + (phase / 2.0).floor() * 32.0,
                ],
                0.5,
            )
        };
        for i in 0..400 {
            idx.insert(entity(i), spot(i, 0), QueryMask::ALL);
        }
        // Warm up: one full lap, with a removal and re-insert of every entity.
        for step in 1..=4 {
            for i in 0..400 {
                idx.update(entity(i), spot(i, step));
            }
        }
        for i in 0..400 {
            idx.remove(entity(i));
            idx.insert(entity(i), spot(i, 0), QueryMask::ALL);
        }
        let warm = idx.stats();
        for step in 1..=40 {
            for i in 0..400 {
                assert!(idx.update(entity(i), spot(i, step)));
            }
        }
        for i in 0..400 {
            idx.remove(entity(i));
            idx.insert(entity(i), spot(i, 0), QueryMask::ALL);
        }
        assert_eq!(idx.stats().grows, warm.grows);
        assert_eq!(idx.stats().entities, 400);
        assert_eq!(idx.stats().nodes, warm.nodes);
    }
}
