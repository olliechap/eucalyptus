//! Things with a place: scattered points and the placements made from them.
//!
//! A [`SpatialSet`] holds elements over a rectangle of the lattice, each at a world position
//! inside it, in one canonical order (by `z`, then `x`, then id). The order does not depend on
//! how the set was put together, so a set stitched from tiles is the same, bit for bit, as
//! the set made in one piece.
//!
//! Every element has an [`OutputElementId`] that stays the same from one run to the next, so
//! an edit a person makes to one element (move it, delete it, lock it) can find it again
//! after the graph is run again.

use std::cmp::Ordering;

use euc_math::mix64;

use crate::{GridRect, NodeStableId, ProcError};

/// The stable identity of one generated element.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct OutputElementId(pub u64);

impl OutputElementId {
    /// The id of the element a node makes in cell `(x, z)` of its own fixed lattice, at
    /// `index` within that cell. It depends on the node's stable id and the cell, not on the
    /// seed, the tile size or anything else in the graph: an element that is still there after
    /// a parameter change keeps its id.
    pub fn in_cell(node: NodeStableId, x: i64, z: i64, index: u32) -> Self {
        let mut hash = mix64(node.0 ^ 0x656c_656d_656e_7421);
        hash = mix64(hash ^ x as u64);
        hash = mix64(hash.wrapping_add(0x9e37_79b9_7f4a_7c15) ^ z as u64);
        Self(mix64(
            hash ^ u64::from(index).wrapping_mul(0xc2b2_ae3d_27d4_eb4f),
        ))
    }

    /// The id of an element `node` makes from geometry rather than a lattice cell: a block
    /// from its anchor half-edge, a junction from its point (PROC-13). `key` names the element
    /// and nothing else, never its order or the seed.
    pub fn keyed(node: NodeStableId, key: &[u64]) -> Self {
        let mut hash = mix64(node.0 ^ 0x6b65_7965_645f_6964);
        for (i, k) in key.iter().enumerate() {
            hash =
                mix64(hash ^ mix64(k.wrapping_add((i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))));
        }
        Self(hash)
    }

    /// The id of what `node` makes from the element `self`: a placement from a point.
    pub fn derived(self, node: NodeStableId) -> Self {
        Self(mix64(self.0 ^ mix64(node.0 ^ 0x6465_7269_7665_6421)))
    }
}

/// An element of a [`SpatialSet`]: it has an id and a place on the ground plane.
pub trait Located: Clone + PartialEq {
    fn id(&self) -> OutputElementId;
    /// World `[x, z]` in metres.
    fn ground(&self) -> [f64; 2];
    /// The element's bytes for hashing and bit comparison, appended to `out`.
    fn write_bits(&self, out: &mut Vec<u8>);
}

/// One scattered point.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ScatterPoint {
    pub id: OutputElementId,
    /// World position on the ground plane, metres.
    pub x: f64,
    pub z: f64,
    /// Rotation about the up axis, radians, 0 to 2π.
    pub yaw: f32,
    /// Uniform scale.
    pub scale: f32,
    /// Which of the scatter's variants this point is, from 0.
    pub variant: u32,
}

impl Located for ScatterPoint {
    fn id(&self) -> OutputElementId {
        self.id
    }

    fn ground(&self) -> [f64; 2] {
        [self.x, self.z]
    }

    fn write_bits(&self, out: &mut Vec<u8>) {
        out.extend(self.id.0.to_le_bytes());
        out.extend(self.x.to_bits().to_le_bytes());
        out.extend(self.z.to_bits().to_le_bytes());
        out.extend(self.yaw.to_bits().to_le_bytes());
        out.extend(self.scale.to_bits().to_le_bytes());
        out.extend(self.variant.to_le_bytes());
    }
}

/// One thing to place in the world: a prop, a plant, a rock.
#[derive(Clone, PartialEq, Debug)]
pub struct Placement {
    pub id: OutputElementId,
    /// What to place: the name of an entity template or kit piece, resolved to an asset when
    /// the output is baked.
    pub template: String,
    /// World position `[x, y, z]` in metres; `y` is up.
    pub pos: [f64; 3],
    /// Rotation about the up axis, radians.
    pub yaw: f32,
    /// Uniform scale.
    pub scale: f32,
    /// The placement's up axis, a unit vector: [`Placement::UPRIGHT`] unless it leans with the
    /// ground (`scatter.place@1`'s `align_to_normal`). The yaw turns about it.
    pub up: [f32; 3],
}

impl Placement {
    /// Straight up: world Y.
    pub const UPRIGHT: [f32; 3] = [0.0, 1.0, 0.0];
}

impl Located for Placement {
    fn id(&self) -> OutputElementId {
        self.id
    }

    fn ground(&self) -> [f64; 2] {
        [self.pos[0], self.pos[2]]
    }

