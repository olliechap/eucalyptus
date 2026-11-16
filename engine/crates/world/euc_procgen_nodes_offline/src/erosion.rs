//! Erosion: the CPU reference implementations.
//!
//! Both nodes are explicit grid simulations: every iteration computes each cell's new state
//! from the old state of the cells around it, in a fixed order, with only `+ − × ÷` and
//! `sqrt`. That makes them bit-exact on every machine, independent of thread count, and
//! local: after `n` iterations a cell depends only on cells within `n` times the stencil
//! radius. So the halo is exact, and a tile eroded with its halo is the same, to the bit, as
//! the same cells of a whole world eroded at once. A GPU version (module spec, evolution v2)
//! must reproduce these.
//!
//! The simulation runs over the region grown by the halo. Cells at the edge of that buffer
//! read a copy of themselves for the neighbours they lack, which is wrong, and the error
//! moves inward by one stencil radius per iteration; it stops just short of the region.

use std::sync::Arc;

use euc_procgen::{
    Field, GenContext, GridRect, NodeDesc, NodeInputs, NodeOutputs, NodeTypeName, ParamDesc,
    ParamValue, Params, PinData, PinDesc, PinType, ProcError, ProcNode,
};

fn name(name: &str) -> NodeTypeName {
    NodeTypeName::new(name, 1).expect("node names here are well formed")
}

/// A row-major buffer over a rectangle, read with the edge repeated outward.
struct Grid {
    w: usize,
    h: usize,
    data: Vec<f32>,
}

impl Grid {
    fn new(w: usize, h: usize, fill: f32) -> Self {
        Self {
            w,
            h,
            data: vec![fill; w * h],
        }
    }

    fn from_field(field: &Field, rect: GridRect) -> Self {
        let mut grid = Self::new(rect.w as usize, rect.h as usize, 0.0);
        let mut at = 0;
        for z in rect.z..rect.z + i64::from(rect.h) {
            for x in rect.x..rect.x + i64::from(rect.w) {
                grid.data[at] = field.at(x, z);
                at += 1;
            }
        }
        grid
    }

    /// The value at `(x, z)`, with coordinates outside the buffer held to its edge.
    #[inline]
    fn get(&self, x: isize, z: isize) -> f32 {
        let x = x.clamp(0, self.w as isize - 1) as usize;
        let z = z.clamp(0, self.h as isize - 1) as usize;
        self.data[z * self.w + x]
    }

    /// The part of the buffer `margin` cells in from every edge, as a field over `rect`.
    fn crop(&self, margin: usize, rect: GridRect) -> Field {
        let mut out = Field::new(rect, 0.0);
        let width = rect.w as usize;
        for row in 0..rect.h as usize {
            let from = (row + margin) * self.w + margin;
            out.data_mut()[row * width..(row + 1) * width]
                .copy_from_slice(&self.data[from..from + width]);
        }
        out
    }
}

fn height_output(field: Field) -> PinData {
    PinData::Heightfield(Arc::new(field))
}

/// `terrain.erode_thermal@1`: loose material slides until no slope is steeper than the talus
/// angle.
///
/// Each iteration, for every pair of side-by-side cells whose height difference is more than
/// the talus angle allows over one sample, `rate / 4` of the excess moves from the higher to
/// the lower. What leaves one cell arrives in the other, so material is conserved. The halo
/// is one sample per iteration.
pub struct ThermalErosion;

