//! A cell's colliders by physics region.
//!
//! A static batch goes into the one region that holds its origin, and reaches no further past
//! it than the seam margin. A cell's parts are grouped by the region each one's middle is in,
//! and each group is a batch of its own. For most leaf cells that is one group: a leaf cell lies
//! in one region, and only a collider that hangs over the region's edge can have its middle in
//! the next. A cell of a higher level can lie over several regions.
//!
//! Each batch is measured from its region's origin. Physics copies a batch that reaches over an
//! edge into the regions there, and takes a batch only within `WorldPos::MAX_LOCAL_RANGE` of each
//! region's origin, so regions are at most [`MAX_REGION_M`] wide: the origins of two that meet
//! at a corner are then within that range of each other.

use std::collections::BTreeMap;

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{RegionGrid, RegionId};
use euc_physics_format::{read_header, PartShape, StaticBatchData, StaticBatchPart};

/// The widest region streamed colliders go into: `WorldPos::MAX_LOCAL_RANGE` over the square root
/// of two, in whole metres.
pub const MAX_REGION_M: f64 = 2_896.0;

/// `data` as one batch per region of `regions` that its parts' middles are in, ascending by
/// region.
pub(crate) fn by_region(
    data: StaticBatchData,
    regions: &RegionGrid,
) -> Result<Vec<StaticBatchData>, String> {
    if regions.size_m > MAX_REGION_M {
        return Err(format!(
            "physics regions of {} m are too wide for streamed colliders; the most is \
             {MAX_REGION_M} m",
            regions.size_m
        ));
    }
    let centres = data
        .shapes
        .iter()
        .enumerate()
        .map(|(i, bytes)| {
            let header = read_header(bytes).map_err(|err| format!("shape {i}: {err}"))?;
            let [min, max] = [header.aabb_min, header.aabb_max].map(|[x, y, z]| Vec3::new(x, y, z));
            Ok((min + max) * 0.5)
        })
        .collect::<Result<Vec<Vec3>, String>>()?;
    let origin = data.origin;
    let region_of = |part: &StaticBatchPart| -> Result<RegionId, String> {
        // A primitive's middle is its own origin; a cooked shape's is its box's.
        let centre = match part.shape {
            PartShape::Cooked(i) => *centres
                .get(i as usize)
                .ok_or_else(|| format!("a part names shape {i} of {}", centres.len()))?,
            _ => Vec3::ZERO,
        };
        let [x, y, z, w] = part.rotation;
        let turned = Quat { x, y, z, w }.rotate(centre);
        let at = |axis: usize, turned: f32| {
            origin[axis] + f64::from(part.translation[axis]) + f64::from(turned)
        };
        Ok(regions.region_of(pos([at(0, turned.x), at(1, turned.y), at(2, turned.z)])))
    };
    let mut groups: BTreeMap<RegionId, Vec<StaticBatchPart>> = BTreeMap::new();
    for part in &data.parts {
        groups.entry(region_of(part)?).or_default().push(*part);
    }
    Ok(groups
        .into_iter()
        .map(|(region, mut parts)| {
            let to = regions.origin(region).0;
            let to = [to.x, to.y, to.z];
            for part in &mut parts {
                for (axis, to) in to.iter().enumerate() {
                    let at = origin[axis] + f64::from(part.translation[axis]);
                    part.translation[axis] = (at - to) as f32;
                }
            }
            // A batch keeps only the shapes its parts name.
            StaticBatchData {
                origin: to,
                shapes: data.shapes.clone(),
                parts,
            }
        })
        .collect())
}

fn pos([x, y, z]: [f64; 3]) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}
