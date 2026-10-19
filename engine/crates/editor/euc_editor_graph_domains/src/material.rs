//! The material adapter: `euc_materials` graphs (`.mgraph`) on the graph page.
//!
//! The palette comes from [`euc_materials::catalogue`], so it follows the node library. A node's
//! parameters are its `NodeOp` fields; the material's own sections (domain, shading model,
//! parameters and static switches) are the document's `extra`. Validation and compilation are
//! `euc_materials`' own ([`MaterialGraph::validate`]); the adapter only maps diagnostics onto
//! nodes. Pin types are worked out here for colour and for refusing links early, with the same
//! rules the compiler applies: a `Float` splats into any vector and a wider vector truncates.

use euc_editor_graph::doc::DocLink;
use euc_editor_graph::editor_section::{folded_links, EditorSection};
use euc_editor_graph::json::{from_value, json_to_value, to_value, value_to_json};
use euc_editor_graph::ron_comments::FileComment;
use euc_editor_graph::{
    Compat, DocNode, GraphDiagnostic, GraphDoc, GraphDomain, GraphDomainAdapter, GraphError,
    NodeDesc, NodeFlags, NodeId, NodePins, PinDesc, PinType, PreviewKind, Severity, REROUTE,
};
use euc_materials::graph::{InputPin, PinDefault, PinKind};
use euc_materials::{
    MaterialDomain, MaterialEdge, MaterialGraph, MaterialNode, NodeOp, ParameterDecl, PinRef,
    ShaderIncludes, ShadingModelId, StaticSwitchDecl, ValueType,
};
use euc_reflect::Value;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use crate::comments;

/// The material's own sections, kept as the document's `extra`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Sections {
    domain: MaterialDomain,
    shading_model: ShadingModelId,
    parameters: Vec<ParameterDecl>,
    static_switches: Vec<StaticSwitchDecl>,
    /// The file's comments and where each one sits, written back on save.
    #[serde(default)]
    comments: Vec<FileComment>,
}

/// The keys comments on the material's list items keep: a node's id, an edge's two pins, a
/// parameter's or switch's name.
fn keys(graph: &MaterialGraph) -> comments::Keys {
    comments::Keys::from([
        (
            "nodes",
            graph.nodes.iter().map(|n| n.id.0.to_string()).collect(),
        ),
        (
            "edges",
            graph
                .edges
                .iter()
                .map(|e| comments::link_key(e.from.node.0, &e.from.pin, e.to.node.0, &e.to.pin))
                .collect(),
        ),
        (
            "parameters",
            graph.parameters.iter().map(|p| p.name.clone()).collect(),
        ),
        (
            "static_switches",
            graph
                .static_switches
                .iter()
                .map(|w| w.name.clone())
                .collect(),
        ),
    ])
}

/// Material graphs.
pub struct MaterialAdapter {
    catalogue: Vec<NodeDesc>,
}

impl Default for MaterialAdapter {
    fn default() -> Self {
        Self::new()
    }
}

fn numerics() -> PinType {
    PinType::AnyOf(vec![
        PinType::Float,
        PinType::Vec2,
        PinType::Vec3,
        PinType::Vec4,
    ])
}

fn pin_type(ty: ValueType) -> PinType {
    match ty {
        ValueType::Float => PinType::Float,
        ValueType::Vec2 => PinType::Vec2,
        ValueType::Vec3 => PinType::Vec3,
        ValueType::Vec4 => PinType::Vec4,
        ValueType::Texture2D => PinType::Texture,
        ValueType::Sampler => PinType::Sampler,
    }
}

fn width(ty: &PinType) -> Option<u32> {
    match ty {
        PinType::Float => Some(1),
        PinType::Vec2 => Some(2),
        PinType::Vec3 => Some(3),
        PinType::Vec4 | PinType::Colour => Some(4),
        _ => None,
    }
}

fn numeric(n: u32) -> PinType {
    ValueType::numeric(n).map_or_else(numerics, pin_type)
}

fn input_desc(pin: &InputPin) -> PinDesc {
    let ty = match pin.kind {
        PinKind::Exact(ty) => pin_type(ty),
        PinKind::Numeric => numerics(),
    };
    let desc = PinDesc::new(pin.name, ty);
    match pin.default {
        PinDefault::Required => desc,
        // The material graph keeps no value per pin, so an unlinked pin takes the compiler's
        // default and the editor offers nothing to set.
        _ => desc.optional(),
    }
}

