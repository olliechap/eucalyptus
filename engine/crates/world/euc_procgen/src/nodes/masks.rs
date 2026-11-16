//! Masks measured from the shape of a field: slope, curvature and distance.

use euc_math::det;

use super::{choice, field_output, type_name};
use crate::{
    Field, GenContext, NodeDesc, NodeInputs, NodeOutputs, ParamDesc, ParamValue, Params, PinDesc,
    PinType, ProcError, ProcNode,
};

/// `mask.slope@1`: how steep the terrain is.
///
/// The gradient is the central difference over one sample each way. The mask is 0 where the
/// slope is at most `min_deg`, 1 where it is at least `max_deg`, and linear in the angle
/// between; equal angles make a step.
pub struct Slope;

impl ProcNode for Slope {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("mask.slope", 1),
            category: "mask".into(),
            inputs: vec![PinDesc::new("height", PinType::Heightfield)],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![
                ParamDesc::new(
                    "min_deg",
                    ParamValue::Float(20.0),
                    "Slopes at or below this give 0.",
                )
                .range(0.0, 90.0)
                .unit("°"),
                ParamDesc::new(
                    "max_deg",
                    ParamValue::Float(40.0),
                    "Slopes at or above this give 1.",
                )
                .range(0.0, 90.0)
                .unit("°"),
            ],
        }
    }

    fn halo_samples(&self, _params: &Params) -> u32 {
        1
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let input = inputs.heightfield("height")?;
        let (min_deg, max_deg) = (params.f32("min_deg")?, params.f32("max_deg")?);
        if max_deg < min_deg {
            return Err(ProcError::Param {
                name: "max_deg".into(),
                reason: format!("{max_deg} is below min_deg, {min_deg}"),
            });
        }
        let run = 2.0 * ctx.resolution_m;
        let field = Field::from_fn(ctx.region, |x, z| {
            let gx = (input.at(x + 1, z) - input.at(x - 1, z)) / run;
            let gz = (input.at(x, z + 1) - input.at(x, z - 1)) / run;
            let degrees = det::atan2((gx * gx + gz * gz).sqrt(), 1.0).to_degrees();
            if max_deg == min_deg {
                if degrees >= min_deg {
                    1.0
                } else {
                    0.0
                }
            } else {
                ((degrees - min_deg) / (max_deg - min_deg)).clamp(0.0, 1.0)
            }
        });
        Ok(field_output(true, field))
    }
}

const CURVATURE_MODES: [&str; 3] = ["convex", "concave", "signed"];

/// `mask.curvature@1`: ridges and valleys.
///
/// The curvature is the Laplacian of the height over the four neighbours, in 1/m: positive in
/// a hollow, negative on a crest. Times `scale_m` it becomes a weight: `convex` is 1 on sharp
/// crests and 0 elsewhere, `concave` is 1 in sharp hollows, and `signed` is 0.5 on flat
/// ground, rising to 1 on crests and falling to 0 in hollows.
pub struct Curvature;

impl ProcNode for Curvature {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("mask.curvature", 1),
            category: "mask".into(),
            inputs: vec![PinDesc::new("height", PinType::Heightfield)],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![
                ParamDesc::new("mode", ParamValue::Text("convex".into()), "What to select: convex (crests), concave (hollows) or signed (both, flat is 0.5)."),
                ParamDesc::new("scale_m", ParamValue::Float(10.0), "A bend of one over this many metres gives a full weight.").range(0.0, 1.0e6).unit("m"),
            ],
        }
    }

    fn halo_samples(&self, _params: &Params) -> u32 {
        1
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let input = inputs.heightfield("height")?;
        let mode = choice("mode", params.text("mode")?, &CURVATURE_MODES)?;
        let scale = params.f32("scale_m")? / (ctx.resolution_m * ctx.resolution_m);
        let field = Field::from_fn(ctx.region, |x, z| {
            let around =
                input.at(x - 1, z) + input.at(x + 1, z) + input.at(x, z - 1) + input.at(x, z + 1);
            let bend = (around - 4.0 * input.at(x, z)) * scale;
            match mode {
                0 => (-bend).clamp(0.0, 1.0),
                1 => bend.clamp(0.0, 1.0),
                _ => 0.5 - 0.5 * bend.clamp(-1.0, 1.0),
            }
        });
        Ok(field_output(true, field))
    }
}

