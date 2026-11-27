//! Surface cards (lighting spec, "Global illumination" item 3 and "Data formats and schemas";
//! LGT-29): up to six axis-aligned boxes around a mesh, each captured by an orthographic view
//! along one axis into the surface cache's atlas. They are placed offline by
//! `euc_lighting_bake`'s `euc.lighting.surface_cards` step and stored beside the mesh's
//! `ClusterMesh`.
//!
//! A card faces one signed axis ([`CardAxis`]): it holds the surfaces whose normals point that
//! way, seen from outside its box on that side. Its box is in the mesh's own space, where it is
//! axis-aligned; an instance's transform makes it an oriented box in the world. Its resolution is
//! a power of two along each of the box's two other sides ([`CardAxis::uv_axes`]).
//! [`MeshCards::coverage`] is the share of the surface some card sees; a mesh the step found
//! under its minimum is marked [`MeshCards::sdf_fallback`], and its hits are lit from the
//! distance field instead of the cache.

use crate::LightingError;

/// The asset type of a mesh's cooked surface cards: the sub-asset `cards/<mesh>` the mesh cook
/// writes beside each static mesh (LGT-30).
pub const MESH_CARDS_TYPE: &str = "euc.mesh_cards";
/// Most cards a mesh: one a signed axis.
pub const MAX_MESH_CARDS: usize = 6;
/// Widest card side, as a power of two (4096 texels).
pub const MAX_CARD_RESOLUTION_LOG2: u8 = 12;

const MAGIC: [u8; 4] = *b"MCRD";
const VERSION: u16 = 1;
const FLAG_SDF_FALLBACK: u8 = 1;
/// Bytes a card takes: the axis, two resolutions, two corners.
const CARD_BYTES: usize = 3 + 24;

/// The way a card faces: the outward normal of the surfaces it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CardAxis {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl CardAxis {
    /// Every axis, in the order cards are stored.
    pub const ALL: [CardAxis; 6] = [
        CardAxis::PosX,
        CardAxis::NegX,
        CardAxis::PosY,
        CardAxis::NegY,
        CardAxis::PosZ,
        CardAxis::NegZ,
    ];

    /// The axis's place in [`CardAxis::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(i: u8) -> Option<Self> {
        Self::ALL.get(usize::from(i)).copied()
    }

    /// The mesh-space axis, 0 to 2.
    pub fn component(self) -> usize {
        self.index() / 2
    }

    /// Whether the card faces the positive way along its axis.
    pub fn positive(self) -> bool {
        self.index().is_multiple_of(2)
    }

    /// The unit direction the card faces.
    pub fn dir(self) -> [f32; 3] {
        let mut d = [0.0; 3];
        d[self.component()] = if self.positive() { 1.0 } else { -1.0 };
        d
    }

    /// The mesh-space axes of the card's texel rows and columns: `(k + 1) % 3` and
    /// `(k + 2) % 3` of its axis `k`.
    pub fn uv_axes(self) -> (usize, usize) {
        let k = self.component();
        ((k + 1) % 3, (k + 2) % 3)
    }
}

/// One card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshCard {
    pub axis: CardAxis,
    /// The card's box in mesh space; the capture looks along `-axis` from its `axis` face.
    pub obb_min: [f32; 3],
    pub obb_max: [f32; 3],
    /// Texels along [`CardAxis::uv_axes`], as powers of two.
    pub resolution_log2: [u8; 2],
}

impl MeshCard {
    /// Texels along the card's two sides.
    pub fn resolution(&self) -> [u32; 2] {
        self.resolution_log2.map(|l| 1u32 << l)
    }
}

/// A mesh's cooked surface cards.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshCards {
    /// The mesh's own bounds, in mesh space.
    pub mesh_min: [f32; 3],
    pub mesh_max: [f32; 3],
    /// The share of the mesh's surface, by area, that some card sees: 0 to 1.
    pub coverage: f32,
    /// The coverage was under the placement's minimum: light this mesh's hits from its
    /// distance field, not the surface cache.
    pub sdf_fallback: bool,
    /// At most [`MAX_MESH_CARDS`], one an axis, in [`CardAxis::ALL`] order.
    pub cards: Vec<MeshCard>,
}