/// `material.tex_coord` reads `Tex coord`.
fn title(kind: &str) -> String {
    let tail = kind.rsplit('.').next().unwrap_or(kind).replace('_', " ");
    let mut chars = tail.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => tail,
    }
}

fn category_colour(category: &str) -> [u8; 3] {
    match category {
        "Inputs" => [86, 180, 233],
        "Surface" => [0, 158, 115],
        "Textures" => [230, 159, 0],
        "Shading" => [204, 121, 167],
        "Output" => [213, 94, 0],
        "Utility" => [150, 150, 150],
        _ => [120, 140, 160],
    }
}

/// A node op's fields as a value: `Constant { value }` gives `{value}`; a unit op gives `Unit`.
pub fn op_params(op: &NodeOp) -> Value {
    match serde_json::to_value(op) {
        Ok(Json::Object(map)) if map.len() == 1 => {
            map.values().next().map_or(Value::Unit, json_to_value)
        }
        _ => Value::Unit,
    }
}

/// The op a node kind and its fields make.
pub fn op_of(kind: &str, params: &Value) -> Result<NodeOp, String> {
    let template = euc_materials::catalogue()
        .into_iter()
        .find(|d| d.kind == kind)
        .ok_or_else(|| format!("{kind} is not a material node"))?
        .template;
    let tag = match serde_json::to_value(&template) {
        Ok(Json::String(_)) => return Ok(template),
        Ok(Json::Object(map)) => map.keys().next().cloned().unwrap_or_default(),
        _ => return Err(format!("{kind} has no form")),
    };
    serde_json::from_value(json!({ tag: value_to_json(params) }))
        .map_err(|e| format!("{} settings: {e}", title(kind)))
}

impl MaterialAdapter {
    pub fn new() -> Self {
        let catalogue = euc_materials::catalogue()
            .into_iter()
            .map(|d| {
                let mut words: Vec<&str> = d.kind["material.".len()..].split('_').collect();
                words.push(d.category);
                let mut desc = NodeDesc::new(d.kind, GraphDomain::Material, title(d.kind))
                    .category(&[d.category])
                    .keywords(&words)
                    .params(op_params(&d.template))
                    .docs(d.template.summary())
                    .colour(category_colour(d.category))
                    .flags(NodeFlags::PURE);
                for pin in &d.inputs {
                    desc = desc.input(input_desc(pin));
                }
                for name in d.outputs {
                    desc = desc.output(PinDesc::new(*name, numerics()));
                }
                desc
            })
            .collect();
        Self { catalogue }
    }

    /// The type a node's output carries, worked out from what feeds it.
    fn output_type(&self, doc: &GraphDoc, node: &DocNode, pin: &str, depth: usize) -> PinType {
        if depth > 32 {
            return numerics();
        }
        let Ok(op) = op_of(&node.kind, &node.params) else {
            return numerics();
        };
        let input = |name: &str| -> Option<PinType> {
            let link = doc
                .links
                .iter()
                .find(|l| l.to == node.id && l.to_pin == name)?;
            let mut source = doc.node(link.from)?;
            let mut from_pin = link.from_pin.clone();
            // Through reroutes to the real source.
            for _ in 0..64 {
                if source.kind != REROUTE {
                    break;
                }
                let next = doc.links.iter().find(|l| l.to == source.id)?;
                from_pin = next.from_pin.clone();
                source = doc.node(next.from)?;
            }
            Some(self.output_type(doc, source, &from_pin, depth + 1))
        };
        let widest = |names: &[&str]| -> PinType {
            let widths: Vec<u32> = names
                .iter()
                .filter_map(|n| input(n))
                .filter_map(|t| width(&t))
                .collect();
            if widths.is_empty() {
                numerics()
            } else {
                numeric(widths.into_iter().max().unwrap_or(1))
            }
        };
        match op {
            NodeOp::Constant { value } => numeric(value.len() as u32),
            NodeOp::Color { .. } => PinType::Vec4,
            NodeOp::Parameter { name } => from_value::<Sections>(&doc.extra)
                .ok()
                .and_then(|s| s.parameters.into_iter().find(|p| p.name == name))
                .map_or_else(numerics, |p| match p.ty {
                    euc_materials::ParamType::Texture2D => PinType::Texture,
                    euc_materials::ParamType::Sampler => PinType::Sampler,
                    other => numeric(other.components().unwrap_or(1)),
                }),
            NodeOp::TexCoord => PinType::Vec2,
            NodeOp::WorldPosition | NodeOp::VertexNormal | NodeOp::ViewDirection => PinType::Vec3,
            NodeOp::Time | NodeOp::Dot | NodeOp::Length | NodeOp::Fresnel => PinType::Float,
            NodeOp::TextureSample => match pin {
                "rgba" => PinType::Vec4,
                "rgb" => PinType::Vec3,
                _ => PinType::Float,
            },
            NodeOp::TilingOffset => PinType::Vec2,
            NodeOp::NormalMapUnpack { .. } => PinType::Vec3,
            NodeOp::Swizzle { mask } => numeric(mask.len().clamp(1, 4) as u32),
            NodeOp::Combine => {
                let linked = |n: &str| doc.links.iter().any(|l| l.to == node.id && l.to_pin == n);
                numeric(if linked("w") {
                    4
                } else if linked("z") {
                    3
                } else {
                    2
                })
            }
            NodeOp::Custom { output, .. } => pin_type(output),
            NodeOp::Lerp => widest(&["a", "b"]),
            NodeOp::Step => widest(&["edge", "x"]),
            NodeOp::SmoothStep => widest(&["x"]),
            NodeOp::StaticSwitch { .. } => widest(&["on", "off"]),
            NodeOp::Output => numerics(),
            _ => widest(&["a", "b", "x"]),
        }
    }

