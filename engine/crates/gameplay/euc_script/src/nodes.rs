//! The core node kinds and the pins each one has.

use crate::api::{ApiItemKind, ScriptApi};
use crate::graph::{GraphNode, GraphVariable, Literal, PinType};
use crate::ir::{BinaryOp, Compound, EntryEvent, TernaryOp, UnaryOp};

/// Most outputs a `flow.sequence` node may have.
pub const MAX_SEQUENCE_OUTPUTS: i64 = 16;

/// Every core node kind with a one-line description, for editors and agents.
pub const CORE_NODE_KINDS: &[(&str, &str)] = &[
    (
        "event.begin_play",
        "Runs once on the first tick after the graph loads.",
    ),
    ("event.tick", "Runs every fixed tick. Outputs dt and tick."),
    (
        "event.trigger_enter",
        "Runs when something enters a trigger. Param trigger (optional). Outputs other.",
    ),
    (
        "event.trigger_exit",
        "Runs when something leaves a trigger. Param trigger (optional). Outputs other.",
    ),
    (
        "event.custom",
        "Runs when the named event is raised. Param name.",
    ),
    ("event.emit", "Raises a named custom event. Param name."),
    ("flow.branch", "Continues on true or false."),
    (
        "flow.sequence",
        "Runs then_0, then_1 and so on in order. Param outputs (2 to 16).",
    ),
    (
        "flow.gate",
        "Passes enter to exit while open. Inputs open, close, toggle. Param start_open.",
    ),
    (
        "flow.do_once",
        "Passes in to completed once until reset. Param start_closed.",
    ),
    (
        "flow.delay",
        "Continues at completed after ticks fixed ticks.",
    ),
    ("var.get", "Reads a graph variable. Param name."),
    ("var.set", "Writes a graph variable. Param name."),
    ("host.get", "Reads a host property. Param item."),
    ("host.set", "Writes a writable host property. Param item."),
    ("host.call", "Calls a host function. Param item."),
    (
        "world.wind",
        "Samples the wind field at position and altitude above the ground.",
    ),
    ("world.time", "Game seconds and the fixed tick number."),
    ("float.add", "a + b"),
    ("float.sub", "a - b"),
    ("float.mul", "a * b"),
    ("float.div", "a / b, or 0 when b is 0"),
    ("float.min", "The smaller of a and b"),
    ("float.max", "The larger of a and b"),
    ("float.abs", "|value|"),
    ("float.neg", "-value"),
    ("float.floor", "Largest int not above value"),
    ("float.round", "Nearest int"),
    ("float.clamp", "value limited to min..max"),
    ("float.lerp", "a + (b - a) * t"),
    ("int.add", "a + b, wrapping"),
    ("int.sub", "a - b, wrapping"),
    ("int.mul", "a * b, wrapping"),
    ("int.div", "a / b, or 0 when b is 0"),
    ("int.rem", "a % b, or 0 when b is 0"),
    ("int.min", "The smaller of a and b"),
    ("int.max", "The larger of a and b"),
    ("vec3.make", "A vector from x, y and z"),
    ("vec3.break", "x, y and z of a vector"),
    ("vec3.add", "a + b"),
    ("vec3.sub", "a - b"),
    ("vec3.scale", "vector * scale"),
    ("vec3.length", "Length of a vector"),
    ("vec3.dot", "Dot product"),
    ("vec2.make", "A 2D vector from x and y"),
    ("vec2.break", "x and y of a 2D vector"),
    ("vec2.add", "a + b"),
    ("vec2.sub", "a - b"),
    ("vec2.scale", "vector * scale"),
    ("vec2.length", "Length of a 2D vector"),
    ("vec2.dot", "Dot product"),
    ("vec4.make", "A 4D vector from x, y, z and w"),
    ("vec4.break", "x, y, z and w of a 4D vector"),
    ("vec4.add", "a + b"),
    ("vec4.sub", "a - b"),
    ("vec4.scale", "vector * scale"),
    ("vec4.length", "Length of a 4D vector"),
    ("vec4.dot", "Dot product"),
    (
        "quat.make",
        "A rotation from quaternion parts x, y, z and w, normalised (identity when all are 0)",
    ),
    ("quat.break", "x, y, z and w of a rotation"),
    (
        "quat.from_axis_angle",
        "The rotation of degrees about axis (identity for a zero axis)",
    ),
    (
        "quat.from_euler",
        "The rotation of Euler degrees: x pitch, y yaw, z roll, applied roll, pitch, then yaw",
    ),
    (
        "quat.to_euler",
        "Euler degrees of a rotation: x pitch, y yaw, z roll, as quat.from_euler reads them",
    ),
    ("quat.mul", "a * b: rotate by b, then by a"),
    ("quat.rotate", "vector rotated by rotation"),
    ("quat.inverse", "The opposite rotation"),
    (
        "quat.slerp",
        "Spherical blend t of the way from a to b, the short way round",
    ),
    (
        "transform.make",
        "A transform from translation, rotation and scale",
    ),
    (
        "transform.break",
        "Translation, rotation and scale of a transform",
    ),
    ("transform.mul", "parent * child: child in parent's space"),
    ("transform.inverse", "The transform that undoes it"),
    (
        "transform.point",
        "point moved by transform: scaled, rotated, then translated",
    ),
    ("cmp.lt", "a < b"),
    ("cmp.le", "a <= b"),
    ("cmp.gt", "a > b"),
    ("cmp.ge", "a >= b"),
    ("cmp.eq", "a == b"),
    ("cmp.ne", "a != b"),
    ("bool.and", "a and b"),
    ("bool.or", "a or b"),
    ("bool.xor", "a xor b"),
    ("bool.not", "not value"),
    ("entity.eq", "a and b are the same entity"),
    ("entity.valid", "entity is set"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NodeClass {
    Event,
    Pure,
    Impure,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pin {
    pub name: String,
    pub ty: PinType,
}

fn pin(name: &str, ty: PinType) -> Pin {
    Pin {
        name: name.to_string(),
        ty,
    }
}

fn exec(name: &str) -> Pin {
    pin(name, PinType::Exec)
}

/// What a node does when it runs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NodeOp {
    Event(EntryEvent),
    Unary(UnaryOp),
    Binary(BinaryOp),
    Ternary(TernaryOp),
    MakeVec3,
    BreakVec3,
    Make(Compound),
    Break(Compound),
    VarGet(u32),
    VarSet(u32),
    HostGet(String),
    HostSet(String),
    HostCall(String),
    Wind,
    Time,
    Emit(String),
    Branch,
    Sequence(usize),
    Gate { start_open: bool },
    DoOnce { start_closed: bool },
    Delay,
}

/// The pins and behaviour of one node, after its params and the API are applied.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shape {
    pub class: NodeClass,
    pub inputs: Vec<Pin>,
    pub outputs: Vec<Pin>,
    pub op: NodeOp,
}

impl Shape {
    pub fn input(&self, name: &str) -> Option<&Pin> {
        self.inputs.iter().find(|p| p.name == name)
    }

    pub fn output(&self, name: &str) -> Option<&Pin> {
        self.outputs.iter().find(|p| p.name == name)
    }
}

/// A problem with one node's kind or params.
pub(crate) struct ShapeError {
    pub pin: Option<String>,
    pub message: String,
}

fn err(message: impl Into<String>) -> ShapeError {
    ShapeError {
        pin: None,
        message: message.into(),
    }
}

fn text_param<'a>(node: &'a GraphNode, name: &str) -> Result<&'a str, ShapeError> {
    match node.params.get(name) {
        Some(Literal::Text(text)) if !text.is_empty() => Ok(text),
        Some(_) => Err(err(format!("param {name} must be non-empty text"))),
        None => Err(err(format!("missing param {name}"))),
    }
}