/// The furthest `mask.distance@1` looks, in samples.
pub const MAX_DISTANCE_SAMPLES: u32 = 2048;

/// `mask.distance@1`: falloff with distance from where a mask is set.
///
/// A sample is "set" where the input is at least `threshold`. The output is 1 on a set
/// sample and falls in a straight line to 0 at `max_distance_m` from the nearest one, by the
/// exact Euclidean distance between sample centres. `invert` gives 0 on set samples rising to
/// 1 at the full distance. The halo is `max_distance_m`.
pub struct Distance;

impl Distance {
    fn reach(params: &Params, resolution_m: f32) -> Result<u32, ProcError> {
        // The same arithmetic the compiler uses for the halo, so the reach never exceeds it.
        let samples = (f64::from(params.f32("max_distance_m")?) / f64::from(resolution_m)).ceil();
        if samples > f64::from(MAX_DISTANCE_SAMPLES) {
            return Err(ProcError::Param {
                name: "max_distance_m".into(),
                reason: format!(
                    "{samples} samples at this resolution is over the limit of {MAX_DISTANCE_SAMPLES}"
                ),
            });
        }
        Ok(samples as u32)
    }
}

impl ProcNode for Distance {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("mask.distance", 1),
            category: "mask".into(),
            inputs: vec![PinDesc::new("mask", PinType::Mask)],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![
                ParamDesc::new(
                    "threshold",
                    ParamValue::Float(0.5),
                    "Input at or above this counts as set.",
                )
                .range(-1.0e9, 1.0e9),
                ParamDesc::new(
                    "max_distance_m",
                    ParamValue::Float(64.0),
                    "Where the falloff reaches its end.",
                )
                .range(0.001, 1.0e5)
                .unit("m"),
                ParamDesc::new(
                    "invert",
                    ParamValue::Bool(false),
                    "0 on set samples rising to 1, not 1 falling to 0.",
                ),
            ],
        }
    }

    fn halo_m(&self, params: &Params) -> f32 {
        params.f32("max_distance_m").unwrap_or(0.0)
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let input = inputs.mask("mask")?;
        let threshold = params.f32("threshold")?;
        let max_m = params.f32("max_distance_m")?;
        let invert = params.bool("invert")?;
        let reach = i64::from(Self::reach(params, ctx.resolution_m)?);

        // Pass 1, along x: for every sample of the region's columns and the rows within reach,
        // the squared distance in samples to the nearest set sample of its row. Whole numbers,
        // so the result is exact and the same for any tiling.
        const FAR: i64 = i64::MAX / 4;
        let region = ctx.region;
        let rows = region.expand(reach as u32);
        let rows = crate::GridRect::new(region.x, rows.z, region.w, rows.h);
        let width = region.w as usize;
        let mut along: Vec<i64> = vec![FAR; rows.sample_count() as usize];
        for (row, z) in (rows.z..rows.z + i64::from(rows.h)).enumerate() {
            let line = &mut along[row * width..(row + 1) * width];
            // Sweep right, then left, over the row and its reach on both sides.
            let mut last: Option<i64> = None;
            for x in region.x - reach..region.x + i64::from(region.w) {
                if input.at(x, z) >= threshold {
                    last = Some(x);
                }
                if x >= region.x
                    && let Some(set) = last
                {
                    line[(x - region.x) as usize] = (x - set) * (x - set);
                }
            }
            let mut last: Option<i64> = None;
            for x in (region.x..region.x + i64::from(region.w) + reach).rev() {
                if input.at(x, z) >= threshold {
                    last = Some(x);
                }
                if x < region.x + i64::from(region.w)
                    && let Some(set) = last
                {
                    let slot = &mut line[(x - region.x) as usize];
                    *slot = (*slot).min((set - x) * (set - x));
                }
            }
        }

        // Pass 2, along z: the least of row distance squared plus the row's own.
        let field = Field::from_fn(region, |x, z| {
            let column = (x - region.x) as usize;
            let mut best = FAR;
            for dz in -reach..=reach {
                let row = (z + dz - rows.z) as usize;
                best = best.min(along[row * width + column] + dz * dz);
            }
            let metres = ((best as f64).sqrt() * f64::from(ctx.resolution_m)) as f32;
            let near = 1.0 - (metres.min(max_m) / max_m);
            if invert {
                1.0 - near
            } else {
                near
            }
        });
        Ok(field_output(true, field))
    }
}
