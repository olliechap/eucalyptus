//! Identity, pins, node descriptions, diagnostics and errors shared by every graph domain.

use std::fmt;

use mer_reflect::Value;
use serde::{Deserialize, Serialize};

/// A node's id. It is random when the node is made (below 2^53, so JSON readers keep it
/// exact), stays with the node for its whole life and is never derived from a list index.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u64);

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A pin's name on its node: `a`, `out`, `base_color`.
pub type PinName = String;

/// A node kind's stable id: `material.lerp`, `script.branch`, `math.add`.
pub type NodeKindId = String;

/// Which side of a node a pin is on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum PinDir {
    In,
    Out,
}

/// One pin of one node.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub struct PinRef {
    pub node: NodeId,
    pub pin: PinName,
    pub dir: PinDir,
}

impl PinRef {
    pub fn output(node: NodeId, pin: impl Into<String>) -> Self {
        Self {
            node,
            pin: pin.into(),
            dir: PinDir::Out,
        }
    }

    pub fn input(node: NodeId, pin: impl Into<String>) -> Self {
        Self {
            node,
            pin: pin.into(),
            dir: PinDir::In,
        }
    }
}

impl fmt::Display for PinRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.node, self.pin)
    }
}

/// A wire from an output pin to an input pin. Links are identified by their four ends.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub struct Link {
    pub from: PinRef,
    pub to: PinRef,
}

impl Link {
    pub fn new(from: NodeId, from_pin: &str, to: NodeId, to_pin: &str) -> Self {
        Self {
            from: PinRef::output(from, from_pin),
            to: PinRef::input(to, to_pin),
        }
    }
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} -> {}", self.from, self.to)
    }
}

/// What a pin carries. Domains map their own types onto these.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum PinType {
    Bool,
    Int,
    Float,
    Vec2,
    Vec3,
    Vec4,
    Colour,
    Texture,
    Sampler,
    /// An animation pose.
    Pose,
    /// Execution order in visual scripts.
    Exec,
    /// An entity handle.
    Entity,
    Event(String),
    /// Any of these; resolved on connect.
    AnyOf(Vec<PinType>),
    /// Anything. Reroutes take this until they are connected.
    Any,
    /// A domain's own type, such as `anim.state`.
    Domain(String),
}

/// How a pin is drawn. Every pin colour is paired with a shape, so type never depends on
/// colour alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PinShape {
    /// Scalars: bool, int, float, entity.
    Circle,
    /// Vectors and colours: a ring with a dot.
    Ring,
    /// Resources and domain types: textures, samplers, poses, states.
    Square,
    /// Execution.
    Triangle,
    /// Events.
    Diamond,
}

impl PinType {
    /// The name people read: `Float`, `Vec3`, `Float or Vec3`.
    pub fn name(&self) -> String {
        match self {
            PinType::Bool => "Bool".into(),
            PinType::Int => "Int".into(),
            PinType::Float => "Float".into(),
            PinType::Vec2 => "Vec2".into(),
            PinType::Vec3 => "Vec3".into(),
            PinType::Vec4 => "Vec4".into(),
            PinType::Colour => "Colour".into(),
            PinType::Texture => "Texture".into(),
            PinType::Sampler => "Sampler".into(),
            PinType::Pose => "Pose".into(),
            PinType::Exec => "Exec".into(),
            PinType::Entity => "Entity".into(),
            PinType::Event(name) => format!("Event {name}"),
            PinType::AnyOf(types) => types
                .iter()
                .map(PinType::name)
                .collect::<Vec<_>>()
                .join(" or "),
            PinType::Any => "Any".into(),
            PinType::Domain(name) => name.clone(),
        }
    }

    pub fn shape(&self) -> PinShape {
        match self {
            PinType::Bool | PinType::Int | PinType::Float | PinType::Entity | PinType::Any => {
                PinShape::Circle
            }
            PinType::Vec2 | PinType::Vec3 | PinType::Vec4 | PinType::Colour => PinShape::Ring,
            PinType::Exec => PinShape::Triangle,
            PinType::Event(_) => PinShape::Diamond,
            PinType::AnyOf(types) => types.first().map_or(PinShape::Circle, PinType::shape),
            PinType::Texture | PinType::Sampler | PinType::Pose | PinType::Domain(_) => {
                PinShape::Square
            }
        }
    }

    /// The pin's colour, from a colour-blind safe set (Okabe-Ito). Always drawn with
    /// [`PinType::shape`].
    pub fn colour(&self) -> [u8; 3] {
        match self {
            PinType::Bool => [213, 94, 0],
            PinType::Int => [0, 158, 115],
            PinType::Float => [86, 180, 233],
            PinType::Vec2 => [240, 228, 66],
            PinType::Vec3 => [230, 159, 0],
            PinType::Vec4 | PinType::Colour => [204, 121, 167],
            PinType::Texture | PinType::Sampler => [0, 114, 178],
            PinType::Pose => [0, 158, 115],
            PinType::Exec => [220, 220, 220],
            PinType::Entity => [0, 114, 178],
            PinType::Event(_) => [213, 94, 0],
            PinType::AnyOf(types) => types.first().map_or([150, 150, 150], PinType::colour),
            PinType::Any => [150, 150, 150],
            PinType::Domain(_) => [180, 180, 180],
        }
    }

