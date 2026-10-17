//! The toy `test.math` domain the framework's tests use: constants, arithmetic, vectors and
//! conversions between them. It has every feature an adapter can have (typed pins, implicit
//! conversions, defaults, validation, a file format) and nothing a real domain needs.

use mer_reflect::Value;

use crate::doc::{DocNode, GraphDoc, REROUTE};
use crate::editor_section::folded_links;
use crate::json::{json_to_value, object, value_to_json};
use crate::model::GraphDomainAdapter;
use crate::types::{
    GraphDiagnostic, GraphDomain, GraphError, NodeDesc, NodeFlags, NodeKindId, PinDesc, PinType,
    PreviewKind,
};

/// The math node kinds. The catalogue is built from this list, as real adapters build theirs
/// from the domain crate's node types.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MathOp {
    Constant,
    Int,
    Vector,
    Add,
    Multiply,
    Length,
    Split,
    ToFloat,
    Round,
    Splat,
    Output,
}

impl MathOp {
    pub const ALL: [MathOp; 11] = [
        MathOp::Constant,
        MathOp::Int,
        MathOp::Vector,
        MathOp::Add,
        MathOp::Multiply,
        MathOp::Length,
        MathOp::Split,
        MathOp::ToFloat,
        MathOp::Round,
        MathOp::Splat,
        MathOp::Output,
    ];

    pub fn kind(self) -> &'static str {
        match self {
            MathOp::Constant => "math.constant",
            MathOp::Int => "math.int",
            MathOp::Vector => "math.vector",
            MathOp::Add => "math.add",
            MathOp::Multiply => "math.multiply",
            MathOp::Length => "math.length",
            MathOp::Split => "math.split",
            MathOp::ToFloat => "math.to_float",
            MathOp::Round => "math.round",
            MathOp::Splat => "math.splat",
            MathOp::Output => "math.output",
        }
    }

    fn desc(self) -> NodeDesc {
        let d = |title: &str, category: &str| {
            NodeDesc::new(self.kind(), GraphDomain::TestMath, title).category(&[category])
        };
        let float = |name: &str, default: f32| {
            PinDesc::new(name, PinType::Float).default_value(Value::F32(default))
        };
        match self {
            MathOp::Constant => d("Constant", "Inputs")
                .keywords(&["number", "scalar", "value"])
                .params(object(vec![("value", Value::F32(1.0))]))
                .output(PinDesc::new("value", PinType::Float))
                .docs("A number."),
            MathOp::Int => d("Whole number", "Inputs")
                .keywords(&["int", "integer", "count"])
                .params(object(vec![("value", Value::I64(0))]))
                .output(PinDesc::new("value", PinType::Int))
                .docs("A whole number."),
            MathOp::Vector => d("Vector", "Inputs")
                .keywords(&["vec3", "xyz", "direction"])
                .params(object(vec![
                    ("x", Value::F32(0.0)),
                    ("y", Value::F32(0.0)),
                    ("z", Value::F32(0.0)),
                ]))
                .output(PinDesc::new("value", PinType::Vec3))
                .docs("Three numbers."),
            MathOp::Add => d("Add", "Math")
                .keywords(&["plus", "sum", "+"])
                .input(float("a", 0.0))
                .input(float("b", 0.0))
                .output(PinDesc::new("sum", PinType::Float))
                .docs("a + b.")
                .flags(NodeFlags::PURE),
            MathOp::Multiply => d("Multiply", "Math")
                .keywords(&["times", "product", "*", "scale"])
                .input(float("a", 1.0))
                .input(float("b", 1.0))
                .output(PinDesc::new("product", PinType::Float))
                .docs("a × b.")
                .flags(NodeFlags::PURE),
            MathOp::Length => d("Length", "Vector")
                .keywords(&["magnitude", "norm", "distance"])
                .input(PinDesc::new("v", PinType::Vec3))
                .output(PinDesc::new("length", PinType::Float))
                .docs("How long a vector is.")
                .flags(NodeFlags::PURE),
            MathOp::Split => d("Split", "Vector")
                .keywords(&["components", "break", "xyz"])
                .input(PinDesc::new("v", PinType::Vec3))
                .output(PinDesc::new("x", PinType::Float))
                .output(PinDesc::new("y", PinType::Float))
                .output(PinDesc::new("z", PinType::Float))
                .docs("A vector's three numbers.")
                .flags(NodeFlags::PURE),
            MathOp::ToFloat => d("To number", "Conversion")
                .keywords(&["cast", "float"])
                .input(PinDesc::new("value", PinType::Int))
                .output(PinDesc::new("value", PinType::Float))
                .docs("A whole number as a number.")
                .flags(NodeFlags::PURE),
            MathOp::Round => d("Round", "Conversion")
                .keywords(&["cast", "int", "nearest"])
                .input(PinDesc::new("value", PinType::Float))
                .output(PinDesc::new("value", PinType::Int))
                .docs("The nearest whole number.")
                .flags(NodeFlags::PURE),
            MathOp::Splat => d("Splat", "Conversion")
                .keywords(&["broadcast", "vec3"])
                .input(PinDesc::new("value", PinType::Float))
                .output(PinDesc::new("value", PinType::Vec3))
                .docs("One number in all three places of a vector.")
                .flags(NodeFlags::PURE),
            MathOp::Output => d("Output", "Output")
                .keywords(&["result", "end"])
                .input(PinDesc::new("result", PinType::Float).optional())
                .input(PinDesc::new("vector", PinType::Vec3).optional())
                .docs("What the graph computes.")
                .flags(NodeFlags::SIDE_EFFECTS),
        }
        .colour(match self {
            MathOp::Constant | MathOp::Int | MathOp::Vector => [86, 180, 233],
            MathOp::Output => [213, 94, 0],
            _ => [0, 158, 115],
        })
    }
}

