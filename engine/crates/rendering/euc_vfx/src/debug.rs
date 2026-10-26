//! `vfx.debug_view`: overlays the effect system draws over the lit image, in the `vfx.draw`
//! pass after the sprites.
//!
//! - `overdraw` draws each sprite as flat additive heat instead of its colour, so the image
//!   brightens where sprites stack. Every fragment inside a sprite's disc counts, even one the
//!   depth test of soft particles would hide, since the GPU shades it either way.
//! - `emitter_bounds` draws each running emitter's bounds ([`EmitterBounds`]) as a box in
//!   cyan, and the effect's authored `bounds_m` as a box in yellow.
//! - `budgets` draws a bar per capped category and one for the heap pages in the top left: a
//!   bar's fill is its use against its budget, green under three quarters, then amber, then red
//!   once the budget is reached.

use euc_math::WorldPos;

use crate::world::{EmitterBounds, VfxBudgets, VfxStats};
use euc_vfx_graph::VfxCategory;

/// The setting that picks the view.
pub const DEBUG_VIEW: &str = "vfx.debug_view";

/// A debug overlay of the effect system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VfxDebugView {
    #[default]
    Off,
    Overdraw,
    EmitterBounds,
    Budgets,
}

impl VfxDebugView {
    pub const ALL: [VfxDebugView; 4] = [
        VfxDebugView::Off,
        VfxDebugView::Overdraw,
        VfxDebugView::EmitterBounds,
        VfxDebugView::Budgets,
    ];

    /// The value `vfx.debug_view` takes for it.
    pub fn key(self) -> &'static str {
        match self {
            VfxDebugView::Off => "off",
            VfxDebugView::Overdraw => "overdraw",
            VfxDebugView::EmitterBounds => "emitter_bounds",
            VfxDebugView::Budgets => "budgets",
        }
    }

    pub fn from_setting(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.key() == value)
    }
}

/// One bar of the budget panel.
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetRow {
    /// `heap_pages` or a category's name in lower case.
    pub name: String,
    pub used: u64,
    pub budget: u64,
}

impl BudgetRow {
    /// Use against budget; 1 or more once the budget is reached.
    pub fn fraction(&self) -> f32 {
        if self.budget == 0 {
            return 0.0;
        }
        self.used as f32 / self.budget as f32
    }
}

/// The heap pages, then every category with a particle budget.
pub fn budget_rows(stats: &VfxStats, budgets: &VfxBudgets) -> Vec<BudgetRow> {
    let mut rows = vec![BudgetRow {
        name: "heap_pages".into(),
        used: stats.pages_used as u64,
        budget: budgets.heap_pages as u64,
    }];
    for category in VfxCategory::ALL {
        if let Some(budget) = budgets.category_particles[category.index()] {
            rows.push(BudgetRow {
                name: format!("{category:?}").to_lowercase(),
                used: stats.category_particles[category.index()] as u64,
                budget: budget as u64,
            });
        }
    }
    rows
}

/// A debug vertex: `pos.w` is 1 for a world position relative to the scene origin and 0 for a
/// position in normalised device coordinates.
pub(crate) const VERTEX_FLOATS: usize = 8;

