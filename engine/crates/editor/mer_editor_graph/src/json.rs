//! Moving between reflected [`Value`]s, JSON and a domain crate's serde types.
//!
//! Domain crates describe their graphs with serde, and `mer_reflect` has no serde bridge yet,
//! so adapters go through JSON: a domain type becomes JSON, then a [`Value`] the editor patches.
//! A number that an `f32` holds exactly becomes [`Value::F32`], so values read as people wrote
//! them. JSON objects become structs with an empty name.

use mer_reflect::Value;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value as Json};

use crate::types::GraphError;

/// An empty parameter struct.
pub fn empty() -> Value {
    Value::Struct {
        name: String::new(),
        fields: Vec::new(),
    }
}

/// A struct with an empty name from `(field, value)` pairs.
pub fn object(fields: Vec<(&str, Value)>) -> Value {
    Value::Struct {
        name: String::new(),
        fields: fields
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    }
}

pub fn json_to_value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Unit,
        Json::Bool(v) => Value::Bool(*v),
        Json::Number(number) => {
            if let Some(int) = number.as_i64() {
                Value::I64(int)
            } else if let Some(float) = number.as_f64() {
                let narrow = float as f32;
                if f64::from(narrow) == float {
                    Value::F32(narrow)
                } else {
                    Value::F64(float)
                }
            } else {
                Value::F64(number.as_f64().unwrap_or(0.0))
            }
        }
        Json::String(text) => Value::Str(text.clone()),
        Json::Array(items) => Value::List(items.iter().map(json_to_value).collect()),
        Json::Object(map) => Value::Struct {
            name: String::new(),
            fields: map
                .iter()
                .map(|(name, value)| (name.clone(), json_to_value(value)))
                .collect(),
        },
    }
}

pub fn value_to_json(value: &Value) -> Json {
    to_json(value, false)
}

/// For text people and agents read: an `f32` as its shortest decimal (`0.86`, not
/// `0.8600000143051147`). Reading it back gives the same `f32` through a template
/// ([`value_like`]), but not always without one.
pub fn value_to_readable_json(value: &Value) -> Json {
    to_json(value, true)
}

fn to_json(value: &Value, short: bool) -> Json {
    match value {
        Value::Unit => Json::Null,
        Value::Bool(v) => Json::Bool(*v),
        Value::I32(v) => (*v).into(),
        Value::I64(v) => (*v).into(),
        Value::F32(v) => {
            let wide = if short {
                v.to_string().parse::<f64>().unwrap_or(f64::from(*v))
            } else {
                f64::from(*v)
            };
            serde_json::Number::from_f64(wide).map_or(Json::Null, Json::Number)
        }
        Value::F64(v) => serde_json::Number::from_f64(*v).map_or(Json::Null, Json::Number),
        Value::Str(text) => Json::String(text.clone()),
        Value::List(items) => Json::Array(items.iter().map(|v| to_json(v, short)).collect()),
        Value::Struct { fields, .. } => Json::Object(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), to_json(value, short)))
                .collect::<Map<String, Json>>(),
        ),
        Value::Enum { variant, payload } => {
            if matches!(**payload, Value::Unit) {
                Json::String(variant.clone())
            } else {
                let mut map = Map::new();
                map.insert(variant.clone(), to_json(payload, short));
                Json::Object(map)
            }
        }
    }
}

/// A serde value as a [`Value`].
pub fn to_value<T: Serialize>(item: &T) -> Result<Value, GraphError> {
    serde_json::to_value(item)
        .map(|json| json_to_value(&json))
        .map_err(|error| GraphError::Domain(error.to_string()))
}

/// A [`Value`] back as a serde value.
pub fn from_value<T: DeserializeOwned>(value: &Value) -> Result<T, GraphError> {
    serde_json::from_value(value_to_json(value))
        .map_err(|error| GraphError::Domain(error.to_string()))
}

/// A JSON Schema for values shaped like `value`, for agents.
pub fn schema_of(value: &Value) -> Json {
    match value {
        Value::Unit => serde_json::json!({"type": "null"}),
        Value::Bool(_) => serde_json::json!({"type": "boolean"}),
        Value::I32(_) | Value::I64(_) => serde_json::json!({"type": "integer"}),
        Value::F32(_) | Value::F64(_) => serde_json::json!({"type": "number"}),
        Value::Str(_) => serde_json::json!({"type": "string"}),
        Value::List(items) => match items.first() {
            Some(first) => serde_json::json!({"type": "array", "items": schema_of(first)}),
            None => serde_json::json!({"type": "array"}),
        },
        Value::Struct { fields, .. } => {
            let properties: Map<String, Json> = fields
                .iter()
                .map(|(name, value)| (name.clone(), schema_of(value)))
                .collect();
            serde_json::json!({"type": "object", "properties": properties})
        }
        Value::Enum { .. } => serde_json::json!({}),
    }
}

/// A value from JSON shaped like `like`: numbers take the kind `like` has there, so an agent's
/// `0.5` for an `F32` field stays an `F32`.
pub fn value_like(json: &Json, like: &Value) -> Value {
    match (json, like) {
        (Json::Number(number), Value::F32(_)) => Value::F32(number.as_f64().unwrap_or(0.0) as f32),
        (Json::Number(number), Value::F64(_)) => Value::F64(number.as_f64().unwrap_or(0.0)),
        (Json::Number(number), Value::I32(_)) => number
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .map_or_else(|| json_to_value(json), Value::I32),
        (Json::Number(number), Value::I64(_)) => number
            .as_i64()
            .map_or_else(|| json_to_value(json), Value::I64),
        (Json::Array(items), Value::List(like_items)) => Value::List(
            items
                .iter()
                .enumerate()
                .map(
                    |(at, item)| match like_items.get(at).or(like_items.first()) {
                        Some(like) => value_like(item, like),
                        None => json_to_value(item),
                    },
                )
                .collect(),
        ),
        (Json::Object(map), Value::Struct { name, fields }) => Value::Struct {
            name: name.clone(),
            fields: map
                .iter()
                .map(|(key, item)| {
                    let like = fields.iter().find(|(field, _)| field == key);
                    let value = match like {
                        Some((_, like)) => value_like(item, like),
                        None => json_to_value(item),
                    };
                    (key.clone(), value)
                })
                .collect(),
        },
        _ => json_to_value(json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_floats_are_short_and_read_back_through_a_template() {
        let v = Value::List(vec![Value::F32(0.86), Value::F32(24.0)]);
        assert_eq!(value_to_readable_json(&v), serde_json::json!([0.86, 24.0]));
        let back = value_like(&value_to_readable_json(&v), &v);
        assert_eq!(back, v);
    }

    #[test]
    fn floats_an_f32_holds_stay_f32_and_round_trip() {
        let json = serde_json::json!({"a": 0.1f32, "b": 1, "c": [true, "x"], "d": 0.1f64});
        let value = json_to_value(&json);
        assert_eq!(value.field("a"), Some(&Value::F32(0.1)));
        assert_eq!(value.field("b"), Some(&Value::I64(1)));
        assert_eq!(value.field("d"), Some(&Value::F64(0.1)));
        assert_eq!(value_to_json(&value), json);
    }

    #[test]
    fn values_take_the_number_kind_of_their_template() {
        let like = object(vec![("alpha", Value::F32(0.0)), ("count", Value::I64(0))]);
        let value = value_like(&serde_json::json!({"alpha": 1, "count": 3}), &like);
        assert_eq!(value.field("alpha"), Some(&Value::F32(1.0)));
        assert_eq!(value.field("count"), Some(&Value::I64(3)));
    }
}
