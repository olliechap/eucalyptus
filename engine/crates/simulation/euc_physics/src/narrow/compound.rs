//! Compounds: convex pieces fixed together.

use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;

use euc_math::Vec3;

use super::hull::Hull;
use super::shape::{Convex, Solid};
use super::surface::SurfaceError;
use super::tree::{Bounds, Tree};
use super::vec::{Frame, V};
use super::Placement;

/// A convex shape a compound keeps. Hulls are shared, so a thousand of one prop hold one.
#[derive(Clone, Debug)]
pub(crate) enum Piece {
    Sphere { radius: f32 },
    Capsule { half_height: f32, radius: f32 },
    Box { half_extents: Vec3 },
    Cylinder { half_height: f32, radius: f32 },
    Hull(Arc<Hull>),
}

impl Piece {
    /// About how many bytes the piece holds beyond its own size.
    pub fn memory_bytes(&self) -> usize {
        match self {
            Piece::Hull(hull) => hull.memory_bytes(),
            _ => 0,
        }
    }

    pub fn convex(&self) -> Convex<'_> {
        match self {
            Piece::Sphere { radius } => Convex::Sphere { radius: *radius },
            Piece::Capsule {
                half_height,
                radius,
            } => Convex::Capsule {
                half_height: *half_height,
                radius: *radius,
            },
            Piece::Box { half_extents } => Convex::Box {
                half_extents: *half_extents,
            },
            Piece::Cylinder {
                half_height,
                radius,
            } => Convex::Cylinder {
                half_height: *half_height,
                radius: *radius,
            },
            Piece::Hull(hull) => Convex::Hull(hull),
        }
    }
}

/// Pieces and where each is in the compound's frame. A piece's index is its place in the list.
#[derive(Debug)]
pub(crate) struct Compound {
    pieces: Vec<(Frame, Piece)>,
    /// For each side of each piece two bits: whether it is known if other pieces block a push out of it, and whether they do. It follows
    /// from the pieces alone, so whoever finds it finds the same.
    sides: Vec<AtomicU16>,
    tree: Tree,
    bounds: Bounds,
}

impl Compound {
    /// About how many bytes it holds. Its hulls are counted where they are known.
    pub fn memory_bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(&*self.pieces)
            + size_of_val(&*self.sides)
            + self.tree.memory_bytes()
    }

    pub fn new(pieces: Vec<(Placement, Piece)>) -> Result<Compound, SurfaceError> {
        if pieces.is_empty() {
            return Err(SurfaceError::Count);
        }
        if u32::try_from(pieces.len()).is_err() {
            return Err(SurfaceError::Length);
        }
        let pieces = pieces
            .into_iter()
            .map(|(at, piece)| {
                let frame = Frame {
                    cols: Frame::rotation(at.rotation)?,
                    at: V::of(at.position),
                };
                Solid::new(&piece.convex(), frame)
                    .is_valid()
                    .then_some((frame, piece))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(SurfaceError::NotFinite)?;
        let boxes: Vec<Bounds> = pieces
            .iter()
            .map(|(at, piece)| Solid::new(&piece.convex(), *at).bounds())
            .collect();
        Ok(Compound {
            tree: Tree::new(&boxes),
            bounds: Bounds::of(boxes.iter().flat_map(|b| [b.low, b.high])),
            sides: pieces.iter().map(|_| AtomicU16::new(0)).collect(),
            pieces,
        })
    }

    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    pub fn bounds(&self) -> Bounds {
        self.bounds
    }

    /// Whether other pieces block a push out of side `side` of piece `i`, if that was noted.
    pub fn side(&self, i: u32, side: usize) -> Option<bool> {
        let bits = self.sides[i as usize].load(Ordering::Relaxed) >> (2 * side);
        (bits & 1 != 0).then_some(bits & 2 != 0)
    }

    pub fn note_side(&self, i: u32, side: usize, is_blocked: bool) {
        let bits = 1 | u16::from(is_blocked) << 1;
        self.sides[i as usize].fetch_or(bits << (2 * side), Ordering::Relaxed);
    }

    /// Piece `i`, and which way its own Y lies in the compound's frame.
    pub fn piece(&self, i: u32) -> Option<(&Piece, Vec3)> {
        let (own, piece) = self.pieces.get(i as usize)?;
        Some((piece, own.cols[1].f32()))
    }

    pub fn walk(&self, bounds: &Bounds, each: &mut impl FnMut(u32)) {
        self.tree.walk(bounds, each);
    }

    /// Piece `i`, in the frame the compound itself has the frame `at` in.
    pub fn solid(&self, i: u32, at: &Frame) -> Solid<'_> {
        let (own, piece) = &self.pieces[i as usize];
        Solid::new(
            &piece.convex(),
            Frame {
                cols: own.cols.map(|c| at.dir(c)),
                at: at.point(own.at),
            },
        )
    }
}
