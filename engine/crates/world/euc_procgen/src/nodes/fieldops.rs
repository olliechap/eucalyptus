//! Sample-by-sample nodes: constants, remaps, blends and terraces. None needs a halo.

use super::{choice, field_output, field_pin, type_name};
use crate::{
    Field, GenContext, NodeDesc, NodeInputs, NodeOutputs, ParamDesc, ParamValue, Params, PinData,
    PinDesc, PinType, ProcError, ProcNode,
};

/// The field on `pin`, whichever of the two field kinds it is.
fn field_input<'a>(inputs: &NodeInputs<'a>, pin: &str, mask: bool) -> Result<&'a Field, ProcError> {
    if mask {
        inputs.mask(pin)
    } else {
        inputs.heightfield(pin)
    }
}

/// `terrain.constant@1` and `mask.constant@1`: one value everywhere.
pub struct Constant {
    pub mask: bool,
}

impl ProcNode for Constant {
    fn desc(&self) -> NodeDesc {
        let (pin, ty) = field_pin(self.mask);
        let param = if self.mask {
            ParamDesc::new("value", ParamValue::Float(1.0), "The weight everywhere.")
                .range(0.0, 1.0)
        } else {
            ParamDesc::new("value_m", ParamValue::Float(0.0), "The height everywhere.")
                .range(-1.0e6, 1.0e6)
                .unit("m")
        };
        NodeDesc {
            name: type_name(
                if self.mask {
                    "mask.constant"
                } else {
                    "terrain.constant"
                },
                1,
            ),
            category: "source".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new(pin, ty)],
            params: vec![param],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let value = params.f32(if self.mask { "value" } else { "value_m" })?;
        Ok(field_output(self.mask, Field::new(ctx.region, value)))
    }
}

const CURVES: [&str; 3] = ["linear", "smoothstep", "smootherstep"];

/// The remap family: maps the input range `in_min..in_max` to `out_min..out_max`.
///
/// `t = (v − in_min) / (in_max − in_min)`; with `clamp` it is held to 0 to 1 and shaped by
/// `curve`; the result is `out_min + t · (out_max − out_min)`. Equal `in_min` and `in_max`
/// make a step at that value. An inverted input or output range is allowed, which is how a
/// mask is inverted (`out_min` 1, `out_max` 0).
pub struct Remap {
    name: &'static str,
    from_mask: bool,
    to_mask: bool,
    defaults: [f64; 4],
}

impl Remap {
    /// `terrain.remap@1`: height to height.
    pub const TERRAIN: Remap = Remap {
        name: "terrain.remap",
        from_mask: false,
        to_mask: false,
        defaults: [0.0, 100.0, 0.0, 100.0],
    };
    /// `mask.remap@1`: mask to mask.
    pub const MASK: Remap = Remap {
        name: "mask.remap",
        from_mask: true,
        to_mask: true,
        defaults: [0.0, 1.0, 0.0, 1.0],
    };
    /// `mask.from_height@1`: selects an altitude band.
    pub const FROM_HEIGHT: Remap = Remap {
        name: "mask.from_height",
        from_mask: false,
        to_mask: true,
        defaults: [0.0, 100.0, 0.0, 1.0],
    };
    /// `terrain.from_mask@1`: a mask as heights.
    pub const FROM_MASK: Remap = Remap {
        name: "terrain.from_mask",
        from_mask: true,
        to_mask: false,
        defaults: [0.0, 1.0, 0.0, 100.0],
    };
}