fn optional_text(node: &GraphNode, name: &str) -> Result<Option<String>, ShapeError> {
    match node.params.get(name) {
        None => Ok(None),
        Some(Literal::Text(text)) if text.is_empty() => Ok(None),
        Some(Literal::Text(text)) => Ok(Some(text.clone())),
        Some(_) => Err(err(format!("param {name} must be text"))),
    }
}

fn bool_param(node: &GraphNode, name: &str) -> Result<bool, ShapeError> {
    match node.params.get(name) {
        None => Ok(false),
        Some(Literal::Bool(v)) => Ok(*v),
        Some(_) => Err(err(format!("param {name} must be true or false"))),
    }
}

fn binary(ty: PinType, out: PinType, op: BinaryOp) -> Shape {
    Shape {
        class: NodeClass::Pure,
        inputs: vec![pin("a", ty), pin("b", ty)],
        outputs: vec![pin("result", out)],
        op: NodeOp::Binary(op),
    }
}

fn unary(name: &str, ty: PinType, out: PinType, op: UnaryOp) -> Shape {
    Shape {
        class: NodeClass::Pure,
        inputs: vec![pin(name, ty)],
        outputs: vec![pin("result", out)],
        op: NodeOp::Unary(op),
    }
}

/// Four `Float` pins `x`, `y`, `z`, `w`.
fn xyzw() -> Vec<Pin> {
    ["x", "y", "z", "w"]
        .into_iter()
        .map(|name| pin(name, PinType::Float))
        .collect()
}

