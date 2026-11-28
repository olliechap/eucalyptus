//! Canonical JSON text: the rules of reflection's schema export (REFL-18), so every file bindgen
//! writes reads the same way and does not depend on the features cargo unifies into
//! `serde_json`.

use serde_json::Value as Json;

/// `value` as canonical text: object keys in byte order, arrays and objects one item per line
/// with two-space indents, empty ones as `[]` and `{}`, and one trailing newline. Strings and
/// numbers are written by `serde_json`.
pub(crate) fn to_canonical(value: &Json) -> String {
    let mut out = String::new();
    write(value, 0, &mut out);
    out.push('\n');
    out
}

fn indent(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write(value: &Json, depth: usize, out: &mut String) {
    match value {
        Json::Array(items) if items.is_empty() => out.push_str("[]"),
        Json::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                indent(out, depth + 1);
                write(item, depth + 1, out);
            }
            indent(out, depth);
            out.push(']');
        }
        Json::Object(map) if map.is_empty() => out.push_str("{}"),
        Json::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (at, key) in keys.into_iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                indent(out, depth + 1);
                out.push_str(&Json::String(key.clone()).to_string());
                out.push_str(": ");
                write(&map[key], depth + 1, out);
            }
            indent(out, depth);
            out.push('}');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_are_sorted_and_nesting_is_indented() {
        let value = json!({ "b": [1, { "d": null, "c": "x\"y" }], "a": {}, "e": [] });
        assert_eq!(
            to_canonical(&value),
            "{\n  \"a\": {},\n  \"b\": [\n    1,\n    {\n      \"c\": \"x\\\"y\",\n      \"d\": null\n    }\n  ],\n  \"e\": []\n}\n"
        );
    }
}
