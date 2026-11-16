//! Toy nodes for the evaluator tests. Each is small enough to check by hand, and the tests
//! compute what they should give with plain loops over the whole region.
#![allow(dead_code)]

use std::sync::Arc;

use euc_math::StreamId;
use euc_procgen::{
    Edge, Field, GenContext, NodeDesc, NodeInputs, NodeInstance, NodeOutputs, NodeRegistry,
    NodeScope, NodeStableId, NodeTypeName, ParamDesc, ParamValue, Params, PinData, PinDesc, PinRef,
    PinType, ProcError, ProcNode,
};

pub fn ty(name: &str) -> NodeTypeName {
    NodeTypeName::parse(name).expect("node type")
}

fn desc(
    name: &str,
    inputs: Vec<PinDesc>,
    outputs: Vec<PinDesc>,
    params: Vec<ParamDesc>,
) -> NodeDesc {
    NodeDesc {
        name: ty(name),
        category: "test".into(),
        inputs,
        outputs,
        params,
    }
}

fn height(field: Field) -> NodeOutputs {
    NodeOutputs::new().with("height", PinData::Heightfield(Arc::new(field)))
}

/// The value `toy.hash@1` gives at a lattice sample: a hash of the position, so it is the
/// same whichever tile computes it.
pub fn hash_value(ctx: &GenContext, x: i64, z: i64, amplitude: f32) -> f32 {
    ctx.hash_rng()
        .f32(x as u64, z as u64, StreamId::from_name("toy.hash"))
        * amplitude
}

/// `toy.hash@1`: a height field of position-hashed values.
pub struct Hash;

impl ProcNode for Hash {
    fn desc(&self) -> NodeDesc {
        desc(
            "toy.hash@1",
            vec![],
            vec![PinDesc::new("height", PinType::Heightfield)],
            vec![ParamDesc::new("amplitude", ParamValue::Float(1.0), "")],
        )
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let amplitude = params.f32("amplitude")?;
        Ok(height(Field::from_fn(ctx.region, |x, z| {
            hash_value(ctx, x, z, amplitude)
        })))
    }
}

/// `toy.blur@1`: the mean of the `(2r + 1)²` samples around each sample, summed row by row.
pub struct Blur;

pub fn blur_at(input: &Field, x: i64, z: i64, radius: i64) -> f32 {
    let mut sum = 0.0f32;
    for dz in -radius..=radius {
        for dx in -radius..=radius {
            sum += input.at(x + dx, z + dz);
        }
    }
    sum / ((2 * radius + 1) * (2 * radius + 1)) as f32
}

impl ProcNode for Blur {
    fn desc(&self) -> NodeDesc {
        desc(
            "toy.blur@1",
            vec![PinDesc::new("height", PinType::Heightfield)],
            vec![PinDesc::new("height", PinType::Heightfield)],
            vec![
                ParamDesc::new("radius", ParamValue::Int(1), "").range(0.0, 64.0),
                // The halo the node declares, when a test wants it to under-declare.
                ParamDesc::new("declared", ParamValue::Int(-1), ""),
            ],
        )
    }

    fn halo_samples(&self, params: &Params) -> u32 {
        let declared = params.i64("declared").unwrap_or(-1);
        let radius = params.i64("radius").unwrap_or(0);
        if declared >= 0 {
            declared as u32
        } else {
            radius as u32
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let input = inputs.heightfield("height")?;
        let radius = params.i64("radius")?;
        Ok(height(Field::from_fn(ctx.region, |x, z| {
            blur_at(input, x, z, radius)
        })))
    }
}

/// `toy.add@1`: `a + b · weight`, sample by sample; `weight` is an optional scalar input.
pub struct Add;

impl ProcNode for Add {
    fn desc(&self) -> NodeDesc {
        desc(
            "toy.add@1",
            vec![
                PinDesc::new("a", PinType::Heightfield),
                PinDesc::new("b", PinType::Heightfield),
                PinDesc::optional("weight", PinType::Scalar),
            ],
            vec![PinDesc::new("height", PinType::Heightfield)],
            vec![],
        )
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        _params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let (a, b) = (inputs.heightfield("a")?, inputs.heightfield("b")?);
        let weight = match inputs.get("weight") {
            Some(_) => inputs.scalar("weight")? as f32,
            None => 1.0,
        };
        Ok(height(Field::from_fn(ctx.region, |x, z| {
            a.at(x, z) + b.at(x, z) * weight
        })))
    }
}

/// `toy.slope@1`: the central difference along x, as a mask; a stencil of one sample.
pub struct Slope;

pub fn slope_at(input: &Field, x: i64, z: i64) -> f32 {
    (input.at(x + 1, z) - input.at(x - 1, z)) * 0.5
}

impl ProcNode for Slope {
    fn desc(&self) -> NodeDesc {
        desc(
            "toy.slope@1",
            vec![PinDesc::new("height", PinType::Heightfield)],
            vec![PinDesc::new("mask", PinType::Mask)],
            vec![],
        )
    }