/// A transform's parts: `translation`, `rotation`, `scale`.
fn trs() -> Vec<Pin> {
    vec![
        pin("translation", PinType::Vec3),
        pin("rotation", PinType::Quat),
        pin("scale", PinType::Vec3),
    ]
}

fn variable<'a>(
    node: &GraphNode,
    vars: &'a [GraphVariable],
) -> Result<(u32, &'a GraphVariable), ShapeError> {
    let name = text_param(node, "name")?;
    vars.iter()
        .enumerate()
        .find(|(_, v)| v.name == name)
        .map(|(i, v)| (i as u32, v))
        .ok_or_else(|| err(format!("no variable named {name}")))
}

/// Works out a node's pins from its kind, params, the API and the graph's variables.
pub(crate) fn shape(
    node: &GraphNode,
    api: &ScriptApi,
    vars: &[GraphVariable],
) -> Result<Shape, ShapeError> {
    use PinType::*;
    let event = |event: EntryEvent, outputs: Vec<Pin>| Shape {
        class: NodeClass::Event,
        inputs: Vec::new(),
        outputs,
        op: NodeOp::Event(event),
    };
    let impure = |inputs: Vec<Pin>, outputs: Vec<Pin>, op: NodeOp| Shape {
        class: NodeClass::Impure,
        inputs,
        outputs,
        op,
    };
    let pure = |inputs: Vec<Pin>, outputs: Vec<Pin>, op: NodeOp| Shape {
        class: NodeClass::Pure,
        inputs,
        outputs,
        op,
    };
    let shape = match node.kind.as_str() {
        "event.begin_play" => event(EntryEvent::BeginPlay, vec![exec("then")]),
        "event.tick" => event(
            EntryEvent::Tick,
            vec![exec("then"), pin("dt", Float), pin("tick", Int)],
        ),
        "event.trigger_enter" => event(
            EntryEvent::TriggerEnter {
                trigger: optional_text(node, "trigger")?,
            },
            vec![exec("then"), pin("other", Entity)],
        ),
        "event.trigger_exit" => event(
            EntryEvent::TriggerExit {
                trigger: optional_text(node, "trigger")?,
            },
            vec![exec("then"), pin("other", Entity)],
        ),
        "event.custom" => event(
            EntryEvent::Custom {
                name: text_param(node, "name")?.to_string(),
            },
            vec![exec("then")],
        ),
        "event.emit" => impure(
            vec![exec("in")],
            vec![exec("then")],
            NodeOp::Emit(text_param(node, "name")?.to_string()),
        ),
        "flow.branch" => impure(
            vec![exec("in"), pin("condition", Bool)],
            vec![exec("true"), exec("false")],
            NodeOp::Branch,
        ),
        "flow.sequence" => {
            let count = match node.params.get("outputs") {
                None => 2,
                Some(Literal::Int(n)) if (1..=MAX_SEQUENCE_OUTPUTS).contains(n) => *n,
                Some(_) => {
                    return Err(err(format!(
                        "param outputs must be an int from 1 to {MAX_SEQUENCE_OUTPUTS}"
                    )))
                }
            } as usize;
            impure(
                vec![exec("in")],
                (0..count).map(|i| exec(&format!("then_{i}"))).collect(),
                NodeOp::Sequence(count),
            )
        }
        "flow.gate" => impure(
            vec![exec("enter"), exec("open"), exec("close"), exec("toggle")],
            vec![exec("exit")],
            NodeOp::Gate {
                start_open: bool_param(node, "start_open")?,
            },
        ),
        "flow.do_once" => impure(
            vec![exec("in"), exec("reset")],
            vec![exec("completed")],
            NodeOp::DoOnce {
                start_closed: bool_param(node, "start_closed")?,
            },
        ),
        "flow.delay" => impure(
            vec![exec("in"), pin("ticks", Int)],
            vec![exec("completed")],
            NodeOp::Delay,
        ),
        "var.get" => {
            let (index, var) = variable(node, vars)?;
            pure(
                Vec::new(),
                vec![pin("value", var.ty)],
                NodeOp::VarGet(index),
            )
        }
        "var.set" => {
            let (index, var) = variable(node, vars)?;
            impure(
                vec![exec("in"), pin("value", var.ty)],
                vec![exec("then"), pin("value", var.ty)],
                NodeOp::VarSet(index),
            )
        }
        "host.get" | "host.set" | "host.call" => return host_shape(node, api),
        "world.wind" => pure(
            vec![pin("position", Vec3), pin("altitude", Float)],
            vec![
                pin("velocity", Vec3),
                pin("speed", Float),
                pin("gust", Float),
            ],
            NodeOp::Wind,
        ),
        "world.time" => pure(
            Vec::new(),
            vec![pin("seconds", Float), pin("tick", Int)],
            NodeOp::Time,
        ),
        "float.add" => binary(Float, Float, BinaryOp::FloatAdd),
        "float.sub" => binary(Float, Float, BinaryOp::FloatSub),
        "float.mul" => binary(Float, Float, BinaryOp::FloatMul),
        "float.div" => binary(Float, Float, BinaryOp::FloatDiv),
        "float.min" => binary(Float, Float, BinaryOp::FloatMin),
        "float.max" => binary(Float, Float, BinaryOp::FloatMax),
        "float.abs" => unary("value", Float, Float, UnaryOp::FloatAbs),
        "float.neg" => unary("value", Float, Float, UnaryOp::FloatNeg),
        "float.floor" => unary("value", Float, Int, UnaryOp::FloatFloor),
        "float.round" => unary("value", Float, Int, UnaryOp::FloatRound),
        "float.clamp" => pure(
            vec![pin("value", Float), pin("min", Float), pin("max", Float)],
            vec![pin("result", Float)],
            NodeOp::Ternary(TernaryOp::FloatClamp),
        ),
        "float.lerp" => pure(
            vec![pin("a", Float), pin("b", Float), pin("t", Float)],
            vec![pin("result", Float)],
            NodeOp::Ternary(TernaryOp::FloatLerp),
        ),
        "int.add" => binary(Int, Int, BinaryOp::IntAdd),
        "int.sub" => binary(Int, Int, BinaryOp::IntSub),
        "int.mul" => binary(Int, Int, BinaryOp::IntMul),
        "int.div" => binary(Int, Int, BinaryOp::IntDiv),
        "int.rem" => binary(Int, Int, BinaryOp::IntRem),
        "int.min" => binary(Int, Int, BinaryOp::IntMin),
        "int.max" => binary(Int, Int, BinaryOp::IntMax),
        "vec3.make" => pure(
            vec![pin("x", Float), pin("y", Float), pin("z", Float)],
            vec![pin("vector", Vec3)],
            NodeOp::MakeVec3,
        ),
        "vec3.break" => pure(
            vec![pin("vector", Vec3)],
            vec![pin("x", Float), pin("y", Float), pin("z", Float)],
            NodeOp::BreakVec3,
        ),
        "vec3.add" => binary(Vec3, Vec3, BinaryOp::Vec3Add),
        "vec3.sub" => binary(Vec3, Vec3, BinaryOp::Vec3Sub),
        "vec3.scale" => pure(
            vec![pin("vector", Vec3), pin("scale", Float)],
            vec![pin("result", Vec3)],
            NodeOp::Binary(BinaryOp::Vec3Scale),
        ),
        "vec3.length" => unary("vector", Vec3, Float, UnaryOp::Vec3Length),
        "vec3.dot" => binary(Vec3, Float, BinaryOp::Vec3Dot),
        "vec2.make" => pure(
            vec![pin("x", Float), pin("y", Float)],
            vec![pin("vector", Vec2)],
            NodeOp::Make(Compound::Vec2),
        ),
        "vec2.break" => pure(
            vec![pin("vector", Vec2)],
            vec![pin("x", Float), pin("y", Float)],
            NodeOp::Break(Compound::Vec2),
        ),
        "vec2.add" => binary(Vec2, Vec2, BinaryOp::Vec2Add),
        "vec2.sub" => binary(Vec2, Vec2, BinaryOp::Vec2Sub),
        "vec2.scale" => pure(
            vec![pin("vector", Vec2), pin("scale", Float)],
            vec![pin("result", Vec2)],
            NodeOp::Binary(BinaryOp::Vec2Scale),
        ),
        "vec2.length" => unary("vector", Vec2, Float, UnaryOp::Vec2Length),
        "vec2.dot" => binary(Vec2, Float, BinaryOp::Vec2Dot),
        "vec4.make" => pure(
            xyzw(),
            vec![pin("vector", Vec4)],
            NodeOp::Make(Compound::Vec4),
        ),
        "vec4.break" => pure(
            vec![pin("vector", Vec4)],
            xyzw(),
            NodeOp::Break(Compound::Vec4),
        ),
        "vec4.add" => binary(Vec4, Vec4, BinaryOp::Vec4Add),
        "vec4.sub" => binary(Vec4, Vec4, BinaryOp::Vec4Sub),
        "vec4.scale" => pure(
            vec![pin("vector", Vec4), pin("scale", Float)],
            vec![pin("result", Vec4)],
            NodeOp::Binary(BinaryOp::Vec4Scale),
        ),
        "vec4.length" => unary("vector", Vec4, Float, UnaryOp::Vec4Length),
        "vec4.dot" => binary(Vec4, Float, BinaryOp::Vec4Dot),
        "quat.make" => pure(
            xyzw(),
            vec![pin("rotation", Quat)],
            NodeOp::Make(Compound::Quat),
        ),
        "quat.break" => pure(
            vec![pin("rotation", Quat)],
            xyzw(),
            NodeOp::Break(Compound::Quat),
        ),
        "quat.from_axis_angle" => pure(
            vec![pin("axis", Vec3), pin("degrees", Float)],
            vec![pin("rotation", Quat)],
            NodeOp::Binary(BinaryOp::QuatFromAxisAngle),
        ),
        "quat.from_euler" => pure(
            vec![pin("degrees", Vec3)],
            vec![pin("rotation", Quat)],
            NodeOp::Unary(UnaryOp::QuatFromEuler),
        ),
        "quat.to_euler" => pure(
            vec![pin("rotation", Quat)],
            vec![pin("degrees", Vec3)],
            NodeOp::Unary(UnaryOp::QuatToEuler),
        ),
        "quat.mul" => binary(Quat, Quat, BinaryOp::QuatMul),
        "quat.rotate" => pure(
            vec![pin("rotation", Quat), pin("vector", Vec3)],
            vec![pin("result", Vec3)],
            NodeOp::Binary(BinaryOp::QuatRotate),
        ),
        "quat.inverse" => unary("rotation", Quat, Quat, UnaryOp::QuatInverse),
        "quat.slerp" => pure(
            vec![pin("a", Quat), pin("b", Quat), pin("t", Float)],
            vec![pin("result", Quat)],
            NodeOp::Ternary(TernaryOp::QuatSlerp),
        ),
        "transform.make" => pure(
            trs(),
            vec![pin("transform", Transform)],
            NodeOp::Make(Compound::Transform),
        ),
        "transform.break" => pure(
            vec![pin("transform", Transform)],
            trs(),
            NodeOp::Break(Compound::Transform),
        ),
        "transform.mul" => pure(
            vec![pin("parent", Transform), pin("child", Transform)],
            vec![pin("result", Transform)],
            NodeOp::Binary(BinaryOp::TransformMul),
        ),
        "transform.inverse" => unary("transform", Transform, Transform, UnaryOp::TransformInverse),
        "transform.point" => pure(
            vec![pin("transform", Transform), pin("point", Vec3)],
            vec![pin("result", Vec3)],
            NodeOp::Binary(BinaryOp::TransformPoint),
        ),
        "cmp.lt" => binary(Float, Bool, BinaryOp::Lt),
        "cmp.le" => binary(Float, Bool, BinaryOp::Le),
        "cmp.gt" => binary(Float, Bool, BinaryOp::Gt),
        "cmp.ge" => binary(Float, Bool, BinaryOp::Ge),
        "cmp.eq" => binary(Float, Bool, BinaryOp::Eq),
        "cmp.ne" => binary(Float, Bool, BinaryOp::Ne),
        "bool.and" => binary(Bool, Bool, BinaryOp::BoolAnd),
        "bool.or" => binary(Bool, Bool, BinaryOp::BoolOr),
        "bool.xor" => binary(Bool, Bool, BinaryOp::BoolXor),
        "bool.not" => unary("value", Bool, Bool, UnaryOp::BoolNot),
        "entity.eq" => binary(Entity, Bool, BinaryOp::EntityEq),
        "entity.valid" => unary("entity", Entity, Bool, UnaryOp::EntityValid),
        other => return Err(err(format!("unknown node kind {other}"))),
    };
    Ok(shape)
}

