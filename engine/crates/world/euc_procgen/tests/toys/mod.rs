//! Toy node types for the compiler tests: they declare pins, parameters, halos, scopes and
//! modes, and are never run.
#![allow(dead_code)]

use euc_procgen::{
    Edge, GenContext, NodeDesc, NodeInputs, NodeInstance, NodeOutputs, NodeRegistry, NodeScope,
    NodeStableId, NodeTypeName, ParamDesc, ParamValue, Params, PinDesc, PinRef, PinType, ProcError,
    ProcNode,
};

pub struct Toy {
    pub desc: NodeDesc,
    pub halo_param: Option<&'static str>,
    pub halo_samples: u32,
    pub scope: NodeScope,
    pub runtime: bool,
}

impl ProcNode for Toy {
    fn desc(&self) -> NodeDesc {
        self.desc.clone()
    }

    fn halo_m(&self, params: &Params) -> f32 {
        self.halo_param
            .and_then(|name| params.f32(name).ok())
            .unwrap_or(0.0)
    }

    fn halo_samples(&self, _params: &Params) -> u32 {
        self.halo_samples
    }

    fn scope(&self) -> NodeScope {
        self.scope
    }

    fn runtime_allowed(&self) -> bool {
        self.runtime
    }

    fn evaluate(
        &self,
        _ctx: &GenContext,
        _params: &Params,
        _inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        Ok(NodeOutputs::new())
    }
}

pub fn ty(name: &str) -> NodeTypeName {
    NodeTypeName::parse(name).expect("node type")
}

fn toy(name: &str, inputs: Vec<PinDesc>, outputs: Vec<PinDesc>, params: Vec<ParamDesc>) -> Toy {
    Toy {
        desc: NodeDesc {
            name: ty(name),
            category: "test".into(),
            inputs,
            outputs,
            params,
        },
        halo_param: None,
        halo_samples: 0,
        scope: NodeScope::Tiled,
        runtime: true,
    }
}

/// The registry every compiler test uses.
///
/// | type | inputs | outputs | notes |
/// |---|---|---|---|
/// | `t.const@1` | — | `value` Scalar | `value` 0..100 |
/// | `t.height@1` | — | `height` | `frequency`, `octaves` 1..8, `label`, `ridged` |
/// | `t.blur@1` | `height` | `height` | halo `radius_m` metres |
/// | `t.slope@1` | `height` | `mask` Mask | halo 1 sample |
/// | `t.blend@1` | `a`, `b`, optional `mask`, optional `amount` Scalar | `height` | |
/// | `t.erode@1` | `height` | `height`, `flow` Mask | offline only, halo `reach_m` |
/// | `t.rivers@1` | `height` | `height` | global |
pub fn registry() -> NodeRegistry {
    use PinType::{Heightfield as H, Mask, Scalar};
    let mut registry = NodeRegistry::new();
    let mut add = |node: Toy| registry.register(Box::new(node)).expect("registers");
    add(toy(
        "t.const@1",
        vec![],
        vec![PinDesc::new("value", Scalar)],
        vec![ParamDesc::new("value", ParamValue::Float(1.0), "").range(0.0, 100.0)],
    ));
    add(toy(
        "t.height@1",
        vec![],
        vec![PinDesc::new("height", H)],
        vec![
            ParamDesc::new("frequency", ParamValue::Float(0.01), ""),
            ParamDesc::new("octaves", ParamValue::Int(4), "").range(1.0, 8.0),
            ParamDesc::new("label", ParamValue::Text(String::new()), ""),
            ParamDesc::new("ridged", ParamValue::Bool(false), ""),
            ParamDesc::new("stops", ParamValue::List(vec![]), ""),
        ],
    ));
    add(Toy {
        halo_param: Some("radius_m"),
        ..toy(
            "t.blur@1",
            vec![PinDesc::new("height", H)],
            vec![PinDesc::new("height", H)],
            vec![ParamDesc::new("radius_m", ParamValue::Float(4.0), "").range(0.0, 1.0e9)],
        )
    });
    add(Toy {
        halo_samples: 1,
        ..toy(
            "t.slope@1",
            vec![PinDesc::new("height", H)],
            vec![PinDesc::new("mask", Mask)],
            vec![],
        )
    });
    add(toy(
        "t.blend@1",
        vec![
            PinDesc::new("a", H),
            PinDesc::new("b", H),
            PinDesc::optional("mask", Mask),
            PinDesc::optional("amount", Scalar),
        ],
        vec![PinDesc::new("height", H)],
        vec![],
    ));
    add(Toy {
        halo_param: Some("reach_m"),
        runtime: false,
        ..toy(
            "t.erode@1",
            vec![PinDesc::new("height", H)],
            vec![PinDesc::new("height", H), PinDesc::new("flow", Mask)],
            vec![ParamDesc::new("reach_m", ParamValue::Float(64.0), "")],
        )
    });
    add(Toy {
        scope: NodeScope::Global,
        ..toy(
            "t.rivers@1",
            vec![PinDesc::new("height", H)],
            vec![PinDesc::new("height", H)],
            vec![],
        )
    });
    registry
}

pub fn node(id: u64, node_type: &str) -> NodeInstance {
    NodeInstance {
        stable_id: NodeStableId(id),
        node_type: ty(node_type),
        params: Params::new(),
    }
}

pub fn node_with(id: u64, node_type: &str, params: Params) -> NodeInstance {
    NodeInstance {
        params,
        ..node(id, node_type)
    }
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
