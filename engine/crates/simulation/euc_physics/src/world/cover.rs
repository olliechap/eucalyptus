//! Which material each part of a collider's surface has, for its contacts (PHYS-83).

use std::collections::BTreeMap;
use std::sync::Arc;

use rapier3d::parry::shape::SharedShape;
use rapier3d::prelude as rp;
use rp::CoefficientCombineRule;

use super::{collider_handle, combine, raw_collider};
use crate::types::{ColliderHandle, PhysicsMaterial, PhysicsMaterialId};

/// Set in the user data of a collider that has a [`Cover`], and so of its copies, beside the seams' flags.
pub(super) const COVERED: u128 = 1 << 10;

/// The materials of a mesh by triangle, or of a height field by cell.
#[derive(Debug)]
pub(crate) struct Cover {
    /// As a query entry has them: a field's column by column.
    materials: Arc<[PhysicsMaterialId]>,
    /// The collider's own, for a part that has none.
    own: PhysicsMaterialId,
    /// A field's rows and columns of cells.
    cells: Option<[usize; 2]>,
}

impl Cover {
    pub fn new(
        shape: &SharedShape,
        materials: Option<&Arc<[PhysicsMaterialId]>>,
        own: PhysicsMaterialId,
    ) -> Option<Arc<Cover>> {
        let materials = Arc::clone(materials?);
        let field = shape.as_heightfield();
        (field.is_some() || shape.as_trimesh().is_some()).then(|| {
            let cells = field.map(|f| [f.nrows(), f.ncols()]);
            Arc::new(Cover {
                materials,
                own,
                cells,
            })
        })
    }

    /// The material of a part as the kernel numbers them ([`PatchPoint::parts`](crate::narrow::PatchPoint)): a mesh's
    /// triangle, or two to a field's cell, row by row.
    pub fn of_part(&self, part: u32) -> PhysicsMaterialId {
        let part = part as usize;
        self.at(match self.cells {
            Some([rows, cols]) => part / 2 % cols * rows + part / 2 / cols,
            None => part,
        })
    }

    /// The same of one as the backend numbers them, a field's column by column with every second triangle after all the first.
    pub fn of_subshape(&self, part: u32) -> PhysicsMaterialId {
        let part = part as usize;
        self.at(self.cells.map_or(part, |[rows, cols]| part % (rows * cols)))
    }

    /// Either, by who found the contact.
    pub fn material(&self, part: u32, is_ours: bool) -> PhysicsMaterialId {
        match is_ours {
            true => self.of_part(part),
            false => self.of_subshape(part),
        }
    }

    fn at(&self, i: usize) -> PhysicsMaterialId {
        self.materials.get(i).copied().unwrap_or(self.own)
    }
}

/// Adds to what a material was pushed.
pub(super) fn add_push(sums: &mut Vec<(PhysicsMaterialId, f32)>, id: PhysicsMaterialId, by: f32) {
    match sums.iter_mut().find(|(other, _)| *other == id) {
        Some((_, sum)) => *sum += by,
        None => sums.push((id, by)),
    }
}

/// The one that was pushed most in all, the lowest of those that were pushed alike.
pub(super) fn most_pushed(sums: &[(PhysicsMaterialId, f32)]) -> Option<PhysicsMaterialId> {
    let mut most: Option<(PhysicsMaterialId, f32)> = None;
    for (id, by) in sums {
        if most.is_none_or(|(first, best)| *by > best || (*by == best && *id < first)) {
            most = Some((*id, *by));
        }
    }
    most.map(|(id, _)| id)
}

/// What a side of a contact brings to its friction and its bounce.
pub(super) struct Grip {
    friction: (f32, CoefficientCombineRule),
    restitution: (f32, CoefficientCombineRule),
}

impl Grip {
    pub fn of(c: &rp::Collider) -> Grip {
        Grip {
            friction: (c.friction(), c.friction_combine_rule()),
            restitution: (c.restitution(), c.restitution_combine_rule()),
        }
    }

    pub fn from(m: &PhysicsMaterial) -> Grip {
        Grip {
            friction: (m.dynamic_friction, combine(m.friction_combine)),
            restitution: (m.restitution, combine(m.restitution_combine)),
        }
    }

    /// The friction and the restitution of the two.
    pub fn with(&self, other: &Grip) -> (f32, f32) {
        let both = |(a, by): (f32, CoefficientCombineRule), (b, or)| {
            CoefficientCombineRule::combine(a, b, by, or)
        };
        (
            both(self.friction, other.friction),
            both(self.restitution, other.restitution),
        )
    }
}

/// The covers of a world's colliders, its copies' and its batches' too.
#[derive(Clone, Default)]
pub(super) struct Covers {
    of: BTreeMap<ColliderHandle, Arc<Cover>>,
    /// With this many, those of colliders that are gone are let go. No handle comes twice, so until then they do no harm.
    full: usize,
}

impl Covers {
    pub fn get(&self, h: rp::ColliderHandle, collider: &rp::Collider) -> Option<&Arc<Cover>> {
        let is_covered = collider.user_data & COVERED != 0;
        is_covered.then(|| self.of.get(&collider_handle(h)))?
    }

    pub fn put(
        &mut self,
        h: rp::ColliderHandle,
        cover: Option<Arc<Cover>>,
        colliders: &rp::ColliderSet,
    ) {
        let Some(cover) = cover else {
            return;
        };
        if self.of.len() >= self.full {
            self.of.retain(|h, _| colliders.contains(raw_collider(*h)));
            self.full = self.of.len() * 2 + 16;
        }
        self.of.insert(collider_handle(h), cover);
    }
}