/// A node's pins once its params, the host API and the graph's variables are applied, for
/// editors.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeSignature {
    pub inputs: Vec<(String, PinType)>,
    pub outputs: Vec<(String, PinType)>,
    /// An event node: it starts a run instead of being reached by one.
    pub event: bool,
    /// No exec pins: it runs when an output is read.
    pub pure: bool,
}

/// The pins the type checker gives `node`, or the checker's message when the node is not
/// valid (an unknown kind, a missing param, a host item `api` does not have).
pub fn node_signature(
    node: &GraphNode,
    api: &ScriptApi,
    vars: &[GraphVariable],
) -> Result<NodeSignature, String> {
    let shape = shape(node, api, vars).map_err(|e| e.message)?;
    let list = |pins: &[Pin]| pins.iter().map(|p| (p.name.clone(), p.ty)).collect();
    Ok(NodeSignature {
        inputs: list(&shape.inputs),
        outputs: list(&shape.outputs),
        event: shape.class == NodeClass::Event,
        pure: shape.class == NodeClass::Pure,
    })
}

/// The params a core node kind reads, with the value a new node starts with. Kinds not
/// listed read none.
pub fn default_params(kind: &str) -> Vec<(&'static str, Literal)> {
    let text = |t: &str| Literal::Text(t.to_string());
    match kind {
        "event.trigger_enter" | "event.trigger_exit" => vec![("trigger", text(""))],
        "event.custom" | "event.emit" => vec![("name", text("event"))],
        "flow.sequence" => vec![("outputs", Literal::Int(2))],
        "flow.gate" => vec![("start_open", Literal::Bool(false))],
        "flow.do_once" => vec![("start_closed", Literal::Bool(false))],
        "var.get" | "var.set" => vec![("name", text(""))],
        "host.get" | "host.set" | "host.call" => vec![("item", text(""))],
        _ => Vec::new(),
    }
}

