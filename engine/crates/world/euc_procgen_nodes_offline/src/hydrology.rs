//! Hydrology: where water goes over a whole domain.
//!
//! Flow accumulation is not local: the water at a cell comes from its whole catchment. So
//! `terrain.hydrology@1` is a [`NodeScope::Global`] node: it runs once over the requested
//! region (grown by its readers' margin), and tiled nodes downstream read windows of its
//! result. Its output therefore depends on the region asked for: the edge of the region is
//! where water leaves, and a catchment cut by that edge is smaller than the real one.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::Arc;

use euc_procgen::{
    Field, GenContext, NodeDesc, NodeInputs, NodeOutputs, NodeScope, NodeTypeName, ParamDesc,
    ParamValue, Params, PinData, PinDesc, PinType, ProcError, ProcNode,
};

/// The widest a river may be drawn, in samples of half-width.
pub const MAX_RIVER_HALF_WIDTH_SAMPLES: u32 = 64;

/// A cell waiting in the flood, lowest water level first; equal levels by cell index, so the
/// order never depends on how the heap happens to arrange them.
struct Waiting {
    level: f32,
    cell: u32,
}

impl PartialEq for Waiting {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Waiting {}

impl PartialOrd for Waiting {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Waiting {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed: `BinaryHeap` pops the greatest, and the lowest level must come first.
        other
            .level
            .total_cmp(&self.level)
            .then_with(|| other.cell.cmp(&self.cell))
    }
}

/// What the flood works out for every cell of a `w × h` grid.
pub(crate) struct Drainage {
    /// The water level: the terrain, or the level of the lake that covers it.
    pub level: Vec<f32>,
    /// The cell each cell drains to; `u32::MAX` for a cell on the edge, where water leaves.
    pub receiver: Vec<u32>,
    /// Cells from the edge inward: every cell comes after the cell it drains to.
    pub order: Vec<u32>,
}

const NONE: u32 = u32::MAX;
/// The eight neighbours, sides first.
const AROUND: [(i64, i64); 8] = [
    (-1, 0),
    (1, 0),
    (0, -1),
    (0, 1),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 1),
];

/// Priority flood (Barnes, Lehman and Mulla, 2014): water rises from the edge of the grid
/// inward, lowest level first. A cell reached from a neighbour drains to that neighbour, and
/// its water level is its own height or the neighbour's level if that is higher, which fills
/// every hollow to its spill point and gives every cell a way out.
pub(crate) fn drain(heights: &[f32], w: usize, h: usize) -> Drainage {
    let count = w * h;
    let mut level = heights.to_vec();
    let mut receiver = vec![NONE; count];
    let mut order = Vec::with_capacity(count);
    let mut seen = vec![false; count];
    let mut heap = BinaryHeap::with_capacity(2 * (w + h));
    for z in 0..h {
        for x in 0..w {
            if x == 0 || z == 0 || x + 1 == w || z + 1 == h {
                let cell = z * w + x;
                seen[cell] = true;
                heap.push(Waiting {
                    level: heights[cell],
                    cell: cell as u32,
                });
            }
        }
    }
    while let Some(Waiting { level: here, cell }) = heap.pop() {
        order.push(cell);
        let (x, z) = ((cell as usize % w) as i64, (cell as usize / w) as i64);
        for (dx, dz) in AROUND {
            let (nx, nz) = (x + dx, z + dz);
            if nx < 0 || nz < 0 || nx >= w as i64 || nz >= h as i64 {
                continue;
            }
            let next = nz as usize * w + nx as usize;
            if seen[next] {
                continue;
            }
            seen[next] = true;
            receiver[next] = cell;
            level[next] = if heights[next] > here {
                heights[next]
            } else {
                here
            };
            heap.push(Waiting {
                level: level[next],
                cell: next as u32,
            });
        }
    }
    Drainage {
        level,
        receiver,
        order,
    }
}

/// `terrain.hydrology@1`: lakes, flow accumulation and rivers over the whole domain.
///
/// 1. **Lakes.** Every hollow is filled to its spill point; `surface` is the water level over
///    lakes and the terrain elsewhere, and `lakes` is 1 where the water is deeper than
///    `lake_min_depth_m`.
/// 2. **Flow.** Each cell drains to the neighbour the flood reached it from, and sends its own
///    area (times the optional `rain` mask) plus everything it received. `flow` is that
///    catchment area as a weight (`flow_full_area_m2` gives 1).
/// 3. **Rivers.** A cell whose catchment is at least `river_area_m2` is a river. Its width
///    grows with the square root of the catchment, from `width_m`, up to `max_width_m`;
///    `rivers` is 1 on the centre line falling to 0 at the bank. `height` is the terrain with
///    the channels cut, `depth_m` deep where a river starts and deeper downstream up to
///    `max_depth_m`. Lake beds are not cut.
pub struct Hydrology;