impl ProcNode for ThermalErosion {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: name("terrain.erode_thermal"),
            category: "erosion".into(),
            inputs: vec![PinDesc::new("height", PinType::Heightfield)],
            outputs: vec![PinDesc::new("height", PinType::Heightfield)],
            params: vec![
                ParamDesc::new(
                    "iterations",
                    ParamValue::Int(32),
                    "How many times material slides one sample; also the halo in samples.",
                )
                .range(1.0, 1024.0),
                ParamDesc::new(
                    "talus_deg",
                    ParamValue::Float(35.0),
                    "The steepest slope that holds; steeper ground slides.",
                )
                .range(0.0, 89.0)
                .unit("°"),
                ParamDesc::new(
                    "rate",
                    ParamValue::Float(0.5),
                    "How much of the excess moves each iteration.",
                )
                .range(0.0, 1.0),
            ],
        }
    }

    fn halo_samples(&self, params: &Params) -> u32 {
        params.i64("iterations").unwrap_or(0).max(0) as u32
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
        let iterations = params.i64("iterations")? as usize;
        let talus = euc_math::det::sin(params.f32("talus_deg")?.to_radians())
            / euc_math::det::cos(params.f32("talus_deg")?.to_radians())
            * ctx.resolution_m;
        let k = params.f32("rate")? * 0.25;
        let padded = ctx.region.expand(iterations as u32);
        let mut grid = Grid::from_field(inputs.heightfield("height")?, padded);
        let mut next = Grid::new(grid.w, grid.h, 0.0);
        // What a cell gains from one neighbour: negative when it is the higher of the two.
        // From the neighbour's side the difference is the exact negative, so the two agree.
        let gain = |here: f32, there: f32| -> f32 {
            let diff = there - here;
            if diff > talus {
                k * (diff - talus)
            } else if diff < -talus {
                k * (diff + talus)
            } else {
                0.0
            }
        };
        for _ in 0..iterations {
            for z in 0..grid.h as isize {
                for x in 0..grid.w as isize {
                    let here = grid.get(x, z);
                    let moved = gain(here, grid.get(x - 1, z))
                        + gain(here, grid.get(x + 1, z))
                        + gain(here, grid.get(x, z - 1))
                        + gain(here, grid.get(x, z + 1));
                    // Nothing moved: keep the value's exact bits (−0 + 0 would become +0).
                    next.data[z as usize * grid.w + x as usize] =
                        if moved == 0.0 { here } else { here + moved };
                }
            }
            std::mem::swap(&mut grid, &mut next);
        }
        Ok(NodeOutputs::new().with("height", height_output(grid.crop(iterations, ctx.region))))
    }
}

/// Cells of influence per hydraulic iteration: fluxes read heights one cell away, water and
/// discharge read fluxes one cell away, and sediment arrives from one cell away.
pub const HYDRAULIC_STENCIL: u32 = 3;

/// `terrain.erode_hydraulic@1`: rain runs downhill, picks up soil where it runs fast and drops
/// it where it slows (the virtual pipe model of Mei, Decaudin and Hu, 2007).
///
/// Every cell holds terrain height, water depth and suspended sediment, and four outflow
/// fluxes to its side neighbours. One iteration: rain adds water; the fluxes grow with the
/// water-surface drop to each neighbour and are scaled back so a cell never gives more water
/// than it has; water moves; the discharge (speed times depth) and the local tilt set how much
/// sediment the water can carry, so a thin film carries almost nothing and a stream a lot; the bed erodes or sediment settles toward that capacity; sediment moves
/// with the water, in proportion to the water that moves, so none is lost; some water
/// evaporates.
///
/// Outputs: the eroded `height`; `sediment`, the net rise of the bed where material settled,
/// as a weight (`mask_scale_m` of rise gives 1); and `flow`, the discharge (speed times depth)
/// averaged over the run, as a weight (`flow_scale` gives 1); and `suspended`, the soil still
/// in the water when the run ends, in metres of bed, so that `height + suspended` adds up to
/// the input everywhere soil could not leave.
/// An optional `rain` mask scales the rain per cell. The halo is three samples per iteration.
pub struct HydraulicErosion;

impl ProcNode for HydraulicErosion {
    fn desc(&self) -> NodeDesc {
        let p = |name: &str, value: f64, min: f64, max: f64, help: &str| {
            ParamDesc::new(name, ParamValue::Float(value), help).range(min, max)
        };
        NodeDesc {
            name: name("terrain.erode_hydraulic"),
            category: "erosion".into(),
            inputs: vec![
                PinDesc::new("height", PinType::Heightfield),
                PinDesc::optional("rain", PinType::Mask),
            ],
            outputs: vec![
                PinDesc::new("height", PinType::Heightfield),
                PinDesc::new("sediment", PinType::Mask),
                PinDesc::new("flow", PinType::Mask),
                PinDesc::new("suspended", PinType::Heightfield),
            ],
            params: vec![
                ParamDesc::new("iterations", ParamValue::Int(48), "Simulation steps; the halo is three samples for each.").range(1.0, 512.0),
                p("time_step", 0.05, 0.001, 1.0, "Simulated seconds per iteration. Smaller is steadier and erodes less per step.").unit("s"),
                p("rain", 0.02, 0.0, 10.0, "Water added everywhere each second, as depth.").unit("m/s"),
                p("evaporation", 0.05, 0.0, 10.0, "Share of the water lost each second."),
                p("capacity", 1.0, 0.0, 1.0e4, "How much sediment a given discharge on a given tilt can carry."),
                p("erosion", 0.3, 0.0, 1.0, "How quickly the bed gives soil to water that can carry more."),
                p("deposition", 0.3, 0.0, 1.0, "How quickly sediment settles from water carrying too much."),
                p("min_tilt", 0.01, 0.0, 1.0, "The least tilt used for capacity, so flat water still carries a little."),
                p("max_step_m", 0.25, 0.0, 100.0, "The most the bed may rise or fall in one iteration.").unit("m"),
                p("mask_scale_m", 1.0, 0.001, 1000.0, "Bed rise that gives a sediment weight of 1.").unit("m"),
                p("flow_scale", 0.05, 0.000_001, 1000.0, "Average discharge that gives a flow weight of 1.").unit("m²/s"),
            ],
        }
    }