    /// True when a value of type `from` fits this pin with no conversion.
    pub fn accepts(&self, from: &PinType) -> bool {
        match (self, from) {
            (PinType::Any, _) | (_, PinType::Any) => true,
            (a, b) if a == b => true,
            (PinType::AnyOf(options), PinType::AnyOf(given)) => {
                given.iter().any(|g| options.iter().any(|o| o.accepts(g)))
            }
            (PinType::AnyOf(options), other) => options.iter().any(|o| o.accepts(other)),
            (this, PinType::AnyOf(given)) => given.iter().any(|g| this.accepts(g)),
            _ => false,
        }
    }
}

/// A node kind's flags.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct NodeFlags(pub u8);

impl NodeFlags {
    pub const NONE: NodeFlags = NodeFlags(0);
    /// No side effects; the same inputs give the same outputs.
    pub const PURE: NodeFlags = NodeFlags(1);
    pub const SIDE_EFFECTS: NodeFlags = NodeFlags(2);
    /// Takes more than one tick or frame.
    pub const LATENT: NodeFlags = NodeFlags(4);
    pub const DEPRECATED: NodeFlags = NodeFlags(8);
    /// Made by the editor, such as a conversion or a reroute; not in the palette.
    pub const HIDDEN: NodeFlags = NodeFlags(16);

    pub fn contains(self, other: NodeFlags) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn with(self, other: NodeFlags) -> NodeFlags {
        NodeFlags(self.0 | other.0)
    }
}

/// One pin of a node kind.
#[derive(Clone, PartialEq, Debug)]
pub struct PinDesc {
    pub name: PinName,
    pub ty: PinType,
    /// The node works without a link here.
    pub optional: bool,
    /// The value used when nothing is linked.
    pub default: Option<Value>,
    /// Takes more than one link. Inputs take one unless this is set; outputs take many.
    pub multi: bool,
}

impl PinDesc {
    pub fn new(name: impl Into<String>, ty: PinType) -> Self {
        Self {
            name: name.into(),
            ty,
            optional: false,
            default: None,
            multi: false,
        }
    }

    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    pub fn default_value(mut self, value: Value) -> Self {
        self.default = Some(value);
        self.optional = true;
        self
    }

    pub fn multi(mut self) -> Self {
        self.multi = true;
        self
    }
}

/// A node kind in a domain's catalogue. Adapters build these from the domain crate's node
/// types, never from a hand-kept list.
#[derive(Clone, PartialEq, Debug)]
pub struct NodeDesc {
    /// Stable id, such as `material.lerp`.
    pub kind: NodeKindId,
    /// The graph style it belongs in.
    pub domain: GraphDomain,
    pub title: String,
    /// The palette path, such as `["Math"]`.
    pub category: Vec<String>,
    pub keywords: Vec<String>,
    pub inputs: Vec<PinDesc>,
    pub outputs: Vec<PinDesc>,
    /// The parameters a new node starts with, edited inline. A struct, or `Unit` for none.
    pub params: Value,
    pub docs: String,
    pub colour: [u8; 3],
    pub flags: NodeFlags,
}

impl NodeDesc {
    pub fn new(kind: impl Into<String>, domain: GraphDomain, title: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            domain,
            title: title.into(),
            category: Vec::new(),
            keywords: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            params: Value::Unit,
            docs: String::new(),
            colour: [120, 120, 120],
            flags: NodeFlags::NONE,
        }
    }

    pub fn category(mut self, path: &[&str]) -> Self {
        self.category = path.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn keywords(mut self, words: &[&str]) -> Self {
        self.keywords = words.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn input(mut self, pin: PinDesc) -> Self {
        self.inputs.push(pin);
        self
    }

    pub fn output(mut self, pin: PinDesc) -> Self {
        self.outputs.push(pin);
        self
    }

    pub fn params(mut self, params: Value) -> Self {
        self.params = params;
        self
    }

    pub fn docs(mut self, docs: impl Into<String>) -> Self {
        self.docs = docs.into();
        self
    }

    pub fn colour(mut self, colour: [u8; 3]) -> Self {
        self.colour = colour;
        self
    }

    pub fn flags(mut self, flags: NodeFlags) -> Self {
        self.flags = flags;
        self
    }

    /// The catalogue entry as JSON, for `graph.catalogue` and generate tasks.
    pub fn to_json(&self) -> serde_json::Value {
        let pins = |pins: &[PinDesc]| -> Vec<serde_json::Value> {
            pins.iter()
                .map(|pin| {
                    serde_json::json!({
                        "name": pin.name,
                        "type": pin.ty.name(),
                        "optional": pin.optional,
                        "multi": pin.multi,
                        "default": pin.default.as_ref().map(crate::json::value_to_json),
                    })
                })
                .collect()
        };
        serde_json::json!({
            "kind": self.kind,
            "domain": self.domain.as_str(),
            "title": self.title,
            "category": self.category,
            "keywords": self.keywords,
            "inputs": pins(&self.inputs),
            "outputs": pins(&self.outputs),
            "params": crate::json::value_to_json(&self.params),
            "params_schema": crate::json::schema_of(&self.params),
            "docs": self.docs,
        })
    }
}

/// The pins one node has. Most come from its [`NodeDesc`]; some domains add pins per node.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct NodePins {
    pub inputs: Vec<PinDesc>,
    pub outputs: Vec<PinDesc>,
}