impl ProcNode for Hydrology {
    fn desc(&self) -> NodeDesc {
        let p = |name: &str, value: f64, min: f64, max: f64, unit: &str, help: &str| {
            ParamDesc::new(name, ParamValue::Float(value), help)
                .range(min, max)
                .unit(unit)
        };
        NodeDesc {
            name: NodeTypeName::new("terrain.hydrology", 1).expect("a well-formed name"),
            category: "hydrology".into(),
            inputs: vec![
                PinDesc::new("height", PinType::Heightfield),
                PinDesc::optional("rain", PinType::Mask),
            ],
            outputs: vec![
                PinDesc::new("height", PinType::Heightfield),
                PinDesc::new("surface", PinType::Heightfield),
                PinDesc::new("rivers", PinType::Mask),
                PinDesc::new("lakes", PinType::Mask),
                PinDesc::new("flow", PinType::Mask),
            ],
            params: vec![
                p(
                    "river_area_m2",
                    250_000.0,
                    1.0,
                    1.0e12,
                    "m²",
                    "The catchment a stream needs to count as a river.",
                ),
                p(
                    "width_m",
                    6.0,
                    0.0,
                    1000.0,
                    "m",
                    "Width of a river where it starts.",
                ),
                p(
                    "max_width_m",
                    60.0,
                    0.0,
                    10_000.0,
                    "m",
                    "The widest a river gets downstream.",
                ),
                p(
                    "depth_m",
                    1.5,
                    0.0,
                    100.0,
                    "m",
                    "How deep the channel is cut where a river starts.",
                ),
                p(
                    "max_depth_m",
                    8.0,
                    0.0,
                    1000.0,
                    "m",
                    "The deepest a channel is cut downstream.",
                ),
                p(
                    "lake_min_depth_m",
                    0.5,
                    0.0,
                    1000.0,
                    "m",
                    "Standing water shallower than this is not a lake.",
                ),
                p(
                    "flow_full_area_m2",
                    1_000_000.0,
                    1.0,
                    1.0e12,
                    "m²",
                    "The catchment that gives a flow weight of 1.",
                ),
            ],
        }
    }

    fn scope(&self) -> NodeScope {
        NodeScope::Global
    }