impl ProcNode for Remap {
    fn desc(&self) -> NodeDesc {
        let (in_pin, in_ty) = field_pin(self.from_mask);
        let (out_pin, out_ty) = field_pin(self.to_mask);
        let [in_min, in_max, out_min, out_max] = self.defaults;
        let bound = |name: &str, value: f64, help: &str| {
            ParamDesc::new(name, ParamValue::Float(value), help).range(-1.0e9, 1.0e9)
        };
        NodeDesc {
            name: type_name(self.name, 1),
            category: "adjust".into(),
            inputs: vec![PinDesc::new(in_pin, in_ty)],
            outputs: vec![PinDesc::new(out_pin, out_ty)],
            params: vec![
                bound("in_min", in_min, "The input value that maps to out_min."),
                bound("in_max", in_max, "The input value that maps to out_max."),
                bound("out_min", out_min, "The output for in_min."),
                bound("out_max", out_max, "The output for in_max."),
                ParamDesc::new(
                    "clamp",
                    ParamValue::Bool(true),
                    "Holds inputs outside the input range to its ends.",
                ),
                ParamDesc::new(
                    "curve",
                    ParamValue::Text("linear".into()),
                    "The shape between the ends: linear, smoothstep or smootherstep. Needs clamp.",
                ),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let input = field_input(inputs, field_pin(self.from_mask).0, self.from_mask)?;
        let (in_min, in_max) = (params.f32("in_min")?, params.f32("in_max")?);
        let (out_min, out_max) = (params.f32("out_min")?, params.f32("out_max")?);
        let clamp = params.bool("clamp")?;
        let curve = choice("curve", params.text("curve")?, &CURVES)?;
        if curve != 0 && !clamp {
            return Err(ProcError::Param {
                name: "curve".into(),
                reason: "a curve other than linear needs clamp".into(),
            });
        }
        let span = in_max - in_min;
        let field = Field::from_fn(ctx.region, |x, z| {
            let value = input.at(x, z);
            let mut t = if span == 0.0 {
                if value >= in_min {
                    1.0
                } else {
                    0.0
                }
            } else {
                (value - in_min) / span
            };
            if clamp {
                t = t.clamp(0.0, 1.0);
                t = match curve {
                    1 => t * t * (3.0 - 2.0 * t),
                    2 => t * t * t * (t * (t * 6.0 - 15.0) + 10.0),
                    _ => t,
                };
            }
            out_min + t * (out_max - out_min)
        });
        Ok(field_output(self.to_mask, field))
    }
}

const MODES: [&str; 6] = ["lerp", "add", "subtract", "multiply", "min", "max"];

/// `terrain.blend@1` and `mask.blend@1`: combines `a` and `b`.
///
/// The result is `a + (op(a, b) − a) · amount · mask`, where `op` is `b` itself for `lerp`,
/// or `a + b`, `a − b`, `a · b`, `min(a, b)`, `max(a, b)`. With no mask connected the mask is
/// 1 everywhere, so `amount` 1 gives `op(a, b)` and `amount` 0 gives `a`.
pub struct Blend {
    pub mask: bool,
}

impl ProcNode for Blend {
    fn desc(&self) -> NodeDesc {
        let (pin, ty) = field_pin(self.mask);
        NodeDesc {
            name: type_name(
                if self.mask {
                    "mask.blend"
                } else {
                    "terrain.blend"
                },
                1,
            ),
            category: "combine".into(),
            inputs: vec![
                PinDesc::new("a", ty),
                PinDesc::new("b", ty),
                PinDesc::optional("mask", PinType::Mask),
            ],
            outputs: vec![PinDesc::new(pin, ty)],
            params: vec![
                ParamDesc::new(
                    "mode",
                    ParamValue::Text("lerp".into()),
                    "How b combines with a: lerp, add, subtract, multiply, min or max.",
                ),
                ParamDesc::new(
                    "amount",
                    ParamValue::Float(1.0),
                    "How much of the combination is applied.",
                )
                .range(0.0, 1.0),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let a = field_input(inputs, "a", self.mask)?;
        let b = field_input(inputs, "b", self.mask)?;
        let weight = match inputs.get("mask") {
            Some(PinData::Mask(field)) => Some(&**field),
            Some(_) => return Err(inputs.mask("mask").expect_err("not a mask")),
            None => None,
        };
        let mode = choice("mode", params.text("mode")?, &MODES)?;
        let amount = params.f32("amount")?;
        let field = Field::from_fn(ctx.region, |x, z| {
            let (a, b) = (a.at(x, z), b.at(x, z));
            let combined = match mode {
                0 => b,
                1 => a + b,
                2 => a - b,
                3 => a * b,
                4 => a.min(b),
                _ => a.max(b),
            };
            let weight = amount * weight.map_or(1.0, |mask| mask.at(x, z));
            a + (combined - a) * weight
        });
        Ok(field_output(self.mask, field))
    }
}

/// `terrain.terrace@1`: cuts heights into steps of `step_m`.
///
/// Within each step the height stays on the step's floor for the first `sharpness` of the
/// way up and then rises in a straight line to the next floor: 0 leaves the terrain as it
/// was, 1 gives flat terraces with vertical risers.
pub struct Terrace;

impl ProcNode for Terrace {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("terrain.terrace", 1),
            category: "adjust".into(),
            inputs: vec![PinDesc::new("height", PinType::Heightfield)],
            outputs: vec![PinDesc::new("height", PinType::Heightfield)],
            params: vec![
                ParamDesc::new("step_m", ParamValue::Float(10.0), "Height of each terrace.")
                    .range(0.001, 1.0e5)
                    .unit("m"),
                ParamDesc::new(
                    "sharpness",
                    ParamValue::Float(0.7),
                    "How much of each step is flat.",
                )
                .range(0.0, 1.0),
                ParamDesc::new(
                    "offset_m",
                    ParamValue::Float(0.0),
                    "Height of one terrace floor; the others are whole steps from it.",
                )
                .range(-1.0e6, 1.0e6)
                .unit("m"),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let input = inputs.heightfield("height")?;
        let step = params.f32("step_m")?;
        let sharpness = params.f32("sharpness")?;
        let offset = params.f32("offset_m")?;
        let field = Field::from_fn(ctx.region, |x, z| {
            let steps = (input.at(x, z) - offset) / step;
            let floor = steps.floor();
            let part = steps - floor;
            let risen = if sharpness >= 1.0 {
                0.0
            } else {
                ((part - sharpness) / (1.0 - sharpness)).max(0.0)
            };
            offset + (floor + risen) * step
        });
        Ok(field_output(false, field))
    }
}
