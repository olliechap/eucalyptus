//! Noise nodes over `euc_math::Noise`.

use euc_math::Vec2;

use super::{choice, field_output, field_pin, type_name};
use crate::{
    Field, GenContext, GridRect, NodeDesc, NodeInputs, NodeOutputs, ParamDesc, ParamValue, Params,
    PinDesc, ProcError, ProcNode,
};

const BASES: [&str; 3] = ["perlin", "simplex", "value"];
const FRACTALS: [&str; 3] = ["fbm", "ridged", "billow"];

/// `terrain.noise@1` and `mask.noise@1`: fractal noise as a height field or a mask.
///
/// Each octave is a field of `euc_math::Noise` under its own key, sampled at the world
/// position times the octave's frequency. The sum is divided by the total amplitude, so the
/// noise value `n` stays in −1 to 1; a height is `offset_m + amplitude_m · n`, a mask is
/// `0.5 + 0.5 · n · contrast + bias` clamped to 0 to 1. With `warp_m` above zero the position
/// is first moved by up to that many metres by two more noise fields.
///
/// The value at a sample depends only on its world position, the seed and the node's stable
/// id. Positions are scaled in `f64` and handed to the noise in `f32`, so an octave keeps
/// sub-sample precision out to about 30,000 of its wavelengths from the origin: with a finest
/// wavelength of 4 m, some 120 km. Beyond that the finest octaves coarsen (interface request:
/// `f64` inputs in `euc_math::Noise`).
pub struct Noise {
    pub mask: bool,
}

impl ProcNode for Noise {
    fn desc(&self) -> NodeDesc {
        let (pin, ty) = field_pin(self.mask);
        let mut params = vec![
            ParamDesc::new("basis", ParamValue::Text("perlin".into()), "The noise each octave uses: perlin, simplex or value."),
            ParamDesc::new("fractal", ParamValue::Text("fbm".into()), "How octaves combine: fbm (rolling), ridged (sharp crests) or billow (rounded mounds)."),
            ParamDesc::new("wavelength_m", ParamValue::Float(1024.0), "Size of the largest features.").range(0.001, 1.0e7).unit("m"),
            ParamDesc::new("octaves", ParamValue::Int(6), "Layers of detail, each finer than the last.").range(1.0, 16.0),
            ParamDesc::new("lacunarity", ParamValue::Float(2.0), "How much finer each octave is than the one before.").range(1.0, 8.0),
            ParamDesc::new("gain", ParamValue::Float(0.5), "How much weaker each octave is than the one before.").range(0.0, 1.0),
            ParamDesc::new("warp_m", ParamValue::Float(0.0), "Domain warp: how far positions are pushed around before sampling.").range(0.0, 1.0e6).unit("m"),
            ParamDesc::new("warp_wavelength_m", ParamValue::Float(2048.0), "Size of the warp's swirls.").range(0.001, 1.0e7).unit("m"),
        ];
        if self.mask {
            params.push(
                ParamDesc::new(
                    "contrast",
                    ParamValue::Float(1.0),
                    "Scales the noise about the middle value.",
                )
                .range(0.0, 100.0),
            );
            params.push(
                ParamDesc::new("bias", ParamValue::Float(0.0), "Added after the contrast.")
                    .range(-1.0, 1.0),
            );
        } else {
            params.push(
                ParamDesc::new(
                    "amplitude_m",
                    ParamValue::Float(100.0),
                    "Height of the noise above and below the offset.",
                )
                .range(-1.0e6, 1.0e6)
                .unit("m"),
            );
            params.push(
                ParamDesc::new(
                    "offset_m",
                    ParamValue::Float(0.0),
                    "The height the noise varies about.",
                )
                .range(-1.0e6, 1.0e6)
                .unit("m"),
            );
        }
        NodeDesc {
            name: type_name(
                if self.mask {
                    "mask.noise"
                } else {
                    "terrain.noise"
                },
                1,
            ),
            category: "noise".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new(pin, ty)],
            params,
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let basis = choice("basis", params.text("basis")?, &BASES)?;
        let fractal = choice("fractal", params.text("fractal")?, &FRACTALS)?;
        let octaves = params.i64("octaves")? as usize;
        let lacunarity = params.f64("lacunarity")?;
        let gain = params.f32("gain")?;
        let base_frequency = 1.0 / params.f64("wavelength_m")?;
        let warp_m = params.f64("warp_m")?;
        let warp_frequency = 1.0 / params.f64("warp_wavelength_m")?;
        let (scale, shift) = if self.mask {
            (0.5 * params.f32("contrast")?, 0.5 + params.f32("bias")?)
        } else {
            (params.f32("amplitude_m")?, params.f32("offset_m")?)
        };

        // One noise field per octave and two for the warp, each under its own key.
        let seed = ctx.node_seed();
        let key = |index: u64| {
            euc_math::Noise::new(seed.wrapping_add(index.wrapping_mul(0x9e37_79b9_7f4a_7c15)))
        };
        let fields: Vec<(euc_math::Noise, f64)> = (0..octaves)
            .scan(base_frequency, |frequency, octave| {
                let this = *frequency;
                *frequency *= lacunarity;
                Some((key(octave as u64), this))
            })
            .collect();
        let (warp_x, warp_z) = (key(1000), key(1001));
        let sample = |noise: &euc_math::Noise, x: f64, z: f64| -> f32 {
            let p = Vec2::new(x as f32, z as f32);
            match basis {
                0 => noise.perlin2(p),
                1 => noise.simplex2(p),
                _ => noise.value2(p),
            }
        };

        let mask = self.mask;
        let field = Field::from_fn(ctx.region, |x, z| {
            let [mut wx, mut wz] = GridRect::world(x, z, ctx.resolution_m);
            if warp_m > 0.0 {
                let (px, pz) = (wx * warp_frequency, wz * warp_frequency);
                let dx = f64::from(sample(&warp_x, px, pz));
                let dz = f64::from(sample(&warp_z, px, pz));
                wx += dx * warp_m;
                wz += dz * warp_m;
            }
            let (mut sum, mut total, mut amplitude) = (0.0f32, 0.0f32, 1.0f32);
            for (noise, frequency) in &fields {
                let n = sample(noise, wx * frequency, wz * frequency);
                let shaped = match fractal {
                    0 => n,
                    1 => 1.0 - 2.0 * n.abs(),
                    _ => 2.0 * n.abs() - 1.0,
                };
                sum += shaped * amplitude;
                total += amplitude;
                amplitude *= gain;
            }
            let value = shift + scale * (sum / total);
            if mask {
                value.clamp(0.0, 1.0)
            } else {
                value
            }
        });
        Ok(field_output(mask, field))
    }
}