    fn write_bits(&self, out: &mut Vec<u8>) {
        out.extend(self.id.0.to_le_bytes());
        out.extend((self.template.len() as u64).to_le_bytes());
        out.extend(self.template.as_bytes());
        for value in self.pos {
            out.extend(value.to_bits().to_le_bytes());
        }
        out.extend(self.yaw.to_bits().to_le_bytes());
        out.extend(self.scale.to_bits().to_le_bytes());
        // An upright placement hashes as it did before placements had an up axis.
        if self.up != Self::UPRIGHT {
            for value in self.up {
                out.extend(value.to_bits().to_le_bytes());
            }
        }
    }
}

/// Elements over a rectangle of the lattice, in canonical order.
#[derive(Clone, PartialEq, Debug)]
pub struct SpatialSet<T: Located> {
    rect: GridRect,
    resolution_m: f32,
    items: Vec<T>,
}

/// Scattered points.
pub type PointSet = SpatialSet<ScatterPoint>;
/// Things to place.
pub type PlacementSet = SpatialSet<Placement>;

fn canonical<T: Located>(a: &T, b: &T) -> Ordering {
    let ([ax, az], [bx, bz]) = (a.ground(), b.ground());
    az.total_cmp(&bz)
        .then_with(|| ax.total_cmp(&bx))
        .then_with(|| a.id().cmp(&b.id()))
}