    fn sections(doc: &GraphDoc) -> Sections {
        from_value(&doc.extra).unwrap_or_default()
    }

    /// The material graph a document holds, reroutes folded into direct edges.
    pub fn to_material(&self, doc: &GraphDoc) -> Result<MaterialGraph, GraphError> {
        let sections = Self::sections(doc);
        let nodes = doc
            .nodes
            .iter()
            .filter(|n| n.kind != REROUTE)
            .map(|n| {
                Ok(MaterialNode {
                    id: euc_materials::NodeId(n.id.0),
                    op: op_of(&n.kind, &n.params).map_err(GraphError::Domain)?,
                    pos: n.pos,
                    comment: (!n.comment.is_empty()).then(|| n.comment.clone()),
                })
            })
            .collect::<Result<Vec<_>, GraphError>>()?;
        let edges = folded_links(doc)
            .into_iter()
            .map(|l| MaterialEdge {
                from: PinRef::new(euc_materials::NodeId(l.from.0), l.from_pin),
                to: PinRef::new(euc_materials::NodeId(l.to.0), l.to_pin),
            })
            .collect();
        Ok(MaterialGraph {
            graph_version: euc_materials::GRAPH_VERSION,
            domain: sections.domain,
            shading_model: sections.shading_model,
            nodes,
            edges,
            parameters: sections.parameters,
            static_switches: sections.static_switches,
        })
    }

    /// The document for a material graph.
    pub fn from_material(&self, graph: &MaterialGraph) -> Result<GraphDoc, GraphError> {
        let mut doc = GraphDoc::new(GraphDomain::Material);
        doc.nodes = graph
            .nodes
            .iter()
            .map(|n| {
                let mut node =
                    DocNode::new(NodeId(n.id.0), n.op.kind(), n.pos).with_params(op_params(&n.op));
                node.comment = n.comment.clone().unwrap_or_default();
                node
            })
            .collect();
        doc.links = graph
            .edges
            .iter()
            .map(|e| {
                DocLink::new(
                    NodeId(e.from.node.0),
                    &e.from.pin,
                    NodeId(e.to.node.0),
                    &e.to.pin,
                )
            })
            .collect();
        doc.extra = to_value(&Sections {
            domain: graph.domain,
            shading_model: graph.shading_model,
            parameters: graph.parameters.clone(),
            static_switches: graph.static_switches.clone(),
            comments: Vec::new(),
        })?;
        Ok(doc)
    }
}

impl GraphDomainAdapter for MaterialAdapter {
    fn domain(&self) -> GraphDomain {
        GraphDomain::Material
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["mgraph"]
    }

    /// `.mgraph` is shared with visual scripts; a material graph has `edges` with `op` nodes.
    fn sniff(&self, text: &str) -> bool {
        MaterialGraph::from_ron(text).is_ok()
    }

    fn catalogue(&self) -> &[NodeDesc] {
        &self.catalogue
    }

