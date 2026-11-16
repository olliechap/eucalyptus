//! The node contract: what a node type declares about itself and how it is run.

use serde::{Deserialize, Serialize};

use crate::{GenContext, NodeTypeName, ParamValue, Params, ProcError};

/// The type of a pin. An edge joins two pins of the same type.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum PinType {
    Scalar,
    Seed,
    Heightfield,
    Mask,
    PointSet,
    SplineSet,
    Polygons,
    Mesh,
    Placements,
    CityLayout,
    Interior,
    Findings,
}

/// A value on a pin. The spatial kinds (height fields, masks, point sets and the rest of
/// [`PinType`]) arrive with the work packages that produce them.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub enum PinData {
    Scalar(f64),
    Seed(u64),
}

impl PinData {
    pub fn pin_type(&self) -> PinType {
        match self {
            PinData::Scalar(_) => PinType::Scalar,
            PinData::Seed(_) => PinType::Seed,
        }
    }
}

/// One pin a node type declares.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PinDesc {
    pub name: String,
    pub ty: PinType,
    /// Inputs only: the graph must connect it. An optional input the graph leaves open reads
    /// as absent in [`NodeInputs`].
    pub required: bool,
}

impl PinDesc {
    pub fn new(name: &str, ty: PinType) -> Self {
        Self {
            name: name.to_string(),
            ty,
            required: true,
        }
    }

    pub fn optional(name: &str, ty: PinType) -> Self {
        Self {
            required: false,
            ..Self::new(name, ty)
        }
    }
}

/// One parameter a node type declares. The default's kind is the parameter's type.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ParamDesc {
    pub name: String,
    pub default: ParamValue,
    /// Inclusive bounds for a number.
    pub range: Option<(f64, f64)>,
    pub unit: String,
    pub help: String,
}

impl ParamDesc {
    pub fn new(name: &str, default: ParamValue, help: &str) -> Self {
        Self {
            name: name.to_string(),
            default,
            range: None,
            unit: String::new(),
            help: help.to_string(),
        }
    }

    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.range = Some((min, max));
        self
    }

    pub fn unit(mut self, unit: &str) -> Self {
        self.unit = unit.to_string();
        self
    }
}

/// What a node type is: its name and version, pins, parameters and category. The editor's
/// palette and the agent surface list these.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct NodeDesc {
    pub name: NodeTypeName,
    /// The palette group: `noise`, `mask`, `erosion`.
    pub category: String,
    pub inputs: Vec<PinDesc>,
    pub outputs: Vec<PinDesc>,
    pub params: Vec<ParamDesc>,
}

impl NodeDesc {
    pub fn input(&self, pin: &str) -> Option<&PinDesc> {
        self.inputs.iter().find(|desc| desc.name == pin)
    }

    pub fn output(&self, pin: &str) -> Option<&PinDesc> {
        self.outputs.iter().find(|desc| desc.name == pin)
    }

    pub fn param(&self, name: &str) -> Option<&ParamDesc> {
        self.params.iter().find(|desc| desc.name == name)
    }
}

/// How much of the domain a node needs at once.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub enum NodeScope {
    /// Tile by tile; with its halo, the output does not depend on the tiling.
    #[default]
    Tiled,
    /// Once over the whole domain (road networks, flow accumulation).
    Global,
    /// A coarse global pass that tiles then refine.
    GlobalThenTiled,
}

/// The inputs handed to [`ProcNode::evaluate`], by pin name in the order the node declares.
#[derive(Clone, Copy, Debug)]
pub struct NodeInputs<'a> {
    pins: &'a [(&'a str, Option<&'a PinData>)],
}

impl<'a> NodeInputs<'a> {
    pub fn new(pins: &'a [(&'a str, Option<&'a PinData>)]) -> Self {
        Self { pins }
    }

    /// The value on `pin`; `None` for an optional input the graph left open.
    pub fn get(&self, pin: &str) -> Option<&'a PinData> {
        self.pins
            .iter()
            .find(|(name, _)| *name == pin)
            .and_then(|(_, data)| *data)
    }

    /// The value on a pin that must be connected.
    pub fn require(&self, pin: &str) -> Result<&'a PinData, ProcError> {
        self.get(pin).ok_or_else(|| ProcError::Pin {
            pin: pin.to_string(),
            reason: "not connected".into(),
        })
    }

    pub fn scalar(&self, pin: &str) -> Result<f64, ProcError> {
        match self.require(pin)? {
            PinData::Scalar(value) => Ok(*value),
            other => Err(wrong_type(pin, PinType::Scalar, other)),
        }
    }

    pub fn seed(&self, pin: &str) -> Result<u64, ProcError> {
        match self.require(pin)? {
            PinData::Seed(value) => Ok(*value),
            other => Err(wrong_type(pin, PinType::Seed, other)),
        }
    }
}

pub(crate) fn wrong_type(pin: &str, want: PinType, found: &PinData) -> ProcError {
    ProcError::Pin {
        pin: pin.to_string(),
        reason: format!("want {want:?}, found {:?}", found.pin_type()),
    }
}

/// What [`ProcNode::evaluate`] returns: a value for each output pin, by name.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct NodeOutputs {
    pins: Vec<(String, PinData)>,
}

impl NodeOutputs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder form of [`NodeOutputs::set`].
    pub fn with(mut self, pin: &str, data: PinData) -> Self {
        self.set(pin, data);
        self
    }

    /// Sets `pin`, replacing a value already there.
    pub fn set(&mut self, pin: &str, data: PinData) {
        match self.pins.iter_mut().find(|(name, _)| name == pin) {
            Some(slot) => slot.1 = data,
            None => self.pins.push((pin.to_string(), data)),
        }
    }

    pub fn get(&self, pin: &str) -> Option<&PinData> {
        self.pins
            .iter()
            .find(|(name, _)| name == pin)
            .map(|(_, data)| data)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &PinData)> {
        self.pins.iter().map(|(name, data)| (name.as_str(), data))
    }
}

/// A node type. Built-in nodes and game plugins implement it and add it to a
/// [`NodeRegistry`](crate::NodeRegistry).
///
/// The rules every implementation keeps:
/// 1. `evaluate` is a pure function of its inputs, parameters and the context. It reads
///    nothing else: no clock, no thread id, no global.
/// 2. Random numbers come only from [`GenContext::rng`] or [`GenContext::hash_rng`] with the
///    node's own stable id.
/// 3. A [`NodeScope::Tiled`] node gives the same value at a sample for any tiling that
///    respects its halo.
/// 4. No iteration over a hashed container, and no reduction whose order can change.
/// 5. A change to what the node outputs bumps the version in its name.
pub trait ProcNode: Send + Sync + 'static {
    /// The type's name and version, pins, parameters and category.
    fn desc(&self) -> NodeDesc;

    /// Extra input margin, in metres, the node needs around the region it is asked for.
    fn halo_m(&self, _params: &Params) -> f32 {
        0.0
    }

    /// Extra input margin in whole samples, added to [`ProcNode::halo_m`]: a stencil of one
    /// neighbour is one sample at any resolution.
    fn halo_samples(&self, _params: &Params) -> u32 {
        0
    }

    fn scope(&self) -> NodeScope {
        NodeScope::Tiled
    }

    /// False for a node too heavy or too far-reaching to run while a game plays.
    fn runtime_allowed(&self) -> bool {
        true
    }

    /// Produces every output pin for `ctx.region`. `params` holds a value for each declared
    /// parameter; inputs cover the region grown by the halo.
    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError>;
}
