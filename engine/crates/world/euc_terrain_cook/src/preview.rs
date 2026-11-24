//! Scatter rule preview (TERR-27): the persistent foliage a change to the document's scatter
//! rules would give in a region, against what the rules give now, without changing the
//! document. Both sides are the cook's own lists ([`FoliageScatter::cook_cell`]) of the leaf
//! cells the region touches, read from the caller's cooked ground, so the preview is exactly
//! what applying the change and cooking would give there.

use std::collections::BTreeMap;

use euc_diagnostics::DebugDraw;
use euc_math::{DAabb, DVec3, Vec3, WorldPos};
use euc_terrain::{FoliageInstance, ScatterRule, Terrain};
use euc_world::CellId;

use crate::{FoliageScatter, TerrainCookError, TerrainDocument};

/// Most leaf cells one preview cooks (twice): a 4 × 4 block.
pub const MAX_PREVIEW_CELLS: usize = 16;

/// A change to the document's scatter rules to preview.
#[derive(Clone, PartialEq, Debug)]
pub enum RuleChange {
    /// A new rule after the others.
    Add(ScatterRule),
    /// Rule `index` replaced.
    Replace { index: usize, rule: ScatterRule },
    /// Rule `index` taken out.
    Remove { index: usize },
}

/// How an instance in the region fares under the change.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PreviewChange {
    /// Placed now and after the change.
    Kept,
    /// Placed only after the change.
    Added,
    /// Placed now, gone after the change.
    Removed,
}

/// One instance of a preview.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PreviewInstance {
    pub type_index: u16,
    /// Its world position, as the cook places it (quantised offsets from its cell's centre).
    pub position: WorldPos,
    pub scale: f32,
    pub change: PreviewChange,
}

/// What [`TerrainDocument::preview_rule`] found.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct RulePreview {
    /// The leaf cells cooked, ascending.
    pub cells: Vec<CellId>,
    /// Every instance inside the region now or after the change, cell by cell in the cook's
    /// order: the kept and removed ones as now, then the added ones.
    pub instances: Vec<PreviewInstance>,
    /// Per type: instances in the region now and after the change.
    pub by_type: BTreeMap<u16, (u32, u32)>,
}

impl RulePreview {
    /// Instances of `change`.
    pub fn count(&self, change: PreviewChange) -> usize {
        self.instances.iter().filter(|i| i.change == change).count()
    }
}

/// An instance's identity in a cell's list: two cooks place it the same when all of it agrees.
type Key = (u16, [u32; 3], u32, u8, u8);

fn key(i: &FoliageInstance) -> Key {
    (
        i.type_index,
        i.offset.map(f32::to_bits),
        i.rotation_bits,
        i.scale_code,
        i.flags,
    )
}