    fn halo_samples(&self, _params: &Params) -> u32 {
        1
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        _params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let input = inputs.heightfield("height")?;
        let mask = Field::from_fn(ctx.region, |x, z| slope_at(input, x, z));
        Ok(NodeOutputs::new().with("mask", PinData::Mask(Arc::new(mask))))
    }
}

/// `toy.level@1`: global. Subtracts the lowest sample of its whole region, and reports it.
pub struct Level;

impl ProcNode for Level {
    fn desc(&self) -> NodeDesc {
        desc(
            "toy.level@1",
            vec![PinDesc::new("height", PinType::Heightfield)],
            vec![
                PinDesc::new("height", PinType::Heightfield),
                PinDesc::new("lowest", PinType::Scalar),
            ],
            vec![],
        )
    }

    fn scope(&self) -> NodeScope {
        NodeScope::Global
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        _params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        if ctx.tile.is_some() {
            return Err(ProcError::Pin {
                pin: "height".into(),
                reason: "a global node was given a tile".into(),
            });
        }
        let input = inputs.heightfield("height")?;
        let lowest = input.data().iter().copied().fold(f32::INFINITY, f32::min);
        let out = Field::from_fn(ctx.region, |x, z| input.at(x, z) - lowest);
        Ok(height(out).with("lowest", PinData::Scalar(f64::from(lowest))))
    }
}

/// `toy.const@1`: a scalar.
pub struct Const;

impl ProcNode for Const {
    fn desc(&self) -> NodeDesc {
        desc(
            "toy.const@1",
            vec![],
            vec![PinDesc::new("value", PinType::Scalar)],
            vec![ParamDesc::new("value", ParamValue::Float(1.0), "")],
        )
    }

    fn evaluate(
        &self,
        _ctx: &GenContext,
        params: &Params,
        _inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        Ok(NodeOutputs::new().with("value", PinData::Scalar(params.f64("value")?)))
    }
}

/// `toy.tile_rng@1`: a node that breaks the rules. It draws from the per-tile stream in
/// sample order, so its output depends on how the region was cut into tiles.
pub struct TileRng;

impl ProcNode for TileRng {
    fn desc(&self) -> NodeDesc {
        desc(
            "toy.tile_rng@1",
            vec![],
            vec![PinDesc::new("height", PinType::Heightfield)],
            vec![],
        )
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        _params: &Params,
        _inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let mut rng = ctx.rng();
        Ok(height(Field::from_fn(ctx.region, |_, _| rng.f32())))
    }
}

/// `toy.broken@1`: fails in the way its `how` parameter says, at tiles whose x is at least
/// `from_tile_x` (every piece when it runs globally).
pub struct Broken;

impl ProcNode for Broken {
    fn desc(&self) -> NodeDesc {
        desc(
            "toy.broken@1",
            vec![],
            vec![PinDesc::new("height", PinType::Heightfield)],
            vec![
                ParamDesc::new("how", ParamValue::Text("error".into()), ""),
                ParamDesc::new("from_tile_x", ParamValue::Int(i64::MIN), ""),
            ],
        )
    }

    fn runtime_allowed(&self) -> bool {
        false
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let tile = ctx.tile.expect("tiled");
        let fine = height(Field::new(ctx.region, tile.x as f32));
        if tile.x < params.i64("from_tile_x")? {
            return Ok(fine);
        }
        match params.text("how")? {
            "error" => Err(ProcError::Param {
                name: "how".into(),
                reason: format!("asked to fail at tile {}", tile.x),
            }),
            "panic" => panic!("asked to panic at tile {}", tile.x),
            "rect" => Ok(height(Field::new(ctx.region.expand(1), 0.0))),
            "missing" => Ok(NodeOutputs::new()),
            "type" => Ok(NodeOutputs::new().with("height", PinData::Scalar(1.0))),
            "extra" => Ok(fine.with("more", PinData::Scalar(1.0))),
            _ => Ok(fine),
        }
    }
}

pub fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    let nodes: Vec<Box<dyn ProcNode>> = vec![
        Box::new(Hash),
        Box::new(Blur),
        Box::new(Add),
        Box::new(Slope),
        Box::new(Level),
        Box::new(Const),
        Box::new(TileRng),
        Box::new(Broken),
    ];
    for node in nodes {
        registry.register(node).expect("registers");
    }
    registry
}

pub fn node(id: u64, node_type: &str, params: Params) -> NodeInstance {
    NodeInstance {
        stable_id: NodeStableId(id),
        node_type: ty(node_type),
        params,
    }
}

pub fn hash(id: u64, amplitude: f64) -> NodeInstance {
    node(
        id,
        "toy.hash@1",
        Params::new().with("amplitude", ParamValue::Float(amplitude)),
    )
}

pub fn blur(id: u64, radius: i64) -> NodeInstance {
    node(
        id,
        "toy.blur@1",
        Params::new().with("radius", ParamValue::Int(radius)),
    )
}

pub fn edge(from: (u64, &str), to: (u64, &str)) -> Edge {
    Edge {
        from: pin(from.0, from.1),
        to: pin(to.0, to.1),
    }
}

pub fn pin(node: u64, name: &str) -> PinRef {
    PinRef::new(NodeStableId(node), name)
}
