//! `script_call` (SCRIPT-19): calls a `#[script_api(call)]` function registered in a headless
//! session's [`TypeRegistry`] with JSON arguments, lending the session's ECS [`World`] as host
//! context, and returns the result as JSON or the [`CallError`].
//!
//! Each argument is built into a [`Value`] by its parameter's [`TypeInfo`]: a struct from an
//! object, a tuple struct from an array, an enum from its variant name (a unit variant) or
//! `{variant, payload}`, a list from an array and an option from `null` or its value. The result
//! goes back through `euc_reflect::patch::to_json`, the form agents read everywhere else.
//!
//! Only functions marked `call` can be called, and only `Stable` or `Experimental` ones unless
//! the session's `script.call.allow_internal` setting is on.

use std::sync::Arc;

use euc_agent_surface::session::{SessionAccess, SessionMut};
use euc_agent_surface::{Args, ToolError};
use euc_ecs::World;
use euc_reflect::settings::SessionValues;
use euc_reflect::{
    CallError, CallFrame, ContextSlot, FnInfo, ReflectError, Stability, TypeInfo, TypeKind,
    TypeRegistry, Value as RValue,
};
use serde_json::{json, Value};

/// The `Session` setting that lets `script_call` call `Internal` functions.
pub const ALLOW_INTERNAL: &str = "script.call.allow_internal";

/// What `script_call` needs: the host's sessions, and the registry to call into when a session
/// holds none of its own.
pub(crate) struct CallTool {
    pub(crate) sessions: Arc<dyn SessionAccess>,
    pub(crate) registry: Arc<TypeRegistry>,
}

impl CallTool {
    pub(crate) fn call(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let session = args.required_str("session")?;
        let function = args.str("function");
        let id = args.str("id");
        let raw = args.get("args");
        self.sessions.with_session(session, |session| {
            let registry = session
                .get::<Arc<TypeRegistry>>()
                .cloned()
                .unwrap_or_else(|| self.registry.clone());
            let info = find(&registry, function, id)?;
            let allow_internal = session
                .get::<SessionValues>()
                .and_then(|values| values.get(ALLOW_INTERNAL))
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            if info.stability() == Stability::Internal && !allow_internal {
                return Err(ToolError::invalid(
                    "/function",
                    format!(
                        "`{}` is Internal; a session calls Internal functions only with `{ALLOW_INTERNAL}` on (session_set)",
                        info.path()
                    ),
                ));
            }
            if !info.is_callable() {
                return Err(ToolError::invalid(
                    "/function",
                    CallError::NotCallable { path: info.path() }.to_string(),
                ));
            }
            let mut values = arguments(info, raw)?;
            run(session, info, &mut values)
        })
    }
}

/// The function `function` (a path, or a unique last segment) or `id` names.
fn find(
    registry: &TypeRegistry,
    function: Option<&str>,
    id: Option<&str>,
) -> Result<&'static FnInfo, ToolError> {
    let hint = "Call schema_read with section `functions` to list the script API.";
    match (function, id) {
        (Some(name), None) => registry
            .resolve_function(name)
            .map_err(|err| ToolError::not_found(format!("function `{name}` ({err})"), hint)),
        (None, Some(id)) => registry
            .functions()
            .find(|info| info.id().to_string() == id.trim_start_matches("0x"))
            .ok_or_else(|| ToolError::not_found(format!("function id `{id}`"), hint)),
        _ => Err(ToolError::invalid(
            "",
            "pass exactly one of `function` (a path) and `id`",
        )),
    }
}

/// The call's arguments, one per parameter, from an object keyed by parameter name or an array
/// in order.
fn arguments(info: &FnInfo, raw: Option<&Value>) -> Result<Vec<RValue>, ToolError> {
    let params = info.params;
    match raw {
        None => {
            let missing = params.first().map(|p| p.name);
            match missing {
                None => Ok(Vec::new()),
                Some(name) => Err(ToolError::invalid(
                    "/args",
                    format!(
                        "`{}` takes {} arguments; `{name}` is missing",
                        info.path(),
                        params.len()
                    ),
                )),
            }
        }
        Some(Value::Array(items)) => {
            if items.len() != params.len() {
                return Err(ToolError::invalid(
                    "/args",
                    format!(
                        "`{}` takes {} arguments, not {}",
                        info.path(),
                        params.len(),
                        items.len()
                    ),
                ));
            }
            params
                .iter()
                .zip(items)
                .enumerate()
                .map(|(i, (p, item))| value_from_json(p.param_type(), item, &format!("/args/{i}")))
                .collect()
        }
        Some(Value::Object(map)) => {
            if let Some(extra) = map.keys().find(|k| params.iter().all(|p| p.name != *k)) {
                return Err(ToolError::invalid(
                    format!("/args/{extra}"),
                    format!("`{}` has no parameter `{extra}`", info.path()),
                ));
            }
            params
                .iter()
                .map(|p| {
                    let pointer = format!("/args/{}", p.name);
                    match map.get(p.name) {
                        Some(item) => value_from_json(p.param_type(), item, &pointer),
                        None if p.param_type().kind == TypeKind::Option => Ok(none()),
                        None => Err(ToolError::invalid(pointer, "this argument is missing")),
                    }
                })
                .collect()
        }
        Some(other) => Err(ToolError::invalid(
            "/args",
            format!("expected an object or an array, got {other}"),
        )),
    }
}

