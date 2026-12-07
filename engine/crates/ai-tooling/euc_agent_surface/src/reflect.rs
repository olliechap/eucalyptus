//! Tool arguments as a reflected type (MCP-01): the JSON Schema `#[agent_tool]` puts on a tool,
//! and the call's JSON turned into the type.
//!
//! An argument type is a struct that derives `euc_reflect::Reflect`. Each field becomes a
//! property, described by the field's doc comment. A field is required unless it is an `Option`
//! or marked `#[reflect(default)]`. Field types map by their name in the source:
//!
//! | Rust | JSON Schema |
//! |---|---|
//! | `bool` | `boolean` |
//! | `String` | `string` |
//! | `i32`, `i64` | `integer` |
//! | `u8`, `u16`, `u32` | `integer` with `minimum: 0` (and the type's `maximum` for `u8` and `u16`) |
//! | `f32`, `f64` | `number` |
//! | `Option<T>` | `T`'s schema, not required; `null` reads as `None` |
//! | `Vec<T>` | `array` of `T` |
//! | `[T; N]` | `array` of `T` with exactly `N` items |
//!
//! A field's `#[reflect(hint(range(...)))]` sets `minimum` and `maximum`, and its doc comment
//! (else its `tooltip` hint) is the description. This is the closed, tool-input form;
//! `TypeInfo::json_schema` is the editor's, which requires every field.
//!
//! Any other field type gets an empty schema, which allows anything. [`unsupported_fields`]
//! lists such fields, so a tool's tests can refuse them.

use euc_reflect::{EditorHint, FromReflect, TypeInfo, TypeKind, Value as RValue};
use serde_json::{json, Map, Value};

use crate::ToolError;

/// The schema of one field type, by its name as written; `None` for a type this module does not
/// map.
fn type_schema(type_name: &str) -> Option<Value> {
    if let Some(inner) = generic(type_name, "Option") {
        return type_schema(inner);
    }
    if let Some(inner) = generic(type_name, "Vec") {
        return Some(json!({ "type": "array", "items": type_schema(inner)? }));
    }
    if let Some((inner, n)) = array(type_name) {
        return Some(json!({
            "type": "array", "items": type_schema(inner)?, "minItems": n, "maxItems": n
        }));
    }
    Some(match type_name {
        "bool" => json!({ "type": "boolean" }),
        "String" => json!({ "type": "string" }),
        "i8" => json!({ "type": "integer", "minimum": i8::MIN, "maximum": i8::MAX }),
        "i16" => json!({ "type": "integer", "minimum": i16::MIN, "maximum": i16::MAX }),
        "i32" | "i64" => json!({ "type": "integer" }),
        "u8" => json!({ "type": "integer", "minimum": 0, "maximum": u8::MAX }),
        "u16" => json!({ "type": "integer", "minimum": 0, "maximum": u16::MAX }),
        "u32" => json!({ "type": "integer", "minimum": 0 }),
        "f32" | "f64" => json!({ "type": "number" }),
        _ => return None,
    })
}

/// `T` in `Name<T>`.
fn generic<'a>(type_name: &'a str, name: &str) -> Option<&'a str> {
    let rest = type_name.strip_prefix(name)?.strip_prefix('<')?;
    rest.strip_suffix('>')
}

/// `T` and `N` in `[T;N]`.
fn array(type_name: &str) -> Option<(&str, u64)> {
    let inner = type_name.strip_prefix('[')?.strip_suffix(']')?;
    let (item, n) = inner.rsplit_once(';')?;
    Some((item, n.trim().parse().ok()?))
}

fn is_option(type_name: &str) -> bool {
    generic(type_name, "Option").is_some()
}

/// The fields of `info` whose types [`input_schema`] cannot map. A tool's tests assert this is
/// empty, since the schema of such a field would only say "anything".
pub fn unsupported_fields(info: &TypeInfo) -> Vec<&'static str> {
    info.fields
        .iter()
        .filter(|field| type_schema(field.type_name).is_none())
        .map(|field| field.name)
        .collect()
}

/// A range bound as JSON: a whole number for an integer field (`0`, not `0.0`), so the bound
/// reads as the field's own type (MCP-33).
fn bound(value: f64, integer: bool) -> Value {
    if integer && value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        json!(value as i64)
    } else {
        value.into()
    }
}