    fn runtime_allowed(&self) -> bool {
        false
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let river_area = params.f64("river_area_m2")?;
        let (width, max_width) = (params.f64("width_m")?, params.f64("max_width_m")?);
        let (depth, max_depth) = (params.f64("depth_m")?, params.f64("max_depth_m")?);
        let lake_min_depth = params.f32("lake_min_depth_m")?;
        let flow_full = params.f64("flow_full_area_m2")?;
        let res = f64::from(ctx.resolution_m);
        let widest = (0.5 * width.max(max_width) / res).ceil();
        if widest > f64::from(MAX_RIVER_HALF_WIDTH_SAMPLES) {
            return Err(ProcError::Param {
                name: "max_width_m".into(),
                reason: format!(
                    "a half-width of {widest} samples at this resolution is over the limit of {MAX_RIVER_HALF_WIDTH_SAMPLES}"
                ),
            });
        }

        let region = ctx.region;
        let (w, h) = (region.w as usize, region.h as usize);
        let terrain = inputs
            .heightfield("height")?
            .crop(region)
            .ok_or_else(|| ProcError::Pin {
                pin: "height".into(),
                reason: "does not cover the region".into(),
            })?;
        let heights = terrain.data();
        let rain = match inputs.get("rain") {
            Some(_) => inputs.mask("rain")?.crop(region),
            None => None,
        };
        let drainage = drain(heights, w, h);

        // Catchment area: from the furthest cells toward the edge, each adds to its receiver.
        // Always in flood order, so the sums are the same on every run.
        let cell_area = res * res;
        let mut area: Vec<f64> = match &rain {
            Some(rain) => rain
                .data()
                .iter()
                .map(|r| f64::from(*r) * cell_area)
                .collect(),
            None => vec![cell_area; w * h],
        };
        for &cell in drainage.order.iter().rev() {
            let to = drainage.receiver[cell as usize];
            if to != NONE {
                area[to as usize] += area[cell as usize];
            }
        }

        // Rivers: stamp each river cell's cross-section; overlapping stamps keep the larger.
        let is_lake = |cell: usize| drainage.level[cell] - heights[cell] > lake_min_depth;
        let mut channel = vec![0.0f32; w * h];
        let mut cut = vec![0.0f32; w * h];
        for (cell, catchment) in area.iter().enumerate() {
            if *catchment < river_area {
                continue;
            }
            let grown = (catchment / river_area).sqrt();
            let half_width = (0.5 * (width * grown).min(max_width.max(width))).max(0.5 * res);
            let deep = (depth * grown).min(max_depth.max(depth)) as f32;
            let reach = (half_width / res).ceil() as i64;
            let (x, z) = ((cell % w) as i64, (cell / w) as i64);
            for dz in -reach..=reach {
                for dx in -reach..=reach {
                    let (nx, nz) = (x + dx, z + dz);
                    if nx < 0 || nz < 0 || nx >= w as i64 || nz >= h as i64 {
                        continue;
                    }
                    let across = ((dx * dx + dz * dz) as f64).sqrt() * res / half_width;
                    let profile = (1.0 - across * across) as f32;
                    if profile <= 0.0 {
                        continue;
                    }
                    let at = nz as usize * w + nx as usize;
                    channel[at] = channel[at].max(profile);
                    cut[at] = cut[at].max(profile * deep);
                }
            }
        }

        let field = |values: Vec<f32>| Field::from_data(region, values);
        let carved: Vec<f32> = (0..w * h)
            .map(|cell| {
                if is_lake(cell) {
                    heights[cell]
                } else {
                    heights[cell] - cut[cell]
                }
            })
            .collect();
        let surface: Vec<f32> = (0..w * h)
            .map(|cell| {
                if is_lake(cell) {
                    drainage.level[cell]
                } else {
                    carved[cell]
                }
            })
            .collect();
        let lakes: Vec<f32> = (0..w * h)
            .map(|cell| if is_lake(cell) { 1.0 } else { 0.0 })
            .collect();
        let flow: Vec<f32> = area
            .iter()
            .map(|a| (a / flow_full).clamp(0.0, 1.0) as f32)
            .collect();
        Ok(NodeOutputs::new()
            .with("height", PinData::Heightfield(Arc::new(field(carved)?)))
            .with("surface", PinData::Heightfield(Arc::new(field(surface)?)))
            .with("rivers", PinData::Mask(Arc::new(field(channel)?)))
            .with("lakes", PinData::Mask(Arc::new(field(lakes)?)))
            .with("flow", PinData::Mask(Arc::new(field(flow)?))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flood_fills_a_hollow_to_its_spill_point_and_drains_every_cell() {
        // A 5 × 5 grid: a rim of 5, a hollow of 1 in the middle, and one gap of 3 in the rim.
        #[rustfmt::skip]
        let heights = [
            9.0, 9.0, 9.0, 9.0, 9.0,
            9.0, 5.0, 5.0, 5.0, 9.0,
            9.0, 5.0, 1.0, 5.0, 3.0,
            9.0, 5.0, 5.0, 5.0, 9.0,
            9.0, 9.0, 9.0, 9.0, 9.0,
        ];
        let drainage = drain(&heights, 5, 5);
        // The hollow fills to the lowest way out: the inner rim at 5 (the gap at 3 is beyond it).
        assert_eq!(drainage.level[12], 5.0);
        assert_eq!(drainage.level[13], 5.0);
        assert_eq!(drainage.level[14], 3.0);
        // Every cell is visited once, after the cell it drains to, and reaches the edge.
        assert_eq!(drainage.order.len(), 25);
        let mut position = [0usize; 25];
        for (at, cell) in drainage.order.iter().enumerate() {
            position[*cell as usize] = at;
        }
        for cell in 0..25 {
            let to = drainage.receiver[cell];
            let on_edge = cell % 5 == 0 || cell % 5 == 4 || cell / 5 == 0 || cell / 5 == 4;
            assert_eq!(to == NONE, on_edge, "cell {cell}");
            if to != NONE {
                assert!(position[to as usize] < position[cell], "cell {cell}");
                assert!(
                    drainage.level[to as usize] <= drainage.level[cell],
                    "cell {cell} drains uphill"
                );
            }
        }
        // The hollow drains out through the gap: follow the middle cell to the edge.
        let mut at = 12;
        while drainage.receiver[at] != NONE {
            at = drainage.receiver[at] as usize;
        }
        assert_eq!(at, 14);
        assert_eq!(drainage.receiver[13], 14);
    }
}
