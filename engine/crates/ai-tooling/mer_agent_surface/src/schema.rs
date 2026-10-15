//! A small JSON Schema validator for tool arguments.

use serde_json::Value;

use crate::ToolError;

/// Checks `value` against `schema`, using the part of JSON Schema that tool inputs need:
/// `type`, `properties`, `required`, `additionalProperties: false`, `items`, `enum`,
/// `minimum`, `maximum`, `minLength`, `maxLength`, `minItems` and `maxItems`.
/// Other keywords, such as `description` and `default`, are ignored.
///
/// The error names the failing field as a JSON Pointer (`/components/Transform/scale/0`),
/// so a model can fix its call in one retry.
pub fn validate(schema: &Value, value: &Value) -> Result<(), ToolError> {
    check(schema, value, &mut String::new())
}

fn check(schema: &Value, value: &Value, pointer: &mut String) -> Result<(), ToolError> {
    let fail =
        |pointer: &String, message: String| Err(ToolError::invalid(pointer.clone(), message));
    if let Some(expected) = schema.get("type") {
        let names: Vec<&str> = match expected {
            Value::String(name) => vec![name.as_str()],
            Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !names.is_empty() && !names.iter().any(|name| has_type(value, name)) {
            return fail(
                pointer,
                format!("expected {}, got {}", names.join(" or "), type_of(value)),
            );
        }
    }
    if let Some(Value::Array(options)) = schema.get("enum") {
        if !options.contains(value) {
            let list: Vec<String> = options.iter().map(Value::to_string).collect();
            return fail(pointer, format!("expected one of {}", list.join(", ")));
        }
    }
    match value {
        Value::Object(map) => {
            if let Some(Value::Array(required)) = schema.get("required") {
                for key in required.iter().filter_map(Value::as_str) {
                    if !map.contains_key(key) {
                        return fail(pointer, format!("missing required field `{key}`"));
                    }
                }
            }
            let properties = schema.get("properties").and_then(Value::as_object);
            let closed = schema.get("additionalProperties") == Some(&Value::Bool(false));
            for (key, item) in map {
                let rule = properties.and_then(|properties| properties.get(key));
                let mark = pointer.len();
                push_token(pointer, key);
                match rule {
                    Some(rule) => check(rule, item, pointer)?,
                    None if closed => {
                        let mut known: Vec<&str> = properties
                            .map(|properties| properties.keys().map(String::as_str).collect())
                            .unwrap_or_default();
                        known.sort_unstable();
                        return fail(
                            pointer,
                            format!("unknown field; expected one of: {}", known.join(", ")),
                        );
                    }
                    None => {}
                }
                pointer.truncate(mark);
            }
        }
        Value::Array(items) => {
            if let Some(min) = schema.get("minItems").and_then(Value::as_u64) {
                if (items.len() as u64) < min {
                    return fail(pointer, format!("expected at least {min} items"));
                }
            }
            if let Some(max) = schema.get("maxItems").and_then(Value::as_u64) {
                if items.len() as u64 > max {
                    return fail(pointer, format!("expected at most {max} items"));
                }
            }
            if let Some(rule) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    let mark = pointer.len();
                    push_token(pointer, &index.to_string());
                    check(rule, item, pointer)?;
                    pointer.truncate(mark);
                }
            }
        }
        Value::String(text) => {
            let chars = text.chars().count() as u64;
            if let Some(min) = schema.get("minLength").and_then(Value::as_u64) {
                if chars < min {
                    return fail(pointer, format!("expected at least {min} characters"));
                }
            }
            if let Some(max) = schema.get("maxLength").and_then(Value::as_u64) {
                if chars > max {
                    return fail(pointer, format!("expected at most {max} characters"));
                }
            }
        }
        Value::Number(number) => {
            let number = number.as_f64().unwrap_or(f64::NAN);
            if let Some(min) = schema.get("minimum").and_then(Value::as_f64) {
                if number < min {
                    return fail(pointer, format!("expected a number >= {min}"));
                }
            }
            if let Some(max) = schema.get("maximum").and_then(Value::as_f64) {
                if number > max {
                    return fail(pointer, format!("expected a number <= {max}"));
                }
            }
        }
        Value::Null | Value::Bool(_) => {}
    }
    Ok(())
}

fn has_type(value: &Value, name: &str) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => value
            .as_f64()
            .is_some_and(|number| number.fract() == 0.0 && number.is_finite()),
        _ => true,
    }
}

fn type_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// Appends one RFC 6901 reference token.
fn push_token(pointer: &mut String, token: &str) {
    pointer.push('/');
    pointer.push_str(&token.replace('~', "~0").replace('/', "~1"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "minLength": 1 },
                "size": { "type": "integer", "minimum": 16, "maximum": 1024 },
                "mode": { "enum": ["fast", "full"] },
                "at": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                "a/b": { "type": "object", "properties": {}, "additionalProperties": false }
            },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    fn pointer_of(value: Value) -> String {
        match validate(&schema(), &value) {
            Err(ToolError::InvalidInput { pointer, .. }) => pointer,
            other => panic!("expected invalid input, got {other:?}"),
        }
    }

    #[test]
    fn accepts_valid_input_and_integral_floats() {
        let value = json!({ "path": "a.png", "size": 64.0, "mode": "fast", "at": [0, 1.5, 2] });
        assert_eq!(validate(&schema(), &value), Ok(()));
    }

    #[test]
    fn names_the_failing_field() {
        assert_eq!(pointer_of(json!({})), "");
        assert_eq!(pointer_of(json!({ "path": "" })), "/path");
        assert_eq!(pointer_of(json!({ "path": "x", "size": 8 })), "/size");
        assert_eq!(pointer_of(json!({ "path": "x", "size": 1.5 })), "/size");
        assert_eq!(pointer_of(json!({ "path": "x", "mode": "slow" })), "/mode");
        assert_eq!(
            pointer_of(json!({ "path": "x", "at": [0, "1", 2] })),
            "/at/1"
        );
        assert_eq!(pointer_of(json!({ "path": "x", "at": [0] })), "/at");
        assert_eq!(pointer_of(json!({ "path": "x", "extra": 1 })), "/extra");
        assert_eq!(
            pointer_of(json!({ "path": "x", "a/b": { "c": 1 } })),
            "/a~1b/c"
        );
    }

    #[test]
    fn messages_say_what_was_expected() {
        let error = validate(&schema(), &json!({ "path": 3 })).unwrap_err();
        assert_eq!(
            error.to_string(),
            "invalid input at `/path`: expected string, got a number"
        );
        let error = validate(&schema(), &json!({ "path": "x", "nope": 1 })).unwrap_err();
        assert!(error
            .to_string()
            .contains("expected one of: a/b, at, mode, path, size"));
    }
}
