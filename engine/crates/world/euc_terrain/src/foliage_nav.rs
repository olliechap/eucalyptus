//! What trees and rocks block, as plain numbers for the navmesh builder (TERR-45, feature
//! `physics`). The shapes are the ones physics has, so nobody says twice how thick a trunk is.
//! Terrain and navigation never name each other: the caller copies each footprint into an
//! obstacle of the bake, as it copies a [`crate::TerrainNavGrid`].

use euc_math::{det, DVec3, Vec3, WorldPos};
use euc_world::{CellId, GridDesc};

use crate::{FoliageColliders, FoliageInstance, FoliageShape};

/// Who the footprints are for: the step and height of the agent that the bake is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageNavAgent {
    pub step_m: f32,
    pub height_m: f32,
}

/// What one solid instance blocks, for the navmesh builder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageFootprint {
    /// The instance's place in its cell's list ([`crate::FoliageInstanceId::index`]).
    pub index: u32,
    /// The middle of the outline, at the lowest point of the solid part.
    pub base: WorldPos,
    pub outline: FootprintOutline,
    /// From `base` to the top.
    pub height_m: f32,
}

/// The ground a [`FoliageFootprint`] covers, seen from above.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FootprintOutline {
    Round {
        radius_m: f32,
    },
    /// Turned about up; its own x axis points along `(cos yaw, 0, -sin yaw)`.
    Box {
        half_x_m: f32,
        half_z_m: f32,
        yaw_rad: f32,
    },
}

/// A solid part from the instance's foot: the outline's middle on x and z, its base and its top.
struct Part {
    middle: (f32, f32),
    base: f32,
    top: f32,
    outline: FootprintOutline,
}

/// The sine of 80 degrees: an axis steeper than that says little about the turn.
const STEEP: f32 = 0.984_807_8;

fn part(shape: &FoliageShape, tree: &FoliageInstance, agent: &FoliageNavAgent) -> Part {
    let (scale, turn) = (tree.scale(), tree.rotation());
    match shape {
        FoliageShape::Trunk { radius_m, height_m } => {
            let radius = radius_m * scale;
            let length = (height_m - radius_m) * scale;
            let axis = turn.rotate(Vec3::Y);
            let aside = (axis.x * axis.x + axis.z * axis.z).sqrt();
            // Up to where the last of the trunk's underside passes the agent's head.
            let head = agent.height_m + radius * aside;
            let cut = if axis.y * length > head {
                head / axis.y
            } else {
                length
            };
            let end = axis * length;
            Part {
                middle: (axis.x * cut / 2.0, axis.z * cut / 2.0),
                base: end.y.min(0.0) - radius,
                top: end.y.max(0.0) + radius,
                outline: FootprintOutline::Round {
                    radius_m: radius + aside * cut / 2.0,
                },
            }
        }
        FoliageShape::Ball { radius_m, middle_m } => {
            let radius = radius_m * scale;
            let middle = turn.rotate(Vec3::new(0.0, middle_m * scale, 0.0));
            Part {
                middle: (middle.x, middle.z),
                base: middle.y - radius,
                top: middle.y + radius,
                outline: FootprintOutline::Round { radius_m: radius },
            }
        }
        FoliageShape::Hull(hull) => {
            let mut along = turn.rotate(Vec3::X);
            if along.y.abs() > STEEP {
                along = turn.rotate(Vec3::Z);
            }
            let yaw_rad = det::atan2(-along.z, along.x);
            let (sin, cos) = (det::sin(yaw_rad), det::cos(yaw_rad));
            let mut lo = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
            let mut hi = -lo;
            for p in &hull.vertices {
                let p = turn.rotate(Vec3::new(p[0], p[1], p[2]) * scale);
                // In the box's own axes.
                let p = Vec3::new(p.x * cos - p.z * sin, p.y, p.x * sin + p.z * cos);
                lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            }
            let (x, z) = ((lo.x + hi.x) / 2.0, (lo.z + hi.z) / 2.0);
            Part {
                middle: (x * cos + z * sin, z * cos - x * sin),
                base: lo.y,
                top: hi.y,
                outline: FootprintOutline::Box {
                    half_x_m: (hi.x - lo.x) / 2.0,
                    half_z_m: (hi.z - lo.z) / 2.0,
                    yaw_rad,
                },
            }
        }
    }
}

impl FoliageColliders {
    /// What `trees` of `cell` block, in the order given. Types without a shape block nothing,
    /// and neither does what the agent steps over.
    ///
    /// `trees` is `(0..).zip(&data.instances)` in a cook, and
    /// [`FoliageInstances::live`](crate::FoliageInstances::live) in a running game.
    pub fn footprints<'a>(
        &self,
        grid: &GridDesc,
        cell: CellId,
        trees: impl IntoIterator<Item = (u32, &'a FoliageInstance)>,
        agent: &FoliageNavAgent,
    ) -> Vec<FoliageFootprint> {
        let origin = cell.bounds(grid).center().0;
        let mut out = Vec::new();
        for (index, tree) in trees {
            let Some(shape) = self.shape(tree.type_index) else {
                continue;
            };
            let part = part(shape, tree, agent);
            if part.top <= agent.step_m || part.base > agent.height_m {
                continue;
            }
            let foot = tree.position();
            out.push(FoliageFootprint {
                index,
                base: WorldPos(DVec3::new(
                    origin.x + f64::from(foot.x + part.middle.0),
                    f64::from(foot.y + part.base),
                    origin.z + f64::from(foot.z + part.middle.1),
                )),
                outline: part.outline,
                height_m: part.top - part.base,
            });
        }
        out
    }
}