impl MeshCards {
    /// The card facing `axis`, if the mesh has one.
    pub fn card(&self, axis: CardAxis) -> Option<&MeshCard> {
        self.cards.iter().find(|c| c.axis == axis)
    }

    /// Atlas texels the cards take at full resolution.
    pub fn texels(&self) -> u64 {
        self.cards
            .iter()
            .map(|c| {
                let [u, v] = c.resolution();
                u64::from(u) * u64::from(v)
            })
            .sum()
    }

    /// The cards in the `MCRD` format, little-endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(36 + self.cards.len() * CARD_BYTES);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.push(if self.sdf_fallback {
            FLAG_SDF_FALLBACK
        } else {
            0
        });
        for v in self.mesh_min.iter().chain(&self.mesh_max) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.coverage.to_le_bytes());
        out.push(self.cards.len() as u8);
        for c in &self.cards {
            out.push(c.axis.index() as u8);
            out.extend_from_slice(&c.resolution_log2);
            for v in c.obb_min.iter().chain(&c.obb_max) {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    /// Reads [`MeshCards::to_bytes`]. Refuses truncated, damaged or trailing bytes, more than
    /// six cards, an axis out of order or repeated, a box that is not finite or is inside out, a
    /// resolution over the cap and a coverage outside 0 to 1, without panicking.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LightingError> {
        let bad = |why: &str| LightingError::BadMeshCards(why.into());
        let mut at = 0usize;
        let mut take = |n: usize| -> Result<&[u8], LightingError> {
            let s = bytes
                .get(at..at.saturating_add(n))
                .ok_or_else(|| bad("truncated"))?;
            at += n;
            Ok(s)
        };
        let f32_of = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if take(4)? != MAGIC || take(2)? != VERSION.to_le_bytes() {
            return Err(bad("not surface cards of this version"));
        }
        let flags = take(1)?[0];
        if flags & !FLAG_SDF_FALLBACK != 0 {
            return Err(bad("bad flags"));
        }
        let mut bounds = [0.0f32; 6];
        for v in &mut bounds {
            *v = f32_of(take(4)?);
        }
        let coverage = f32_of(take(4)?);
        if bounds.iter().any(|v| !v.is_finite()) || (0..3).any(|k| bounds[k] > bounds[k + 3]) {
            return Err(bad("the mesh's bounds are not finite or are inside out"));
        }
        if !(0.0..=1.0).contains(&coverage) {
            return Err(bad("the coverage is outside 0 to 1"));
        }
        let count = usize::from(take(1)?[0]);
        if count > MAX_MESH_CARDS {
            return Err(bad("more than six cards"));
        }
        let mut cards: Vec<MeshCard> = Vec::with_capacity(count);
        for _ in 0..count {
            let head = take(3)?;
            let axis = CardAxis::from_index(head[0]).ok_or_else(|| bad("a card's axis"))?;
            if cards.last().is_some_and(|c| c.axis >= axis) {
                return Err(bad("the cards' axes are out of order or repeated"));
            }
            let resolution_log2 = [head[1], head[2]];
            if resolution_log2
                .iter()
                .any(|l| *l > MAX_CARD_RESOLUTION_LOG2)
            {
                return Err(bad("a card's resolution is over the cap"));
            }
            let mut b = [0.0f32; 6];
            for v in &mut b {
                *v = f32_of(take(4)?);
            }
            if b.iter().any(|v| !v.is_finite()) || (0..3).any(|k| b[k] > b[k + 3]) {
                return Err(bad("a card's box is not finite or is inside out"));
            }
            cards.push(MeshCard {
                axis,
                obb_min: [b[0], b[1], b[2]],
                obb_max: [b[3], b[4], b[5]],
                resolution_log2,
            });
        }
        if at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        Ok(Self {
            mesh_min: [bounds[0], bounds[1], bounds[2]],
            mesh_max: [bounds[3], bounds[4], bounds[5]],
            coverage,
            sdf_fallback: flags & FLAG_SDF_FALLBACK != 0,
            cards,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards() -> MeshCards {
        MeshCards {
            mesh_min: [-1.0, 0.0, -1.0],
            mesh_max: [1.0, 2.0, 1.0],
            coverage: 0.875,
            sdf_fallback: false,
            cards: vec![
                MeshCard {
                    axis: CardAxis::PosX,
                    obb_min: [0.5, 0.0, -1.0],
                    obb_max: [1.0, 2.0, 1.0],
                    resolution_log2: [5, 4],
                },
                MeshCard {
                    axis: CardAxis::NegY,
                    obb_min: [-1.0, 0.0, -1.0],
                    obb_max: [1.0, 0.0, 1.0],
                    resolution_log2: [4, 4],
                },
            ],
        }
    }

    #[test]
    fn axes_name_their_directions_and_sides() {
        for (i, a) in CardAxis::ALL.into_iter().enumerate() {
            assert_eq!(a.index(), i);
            assert_eq!(CardAxis::from_index(i as u8), Some(a));
            let d = a.dir();
            assert_eq!(d[a.component()].abs(), 1.0);
            let (u, v) = a.uv_axes();
            assert!(u != a.component() && v != a.component() && u != v);
        }
        assert_eq!(CardAxis::from_index(6), None);
        assert_eq!(CardAxis::NegZ.dir(), [0.0, 0.0, -1.0]);
        assert_eq!(cards().texels(), 32 * 16 + 16 * 16);
        assert_eq!(cards().card(CardAxis::NegY).unwrap().resolution(), [16, 16]);
        assert!(cards().card(CardAxis::PosZ).is_none());
    }

    #[test]
    fn mesh_cards_round_trip_and_damage_is_refused() {
        let c = cards();
        let bytes = c.to_bytes();
        assert_eq!(MeshCards::from_bytes(&bytes).unwrap(), c);
        for cut in 0..bytes.len() {
            assert!(MeshCards::from_bytes(&bytes[..cut]).is_err());
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(MeshCards::from_bytes(&trailing).is_err());
        for at in 0..bytes.len() {
            for flip in [0x01u8, 0x80, 0xFF] {
                let mut damaged = bytes.clone();
                damaged[at] ^= flip;
                let _ = MeshCards::from_bytes(&damaged);
            }
        }
        let refused = |f: &dyn Fn(&mut MeshCards)| {
            let mut c = cards();
            f(&mut c);
            assert!(MeshCards::from_bytes(&c.to_bytes()).is_err());
        };
        refused(&|c| c.cards[1].axis = CardAxis::PosX);
        refused(&|c| c.cards.swap(0, 1));
        refused(&|c| c.cards[0].obb_min[1] = 3.0);
        refused(&|c| c.cards[0].obb_max[2] = f32::NAN);
        refused(&|c| c.cards[0].resolution_log2[0] = MAX_CARD_RESOLUTION_LOG2 + 1);
        refused(&|c| c.coverage = 1.5);
        refused(&|c| c.mesh_min[0] = 2.0);
        refused(&|c| {
            let card = c.cards[0];
            c.cards = CardAxis::ALL
                .iter()
                .chain(&[CardAxis::NegZ])
                .map(|a| MeshCard { axis: *a, ..card })
                .collect();
        });
        // A fallback flag round-trips; a stray flag bit does not.
        let mut flagged = cards();
        flagged.sdf_fallback = true;
        let mut b = flagged.to_bytes();
        assert_eq!(MeshCards::from_bytes(&b).unwrap(), flagged);
        b[6] |= 2;
        assert!(MeshCards::from_bytes(&b).is_err());
    }
}