impl NodePins {
    pub fn get(&self, dir: PinDir, name: &str) -> Option<&PinDesc> {
        match dir {
            PinDir::In => self.inputs.iter().find(|pin| pin.name == name),
            PinDir::Out => self.outputs.iter().find(|pin| pin.name == name),
        }
    }
}

/// Whether two pins can be linked.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Compat {
    Ok,
    /// They can, through a conversion node of this kind the editor puts between them.
    Convert(NodeKindId),
    /// They cannot, and why, in words for the person.
    Incompatible(String),
}

impl Compat {
    pub fn allowed(&self) -> bool {
        !matches!(self, Compat::Incompatible(_))
    }
}

/// The kinds of graph. Each has an adapter in `mer_editor_graph_domains`, except the toy
/// `test.math` domain the framework tests use.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum GraphDomain {
    Material,
    AnimBlend,
    AnimStateMachine,
    Script,
    TestMath,
}

/// How a graph's nodes relate, which picks the layout and the link rules.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GraphStyle {
    /// Values flow along links; no cycles. Layered layout.
    Dataflow,
    /// States and transitions; cycles and many links per pin. Stress layout.
    StateMachine,
}

impl GraphDomain {
    pub const ALL: [GraphDomain; 5] = [
        GraphDomain::Material,
        GraphDomain::AnimBlend,
        GraphDomain::AnimStateMachine,
        GraphDomain::Script,
        GraphDomain::TestMath,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            GraphDomain::Material => "material",
            GraphDomain::AnimBlend => "anim.blend",
            GraphDomain::AnimStateMachine => "anim.state_machine",
            GraphDomain::Script => "script",
            GraphDomain::TestMath => "test.math",
        }
    }

    pub fn parse(text: &str) -> Option<GraphDomain> {
        Self::ALL.into_iter().find(|domain| domain.as_str() == text)
    }

    pub fn title(self) -> &'static str {
        match self {
            GraphDomain::Material => "Material",
            GraphDomain::AnimBlend => "Animation blend tree",
            GraphDomain::AnimStateMachine => "Animation state machine",
            GraphDomain::Script => "Visual script",
            GraphDomain::TestMath => "Test math",
        }
    }

    pub fn style(self) -> GraphStyle {
        match self {
            GraphDomain::AnimStateMachine => GraphStyle::StateMachine,
            _ => GraphStyle::Dataflow,
        }
    }
}

/// How bad a diagnostic is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// A problem the domain's validator found, on a node or pin when it names one.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct GraphDiagnostic {
    pub severity: Severity,
    pub node: Option<NodeId>,
    pub pin: Option<PinName>,
    pub message: String,
}

impl GraphDiagnostic {
    pub fn error(node: Option<NodeId>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            node,
            pin: None,
            message: message.into(),
        }
    }

    pub fn warning(node: Option<NodeId>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            node,
            pin: None,
            message: message.into(),
        }
    }

    pub fn on_pin(mut self, pin: impl Into<String>) -> Self {
        self.pin = Some(pin.into());
        self
    }
}

/// The preview a domain shows beside its graph.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewKind {
    MaterialSphere,
    AnimCharacter,
    ScriptDebug,
    None,
}

/// What went wrong with a graph edit or a graph file.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum GraphError {
    #[error("unknown node kind {0}")]
    UnknownKind(String),
    #[error("there is no node {0}")]
    UnknownNode(NodeId),
    #[error("node {node} has no pin {pin}")]
    UnknownPin { node: NodeId, pin: String },
    #[error("there is no link {0}")]
    UnknownLink(String),
    #[error("cannot connect {from} to {to}: {reason}")]
    Incompatible {
        from: PinRef,
        to: PinRef,
        reason: String,
    },
    #[error("connection would create a cycle in a graph that cannot have cycles")]
    Cycle,
    #[error("no graph editor handles {0}")]
    UnknownDomain(String),
    #[error("not a graph document: {0}")]
    Format(String),
    #[error("{0}")]
    Domain(String),
}