    fn halo_samples(&self, params: &Params) -> u32 {
        params.i64("iterations").unwrap_or(0).max(0) as u32 * HYDRAULIC_STENCIL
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
        let iterations = params.i64("iterations")? as usize;
        let dt = params.f32("time_step")?;
        let rain = params.f32("rain")?;
        let evaporation = (1.0 - params.f32("evaporation")? * dt).max(0.0);
        let capacity = params.f32("capacity")?;
        let (erosion, deposition) = (params.f32("erosion")?, params.f32("deposition")?);
        let min_tilt = params.f32("min_tilt")?;
        let max_step = params.f32("max_step_m")?;
        let mask_scale = params.f32("mask_scale_m")?;
        let flow_scale = params.f32("flow_scale")?;

        const GRAVITY: f32 = 9.81;
        let cell = ctx.resolution_m;
        let area = cell * cell;
        // Pipes as wide as a cell: the flux gained per metre of surface drop per step.
        let flux_gain = dt * area * GRAVITY / cell;

        let margin = iterations * HYDRAULIC_STENCIL as usize;
        let padded = ctx.region.expand(margin as u32);
        let (w, h) = (padded.w as usize, padded.h as usize);
        let original = Grid::from_field(inputs.heightfield("height")?, padded);
        let rain_scale = match inputs.get("rain") {
            Some(_) => Some(Grid::from_field(inputs.mask("rain")?, padded)),
            None => None,
        };

        let mut bed = Grid::new(w, h, 0.0);
        bed.data.copy_from_slice(&original.data);
        let mut water = Grid::new(w, h, 0.0);
        let mut sediment = Grid::new(w, h, 0.0);
        // Outflow to the −x, +x, −z and +z neighbours.
        let mut flux = [
            Grid::new(w, h, 0.0),
            Grid::new(w, h, 0.0),
            Grid::new(w, h, 0.0),
            Grid::new(w, h, 0.0),
        ];
        let mut water_after = Grid::new(w, h, 0.0);
        let mut carried = Grid::new(w, h, 0.0);
        let mut bed_after = Grid::new(w, h, 0.0);
        let mut discharge = Grid::new(w, h, 0.0);
        let mut discharge_now = Grid::new(w, h, 0.0);
        const SIDES: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

        for _ in 0..iterations {
            // 1. Rain.
            for at in 0..w * h {
                let scale = rain_scale.as_ref().map_or(1.0, |grid| grid.data[at]);
                water.data[at] += rain * scale * dt;
            }
            // 2. Outflow: grows with the drop of the water surface, never more than the cell holds.
            for z in 0..h as isize {
                for x in 0..w as isize {
                    let at = z as usize * w + x as usize;
                    let surface = bed.data[at] + water.data[at];
                    let mut out = [0.0f32; 4];
                    for (side, (dx, dz)) in SIDES.iter().enumerate() {
                        let other = bed.get(x + dx, z + dz) + water.get(x + dx, z + dz);
                        out[side] = (flux[side].data[at] + flux_gain * (surface - other)).max(0.0);
                    }
                    let total = out[0] + out[1] + out[2] + out[3];
                    let held = water.data[at] * area;
                    let scale = if total * dt > held {
                        held / (total * dt)
                    } else {
                        1.0
                    };
                    for side in 0..4 {
                        flux[side].data[at] = out[side] * scale;
                    }
                }
            }
            // 3. Water moves; 4. its velocity from the flux through the cell.
            for z in 0..h as isize {
                for x in 0..w as isize {
                    let at = z as usize * w + x as usize;
                    // What each neighbour sends this way, and what leaves. At the buffer's edge
                    // the missing neighbour is this cell itself, which sends nothing this way.
                    let from_left = if x > 0 { flux[1].get(x - 1, z) } else { 0.0 };
                    let from_right = if x + 1 < w as isize {
                        flux[0].get(x + 1, z)
                    } else {
                        0.0
                    };
                    let from_up = if z > 0 { flux[3].get(x, z - 1) } else { 0.0 };
                    let from_down = if z + 1 < h as isize {
                        flux[2].get(x, z + 1)
                    } else {
                        0.0
                    };
                    let (to_left, to_right) = (flux[0].data[at], flux[1].data[at]);
                    let (to_up, to_down) = (flux[2].data[at], flux[3].data[at]);
                    let inflow = from_left + from_right + from_up + from_down;
                    let outflow = to_left + to_right + to_up + to_down;
                    let before = water.data[at];
                    let after = (before + dt * (inflow - outflow) / area).max(0.0);
                    water_after.data[at] = after;
                    let mean = 0.5 * (before + after);
                    let (vx, vz) = if mean > 1.0e-6 {
                        (
                            0.5 * (from_left - to_left + to_right - from_right) / (cell * mean),
                            0.5 * (from_up - to_up + to_down - from_down) / (cell * mean),
                        )
                    } else {
                        (0.0, 0.0)
                    };
                    let through = (vx * vx + vz * vz).sqrt() * mean;
                    discharge_now.data[at] = through;
                    discharge.data[at] += through;
                }
            }
            // 5. Erode or deposit toward what the water can carry.
            for z in 0..h as isize {
                for x in 0..w as isize {
                    let at = z as usize * w + x as usize;
                    let gx = (bed.get(x + 1, z) - bed.get(x - 1, z)) / (2.0 * cell);
                    let gz = (bed.get(x, z + 1) - bed.get(x, z - 1)) / (2.0 * cell);
                    let slope = gx * gx + gz * gz;
                    let tilt = (slope / (1.0 + slope)).sqrt().max(min_tilt);
                    let can_carry = capacity * tilt * discharge_now.data[at];
                    let has = sediment.data[at];
                    // Positive: the bed gives soil. Negative: sediment settles.
                    let change = if can_carry > has {
                        (erosion * (can_carry - has)).min(max_step)
                    } else {
                        (deposition * (can_carry - has)).max(-max_step)
                    };
                    bed_after.data[at] = bed.data[at] - change;
                    carried.data[at] = has + change;
                }
            }
            // 6. Sediment rides the water: the share of a cell's water that leaves through each
            // pipe takes the same share of its sediment along. What one cell loses its
            // neighbours gain, so soil is conserved, and it gathers where water gathers.
            // 7. Evaporation.
            let share = |x: isize, z: isize, side: usize| -> f32 {
                let at = z as usize * w + x as usize;
                let held = water.data[at] * area;
                if held > 0.0 {
                    (flux[side].data[at] * dt / held).min(1.0)
                } else {
                    0.0
                }
            };
            for z in 0..h as isize {
                for x in 0..w as isize {
                    let at = z as usize * w + x as usize;
                    let leaves =
                        (share(x, z, 0) + share(x, z, 1) + share(x, z, 2) + share(x, z, 3))
                            .min(1.0);
                    let mut arrives = 0.0;
                    if x > 0 {
                        arrives += carried.get(x - 1, z) * share(x - 1, z, 1);
                    }
                    if x + 1 < w as isize {
                        arrives += carried.get(x + 1, z) * share(x + 1, z, 0);
                    }
                    if z > 0 {
                        arrives += carried.get(x, z - 1) * share(x, z - 1, 3);
                    }
                    if z + 1 < h as isize {
                        arrives += carried.get(x, z + 1) * share(x, z + 1, 2);
                    }
                    sediment.data[at] = carried.data[at] * (1.0 - leaves) + arrives;
                }
            }
            for at in 0..w * h {
                water.data[at] = water_after.data[at] * evaporation;
            }
            std::mem::swap(&mut bed, &mut bed_after);
        }

        let settled = Field::from_fn(ctx.region, |x, z| {
            let (gx, gz) = ((x - padded.x) as isize, (z - padded.z) as isize);
            ((bed.get(gx, gz) - original.get(gx, gz)) / mask_scale).clamp(0.0, 1.0)
        });
        let per_step = 1.0 / iterations as f32;
        let flow = Field::from_fn(ctx.region, |x, z| {
            let (gx, gz) = ((x - padded.x) as isize, (z - padded.z) as isize);
            (discharge.get(gx, gz) * per_step / flow_scale).clamp(0.0, 1.0)
        });
        Ok(NodeOutputs::new()
            .with("height", height_output(bed.crop(margin, ctx.region)))
            .with("sediment", PinData::Mask(Arc::new(settled)))
            .with("flow", PinData::Mask(Arc::new(flow)))
            .with(
                "suspended",
                height_output(sediment.crop(margin, ctx.region)),
            ))
    }
}
