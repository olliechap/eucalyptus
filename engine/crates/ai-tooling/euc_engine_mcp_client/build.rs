//! Generates the typed tools from `catalogue.json`: an argument struct per tool and a method per
//! tool on its namespace. `tests/catalogue.rs` keeps the file equal to the server's export.

use std::fmt::Write as _;
use std::path::PathBuf;

use serde_json::Value;

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "box", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod",
    "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
    "true", "try", "type", "unsafe", "use", "where", "while", "yield",
];

fn main() {
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let path = dir.join("catalogue.json");
    println!("cargo::rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(&path).expect("catalogue.json");
    let catalogue: Value = serde_json::from_str(&text).expect("catalogue.json is JSON");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("tools.rs");
    std::fs::write(out, generate(&catalogue)).unwrap();
}

fn generate(catalogue: &Value) -> String {
    let mut code = String::new();
    let mut args = String::new();
    for namespace in catalogue["namespaces"].as_array().expect("namespaces") {
        let ns = namespace["name"].as_str().unwrap();
        let ty = format!("{}Tools", camel(ns));
        let summary = namespace["summary"].as_str().unwrap_or_default();
        writeln!(
            code,
            "#[doc = {:?}]\npub struct {ty}<'c, T: Transport> {{ client: &'c mut Client<T> }}\n",
            md(&format!("The `{ns}` tools: {summary}"))
        )
        .unwrap();
        writeln!(
            code,
            "impl<T: Transport> Client<T> {{\n    #[doc = {:?}]\n    pub fn {}(&mut self) -> {ty}<'_, T> {{ {ty} {{ client: self }} }}\n}}\n",
            format!("The `{ns}` tools."),
            ident(ns)
        )
        .unwrap();
        writeln!(code, "impl<T: Transport> {ty}<'_, T> {{").unwrap();
        for tool in namespace["tools"].as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            let verb = name
                .strip_prefix(ns)
                .and_then(|v| v.strip_prefix('_'))
                .unwrap_or(name);
            let args_ty = format!("{}Args", camel(name));
            let doc = format!(
                "`{name}` (version {}, needs `{}`): {}",
                tool["version"],
                tool["permission"].as_str().unwrap_or_default(),
                md(tool["summary"].as_str().unwrap_or_default())
            );
            writeln!(
                code,
                "    #[doc = {doc:?}]\n    pub fn {}(&mut self, args: &args::{args_ty}) -> Result<Value, ClientError> {{\n        self.client.call_with({name:?}, args)\n    }}",
                ident(verb)
            )
            .unwrap();
            args.push_str(&arg_struct(name, &args_ty, &tool["input"]));
        }
        writeln!(code, "}}\n").unwrap();
    }
    format!(
        "{code}\n/// Each tool's arguments, as its input schema in the catalogue gives them.\npub mod args {{\n    use serde::Serialize;\n    use serde_json::Value;\n\n{args}}}\n"
    )
}

fn arg_struct(tool: &str, ty: &str, schema: &Value) -> String {
    let required: Vec<&str> = schema["required"]
        .as_array()
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut fields = String::new();
    if let Some(props) = schema["properties"].as_object() {
        for (name, prop) in props {
            if let Some(doc) = prop["description"].as_str() {
                writeln!(fields, "        #[doc = {:?}]", md(doc)).unwrap();
            }
            if let Some(values) = prop["enum"].as_array() {
                let list: Vec<String> = values.iter().map(Value::to_string).collect();
                writeln!(
                    fields,
                    "        #[doc = {:?}]",
                    format!("One of {}.", list.join(", "))
                )
                .unwrap();
            }
            let field = ident(name);
            if field != *name {
                writeln!(fields, "        #[serde(rename = {name:?})]").unwrap();
            }
            let rust = rust_type(prop);
            if required.contains(&name.as_str()) {
                writeln!(fields, "        pub {field}: {rust},").unwrap();
            } else {
                writeln!(
                    fields,
                    "        #[serde(skip_serializing_if = \"Option::is_none\")]\n        pub {field}: Option<{rust}>,"
                )
                .unwrap();
            }
        }
    }
    format!(
        "    #[doc = {:?}]\n    #[derive(Clone, Debug, Default, PartialEq, Serialize)]\n    pub struct {ty} {{\n{fields}    }}\n\n",
        format!("The arguments of `{tool}`.")
    )
}

fn rust_type(schema: &Value) -> String {
    match schema["type"].as_str() {
        Some("string") => "String".into(),
        Some("boolean") => "bool".into(),
        Some("number") => "f64".into(),
        Some("integer") => {
            if schema["minimum"].as_f64().is_some_and(|m| m >= 0.0) {
                "u64".into()
            } else {
                "i64".into()
            }
        }
        Some("array") => {
            let item = rust_type(&schema["items"]);
            match (schema["minItems"].as_u64(), schema["maxItems"].as_u64()) {
                (Some(a), Some(b)) if a == b && a <= 4 && item != "Value" => {
                    format!("[{item}; {a}]")
                }
                _ => format!("Vec<{item}>"),
            }
        }
        _ if schema["enum"]
            .as_array()
            .is_some_and(|e| e.iter().all(Value::is_string)) =>
        {
            "String".into()
        }
        _ => "Value".into(),
    }
}

/// Text written for a model, made safe for rustdoc: `<media>` is not an HTML tag and `[a]` is
/// not a link.
fn md(text: &str) -> String {
    text.replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

/// `asset_inspect` → `AssetInspect`.
fn camel(name: &str) -> String {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            let first = chars.next().unwrap().to_ascii_uppercase();
            std::iter::once(first).chain(chars).collect::<String>()
        })
        .collect()
}

/// A Rust identifier for a name: keywords and other characters get a trailing `_` or `_`s.
fn ident(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    if KEYWORDS.contains(&out.as_str()) {
        out.push('_');
    }
    out
}