impl<T: Located> SpatialSet<T> {
    /// A set over `rect` at `resolution_m`. The elements are put in canonical order. Refused
    /// if an element lies outside the rectangle's world bounds, has a position that is not
    /// finite, or shares its id with another.
    pub fn new(rect: GridRect, resolution_m: f32, mut items: Vec<T>) -> Result<Self, ProcError> {
        let (min, max) = Self::bounds_of(rect, resolution_m);
        for item in &items {
            let [x, z] = item.ground();
            // The comparison is false for NaN, so a position that is not a number is refused.
            if !(x >= min[0] && x < max[0] && z >= min[1] && z < max[1]) {
                return Err(ProcError::Field(format!(
                    "element {:#x} at ({x}, {z}) is outside its set's bounds, {min:?} to {max:?}",
                    item.id().0
                )));
            }
        }
        items.sort_by(canonical);
        let mut ids: Vec<OutputElementId> = items.iter().map(Located::id).collect();
        ids.sort_unstable();
        if let Some(pair) = ids.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(ProcError::Field(format!(
                "two elements share the id {:#x}",
                pair[0].0
            )));
        }
        Ok(Self {
            rect,
            resolution_m,
            items,
        })
    }

    /// An empty set over `rect`.
    pub fn empty(rect: GridRect, resolution_m: f32) -> Self {
        Self {
            rect,
            resolution_m,
            items: Vec::new(),
        }
    }

    fn bounds_of(rect: GridRect, resolution_m: f32) -> ([f64; 2], [f64; 2]) {
        let (x1, z1) = rect.end();
        (
            GridRect::world(rect.x, rect.z, resolution_m),
            GridRect::world(x1, z1, resolution_m),
        )
    }

    pub fn rect(&self) -> GridRect {
        self.rect
    }

    pub fn resolution_m(&self) -> f32 {
        self.resolution_m
    }

    /// The world rectangle the set covers: `[x, z]` of its near corner and of its far corner,
    /// which is not included.
    pub fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        Self::bounds_of(self.rect, self.resolution_m)
    }

    /// The elements, in canonical order.
    pub fn items(&self) -> &[T] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The elements of every part that lie inside `rect`, as one set. Parts may overlap `rect`
    /// only partly; an element two parts both hold (the same id) is taken once.
    pub fn gather<'a>(
        rect: GridRect,
        resolution_m: f32,
        parts: impl IntoIterator<Item = &'a Self>,
    ) -> Result<Self, ProcError>
    where
        T: 'a,
    {
        let (min, max) = Self::bounds_of(rect, resolution_m);
        let mut items: Vec<T> = Vec::new();
        for part in parts {
            items.extend(
                part.items
                    .iter()
                    .filter(|item| {
                        let [x, z] = item.ground();
                        x >= min[0] && x < max[0] && z >= min[1] && z < max[1]
                    })
                    .cloned(),
            );
        }
        items.sort_by(canonical);
        items.dedup_by(|b, a| a.id() == b.id());
        Self::new(rect, resolution_m, items)
    }

    /// True when both sets cover the same rectangle with the same elements, to the bit.
    pub fn same_bits(&self, other: &Self) -> bool {
        self.rect == other.rect && self.content_hash() == other.content_hash()
    }

    /// BLAKE3 over the rectangle and every element's bits, in canonical order.
    pub fn content_hash(&self) -> [u8; 32] {
        let mut bytes = Vec::with_capacity(32 + self.items.len() * 40);
        bytes.extend(self.rect.x.to_le_bytes());
        bytes.extend(self.rect.z.to_le_bytes());
        bytes.extend(self.rect.w.to_le_bytes());
        bytes.extend(self.rect.h.to_le_bytes());
        bytes.extend(self.resolution_m.to_bits().to_le_bytes());
        for item in &self.items {
            item.write_bits(&mut bytes);
        }
        *blake3::hash(&bytes).as_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(id: u64, x: f64, z: f64) -> ScatterPoint {
        ScatterPoint {
            id: OutputElementId(id),
            x,
            z,
            yaw: 0.0,
            scale: 1.0,
            variant: 0,
        }
    }

    #[test]
    fn a_set_is_in_canonical_order_whatever_order_it_was_given() {
        let rect = GridRect::new(-4, 0, 8, 4);
        let a = PointSet::new(
            rect,
            0.5,
            vec![point(1, 1.0, 1.5), point(2, -1.5, 0.5), point(3, 0.0, 0.5)],
        )
        .expect("fits");
        let b = PointSet::new(
            rect,
            0.5,
            vec![point(3, 0.0, 0.5), point(1, 1.0, 1.5), point(2, -1.5, 0.5)],
        )
        .expect("fits");
        assert_eq!(
            a.items().iter().map(|p| p.id.0).collect::<Vec<_>>(),
            [2, 3, 1]
        );
        assert!(a.same_bits(&b));
        assert_eq!(a.bounds(), ([-2.0, 0.0], [2.0, 2.0]));
        assert_eq!((a.len(), a.is_empty(), a.resolution_m()), (3, false, 0.5));
        assert!(PointSet::empty(rect, 0.5).is_empty());
        // Any difference shows in the hash.
        let moved = PointSet::new(
            rect,
            0.5,
            vec![point(1, 1.0, 1.5), point(2, -1.5, 0.5), point(3, 0.25, 0.5)],
        )
        .expect("fits");
        assert!(!a.same_bits(&moved));
    }

    #[test]
    fn elements_outside_not_finite_or_with_a_repeated_id_are_refused() {
        let rect = GridRect::new(0, 0, 4, 4);
        assert!(PointSet::new(rect, 1.0, vec![point(1, 3.999, 0.0)]).is_ok());
        for bad in [
            point(1, 4.0, 0.0),
            point(1, -0.001, 0.0),
            point(1, 0.0, 4.0),
            point(1, f64::NAN, 0.0),
            point(1, 0.0, f64::INFINITY),
        ] {
            assert!(PointSet::new(rect, 1.0, vec![bad]).is_err(), "{bad:?}");
        }
        assert!(PointSet::new(rect, 1.0, vec![point(7, 1.0, 1.0), point(7, 2.0, 2.0)]).is_err());
    }

    #[test]
    fn gather_stitches_parts_and_crops_to_the_rectangle() {
        let left = PointSet::new(
            GridRect::new(0, 0, 4, 4),
            1.0,
            vec![point(1, 1.0, 1.0), point(2, 3.5, 2.0)],
        )
        .expect("fits");
        let right = PointSet::new(
            GridRect::new(4, 0, 4, 4),
            1.0,
            vec![point(3, 4.5, 0.5), point(4, 7.0, 3.0)],
        )
        .expect("fits");
        let all =
            PointSet::gather(GridRect::new(0, 0, 8, 4), 1.0, [&right, &left]).expect("gathers");
        assert_eq!(
            all.items().iter().map(|p| p.id.0).collect::<Vec<_>>(),
            [3, 1, 2, 4]
        );
        // The same set made in one piece is the same bits.
        let whole = PointSet::new(
            GridRect::new(0, 0, 8, 4),
            1.0,
            vec![
                point(4, 7.0, 3.0),
                point(3, 4.5, 0.5),
                point(2, 3.5, 2.0),
                point(1, 1.0, 1.0),
            ],
        )
        .expect("fits");
        assert!(all.same_bits(&whole));
        // A window takes only what is inside it, and a part given twice adds nothing.
        let window = PointSet::gather(GridRect::new(3, 0, 2, 4), 1.0, [&left, &right, &left])
            .expect("gathers");
        assert_eq!(
            window.items().iter().map(|p| p.id.0).collect::<Vec<_>>(),
            [3, 2]
        );
    }

    #[test]
    fn element_ids_depend_on_the_node_and_cell_only() {
        let id = OutputElementId::in_cell(NodeStableId(7), -3, 12, 0);
        assert_eq!(id, OutputElementId::in_cell(NodeStableId(7), -3, 12, 0));
        let others = [
            OutputElementId::in_cell(NodeStableId(8), -3, 12, 0),
            OutputElementId::in_cell(NodeStableId(7), 12, -3, 0),
            OutputElementId::in_cell(NodeStableId(7), -3, 13, 0),
            OutputElementId::in_cell(NodeStableId(7), -3, 12, 1),
            id.derived(NodeStableId(7)),
            id.derived(NodeStableId(9)),
        ];
        for (index, other) in others.iter().enumerate() {
            assert_ne!(*other, id, "{index}");
            assert!(
                others[..index].iter().all(|earlier| earlier != other),
                "{index}"
            );
        }
        // No two cells of a 200 × 200 block collide.
        let mut seen = std::collections::BTreeSet::new();
        for x in -100..100 {
            for z in -100..100 {
                assert!(seen.insert(OutputElementId::in_cell(NodeStableId(1), x, z, 0)));
            }
        }
    }
}