/// The input schema of a tool whose arguments are the struct `info`: an object with a property
/// per field, `required` when any field is, and no other properties.
pub fn input_schema(info: &TypeInfo) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for field in info.fields {
        let mut schema = type_schema(field.type_name).unwrap_or_else(|| json!({}));
        for hint in field.hints() {
            match hint {
                EditorHint::Range { min, max } => {
                    let integer = schema["type"] == "integer";
                    if min.is_finite() {
                        schema["minimum"] = bound(min, integer);
                    }
                    if max.is_finite() {
                        schema["maximum"] = bound(max, integer);
                    }
                }
                EditorHint::Tooltip(text) => schema["description"] = text.into(),
                _ => {}
            }
        }
        if !field.doc.is_empty() {
            schema["description"] = Value::String(field.doc.to_string());
        }
        properties.insert(field.name.to_string(), schema);
        if !field.optional && !is_option(field.type_name) {
            required.push(Value::String(field.name.to_string()));
        }
    }
    let mut schema = json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false
    });
    if !required.is_empty() {
        schema["required"] = Value::Array(required);
    }
    schema
}

/// The arguments of a call, read into `T`. The registry has already checked them against
/// [`input_schema`], so an error here names a value the schema could not rule out, such as an
/// integer out of range.
pub fn args_from_json<T: FromReflect>(args: &Value) -> Result<T, ToolError> {
    let info = T::type_info();
    let value = struct_value(info, args)?;
    T::from_value(&value).map_err(|err| ToolError::invalid("", err.to_string()))
}

fn struct_value(info: &TypeInfo, json: &Value) -> Result<RValue, ToolError> {
    if info.kind != TypeKind::Struct {
        return Err(ToolError::failed(format!(
            "the arguments of a tool are a struct, and `{}` is not",
            info.name
        )));
    }
    let empty = Map::new();
    let map = match json {
        Value::Object(map) => map,
        Value::Null => &empty,
        other => {
            return Err(ToolError::invalid(
                "",
                format!("expected an object, got {other}"),
            ))
        }
    };
    let mut fields = Vec::with_capacity(info.fields.len());
    for field in info.fields {
        let pointer = format!("/{}", field.name);
        match map.get(field.name) {
            Some(item) => fields.push((
                field.name.to_string(),
                field_value(field.type_name, item, &pointer)?,
            )),
            None if is_option(field.type_name) && !field.optional => {
                fields.push((field.name.to_string(), none()));
            }
            None => {}
        }
    }
    Ok(RValue::Struct {
        name: info.name.to_string(),
        fields,
    })
}

fn none() -> RValue {
    RValue::Enum {
        variant: "None".into(),
        payload: Box::new(RValue::Unit),
    }
}

