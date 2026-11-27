//! `Reflect` for the graph asset, written by hand: the derive has no `u64` or map, and a graph
//! holds both. The value tree is what reflection's patches and binary encoding work on, and
//! what the content hash is taken over.

use std::collections::BTreeMap;

use euc_reflect::{FromReflect, Reflect, ReflectError, Value};

use crate::{
    Edge, ExposedParam, GraphMode, NodeInstance, NodeStableId, NodeTypeName, ParamValue, Params,
    PinRef, ProcGraph,
};

fn strct(name: &str, fields: Vec<(&str, Value)>) -> Value {
    Value::Struct {
        name: name.to_string(),
        fields: fields
            .into_iter()
            .map(|(field, value)| (field.to_string(), value))
            .collect(),
    }
}

fn variant(name: &str, payload: Value) -> Value {
    Value::Enum {
        variant: name.to_string(),
        payload: Box::new(payload),
    }
}

fn id_value(id: NodeStableId) -> Value {
    // The bits of the `u64`, so every id fits.
    Value::I64(id.0 as i64)
}

fn param_value(value: &ParamValue) -> Value {
    match value {
        ParamValue::Bool(v) => variant("Bool", Value::Bool(*v)),
        ParamValue::Int(v) => variant("Int", Value::I64(*v)),
        ParamValue::Float(v) => variant("Float", Value::F64(*v)),
        ParamValue::Text(v) => variant("Text", Value::Str(v.clone())),
        ParamValue::List(items) => {
            variant("List", Value::List(items.iter().map(param_value).collect()))
        }
        ParamValue::Exposed(name) => variant("Exposed", Value::Str(name.clone())),
    }
}

pub(crate) fn params_value(params: &Params) -> Value {
    Value::Struct {
        name: "Params".into(),
        fields: params
            .iter()
            .map(|(name, value)| (name.to_string(), param_value(value)))
            .collect(),
    }
}

fn pin_value(pin: &PinRef) -> Value {
    strct(
        "PinRef",
        vec![
            ("node", id_value(pin.node)),
            ("pin", Value::Str(pin.pin.clone())),
        ],
    )
}

fn wrong(name: &str, expected: &str, found: &Value) -> ReflectError {
    ReflectError::Type {
        name: name.to_string(),
        expected: expected.to_string(),
        found: found.kind_name().to_string(),
    }
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a Value, ReflectError> {
    match value {
        Value::Struct { .. } => value.field(name).ok_or_else(|| ReflectError::Missing {
            name: name.to_string(),
        }),
        other => Err(wrong(name, "a struct", other)),
    }
}

fn text(value: &Value, name: &str) -> Result<String, ReflectError> {
    match value {
        Value::Str(text) => Ok(text.clone()),
        other => Err(wrong(name, "text", other)),
    }
}

fn whole(value: &Value, name: &str) -> Result<i64, ReflectError> {
    match value {
        Value::I64(v) => Ok(*v),
        Value::I32(v) => Ok(i64::from(*v)),
        other => Err(wrong(name, "a whole number", other)),
    }
}

fn number(value: &Value, name: &str) -> Result<f64, ReflectError> {
    value.as_f64().ok_or_else(|| wrong(name, "a number", value))
}

fn list<'a>(value: &'a Value, name: &str) -> Result<&'a [Value], ReflectError> {
    match value {
        Value::List(items) => Ok(items),
        other => Err(wrong(name, "a list", other)),
    }
}

fn id_from(value: &Value, name: &str) -> Result<NodeStableId, ReflectError> {
    whole(value, name).map(|bits| NodeStableId(bits as u64))
}

/// Lists inside lists may nest this deep; reflection's own binary decoder stops at 64.
const MAX_PARAM_DEPTH: u32 = 32;

fn param_from(value: &Value, name: &str, depth: u32) -> Result<ParamValue, ReflectError> {
    let Value::Enum { variant, payload } = value else {
        return Err(wrong(name, "a parameter value", value));
    };
    Ok(match (variant.as_str(), &**payload) {
        ("Bool", Value::Bool(v)) => ParamValue::Bool(*v),
        ("Int", payload) => ParamValue::Int(whole(payload, name)?),
        ("Float", payload) => ParamValue::Float(number(payload, name)?),
        ("Text", payload) => ParamValue::Text(text(payload, name)?),
        ("Exposed", payload) => ParamValue::Exposed(text(payload, name)?),
        ("List", payload) => {
            if depth >= MAX_PARAM_DEPTH {
                return Err(ReflectError::Binary(format!(
                    "parameter {name} nests lists too deep"
                )));
            }
            ParamValue::List(
                list(payload, name)?
                    .iter()
                    .map(|item| param_from(item, name, depth + 1))
                    .collect::<Result<_, _>>()?,
            )
        }
        _ => return Err(wrong(name, "a parameter value", value)),
    })
}