impl TerrainDocument {
    /// The persistent foliage `change` would give in the rectangle from `min` to `max` (x, z),
    /// against what the document's rules give now, read from the cooked tiles in `ground`
    /// (which must hold the tiles within the scatter's reach of the rectangle's cells, as
    /// [`FoliageScatter::cook_cell`] needs). The document is not changed. Refuses a document
    /// without foliage, a change that does not validate or names no rule, a rectangle that is
    /// not finite or is inverted, and one over more than [`MAX_PREVIEW_CELLS`] leaf cells.
    /// Cells with no tile in `ground` are left out.
    pub fn preview_rule(
        &self,
        ground: &Terrain,
        change: &RuleChange,
        min: [f64; 2],
        max: [f64; 2],
    ) -> Result<RulePreview, TerrainCookError> {
        let bad = TerrainCookError::BadEdit;
        let foliage = self
            .foliage()
            .ok_or(bad("the document has no persistent foliage"))?;
        let ok =
            min.iter().chain(&max).all(|v| v.is_finite()) && min[0] <= max[0] && min[1] <= max[1];
        if !ok {
            return Err(bad("a preview needs finite corners with min not past max"));
        }
        let mut rules = foliage.rules.clone();
        match change {
            RuleChange::Add(rule) => rules.push(rule.clone()),
            RuleChange::Replace { index, rule } => {
                *rules
                    .get_mut(*index)
                    .ok_or(bad("no scatter rule has that index"))? = rule.clone();
            }
            RuleChange::Remove { index } => {
                if *index >= rules.len() {
                    return Err(bad("no scatter rule has that index"));
                }
                rules.remove(*index);
            }
        }
        let grid = *self.grid();
        let area = DAabb {
            min: WorldPos(DVec3::new(min[0], -1.0, min[1])),
            max: WorldPos(DVec3::new(max[0], 1.0, max[1])),
        };
        let cells: Vec<CellId> = grid
            .cell_range(0, area)
            .filter(|cell| ground.tile(*cell).is_some())
            .collect();
        if cells.len() > MAX_PREVIEW_CELLS {
            return Err(bad("a preview covers at most 16 leaf cells"));
        }
        let now = self
            .foliage_scatter()?
            .ok_or(bad("the document has no persistent foliage"))?;
        let after = FoliageScatter::new(grid, foliage.types.clone(), rules, foliage.seed)?
            .with_roads(&self.road_curves()?)
            .with_exclusions(foliage.exclusions.clone())
            .with_placements(foliage.placements.clone())?;
        let mut preview = RulePreview {
            cells: cells.clone(),
            ..RulePreview::default()
        };
        for cell in cells {
            let b = cell.bounds(&grid);
            let (cx, cz) = ((b.min.0.x + b.max.0.x) * 0.5, (b.min.0.z + b.max.0.z) * 0.5);
            let place = |i: &FoliageInstance| {
                WorldPos(DVec3::new(
                    cx + f64::from(i.offset[0]),
                    f64::from(i.offset[1]),
                    cz + f64::from(i.offset[2]),
                ))
            };
            let inside = |p: WorldPos| {
                p.0.x >= min[0] && p.0.x <= max[0] && p.0.z >= min[1] && p.0.z <= max[1]
            };
            let before_list: Vec<FoliageInstance> = now
                .cook_cell(ground, cell)?
                .instances
                .into_iter()
                .filter(|i| inside(place(i)))
                .collect();
            let after_list: Vec<FoliageInstance> = after
                .cook_cell(ground, cell)?
                .instances
                .into_iter()
                .filter(|i| inside(place(i)))
                .collect();
            let mut remaining: BTreeMap<Key, u32> = BTreeMap::new();
            for i in &after_list {
                *remaining.entry(key(i)).or_default() += 1;
                preview.by_type.entry(i.type_index).or_default().1 += 1;
            }
            for i in &before_list {
                preview.by_type.entry(i.type_index).or_default().0 += 1;
                let left = remaining.get_mut(&key(i)).filter(|n| **n > 0);
                let change = match left {
                    Some(n) => {
                        *n -= 1;
                        PreviewChange::Kept
                    }
                    None => PreviewChange::Removed,
                };
                preview.instances.push(PreviewInstance {
                    type_index: i.type_index,
                    position: place(i),
                    scale: i.scale(),
                    change,
                });
            }
            for i in &after_list {
                if let Some(n) = remaining.get_mut(&key(i)).filter(|n| **n > 0) {
                    *n -= 1;
                    preview.instances.push(PreviewInstance {
                        type_index: i.type_index,
                        position: place(i),
                        scale: i.scale(),
                        change: PreviewChange::Added,
                    });
                }
            }
        }
        Ok(preview)
    }
}

/// Draws a preview's instances in metres from `origin`, each as wide as its scale (at least
/// half a metre) on the ground plane at its height: an added one as an upright cross (`+`), a
/// removed one as a diagonal cross (`x`), and a kept one as a vertical tick its width tall.
/// Debug lines have no colour, so the shape tells them apart. Returns the lines drawn.
pub fn draw_rule_preview(preview: &RulePreview, origin: WorldPos, draw: &mut DebugDraw) -> usize {
    let before = draw.lines().len();
    for i in &preview.instances {
        let p = i.position.relative_to(origin);
        let h = (i.scale.max(1.0) * 0.5).max(0.25);
        let at = |dx: f32, dy: f32, dz: f32| p + Vec3::new(dx, dy, dz);
        match i.change {
            PreviewChange::Added => {
                draw.line(at(-h, 0.0, 0.0), at(h, 0.0, 0.0));
                draw.line(at(0.0, 0.0, -h), at(0.0, 0.0, h));
            }
            PreviewChange::Removed => {
                draw.line(at(-h, 0.0, -h), at(h, 0.0, h));
                draw.line(at(-h, 0.0, h), at(h, 0.0, -h));
            }
            PreviewChange::Kept => draw.line(at(0.0, 0.0, 0.0), at(0.0, 2.0 * h, 0.0)),
        }
    }
    draw.lines().len() - before
}