fn host_shape(node: &GraphNode, api: &ScriptApi) -> Result<Shape, ShapeError> {
    let name = text_param(node, "item")?;
    let item = api
        .item(name)
        .ok_or_else(|| err(format!("the host API has no item {name}")))?;
    match (node.kind.as_str(), &item.kind) {
        ("host.get", ApiItemKind::Property { ty, .. }) => Ok(Shape {
            class: NodeClass::Pure,
            inputs: Vec::new(),
            outputs: vec![pin("value", *ty)],
            op: NodeOp::HostGet(name.to_string()),
        }),
        ("host.set", ApiItemKind::Property { ty, writable }) => {
            if !writable {
                return Err(err(format!("host property {name} is read-only")));
            }
            Ok(Shape {
                class: NodeClass::Impure,
                inputs: vec![exec("in"), pin("value", *ty)],
                outputs: vec![exec("then")],
                op: NodeOp::HostSet(name.to_string()),
            })
        }
        ("host.call", ApiItemKind::Function { params, ret, pure }) => {
            let mut inputs = Vec::new();
            let mut outputs = Vec::new();
            if !pure {
                inputs.push(exec("in"));
                outputs.push(exec("then"));
            }
            for (param, ty) in params {
                if inputs.iter().any(|p: &Pin| &p.name == param) {
                    return Err(ShapeError {
                        pin: Some(param.clone()),
                        message: format!("host function {name} repeats the pin name {param}"),
                    });
                }
                inputs.push(pin(param, *ty));
            }
            if let Some(ty) = ret {
                outputs.push(pin("result", *ty));
            }
            Ok(Shape {
                class: if *pure {
                    NodeClass::Pure
                } else {
                    NodeClass::Impure
                },
                inputs,
                outputs,
                op: NodeOp::HostCall(name.to_string()),
            })
        }
        ("host.call", _) => Err(err(format!(
            "host item {name} is a property, not a function"
        ))),
        _ => Err(err(format!(
            "host item {name} is a function, not a property"
        ))),
    }
}