    fn pins(&self, doc: &GraphDoc, node: &DocNode) -> Option<NodePins> {
        let op = op_of(&node.kind, &node.params).ok()?;
        let inputs = match &op {
            NodeOp::Custom { inputs, .. } => inputs
                .iter()
                .map(|(name, ty)| PinDesc::new(name.clone(), pin_type(*ty)))
                .collect(),
            _ => op.inputs().iter().map(input_desc).collect(),
        };
        let outputs = op
            .output_names()
            .iter()
            .map(|name| PinDesc::new(*name, self.output_type(doc, node, name, 0)))
            .collect();
        Some(NodePins { inputs, outputs })
    }

    fn node_title(&self, node: &DocNode) -> String {
        match op_of(&node.kind, &node.params) {
            Ok(NodeOp::Parameter { name }) if !name.is_empty() => name,
            Ok(NodeOp::StaticSwitch { name }) if !name.is_empty() => format!("Switch {name}"),
            Ok(NodeOp::Swizzle { mask }) => format!("Swizzle .{mask}"),
            _ => title(&node.kind),
        }
    }

    /// The compiler's rule: any number fits a numeric input; an exact vector input takes a
    /// `Float` (splat) or a vector at least as wide (truncate). Textures and samplers match
    /// exactly.
    fn compat(&self, _domain: GraphDomain, from: &PinType, to: &PinType) -> Compat {
        match (width(from), width(to)) {
            _ if matches!(to, PinType::AnyOf(_)) => {
                if matches!(from, PinType::AnyOf(_)) || width(from).is_some() {
                    Compat::Ok
                } else {
                    Compat::Incompatible(format!("A {} is not a number", from.name()))
                }
            }
            (None, Some(_)) if matches!(from, PinType::AnyOf(_)) => Compat::Ok,
            (Some(have), Some(want)) => {
                if have == 1 || have >= want {
                    Compat::Ok
                } else {
                    Compat::Incompatible(format!(
                        "A {} is narrower than {}; add a Combine node to build it",
                        from.name(),
                        to.name()
                    ))
                }
            }
            _ if from == to => Compat::Ok,
            _ => Compat::Incompatible(format!("A {} does not fit {}", from.name(), to.name())),
        }
    }

    fn check_node(&self, node: &DocNode) -> Result<(), String> {
        if node.kind == REROUTE {
            return Ok(());
        }
        match op_of(&node.kind, &node.params)? {
            NodeOp::Constant { value } if value.is_empty() || value.len() > 4 => {
                Err("a constant holds one to four numbers".into())
            }
            _ => Ok(()),
        }
    }