pub(crate) const DEBUG_WGSL: &str = r#"
struct DebugVertex {
    pos: vec4<f32>,
    color: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> debug_vertices: array<DebugVertex>;

struct DebugOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_debug(@builtin(vertex_index) v: u32) -> DebugOut {
    var out: DebugOut;
    let d = debug_vertices[v];
    if (d.pos.w > 0.5) {
        out.pos = u_view.view_proj * vec4<f32>(d.pos.xyz, 1.0);
    } else {
        out.pos = vec4<f32>(d.pos.xy, 0.5, 1.0);
    }
    out.color = d.color;
    return out;
}

@fragment
fn fs_debug(d: DebugOut) -> @location(0) vec4<f32> {
    return d.color;
}
"#;

/// Additive heat per sprite fragment in the overdraw view.
pub(crate) const OVERDRAW_WGSL: &str = r#"
@fragment
fn fs_overdraw(in: ParticleVarying) -> @location(0) vec4<f32> {
    if (length(in.uv * 2.0 - 1.0) > 1.0) { discard; }
    return vec4<f32>(0.08, 0.03, 0.008, 0.0);
}

// Ribbons, beams and meshes: every covered pixel, whatever the material's shape.
@fragment
fn fs_overdraw_solid(in: ParticleVarying) -> @location(0) vec4<f32> {
    return vec4<f32>(0.08, 0.03, 0.008, 0.0);
}
"#;

const BOUNDS_COLOR: [f32; 4] = [0.0, 4.0, 4.0, 1.0];
const DECLARED_COLOR: [f32; 4] = [4.0, 3.0, 0.0, 1.0];

fn push(out: &mut Vec<f32>, pos: [f32; 3], world: bool, color: [f32; 4]) {
    out.extend_from_slice(&[pos[0], pos[1], pos[2], if world { 1.0 } else { 0.0 }]);
    out.extend_from_slice(&color);
}

fn push_box(out: &mut Vec<f32>, min: [f32; 3], max: [f32; 3], color: [f32; 4]) {
    let corner = |i: usize| {
        [
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ]
    };
    for a in 0..8usize {
        for bit in [1, 2, 4] {
            if a & bit == 0 {
                push(out, corner(a), true, color);
                push(out, corner(a | bit), true, color);
            }
        }
    }
}

/// Line-list vertices for the emitter-bounds view: each emitter's box, then each effect's
/// authored bounds once.
pub(crate) fn bounds_lines(bounds: &[EmitterBounds], origin: WorldPos) -> Vec<f32> {
    let mut out = Vec::new();
    let rel = |p: WorldPos| {
        let v = p.relative_to(origin);
        [v.x, v.y, v.z]
    };
    let mut declared = Vec::new();
    for b in bounds {
        push_box(&mut out, rel(b.min), rel(b.max), BOUNDS_COLOR);
        if b.declared_m > 0.0 && !declared.contains(&b.instance) {
            declared.push(b.instance);
            let c = rel(b.origin);
            let r = b.declared_m;
            push_box(
                &mut out,
                [c[0] - r, c[1] - r, c[2] - r],
                [c[0] + r, c[1] + r, c[2] + r],
                DECLARED_COLOR,
            );
        }
    }
    out
}

/// Triangle-list vertices for the budget panel.
pub(crate) fn budget_panel(rows: &[BudgetRow]) -> Vec<f32> {
    let mut out = Vec::new();
    let quad = |out: &mut Vec<f32>, x0: f32, y0: f32, x1: f32, y1: f32, color: [f32; 4]| {
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
            push(out, [x, y, 0.0], false, color);
        }
    };
    let (left, width, height, gap) = (-0.95, 0.6, 0.06, 0.03);
    for (i, row) in rows.iter().enumerate() {
        let top = 0.95 - i as f32 * (height + gap);
        let bottom = top - height;
        quad(
            &mut out,
            left,
            bottom,
            left + width,
            top,
            [0.02, 0.02, 0.02, 1.0],
        );
        let f = row.fraction();
        let color = if f >= 1.0 {
            [4.0, 0.1, 0.1, 1.0]
        } else if f >= 0.75 {
            [4.0, 2.0, 0.0, 1.0]
        } else {
            [0.1, 3.0, 0.1, 1.0]
        };
        let fill = width * f.clamp(0.0, 1.0);
        if fill > 0.0 {
            quad(&mut out, left, bottom, left + fill, top, color);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::SpawnVfx;
    use crate::world::{VfxSeed, VfxWorld};
    use euc_vfx_graph::VfxSystem;

    #[test]
    fn views_round_trip_through_the_setting() {
        for view in VfxDebugView::ALL {
            assert_eq!(VfxDebugView::from_setting(view.key()), Some(view));
        }
        assert_eq!(VfxDebugView::from_setting("page_use"), None);
    }

    #[test]
    fn falling_sparks_have_bounds_that_reach_down() {
        let text = "(version: 1, name: \"sparks\", category: Impacts, bounds_m: 0.0, emitters: \
                    [(name: \"e\", max_particles: 64, modules: [SpawnBurst(at_s: 0.0, count: \
                    64), Lifetime(min_s: 0.5, max_s: 1.0), VelocityRadial(min_mps: 1.0, \
                    max_mps: 2.0), Gravity(acceleration: (0.0, -10.0, 0.0)), InitSize(min_m: \
                    0.1, max_m: 0.2)])])";
        let system = VfxSystem::from_ron(text).unwrap();
        let mut world = VfxWorld::new(crate::VfxSettings::default());
        let id = world.load(&system).unwrap();
        world
            .spawn(SpawnVfx::new(id, WorldPos::ORIGIN, VfxSeed(1)))
            .unwrap();
        let bounds = world.emitter_bounds();
        let (min, max) = (
            bounds[0].min.relative_to(WorldPos::ORIGIN),
            bounds[0].max.relative_to(WorldPos::ORIGIN),
        );
        // 2 m/s for 1 s, plus half the largest sprite; gravity adds 5 m below.
        assert!(
            (max.y - 2.1).abs() < 1e-4 && (min.y + 7.1).abs() < 1e-4,
            "{min:?} {max:?}"
        );
        assert!((max.x - 2.1).abs() < 1e-4 && (min.x + 2.1).abs() < 1e-4);
        // No authored bounds: one box of 12 edges.
        assert_eq!(
            bounds_lines(&bounds, WorldPos::ORIGIN).len(),
            24 * VERTEX_FLOATS
        );
        let rows = budget_rows(&world.stats(), &world.budgets());
        assert_eq!(rows[0].name, "heap_pages");
        let impacts = rows.iter().find(|r| r.name == "impacts").unwrap();
        assert_eq!(impacts.used, 64);
        // A background and a fill per row while each has some use.
        assert_eq!(budget_panel(&rows).len() % (6 * VERTEX_FLOATS), 0);
    }
}
