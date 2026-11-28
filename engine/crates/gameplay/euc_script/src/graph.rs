//! The visual-script graph asset: nodes, typed pins, links and variables, stored as RON.

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_ecs::Entity;
use euc_math::{Quat, Transform, Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};

use crate::api::ApiVersion;
use crate::ScriptError;

/// The graph format this build reads and writes.
pub const GRAPH_VERSION: u16 = 1;

/// File extension of a graph asset.
pub const GRAPH_EXTENSION: &str = "mgraph";

/// A node's id, stable across edits of one graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u64);

/// A pin's name on its node, such as `then` or `value`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PinId(pub String);

impl From<&str> for PinId {
    fn from(name: &str) -> Self {
        Self(name.to_string())
    }
}

impl std::fmt::Display for PinId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// One end of a link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinRef {
    pub node: NodeId,
    pub pin: PinId,
}

/// A link from an output pin to an input pin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphLink {
    pub from: PinRef,
    pub to: PinRef,
}

/// The type of a pin. `Exec` pins carry control flow; the rest carry values.
///
/// The vector, rotation and transform pins are `f32`, in a local frame, as `euc_math`'s types
/// are. A `WorldPos` (`f64`) has no pin: it stays host-side, and a host hands a graph a `Vec3`
/// relative to an origin it chooses (SCRIPT-20).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PinType {
    Exec,
    Bool,
    Int,
    Float,
    Vec3,
    Entity,
    Vec2,
    Vec4,
    /// A unit quaternion, `euc_math::Quat`.
    Quat,
    /// Translation, rotation and scale, `euc_math::Transform`.
    Transform,
}

impl PinType {
    /// Whether a value of type `self` may feed a pin of type `to`. `Int` widens to `Float`.
    pub fn converts_to(self, to: PinType) -> bool {
        self == to || (self == PinType::Int && to == PinType::Float)
    }

    pub fn name(self) -> &'static str {
        match self {
            PinType::Exec => "Exec",
            PinType::Bool => "Bool",
            PinType::Int => "Int",
            PinType::Float => "Float",
            PinType::Vec3 => "Vec3",
            PinType::Entity => "Entity",
            PinType::Vec2 => "Vec2",
            PinType::Vec4 => "Vec4",
            PinType::Quat => "Quat",
            PinType::Transform => "Transform",
        }
    }
}

/// A literal in a graph file: a node parameter, a pin default or a variable's start value.
/// RON writes it bare: `true`, `3`, `0.5`, `(1.0, 2.0)`, `(1.0, 2.0, 3.0)`,
/// `(1.0, 2.0, 3.0, 4.0)`, `((1.0, 2.0, 3.0), (0.0, 0.0, 0.0, 1.0), (1.0, 1.0, 1.0))`,
/// `"name"`.
///
/// A four-number tuple is a `Vec4` or, written `(x, y, z, w)` as the math spec's text form has
/// it, a `Quat`: the pin it feeds says which. A transform is translation, rotation and scale.
/// A quaternion literal must be a unit one (within `Quat::is_normalized`'s 1e-4); one that is
/// not fits no pin, so the type checker reports it rather than a graph rotating by it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Literal {
    Bool(bool),
    Int(i64),
    Float(f64),
    Vec3([f32; 3]),
    Vec2([f32; 2]),
    Vec4([f32; 4]),
    Transform([f32; 3], [f32; 4], [f32; 3]),
    Text(String),
}

fn unit_quat(q: [f32; 4]) -> Option<Quat> {
    let q = Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    };
    q.is_normalized().then_some(q)
}