    fn param_choices(&self, doc: &GraphDoc, node: &DocNode, param: &str) -> Vec<String> {
        let sections = Self::sections(doc);
        match (node.kind.as_str(), param) {
            ("material.parameter", "name") => {
                sections.parameters.into_iter().map(|p| p.name).collect()
            }
            ("material.static_switch", "name") => sections
                .static_switches
                .into_iter()
                .map(|s| s.name)
                .collect(),
            ("material.custom", "output") => ["Float", "Vec2", "Vec3", "Vec4"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn validate(&self, doc: &GraphDoc) -> Vec<GraphDiagnostic> {
        let graph = match self.to_material(doc) {
            Ok(graph) => graph,
            Err(error) => return vec![GraphDiagnostic::error(None, error.to_string())],
        };
        graph
            .validate(&ShaderIncludes::new())
            .into_iter()
            .map(|d| GraphDiagnostic {
                severity: if d.is_error() {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                node: d.node.map(|n| NodeId(n.0)),
                pin: d.pin.clone(),
                message: match (d.line, &d.include) {
                    (Some(line), Some(include)) => format!("{include}:{line}: {}", d.message),
                    (Some(line), None) => format!("shader line {line}: {}", d.message),
                    _ => d.message.clone(),
                },
            })
            .collect()
    }

    fn import(&self, text: &str) -> Result<GraphDoc, GraphError> {
        let graph = MaterialGraph::from_ron(text).map_err(|e| GraphError::Format(e.to_string()))?;
        let mut doc = self.from_material(&graph)?;
        let mut sections = Self::sections(&doc);
        sections.comments = comments::collect(text, &keys(&graph));
        doc.extra = to_value(&sections)?;
        if let Some(section) = EditorSection::read(text) {
            section.restore(&mut doc);
        }
        Ok(doc)
    }

    fn export(&self, doc: &GraphDoc) -> Result<String, GraphError> {
        let material = self.to_material(doc)?;
        let text = material
            .to_ron()
            .map_err(|e| GraphError::Format(e.to_string()))?;
        let text = EditorSection::of(doc, false).append(&text)?;
        let comments = Self::sections(doc).comments;
        Ok(comments::insert(&text, &comments, &keys(&material)))
    }

    fn starter(&self) -> GraphDoc {
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        graph.nodes[0].pos = [320.0, 0.0];
        self.from_material(&graph)
            .unwrap_or_else(|_| GraphDoc::new(GraphDomain::Material))
    }

    fn preview(&self) -> PreviewKind {
        PreviewKind::MaterialSphere
    }
}

/// Parameter-only: the two graphs differ in parameter defaults at most, so the preview can
/// set values on its instance instead of compiling again.
pub fn parameters_only(a: &MaterialGraph, b: &MaterialGraph) -> bool {
    let strip = |g: &MaterialGraph| {
        let mut g = g.clone();
        for p in &mut g.parameters {
            p.default = euc_materials::ParameterValue::Float(0.0);
            p.range = None;
            p.group.clear();
        }
        for n in &mut g.nodes {
            n.pos = [0.0, 0.0];
            n.comment = None;
        }
        g
    };
    strip(a) == strip(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_editor_graph::{Graph, PinRef as GraphPin};
    use euc_materials::ParameterValue;

    fn sample() -> MaterialGraph {
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        graph.parameters = vec![ParameterDecl::color("tint", [0.8, 0.2, 0.1, 1.0])];
        let tint = graph.add(NodeOp::Parameter {
            name: "tint".into(),
        });
        let rough = graph.add(NodeOp::Constant { value: vec![0.4] });
        let swizzle = graph.add(NodeOp::Swizzle { mask: "rgb".into() });
        graph.connect(tint, "out", swizzle, "x");
        graph.connect_output(swizzle, "out", "base_color");
        graph.connect_output(rough, "out", "roughness");
        graph.nodes[1].pos = [-300.0, 0.0];
        graph.nodes[2].comment = Some("Rough enough".into());
        graph
    }

    fn graph_of(doc: GraphDoc) -> Graph {
        Graph::new("m.mgraph", doc, std::sync::Arc::new(MaterialAdapter::new()))
    }

    #[test]
    fn the_palette_is_the_materials_node_library() {
        let adapter = MaterialAdapter::new();
        let library = euc_materials::catalogue();
        assert_eq!(adapter.catalogue().len(), library.len());
        for kind in library.iter().map(|d| d.kind) {
            let desc = adapter.catalogue().iter().find(|d| d.kind == kind).unwrap();
            assert!(!desc.docs.is_empty(), "{kind} has a summary");
        }
        let lerp = adapter
            .catalogue()
            .iter()
            .find(|d| d.kind == "material.lerp")
            .unwrap();
        let pins: Vec<&str> = lerp.inputs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(pins, ["a", "b", "t"]);
        assert_eq!(lerp.title, "Lerp");
        assert_eq!(lerp.category, ["Math"]);
    }

    #[test]
    fn files_round_trip_with_the_editor_section() {
        let adapter = MaterialAdapter::new();
        let original = sample();
        let mut doc = adapter.import(&original.to_ron().unwrap()).unwrap();
        assert_eq!(doc.nodes.len(), 4);
        assert_eq!(doc.nodes[2].comment, "Rough enough");
        // A comment box and a reroute live only in the editor section.
        doc.comments.push(euc_editor_graph::DocComment {
            id: NodeId(900),
            text: "Colour".into(),
            rect: [-400.0, -100.0, 300.0, 200.0],
            graph: String::new(),
        });
        let into = doc
            .links
            .iter()
            .position(|l| l.to_pin == "roughness")
            .unwrap();
        let link = doc.links.remove(into);
        doc.nodes
            .push(DocNode::new(NodeId(901), REROUTE, [-100.0, 80.0]));
        doc.links
            .push(DocLink::new(link.from, &link.from_pin, NodeId(901), "in"));
        doc.links
            .push(DocLink::new(NodeId(901), "out", link.to, &link.to_pin));
        let text = adapter.export(&doc).unwrap();
        // The materials crate reads the file as it is, editor section and all.
        let mut read = MaterialGraph::from_ron(&text).unwrap();
        read.edges.sort_by_key(|e| (e.to.node, e.to.pin.clone()));
        let mut want = original.clone();
        want.edges.sort_by_key(|e| (e.to.node, e.to.pin.clone()));
        assert_eq!(read, want, "reroutes fold into the direct edge");
        let back = adapter.import(&text).unwrap();
        assert_eq!(back.comments.len(), 1);
        assert!(back.nodes.iter().any(|n| n.kind == REROUTE));
        assert!(adapter.sniff(&text));
        assert!(!adapter.sniff("(graph_version: 1, nodes: [], links: [])"));
    }

    #[test]
    fn links_follow_the_compilers_type_rules() {
        let adapter = MaterialAdapter::new();
        let ok = |from: PinType, to: PinType| adapter.compat(GraphDomain::Material, &from, &to);
        assert_eq!(
            ok(PinType::Float, PinType::Vec3),
            Compat::Ok,
            "a float splats"
        );
        assert_eq!(
            ok(PinType::Vec4, PinType::Vec3),
            Compat::Ok,
            "a wider vector truncates"
        );
        assert!(
            matches!(ok(PinType::Vec2, PinType::Vec3), Compat::Incompatible(why) if why.contains("Combine"))
        );
        assert!(matches!(
            ok(PinType::Texture, PinType::Vec3),
            Compat::Incompatible(_)
        ));
        assert_eq!(ok(PinType::Texture, PinType::Texture), Compat::Ok);
        assert_eq!(ok(PinType::Vec2, numerics()), Compat::Ok);
        assert!(matches!(
            ok(PinType::Sampler, numerics()),
            Compat::Incompatible(_)
        ));

        let doc = adapter.from_material(&sample()).unwrap();
        let graph = graph_of(doc.clone());
        // Types flow from the parameter's declaration through the swizzle.
        let swizzle = doc
            .nodes
            .iter()
            .find(|n| n.kind == "material.swizzle")
            .unwrap();
        assert_eq!(graph.pins(swizzle).outputs[0].ty, PinType::Vec3);
        let tint = doc
            .nodes
            .iter()
            .find(|n| n.kind == "material.parameter")
            .unwrap();
        assert_eq!(graph.pins(tint).outputs[0].ty, PinType::Vec4);
        assert_eq!(graph.title(tint), "tint");
        let mut with_uv = doc.clone();
        with_uv
            .nodes
            .push(DocNode::new(NodeId(50), "material.tex_coord", [0.0, 0.0]));
        let graph = graph_of(with_uv);
        let output = doc
            .nodes
            .iter()
            .find(|n| n.kind == "material.output")
            .unwrap();
        let refused = graph.can_connect(
            &GraphPin::output(NodeId(50), "out"),
            &GraphPin::input(output.id, "base_color"),
        );
        assert!(matches!(refused, Compat::Incompatible(_)), "{refused:?}");
        let fine = graph.can_connect(
            &GraphPin::output(NodeId(50), "out"),
            &GraphPin::input(output.id, "metallic"),
        );
        assert_eq!(fine, Compat::Ok, "a Vec2 truncates into a float");
    }

    #[test]
    fn the_compilers_diagnostics_land_on_nodes() {
        let adapter = MaterialAdapter::new();
        let mut graph = sample();
        let lerp = graph.add(NodeOp::Lerp);
        graph.connect_output(lerp, "out", "emissive");
        let doc = adapter.from_material(&graph).unwrap();
        let diagnostics = adapter.validate(&doc);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.node == Some(NodeId(lerp.0)) && d.severity == Severity::Error),
            "{diagnostics:?}"
        );
        let good = adapter.from_material(&sample()).unwrap();
        assert!(adapter
            .validate(&good)
            .iter()
            .all(|d| d.severity != Severity::Error));
        // Settings that do not make a node are refused before they reach the document.
        let mut bad = DocNode::new(NodeId(7), "material.constant", [0.0, 0.0]);
        bad.params = euc_editor_graph::json::object(vec![("value", Value::List(vec![]))]);
        assert!(adapter.check_node(&bad).is_err());
        bad.params = Value::Str("nonsense".into());
        assert!(adapter.check_node(&bad).is_err());
        let parameter = good
            .nodes
            .iter()
            .find(|n| n.kind == "material.parameter")
            .unwrap();
        assert_eq!(
            adapter.param_choices(&good, parameter, "name"),
            vec!["tint".to_string()]
        );
    }

    #[test]
    fn a_change_to_parameter_values_alone_needs_no_compile() {
        let a = sample();
        let mut b = a.clone();
        b.parameters[0].default = ParameterValue::Vec4([0.1, 0.9, 0.1, 1.0]);
        b.nodes[1].pos = [5.0, 5.0];
        assert!(parameters_only(&a, &b));
        let mut c = a.clone();
        c.nodes[2].op = NodeOp::Constant { value: vec![0.9] };
        assert!(!parameters_only(&a, &c));
    }

    #[test]
    fn op_settings_round_trip_through_values() {
        for desc in euc_materials::catalogue() {
            let params = op_params(&desc.template);
            assert_eq!(
                op_of(desc.kind, &params).unwrap(),
                desc.template,
                "{}",
                desc.kind
            );
        }
    }

    /// The studio's sample material (`engine/content/graphs/banded_paint.mgraph`): bands of a
    /// tint and a cream across V. `EUC_WRITE_SAMPLES=1` writes the file again.
    fn banded_paint() -> MaterialGraph {
        let mut g = MaterialGraph::new(MaterialDomain::Surface);
        g.parameters = vec![
            ParameterDecl::color("tint", [0.62, 0.22, 0.08, 1.0]),
            ParameterDecl::float("bands", 24.0),
            ParameterDecl::float("roughness", 0.45),
        ];
        let at = |g: &mut MaterialGraph, op: NodeOp, pos: [f32; 2]| {
            let id = g.add(op);
            if let Some(node) = g.nodes.iter_mut().find(|n| n.id == id) {
                node.pos = pos;
            }
            id
        };
        let uv = at(&mut g, NodeOp::TexCoord, [-900.0, 0.0]);
        let v = at(&mut g, NodeOp::Swizzle { mask: "y".into() }, [-700.0, 0.0]);
        let bands = at(
            &mut g,
            NodeOp::Parameter {
                name: "bands".into(),
            },
            [-700.0, 120.0],
        );
        let scaled = at(&mut g, NodeOp::Multiply, [-500.0, 40.0]);
        let wave = at(&mut g, NodeOp::Sin, [-320.0, 40.0]);
        let mask = at(&mut g, NodeOp::Saturate, [-160.0, 40.0]);
        let tint = at(
            &mut g,
            NodeOp::Parameter {
                name: "tint".into(),
            },
            [-500.0, -200.0],
        );
        let rgb = at(
            &mut g,
            NodeOp::Swizzle { mask: "rgb".into() },
            [-320.0, -200.0],
        );
        let cream = at(
            &mut g,
            NodeOp::Constant {
                value: vec![0.86, 0.80, 0.66],
            },
            [-320.0, -320.0],
        );
        let mix = at(&mut g, NodeOp::Lerp, [0.0, -160.0]);
        let rough = at(
            &mut g,
            NodeOp::Parameter {
                name: "roughness".into(),
            },
            [0.0, 120.0],
        );
        let metal = at(&mut g, NodeOp::Constant { value: vec![0.0] }, [0.0, 240.0]);
        g.connect(uv, "out", v, "x");
        g.connect(v, "out", scaled, "a");
        g.connect(bands, "out", scaled, "b");
        g.connect(scaled, "out", wave, "x");
        g.connect(wave, "out", mask, "x");
        g.connect(tint, "out", rgb, "x");
        g.connect(rgb, "out", mix, "a");
        g.connect(cream, "out", mix, "b");
        g.connect(mask, "out", mix, "t");
        g.connect_output(mix, "out", "base_color");
        g.connect_output(rough, "out", "roughness");
        g.connect_output(metal, "out", "metallic");
        if let Some(output) = g.nodes.iter_mut().find(|n| matches!(n.op, NodeOp::Output)) {
            output.pos = [260.0, 0.0];
        }
        g
    }

    #[test]
    fn the_sample_material_is_current_and_compiles() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../content/graphs/banded_paint.mgraph");
        let adapter = MaterialAdapter::new();
        let built = banded_paint();
        if std::env::var_os("EUC_WRITE_SAMPLES").is_some() {
            let doc = adapter.from_material(&built).unwrap();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, adapter.export(&doc).unwrap()).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(MaterialGraph::from_ron(&text).unwrap(), built);
        let doc = adapter.import(&text).unwrap();
        let problems = adapter.validate(&doc);
        assert!(problems.is_empty(), "{problems:?}");
    }

    /// Saving a material graph keeps every comment in its file, each by the node, edge,
    /// parameter or field it was written next to. A deleted node's comment, and its edges',
    /// move to the end of their lists.
    #[test]
    fn a_material_file_keeps_every_comment_through_open_edit_and_save() {
        use crate::comments::testing::{file_comments, line_of, open_edit_save, with_comments};
        use euc_editor_graph::GraphModel;
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../content/graphs/banded_paint.mgraph"),
        )
        .unwrap();
        let edge = std::cell::Cell::new(0);
        let (body, mut added) = with_comments(
            &text,
            |line| {
                let t = line.trim();
                if let Some(id) = t.strip_prefix("id: (").and_then(|r| r.strip_suffix("),")) {
                    return Some(format!("// node {id}"));
                }
                if let Some(name) = t
                    .strip_prefix("name: \"")
                    .and_then(|r| r.strip_suffix("\","))
                {
                    return line
                        .starts_with("            n")
                        .then(|| format!("// parameter {name}"));
                }
                (t == "edges: [").then(|| "/* The edges, outputs to inputs. */".to_string())
            },
            |line| {
                let t = line.trim();
                if line == "            from: (" {
                    edge.set(edge.get() + 1);
                    return Some(format!("// edge {}", edge.get()));
                }
                (t == "domain: Surface,").then(|| "// lit".to_string())
            },
        );
        let hand = format!("// Banded paint.\n{body}// The end.\n");
        added.extend(["// Banded paint.".to_string(), "// The end.".to_string()]);
        let mut before = file_comments(&hand);
        before.sort();
        added.sort();
        assert_eq!(before, added, "{hand}");
        assert!(before.len() > 20);
        let gone: Vec<usize> = MaterialGraph::from_ron(&text)
            .unwrap()
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.from.node.0 == 2 || e.to.node.0 == 2)
            .map(|(k, _)| k + 1)
            .collect();
        assert!(!gone.is_empty());

        let saved = open_edit_save("banded_paint.mgraph", &hand, |graph| {
            let (_, add) = graph
                .add_node_in("material.time", [-900.0, 300.0], "")
                .unwrap();
            vec![
                add,
                graph.move_nodes(&[(NodeId(1), [-960.0, 20.0])]),
                graph.remove_nodes(&[NodeId(2)]).unwrap(),
            ]
        });
        let after = file_comments(&saved);
        for c in &before {
            assert!(after.contains(c), "keeps {c}:\n{saved}");
        }
        let graph = MaterialGraph::from_ron(&saved).unwrap();
        assert!(graph.nodes.iter().all(|n| n.id.0 != 2), "the edit is saved");
        assert!(graph.nodes.iter().any(|n| n.op == NodeOp::Time));
        // Each comment is still by what it was written next to.
        for n in graph.nodes.iter().filter(|n| n.op != NodeOp::Time) {
            let id = n.id.0;
            assert_eq!(
                line_of(&saved, &format!("// node {id}")) + 2,
                line_of(&saved, &format!("id: ({id}),")),
                "{saved}"
            );
        }
        let edges = line_of(&saved, "edges: [");
        assert_eq!(line_of(&saved, "The edges, outputs to inputs."), edges - 1);
        assert!(
            line_of(&saved, "// node 2") < edges,
            "a deleted node's comment ends the nodes"
        );
        for k in &gone {
            assert!(line_of(&saved, &format!("// edge {k}")) > edges);
            assert!(line_of(&saved, &format!("// edge {k}")) < line_of(&saved, "parameters: ["));
        }
        for p in &graph.parameters {
            assert_eq!(
                line_of(&saved, &format!("// parameter {}", p.name)) + 2,
                saved
                    .lines()
                    .position(|l| l == format!("            name: \"{}\",", p.name))
                    .unwrap(),
            );
        }
        assert!(saved.contains("    domain: Surface, // lit\n"));
        assert!(saved.starts_with("// Banded paint.\n("));
        assert!(saved.ends_with(")\n// The end.\n"), "{saved}");
        // Opening and saving again changes nothing.
        assert_eq!(
            open_edit_save("banded_paint.mgraph", &saved, |_| Vec::new()),
            saved
        );
    }
}