/// Calls `info` with the session's world lent as its context.
fn run(
    session: &mut dyn SessionMut,
    info: &'static FnInfo,
    values: &mut [RValue],
) -> Result<Value, ToolError> {
    let id = session.id().to_string();
    let world = session.get_mut::<World>().ok_or_else(|| {
        ToolError::not_found(
            format!("the world of session `{id}`"),
            "Open a session with session_open.",
        )
    })?;
    let mut slots = [ContextSlot::new(world)];
    let mut frame = CallFrame::new(values).with_context(&mut slots);
    let path = info.path();
    match info.call(&mut frame) {
        Ok(result) => Ok(json!({
            "function": path,
            "id": info.id().to_string(),
            "signature": info.signature(),
            "ok": true,
            "result": euc_reflect::patch::to_json(&result),
        })),
        Err(ReflectError::Call(err)) => Ok(json!({
            "function": path,
            "id": info.id().to_string(),
            "signature": info.signature(),
            "ok": false,
            "error": { "kind": call_error_kind(&err), "message": err.to_string() },
        })),
        Err(other) => Ok(json!({
            "function": path,
            "id": info.id().to_string(),
            "signature": info.signature(),
            "ok": false,
            "error": { "kind": "Reflect", "message": other.to_string() },
        })),
    }
}

/// The variant's name, as agents match on it.
fn call_error_kind(err: &CallError) -> String {
    let debug = format!("{err:?}");
    debug
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default()
        .to_string()
}

fn none() -> RValue {
    RValue::Enum {
        variant: "None".into(),
        payload: Box::new(RValue::Unit),
    }
}

/// `json` as a value of type `info`. `pointer` names the argument in errors.
pub(crate) fn value_from_json(
    info: &TypeInfo,
    json: &Value,
    pointer: &str,
) -> Result<RValue, ToolError> {
    let wrong = |what: &str| ToolError::invalid(pointer, format!("expected {what}, got {json}"));
    match info.kind {
        TypeKind::Primitive => primitive(info.path, json, pointer),
        TypeKind::Option => match json {
            Value::Null => Ok(none()),
            item => {
                let inner = info
                    .element_type()
                    .ok_or_else(|| wrong("a value of a type this tool cannot build"))?;
                Ok(RValue::Enum {
                    variant: "Some".into(),
                    payload: Box::new(value_from_json(inner, item, pointer)?),
                })
            }
        },
        TypeKind::List => {
            let Value::Array(items) = json else {
                return Err(wrong("an array"));
            };
            let inner = info
                .element_type()
                .ok_or_else(|| wrong("a list of a type this tool cannot build"))?;
            items
                .iter()
                .enumerate()
                .map(|(i, item)| value_from_json(inner, item, &format!("{pointer}/{i}")))
                .collect::<Result<_, _>>()
                .map(RValue::List)
        }
        TypeKind::Struct | TypeKind::TupleStruct => {
            struct_from_json(info.name, info.fields, json, pointer)
        }
        TypeKind::Enum => {
            let (variant, payload) = match json {
                Value::String(name) => (name.as_str(), None),
                Value::Object(map) => match map.get("variant").and_then(Value::as_str) {
                    Some(name) => (name, map.get("payload").filter(|p| !p.is_null())),
                    None => return Err(wrong("`{variant, payload}`")),
                },
                _ => return Err(wrong("a variant name or `{variant, payload}`")),
            };
            let Some(found) = info.variants.iter().find(|v| v.name == variant) else {
                let names: Vec<&str> = info.variants.iter().map(|v| v.name).collect();
                return Err(ToolError::invalid(
                    pointer,
                    format!(
                        "`{}` has no variant `{variant}`; it has {}",
                        info.name,
                        names.join(", ")
                    ),
                ));
            };
            let payload = if found.fields.is_empty() {
                RValue::Unit
            } else {
                let data = payload.ok_or_else(|| {
                    ToolError::invalid(pointer, format!("variant `{variant}` needs a payload"))
                })?;
                struct_from_json(
                    found.name,
                    found.fields,
                    data,
                    &format!("{pointer}/payload"),
                )?
            };
            Ok(RValue::Enum {
                variant: found.name.to_string(),
                payload: Box::new(payload),
            })
        }
        TypeKind::Map | TypeKind::Opaque => Err(ToolError::invalid(
            pointer,
            format!("`{}` cannot be built from JSON by this tool", info.path),
        )),
    }
}