/// The `test.math` adapter.
pub struct MathAdapter {
    catalogue: Vec<NodeDesc>,
}

impl Default for MathAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl MathAdapter {
    pub fn new() -> Self {
        Self {
            catalogue: MathOp::ALL.iter().map(|op| op.desc()).collect(),
        }
    }
}

impl GraphDomainAdapter for MathAdapter {
    fn domain(&self) -> GraphDomain {
        GraphDomain::TestMath
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["mtestgraph"]
    }

    fn catalogue(&self) -> &[NodeDesc] {
        &self.catalogue
    }

    fn conversion(&self, _domain: GraphDomain, from: &PinType, to: &PinType) -> Option<NodeKindId> {
        let kind = match (from, to) {
            (PinType::Int, PinType::Float) => MathOp::ToFloat,
            (PinType::Float, PinType::Int) => MathOp::Round,
            (PinType::Float, PinType::Vec3) => MathOp::Splat,
            _ => return None,
        };
        Some(kind.kind().into())
    }

    fn check_node(&self, node: &DocNode) -> Result<(), String> {
        let Some(desc) = self.catalogue.iter().find(|d| d.kind == node.kind) else {
            return Ok(());
        };
        let Value::Struct { fields, .. } = &desc.params else {
            return Ok(());
        };
        for (name, like) in fields {
            let Some(value) = node.param(name) else {
                return Err(format!("{} needs {name}", desc.title));
            };
            if std::mem::discriminant(value) != std::mem::discriminant(like) {
                return Err(format!(
                    "{name} takes {}, not {}",
                    like.kind_name(),
                    value.kind_name()
                ));
            }
        }
        Ok(())
    }