fn params_from(value: &Value) -> Result<Params, ReflectError> {
    let Value::Struct { fields, .. } = value else {
        return Err(wrong("params", "a struct", value));
    };
    let mut params = BTreeMap::new();
    for (name, value) in fields {
        params.insert(name.clone(), param_from(value, name, 0)?);
    }
    Ok(Params(params))
}

fn pin_from(value: &Value) -> Result<PinRef, ReflectError> {
    Ok(PinRef {
        node: id_from(field(value, "node")?, "node")?,
        pin: text(field(value, "pin")?, "pin")?,
    })
}

impl Reflect for ProcGraph {
    fn type_name(&self) -> &'static str {
        "ProcGraph"
    }

    fn to_value(&self) -> Value {
        let mode = match self.mode {
            GraphMode::OfflineOnly => "OfflineOnly",
            GraphMode::RuntimeAllowed => "RuntimeAllowed",
        };
        let params = self
            .params
            .iter()
            .map(|param| {
                let range = match param.range {
                    Some((min, max)) => Value::List(vec![Value::F64(min), Value::F64(max)]),
                    None => Value::Unit,
                };
                strct(
                    "ExposedParam",
                    vec![
                        ("name", Value::Str(param.name.clone())),
                        ("default", param_value(&param.default)),
                        ("range", range),
                        ("unit", Value::Str(param.unit.clone())),
                    ],
                )
            })
            .collect();
        let nodes = self
            .nodes
            .iter()
            .map(|node| {
                strct(
                    "NodeInstance",
                    vec![
                        ("stable_id", id_value(node.stable_id)),
                        ("node_type", Value::Str(node.node_type.to_string())),
                        ("params", params_value(&node.params)),
                    ],
                )
            })
            .collect();
        let edges = self
            .edges
            .iter()
            .map(|edge| {
                strct(
                    "Edge",
                    vec![("from", pin_value(&edge.from)), ("to", pin_value(&edge.to))],
                )
            })
            .collect();
        let layout = self
            .layout
            .iter()
            .map(|(node, (x, y))| {
                strct(
                    "NodeLayout",
                    vec![
                        ("node", id_value(*node)),
                        ("x", Value::F32(*x)),
                        ("y", Value::F32(*y)),
                    ],
                )
            })
            .collect();
        strct(
            "ProcGraph",
            vec![
                ("version", Value::I64(i64::from(self.version))),
                ("mode", variant(mode, Value::Unit)),
                ("params", Value::List(params)),
                ("nodes", Value::List(nodes)),
                ("edges", Value::List(edges)),
                ("layout", Value::List(layout)),
            ],
        )
    }
}

impl FromReflect for ProcGraph {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        let version = u32::try_from(whole(field(value, "version")?, "version")?)
            .map_err(|_| ReflectError::Binary("version out of range".into()))?;
        let mode = match field(value, "mode")? {
            Value::Enum { variant, .. } if variant == "OfflineOnly" => GraphMode::OfflineOnly,
            Value::Enum { variant, .. } if variant == "RuntimeAllowed" => GraphMode::RuntimeAllowed,
            other => return Err(wrong("mode", "a graph mode", other)),
        };
        let mut params = Vec::new();
        for item in list(field(value, "params")?, "params")? {
            let range = match field(item, "range")? {
                Value::Unit => None,
                Value::List(pair) if pair.len() == 2 => {
                    Some((number(&pair[0], "range")?, number(&pair[1], "range")?))
                }
                other => return Err(wrong("range", "two numbers", other)),
            };
            let name = text(field(item, "name")?, "name")?;
            params.push(ExposedParam {
                default: param_from(field(item, "default")?, &name, 0)?,
                name,
                range,
                unit: text(field(item, "unit")?, "unit")?,
            });
        }
        let mut nodes = Vec::new();
        for item in list(field(value, "nodes")?, "nodes")? {
            let node_type = text(field(item, "node_type")?, "node_type")?;
            nodes.push(NodeInstance {
                stable_id: id_from(field(item, "stable_id")?, "stable_id")?,
                node_type: NodeTypeName::parse(&node_type)
                    .map_err(|err| ReflectError::Binary(err.to_string()))?,
                params: params_from(field(item, "params")?)?,
            });
        }
        let mut edges = Vec::new();
        for item in list(field(value, "edges")?, "edges")? {
            edges.push(Edge {
                from: pin_from(field(item, "from")?)?,
                to: pin_from(field(item, "to")?)?,
            });
        }
        let mut layout = BTreeMap::new();
        for item in list(field(value, "layout")?, "layout")? {
            let coord = |name: &str| -> Result<f32, ReflectError> {
                number(field(item, name)?, name).map(|v| v as f32)
            };
            layout.insert(
                id_from(field(item, "node")?, "node")?,
                (coord("x")?, coord("y")?),
            );
        }
        Ok(ProcGraph {
            version,
            mode,
            params,
            nodes,
            edges,
            layout,
        })
    }
}
