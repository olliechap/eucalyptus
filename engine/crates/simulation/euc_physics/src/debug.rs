//! Physics debug draw: collider outlines, contact normals and query rays as [`DebugDraw`] lines.
//!
//! [`PhysicsWorld::debug_draw`](crate::PhysicsWorld::debug_draw) adds lines for the categories a
//! [`DebugView`] turns on, and [`PhysicsWorld::debug_ray`](crate::PhysicsWorld::debug_ray) adds
//! one query's ray. Lines are `f32` offsets from the world's origin, as everything inside the
//! world is. `physics.debug_draw` picks one category; islands and BVH levels are not drawn yet.

use euc_diagnostics::DebugDraw;

/// How far a contact normal's line reaches, in metres.
pub const CONTACT_NORMAL_LENGTH: f32 = 0.25;

/// What [`PhysicsWorld::debug_draw`](crate::PhysicsWorld::debug_draw) draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DebugView {
    /// Each collider's bounding box in its own frame: 12 lines.
    pub shapes: bool,
    /// A line along the normal from each contact point of every touching pair.
    pub contacts: bool,
    /// Rays passed to [`PhysicsWorld::debug_ray`](crate::PhysicsWorld::debug_ray). The world
    /// keeps no query log, so this only tells the caller to draw them.
    pub queries: bool,
}

impl DebugView {
    pub const OFF: Self = Self {
        shapes: false,
        contacts: false,
        queries: false,
    };

    pub const ALL: Self = Self {
        shapes: true,
        contacts: true,
        queries: true,
    };

    /// The view a `physics.debug_draw` value names. `islands` and `bvh` are not built and draw
    /// nothing, like `off`; an unknown value is `None`.
    pub fn from_setting(value: &str) -> Option<Self> {
        Some(match value {
            "off" | "islands" | "bvh" => Self::OFF,
            "shapes" => Self {
                shapes: true,
                ..Self::OFF
            },
            "contacts" => Self {
                contacts: true,
                ..Self::OFF
            },
            "queries" => Self {
                queries: true,
                ..Self::OFF
            },
            _ => return None,
        })
    }
}

/// Lines added by one [`PhysicsWorld::debug_draw`](crate::PhysicsWorld::debug_draw) call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DebugCounts {
    pub shapes: usize,
    pub contacts: usize,
    /// Lines of static batches' bounds (PHYS-06b), with `shapes` on.
    pub batches: usize,
}

impl DebugCounts {
    pub fn total(&self) -> usize {
        self.shapes + self.contacts + self.batches
    }
}

/// The 12 edges of a box with corners in `parry`'s `Aabb::vertices` order.
const BOX_EDGES: [(usize, usize); 12] = [
    (0, 1),
    (1, 2),
    (2, 3),
    (3, 0),
    (4, 5),
    (5, 6),
    (6, 7),
    (7, 4),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

pub(crate) fn box_lines(draw: &mut DebugDraw, corners: &[euc_math::Vec3; 8]) -> usize {
    for (a, b) in BOX_EDGES {
        draw.line(corners[a], corners[b]);
    }
    BOX_EDGES.len()
}