    fn validate(&self, doc: &GraphDoc) -> Vec<GraphDiagnostic> {
        let mut out = Vec::new();
        let outputs: Vec<&DocNode> = doc
            .nodes
            .iter()
            .filter(|n| n.kind == MathOp::Output.kind())
            .collect();
        match outputs.len() {
            0 => out.push(GraphDiagnostic::error(
                None,
                "The graph has no Output node.",
            )),
            1 => {}
            _ => {
                for extra in &outputs[1..] {
                    out.push(GraphDiagnostic::warning(
                        Some(extra.id),
                        "Only the first Output node is used.",
                    ));
                }
            }
        }
        let links = folded_links(doc);
        for node in doc.nodes.iter().filter(|n| n.kind != REROUTE) {
            let Some(desc) = self.catalogue.iter().find(|d| d.kind == node.kind) else {
                continue;
            };
            for pin in desc.inputs.iter().filter(|p| !p.optional) {
                let linked = links
                    .iter()
                    .any(|l| l.to == node.id && l.to_pin == pin.name);
                if !linked {
                    out.push(
                        GraphDiagnostic::error(
                            Some(node.id),
                            format!("{} needs something linked to {}.", desc.title, pin.name),
                        )
                        .on_pin(pin.name.clone()),
                    );
                }
            }
        }
        out
    }

    fn import(&self, text: &str) -> Result<GraphDoc, GraphError> {
        let json: serde_json::Value =
            serde_json::from_str(text).map_err(|e| GraphError::Format(e.to_string()))?;
        GraphDoc::from_value(&json_to_value(&json))
    }

    fn export(&self, doc: &GraphDoc) -> Result<String, GraphError> {
        serde_json::to_string_pretty(&value_to_json(&doc.to_value()))
            .map_err(|e| GraphError::Format(e.to_string()))
    }

    fn starter(&self) -> GraphDoc {
        let mut doc = GraphDoc::new(GraphDomain::TestMath);
        doc.nodes.push(DocNode::new(
            doc.fresh_id(),
            MathOp::Output.kind(),
            [320.0, 0.0],
        ));
        doc
    }

    fn preview(&self) -> PreviewKind {
        PreviewKind::None
    }
}

/// Evaluates a math graph's Output `result`, for tests that check an edit kept its meaning.
pub fn evaluate(doc: &GraphDoc) -> Option<f64> {
    let links = folded_links(doc);
    let output = doc.nodes.iter().find(|n| n.kind == MathOp::Output.kind())?;
    eval_pin(doc, &links, output.id, "result", 0)?
        .first()
        .copied()
}

fn eval_pin(
    doc: &GraphDoc,
    links: &[crate::doc::DocLink],
    node: crate::types::NodeId,
    pin: &str,
    depth: usize,
) -> Option<Vec<f64>> {
    if depth > 256 {
        return None;
    }
    let Some(link) = links.iter().find(|l| l.to == node && l.to_pin == pin) else {
        let n = doc.node(node)?;
        let desc = MathOp::ALL
            .iter()
            .map(|op| op.desc())
            .find(|d| d.kind == n.kind)?;
        let pin = desc.inputs.iter().find(|p| p.name == pin)?;
        return pin.default.as_ref()?.as_f64().map(|v| vec![v]);
    };
    let source = doc.node(link.from)?;
    let input = |name: &str| eval_pin(doc, links, source.id, name, depth + 1);
    let param = |name: &str| source.param(name).and_then(Value::as_f64);
    let scalar = |v: Option<Vec<f64>>| v.and_then(|v| v.first().copied());
    let value = match source.kind.as_str() {
        "math.constant" | "math.int" => vec![param("value")?],
        "math.vector" => vec![param("x")?, param("y")?, param("z")?],
        "math.add" => vec![scalar(input("a"))? + scalar(input("b"))?],
        "math.multiply" => vec![scalar(input("a"))? * scalar(input("b"))?],
        "math.length" => {
            let v = input("v")?;
            vec![v.iter().map(|c| c * c).sum::<f64>().sqrt()]
        }
        "math.split" => {
            let v = input("v")?;
            let at = match link.from_pin.as_str() {
                "x" => 0,
                "y" => 1,
                _ => 2,
            };
            vec![*v.get(at)?]
        }
        "math.to_float" => vec![scalar(input("value"))?],
        "math.round" => vec![scalar(input("value"))?.round()],
        "math.splat" => {
            let v = scalar(input("value"))?;
            vec![v, v, v]
        }
        _ => return None,
    };
    Some(value)
}