/// A struct (an object) or a tuple struct (an array, or an object keyed `0`, `1`...).
fn struct_from_json(
    name: &str,
    fields: &'static [euc_reflect::FieldInfo],
    json: &Value,
    pointer: &str,
) -> Result<RValue, ToolError> {
    let item = |field: &euc_reflect::FieldInfo, value: &Value, at: String| match field.field_type()
    {
        Some(ty) => value_from_json(ty, value, &at),
        None => Err(ToolError::invalid(
            at,
            format!("field `{}` has no type description", field.name),
        )),
    };
    let built: Vec<(String, RValue)> = match json {
        Value::Array(items) => {
            if items.len() != fields.len() {
                return Err(ToolError::invalid(
                    pointer,
                    format!("`{name}` has {} fields, not {}", fields.len(), items.len()),
                ));
            }
            fields
                .iter()
                .zip(items)
                .map(|(f, v)| {
                    Ok((
                        f.name.to_string(),
                        item(f, v, format!("{pointer}/{}", f.name))?,
                    ))
                })
                .collect::<Result<_, ToolError>>()?
        }
        Value::Object(map) => {
            if let Some(extra) = map.keys().find(|k| fields.iter().all(|f| f.name != *k)) {
                return Err(ToolError::invalid(
                    format!("{pointer}/{extra}"),
                    format!("`{name}` has no field `{extra}`"),
                ));
            }
            let mut out = Vec::with_capacity(fields.len());
            for f in fields {
                let at = format!("{pointer}/{}", f.name);
                match map.get(f.name) {
                    Some(v) => out.push((f.name.to_string(), item(f, v, at)?)),
                    None if f.field_type().is_some_and(|t| t.kind == TypeKind::Option) => {
                        out.push((f.name.to_string(), none()));
                    }
                    // A `#[reflect(default)]` field may be left out; reflection fills it.
                    None if f.optional => {}
                    None => return Err(ToolError::invalid(at, "this field is missing")),
                }
            }
            out
        }
        other => {
            return Err(ToolError::invalid(
                pointer,
                format!("expected an object for `{name}`, got {other}"),
            ))
        }
    };
    Ok(RValue::Struct {
        name: name.to_string(),
        fields: built,
    })
}

fn primitive(path: &str, json: &Value, pointer: &str) -> Result<RValue, ToolError> {
    let wrong = |what: &str| ToolError::invalid(pointer, format!("expected {what}, got {json}"));
    let int = || json.as_i64().ok_or_else(|| wrong("an integer"));
    Ok(match path {
        "bool" => RValue::Bool(json.as_bool().ok_or_else(|| wrong("a boolean"))?),
        "String" | "str" => RValue::Str(json.as_str().ok_or_else(|| wrong("a string"))?.into()),
        "i8" | "i16" | "i32" => {
            RValue::I32(i32::try_from(int()?).map_err(|_| wrong("a 32-bit integer"))?)
        }
        "u8" | "u16" | "u32" | "i64" => RValue::I64(int()?),
        "u64" | "usize" => match json.as_u64() {
            Some(v) => RValue::I64(i64::try_from(v).map_err(|_| wrong("a 63-bit integer"))?),
            None => return Err(wrong("a non-negative integer")),
        },
        // JSON numbers are f64; an `f32` argument is the nearest `f32`.
        "f32" => RValue::F32(json.as_f64().ok_or_else(|| wrong("a number"))? as f32),
        "f64" => RValue::F64(json.as_f64().ok_or_else(|| wrong("a number"))?),
        other => {
            return Err(ToolError::invalid(
                pointer,
                format!("`{other}` cannot be built from JSON by this tool"),
            ))
        }
    })
}