fn vec3(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

impl Literal {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Literal::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Literal::Int(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Literal::Bool(v) => Some(*v),
            _ => None,
        }
    }

    /// The literal as a value of type `ty`, if it fits. Ints widen to floats.
    pub fn to_value(&self, ty: PinType) -> Option<Value> {
        match (self, ty) {
            (Literal::Bool(v), PinType::Bool) => Some(Value::Bool(*v)),
            (Literal::Int(v), PinType::Int) => Some(Value::Int(*v)),
            (Literal::Int(v), PinType::Float) => Some(Value::Float(*v as f64)),
            (Literal::Float(v), PinType::Float) => Some(Value::Float(*v)),
            (Literal::Vec3(v), PinType::Vec3) => Some(Value::Vec3(vec3(*v))),
            (Literal::Vec2(v), PinType::Vec2) => Some(Value::Vec2(Vec2::new(v[0], v[1]))),
            (Literal::Vec4(v), PinType::Vec4) => {
                Some(Value::Vec4(Vec4::new(v[0], v[1], v[2], v[3])))
            }
            (Literal::Vec4(q), PinType::Quat) => unit_quat(*q).map(Value::Quat),
            (Literal::Transform(t, r, s), PinType::Transform) => {
                Some(Value::Transform(Transform {
                    translation: vec3(*t),
                    rotation: unit_quat(*r)?,
                    scale: vec3(*s),
                }))
            }
            _ => None,
        }
    }
}

/// A runtime value on a pin, in a variable or passed to the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    Vec3(Vec3),
    /// `None` is "no entity".
    Entity(Option<Entity>),
    Vec2(Vec2),
    Vec4(Vec4),
    Quat(Quat),
    Transform(Transform),
}

impl Value {
    /// The zero value of a data type. `Exec` has none and gets `Bool(false)`.
    pub fn default_for(ty: PinType) -> Value {
        match ty {
            PinType::Exec | PinType::Bool => Value::Bool(false),
            PinType::Int => Value::Int(0),
            PinType::Float => Value::Float(0.0),
            PinType::Vec3 => Value::Vec3(Vec3::ZERO),
            PinType::Entity => Value::Entity(None),
            PinType::Vec2 => Value::Vec2(Vec2::ZERO),
            PinType::Vec4 => Value::Vec4(Vec4::ZERO),
            PinType::Quat => Value::Quat(Quat::IDENTITY),
            PinType::Transform => Value::Transform(Transform::IDENTITY),
        }
    }

    pub fn ty(&self) -> PinType {
        match self {
            Value::Bool(_) => PinType::Bool,
            Value::Int(_) => PinType::Int,
            Value::Float(_) => PinType::Float,
            Value::Vec3(_) => PinType::Vec3,
            Value::Entity(_) => PinType::Entity,
            Value::Vec2(_) => PinType::Vec2,
            Value::Vec4(_) => PinType::Vec4,
            Value::Quat(_) => PinType::Quat,
            Value::Transform(_) => PinType::Transform,
        }
    }

    /// The value converted to `ty`, if allowed. Ints widen to floats.
    pub fn convert(self, ty: PinType) -> Option<Value> {
        match (self, ty) {
            (Value::Int(v), PinType::Float) => Some(Value::Float(v as f64)),
            (v, ty) if v.ty() == ty => Some(v),
            _ => None,
        }
    }