fn field_value(type_name: &str, json: &Value, pointer: &str) -> Result<RValue, ToolError> {
    let wrong = |what: &str| ToolError::invalid(pointer, format!("expected {what}, got {json}"));
    if let Some(inner) = generic(type_name, "Option") {
        return Ok(match json {
            Value::Null => none(),
            item => RValue::Enum {
                variant: "Some".into(),
                payload: Box::new(field_value(inner, item, pointer)?),
            },
        });
    }
    let item = generic(type_name, "Vec").or_else(|| array(type_name).map(|(item, _)| item));
    if let Some(item) = item {
        let Value::Array(items) = json else {
            return Err(wrong("an array"));
        };
        return items
            .iter()
            .enumerate()
            .map(|(i, v)| field_value(item, v, &format!("{pointer}/{i}")))
            .collect::<Result<_, _>>()
            .map(RValue::List);
    }
    Ok(match type_name {
        "bool" => RValue::Bool(json.as_bool().ok_or_else(|| wrong("a boolean"))?),
        "String" => RValue::Str(json.as_str().ok_or_else(|| wrong("a string"))?.to_string()),
        "i32" => {
            let v = json.as_i64().ok_or_else(|| wrong("an integer"))?;
            RValue::I32(i32::try_from(v).map_err(|_| wrong("a 32-bit integer"))?)
        }
        // i8 and i16 reflect as `I32` (VOX-08b's `EditOp::Raise(i16)`), checked to their range.
        "i8" => {
            let v = json.as_i64().ok_or_else(|| wrong("an integer"))?;
            RValue::I32(
                i8::try_from(v)
                    .map_err(|_| wrong("an 8-bit integer"))?
                    .into(),
            )
        }
        "i16" => {
            let v = json.as_i64().ok_or_else(|| wrong("an integer"))?;
            RValue::I32(
                i16::try_from(v)
                    .map_err(|_| wrong("a 16-bit integer"))?
                    .into(),
            )
        }
        "i64" | "u8" | "u16" | "u32" => {
            RValue::I64(json.as_i64().ok_or_else(|| wrong("an integer"))?)
        }
        "f32" => RValue::F32(json.as_f64().ok_or_else(|| wrong("a number"))? as f32),
        "f64" => RValue::F64(json.as_f64().ok_or_else(|| wrong("a number"))?),
        other => {
            return Err(ToolError::failed(format!(
                "argument type `{other}` at {pointer} has no JSON mapping"
            )))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::Reflect;

    #[derive(Debug, PartialEq, euc_reflect::Reflect)]
    struct Probe {
        /// A name.
        name: String,
        /// How many,
        /// at most.
        count: Option<u8>,
        #[reflect(default, hint(range(min = 0, max = 4), tooltip = "Size."))]
        scale: f32,
        tags: Vec<String>,
        at: [i32; 2],
    }

    #[test]
    fn schema_follows_the_fields() {
        let schema = input_schema(Probe::type_info());
        assert_eq!(
            schema,
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "A name." },
                    "count": { "type": "integer", "minimum": 0, "maximum": 255, "description": "How many, at most." },
                    "scale": { "type": "number", "minimum": 0.0, "maximum": 4.0, "description": "Size." },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "at": { "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2 }
                },
                "required": ["name", "tags", "at"],
                "additionalProperties": false
            })
        );
        assert!(unsupported_fields(Probe::type_info()).is_empty());
    }

    #[derive(Debug, PartialEq, euc_reflect::Reflect)]
    struct Paged {
        #[reflect(hint(range(min = 0, max = 4096)))]
        offset: Option<i64>,
        #[reflect(hint(range(min = 0.5, max = 2)))]
        scale: f32,
    }

    /// MCP-33: an integer field's range bounds are whole numbers in the schema, not `0.0`.
    #[test]
    fn integer_bounds_are_integers() {
        let schema = input_schema(Paged::type_info());
        let text = schema.to_string();
        assert!(
            text.contains(r#""minimum":0,"#) || text.contains(r#""minimum":0}"#),
            "{text}"
        );
        assert_eq!(schema["properties"]["offset"]["minimum"], json!(0));
        assert!(schema["properties"]["offset"]["minimum"].is_i64());
        assert!(schema["properties"]["offset"]["maximum"].is_i64());
        assert_eq!(schema["properties"]["scale"]["minimum"], json!(0.5));
        assert!(
            schema["properties"]["scale"]["maximum"].is_f64(),
            "a number field keeps 2.0"
        );
    }

    #[test]
    fn json_reads_into_the_type() {
        let probe: Probe =
            args_from_json(&json!({ "name": "a", "tags": ["x"], "at": [1, -2] })).unwrap();
        assert_eq!(
            probe,
            Probe {
                name: "a".into(),
                count: None,
                scale: 0.0,
                tags: vec!["x".into()],
                at: [1, -2]
            }
        );
        let probe: Probe = args_from_json(
            &json!({ "name": "a", "count": 3, "scale": 2.5, "tags": [], "at": [0, 0] }),
        )
        .unwrap();
        assert_eq!((probe.count, probe.scale), (Some(3), 2.5));
        let err = args_from_json::<Probe>(
            &json!({ "name": "a", "count": 300, "tags": [], "at": [0, 0] }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("out of range"), "{err}");
        let err = args_from_json::<Probe>(&json!({ "name": "a", "tags": [1], "at": [0, 0] }))
            .unwrap_err();
        assert!(err.to_string().contains("/tags/0"), "{err}");
    }

    #[derive(Debug, PartialEq, euc_reflect::Reflect)]
    struct Small {
        raise: i16,
        nudge: Option<i8>,
    }

    /// VOX-10 (the #859 review's N1): `i8` and `i16` fields have a bounded integer schema and
    /// read from JSON within their range, instead of falling to the unknown arm.
    #[test]
    fn small_signed_integers_have_a_schema_and_read() {
        let info = Small::type_info();
        assert!(unsupported_fields(info).is_empty());
        let schema = input_schema(info);
        assert_eq!(
            schema["properties"]["raise"],
            json!({ "type": "integer", "minimum": -32768, "maximum": 32767 })
        );
        assert_eq!(
            schema["properties"]["nudge"],
            json!({ "type": "integer", "minimum": -128, "maximum": 127 })
        );
        let small: Small = args_from_json(&json!({ "raise": -300, "nudge": -5 })).unwrap();
        assert_eq!(
            small,
            Small {
                raise: -300,
                nudge: Some(-5)
            }
        );
        let err = args_from_json::<Small>(&json!({ "raise": 40000 })).unwrap_err();
        assert!(err.to_string().contains("/raise"), "{err}");
        let err = args_from_json::<Small>(&json!({ "raise": 0, "nudge": 200 })).unwrap_err();
        assert!(err.to_string().contains("/nudge"), "{err}");
    }
}