    pub fn as_bool(self) -> Option<bool> {
        match self {
            Value::Bool(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_int(self) -> Option<i64> {
        match self {
            Value::Int(v) => Some(v),
            _ => None,
        }
    }

    /// A float, or an int widened to one.
    pub fn as_float(self) -> Option<f64> {
        match self {
            Value::Float(v) => Some(v),
            Value::Int(v) => Some(v as f64),
            _ => None,
        }
    }

    pub fn as_vec3(self) -> Option<Vec3> {
        match self {
            Value::Vec3(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_vec2(self) -> Option<Vec2> {
        match self {
            Value::Vec2(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_vec4(self) -> Option<Vec4> {
        match self {
            Value::Vec4(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_quat(self) -> Option<Quat> {
        match self {
            Value::Quat(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_transform(self) -> Option<Transform> {
        match self {
            Value::Transform(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_entity(self) -> Option<Option<Entity>> {
        match self {
            Value::Entity(v) => Some(v),
            _ => None,
        }
    }
}

/// One node in a graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: NodeId,
    /// Stable kind name, such as `flow.branch` or `host.get`.
    pub kind: String,
    /// Position in the editor. The runtime ignores it.
    #[serde(default)]
    pub pos: [f32; 2],
    /// Settings of the node, such as a variable name or an event name.
    #[serde(default)]
    pub params: BTreeMap<String, Literal>,
    /// Values for input pins that have no link.
    #[serde(default)]
    pub pin_defaults: BTreeMap<PinId, Literal>,
    #[serde(default)]
    pub comment: Option<String>,
}

/// A graph variable. Its value lives in the running module and survives hot reload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphVariable {
    pub name: String,
    pub ty: PinType,
    #[serde(default)]
    pub default: Option<Literal>,
}

/// An editor grouping of nodes. The runtime ignores it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphGroup {
    pub name: String,
    #[serde(default)]
    pub nodes: Vec<NodeId>,
}

fn no_asset() -> AssetId {
    AssetId::NONE
}

/// A visual-script graph asset (`.mgraph`). It uses the graph-tools header (`graph_version`,
/// `nodes`, `links`, `groups`) plus the script sections `api_version` and `variables`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptGraph {
    pub graph_version: u16,
    pub api_version: ApiVersion,
    #[serde(default)]
    pub nodes: Vec<GraphNode>,
    #[serde(default)]
    pub links: Vec<GraphLink>,
    #[serde(default)]
    pub variables: Vec<GraphVariable>,
    #[serde(default)]
    pub groups: Vec<GraphGroup>,
    /// The asset this graph was loaded from. Not stored in the file.
    #[serde(skip, default = "no_asset")]
    pub source: AssetId,
}

impl ScriptGraph {
    /// An empty graph written against `api_version`.
    pub fn new(api_version: ApiVersion) -> Self {
        Self {
            graph_version: GRAPH_VERSION,
            api_version,
            nodes: Vec::new(),
            links: Vec::new(),
            variables: Vec::new(),
            groups: Vec::new(),
            source: AssetId::NONE,
        }
    }

    /// Parses graph RON. Newer graph versions are refused.
    pub fn from_ron(text: &str) -> Result<Self, ScriptError> {
        let graph: Self =
            euc_reflect::from_ron(text).map_err(|err| ScriptError::Parse(err.to_string()))?;
        if graph.graph_version > GRAPH_VERSION {
            return Err(ScriptError::GraphVersion(graph.graph_version));
        }
        Ok(graph)
    }

    /// Parses graph RON loaded from `path`, and records the asset id of that path.
    pub fn load(path: &str, text: &str) -> Result<Self, ScriptError> {
        let mut graph = Self::from_ron(text)?;
        graph.source = AssetId::from_path(path);
        Ok(graph)
    }

    pub fn to_ron(&self) -> Result<String, ScriptError> {
        euc_reflect::to_ron(self).map_err(|err| ScriptError::Parse(err.to_string()))
    }

    pub fn node(&self, id: NodeId) -> Option<&GraphNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut GraphNode> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    /// Adds a node of `kind` with the next free id.
    pub fn add(&mut self, kind: &str) -> NodeId {
        let id = NodeId(self.nodes.iter().map(|n| n.id.0 + 1).max().unwrap_or(1));
        self.nodes.push(GraphNode {
            id,
            kind: kind.to_string(),
            pos: [0.0, 0.0],
            params: BTreeMap::new(),
            pin_defaults: BTreeMap::new(),
            comment: None,
        });
        id
    }

    /// Adds a node with parameters.
    pub fn add_with(&mut self, kind: &str, params: &[(&str, Literal)]) -> NodeId {
        let id = self.add(kind);
        if let Some(node) = self.node_mut(id) {
            for (name, value) in params {
                node.params.insert((*name).to_string(), value.clone());
            }
        }
        id
    }

    /// Links `from.from_pin` to `to.to_pin`.
    pub fn connect(&mut self, from: NodeId, from_pin: &str, to: NodeId, to_pin: &str) {
        self.links.push(GraphLink {
            from: PinRef {
                node: from,
                pin: from_pin.into(),
            },
            to: PinRef {
                node: to,
                pin: to_pin.into(),
            },
        });
    }

    /// Sets the value an unlinked input pin uses.
    pub fn set_default(&mut self, node: NodeId, pin: &str, value: Literal) {
        if let Some(node) = self.node_mut(node) {
            node.pin_defaults.insert(pin.into(), value);
        }
    }

    /// Declares a variable.
    pub fn add_variable(&mut self, name: &str, ty: PinType, default: Option<Literal>) {
        self.variables.push(GraphVariable {
            name: name.to_string(),
            ty,
            default,
        });
    }
}
