//! The registry's schema export (REFL-18): one JSON document listing a [`TypeRegistry`]'s
//! reflected types as JSON Schema 2020-12, its script types (REFL-16) and its script API
//! functions (REFL-07), each in path order, so agents and tools read the script API before
//! scripting's bindgen exists.
//!
//! The document is canonical text: object keys sorted, two-space indents, one trailing newline,
//! so the same registry exports the same bytes on every build, link and target, whatever
//! features `serde_json` was built with. Its shape is versioned by
//! [`SchemaExport::FORMAT`] and [`SchemaExport::VERSION`]; a change to what an existing key
//! means, or a new key, bumps the version.
//!
//! ```text
//! {
//!   "format": "euc.reflect.schema_export",
//!   "version": 1,
//!   "types": [ { "path", "name", "kind", "version", "attrs", "schema" } ], // path order
//!   "script_types": [ { "path", "id", "kind", "stability", "since", "attrs",
//!                       "doc", "deprecated", "schema" } ],                   // path order
//!   "functions": [ { "path", "id", "name", "owner", "receiver", "signature", "params",
//!                    "returns", "fallible", "callable", "context", "stability", "since",
//!                    "attrs", "doc", "deprecated" } ]                        // path order
//! }
//! ```
//!
//! A struct, tuple struct or enum is listed once under `types`, with `$id`
//! `euc://schema/<path>/<version>`; everywhere else it is named by `{"$ref": <that id>}`, so a
//! type that holds itself needs no special case. Primitives and containers are written inline.
//! `types` holds every registered type and every struct, tuple struct and enum a listed type,
//! script type or function reaches, so every `$ref` resolves inside the document. Ids are
//! 16-digit lowercase hex strings, since JSON numbers cannot carry every `u64`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value as Json};

use crate::function::{signature_type, Deprecation, FnInfo, ParamInfo, Pass, Receiver};
use crate::registry::{json_type, Attr, EditorHint, FieldInfo, TypeInfo, TypeKind, TypeRegistry};
use crate::script_type::ScriptTypeInfo;

/// The JSON Schema dialect every type schema names in `$schema`.
pub const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// The registry's schema export: see the module docs for the document's shape.
#[derive(Clone, Copy, Debug)]
pub struct SchemaExport<'r> {
    registry: &'r TypeRegistry,
}

impl<'r> SchemaExport<'r> {
    /// The document's `format`: names what kind of document this is.
    pub const FORMAT: &'static str = "euc.reflect.schema_export";

    /// The document's `version`: 1 is REFL-18's shape. It goes up when a key is added or what
    /// one means changes, so a reader can refuse a document it does not know.
    pub const VERSION: u32 = 1;

    /// The export of `registry` as it is now.
    pub fn new(registry: &'r TypeRegistry) -> Self {
        Self { registry }
    }

    /// The whole document as canonical JSON text, ending in a newline.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        write_canonical(&self.document(), 0, &mut out);
        out.push('\n');
        out
    }

    /// `euc://schema/<path>/<version>`: a reflected type's `$id` in the export, which the
    /// engine-mcp spec serves as a resource.
    pub fn schema_id(info: &TypeInfo) -> String {
        format!("euc://schema/{}/{}", info.path, info.version)
    }

    fn document(&self) -> Json {
        let types: Vec<Json> = self.listed_types().into_values().map(type_entry).collect();
        let script_types: Vec<Json> = self
            .registry
            .script_types()
            .map(script_type_entry)
            .collect();
        let functions: Vec<Json> = self.registry.functions().map(function_entry).collect();
        json!({
            "format": Self::FORMAT,
            "version": Self::VERSION,
            "types": types,
            "script_types": script_types,
            "functions": functions,
        })
    }

    /// Every registered type, and every struct, tuple struct and enum reachable from those,
    /// from the script types and from the functions' owners, parameters and returns, by path.
    fn listed_types(&self) -> BTreeMap<&'static str, &'static TypeInfo> {
        // Registered types are listed whatever their kind; reached ones only when named.
        let mut listed: BTreeMap<&'static str, &'static TypeInfo> =
            self.registry.iter().map(|info| (info.path, info)).collect();
        let mut seen: BTreeSet<&'static str> = BTreeSet::new();
        let mut open: Vec<&'static TypeInfo> = self.registry.iter().collect();
        open.extend(self.registry.script_types().map(ScriptTypeInfo::reflected));
        for function in self.registry.functions() {
            open.extend(function.owner_type());
            open.extend(function.params.iter().map(ParamInfo::param_type));
            open.extend(function.ret.as_ref().map(ParamInfo::param_type));
        }
        // Containers are followed but not listed: `Vec` is the path of every `Vec<T>`, so
        // they are not deduplicated by path; a chain of containers ends in a non-container.
        while let Some(info) = open.pop() {
            if is_named(info) {
                if !seen.insert(info.path) {
                    continue;
                }
                listed.insert(info.path, info);
            } else if info.element.is_none() {
                continue;
            }
            let fields = info
                .fields
                .iter()
                .chain(info.variants.iter().flat_map(|variant| variant.fields));
            open.extend(fields.filter_map(FieldInfo::field_type));
            open.extend(info.element_type());
        }
        listed
    }
}

impl TypeRegistry {
    /// The registry's schema export (REFL-18): its types, script types and functions as one
    /// JSON document in path order. [`SchemaExport::to_json`] writes it.
    pub fn schema_export(&self) -> SchemaExport<'_> {
        SchemaExport::new(self)
    }
}

/// A struct, tuple struct or enum: listed under `types` and named elsewhere by `$ref`.
fn is_named(info: &TypeInfo) -> bool {
    matches!(
        info.kind,
        TypeKind::Struct | TypeKind::TupleStruct | TypeKind::Enum
    )
}

fn kind_str(kind: TypeKind) -> &'static str {
    match kind {
        TypeKind::Primitive => "primitive",
        TypeKind::Struct => "struct",
        TypeKind::TupleStruct => "tuple_struct",
        TypeKind::Enum => "enum",
        TypeKind::List => "list",
        TypeKind::Map => "map",
        TypeKind::Option => "option",
        TypeKind::Opaque => "opaque",
    }
}

fn type_entry(info: &'static TypeInfo) -> Json {
    let mut schema = match info.kind {
        TypeKind::Struct | TypeKind::TupleStruct => object_schema(info.fields),
        TypeKind::Enum => enum_schema(info),
        _ => value_schema(info),
    };
    if let Json::Object(map) = &mut schema {
        map.insert("$schema".into(), JSON_SCHEMA_DIALECT.into());
        map.insert("$id".into(), SchemaExport::schema_id(info).into());
        map.insert("title".into(), info.name.into());
    }
    json!({
        "path": info.path,
        "name": info.name,
        "kind": kind_str(info.kind),
        "version": info.version,
        "attrs": attrs_json(info.attrs),
        "schema": schema,
    })
}

/// The schema of a value of `info` where it appears in another schema or a signature: a
/// `$ref` for a named type, inline for the rest.
fn value_schema(info: &'static TypeInfo) -> Json {
    match info.kind {
        _ if is_named(info) => json!({ "$ref": SchemaExport::schema_id(info) }),
        TypeKind::Primitive => primitive_schema(info.path),
        TypeKind::List => {
            let mut schema = json!({ "type": "array" });
            if let Some(element) = info.element_type() {
                schema["items"] = value_schema(element);
            }
            schema
        }
        // `Option<T>` is an enum of `Some(T)` and `None`, as its `Value` is.
        TypeKind::Option => {
            let some = info.element_type().map_or(json!({}), value_schema);
            json!({ "oneOf": [variant_schema("Some", some), variant_schema("None", json!({ "type": "null" }))] })
        }
        TypeKind::Map => json!({ "type": "object" }),
        // Opaque: reflection does not know its value's shape, so any value.
        _ => json!({}),
    }
}

/// A primitive's JSON type by its path; a primitive outside the crate's own (an `Entity`, an
/// `AssetId`) accepts any value, since reflection does not know how it encodes.
fn primitive_schema(path: &str) -> Json {
    match path {
        "bool" | "f32" | "f64" | "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32"
        | "u64" | "usize" | "String" => json!({ "type": json_type(path) }),
        _ => json!({}),
    }
}

/// A struct's or a variant's fields as an object: each field's schema, required unless it
/// has `#[reflect(default)]`, and nothing else allowed.
fn object_schema(fields: &'static [FieldInfo]) -> Json {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for field in fields {
        properties.insert(field.name.to_string(), field_schema(field));
        if !field.optional {
            required.push(Json::from(field.name));
        }
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

/// A field's schema: its type's, or the JSON type its written name maps to when the type was
/// not recorded, with the doc comment and editor hints.
fn field_schema(field: &FieldInfo) -> Json {
    let mut schema = match field.field_type() {
        Some(info) => value_schema(info),
        None => json!({ "type": json_type(field.type_name) }),
    };
    let Json::Object(map) = &mut schema else {
        return schema;
    };
    // A `$ref` keeps its siblings in 2020-12, so hints sit beside it.
    if !field.doc.is_empty() {
        map.insert("description".into(), field.doc.into());
    }
    for hint in field.hints() {
        match hint {
            EditorHint::Range { min, max } => {
                if min.is_finite() {
                    map.insert("minimum".into(), min.into());
                }
                if max.is_finite() {
                    map.insert("maximum".into(), max.into());
                }
            }
            EditorHint::Step(step) => {
                map.insert("x-euc-step".into(), step.into());
            }
            EditorHint::Unit(unit) => {
                map.insert("x-euc-unit".into(), unit.into());
            }
            EditorHint::Tooltip(text) => {
                map.entry("description").or_insert_with(|| text.into());
            }
            EditorHint::Hidden => {
                map.insert("x-euc-hidden".into(), true.into());
            }
            EditorHint::ReadOnly => {
                map.insert("readOnly".into(), true.into());
            }
        }
    }
    schema
}

/// An enum as its `Value` is in agent JSON (`patch::to_json`): `{"variant": name, "payload":
/// null}` for a unit variant, `{"variant": name, "payload": {fields}}` otherwise.
fn enum_schema(info: &'static TypeInfo) -> Json {
    let variants: Vec<Json> = info
        .variants
        .iter()
        .map(|variant| {
            let payload = if variant.fields.is_empty() {
                json!({ "type": "null" })
            } else {
                object_schema(variant.fields)
            };
            variant_schema(variant.name, payload)
        })
        .collect();
    json!({ "oneOf": variants })
}

fn variant_schema(name: &str, payload: Json) -> Json {
    json!({
        "type": "object",
        "properties": { "variant": { "const": name }, "payload": payload },
        "required": ["variant", "payload"],
        "additionalProperties": false,
    })
}

fn attrs_json(attrs: &'static [Attr]) -> Json {
    attrs
        .iter()
        .map(|attr| json!({ "key": attr.key, "value": attr.value }))
        .collect()
}

fn deprecated_json(deprecated: Option<Deprecation>) -> Json {
    match deprecated {
        Some(deprecation) => json!({ "since": deprecation.since, "note": deprecation.note }),
        None => Json::Null,
    }
}

fn pass_str(pass: Pass) -> &'static str {
    match pass {
        Pass::Value => "value",
        Pass::Ref => "ref",
        Pass::Mut => "mut",
    }
}

fn receiver_str(receiver: Receiver) -> &'static str {
    match receiver {
        Receiver::None => "none",
        Receiver::Ref => "ref",
        Receiver::Mut => "mut",
        Receiver::Value => "value",
    }
}

fn script_type_entry(info: &'static ScriptTypeInfo) -> Json {
    let reflected = info.reflected();
    json!({
        "path": info.path(),
        "id": info.id().to_string(),
        "kind": info.kind.as_str(),
        "stability": info.stability().as_str(),
        "since": info.since(),
        "attrs": attrs_json(info.attrs),
        "doc": info.doc,
        "deprecated": deprecated_json(info.deprecated),
        "schema": value_schema(reflected),
    })
}

fn param_json(param: &ParamInfo) -> Json {
    let info = param.param_type();
    json!({
        "name": param.name,
        "type": signature_type(info),
        "pass": pass_str(param.pass),
        "schema": value_schema(info),
    })
}

fn function_entry(info: &'static FnInfo) -> Json {
    let returns = info.ret.as_ref().map_or(Json::Null, |ret| {
        let ty = ret.param_type();
        json!({ "type": signature_type(ty), "schema": value_schema(ty) })
    });
    let context: Vec<Json> = info
        .context
        .iter()
        .map(|slot| json!({ "name": slot.name, "type": slot.type_name, "pass": pass_str(slot.pass) }))
        .collect();
    json!({
        "path": info.path(),
        "id": info.id().to_string(),
        "name": info.name,
        "owner": info.owner_type().map(|owner| owner.path),
        "receiver": receiver_str(info.receiver),
        "signature": info.signature(),
        "params": info.params.iter().map(param_json).collect::<Vec<_>>(),
        "returns": returns,
        "fallible": info.fallible,
        "callable": info.call.is_some(),
        "context": context,
        "stability": info.stability().as_str(),
        "since": info.since(),
        "attrs": attrs_json(info.attrs),
        "doc": info.doc,
        "deprecated": deprecated_json(info.deprecated),
    })
}

/// Canonical JSON text: object keys in byte order, arrays and objects one item per line with
/// two-space indents, empty ones as `[]` and `{}`. Strings and numbers are `serde_json`'s.
pub(crate) fn write_canonical(value: &Json, depth: usize, out: &mut String) {
    let indent = |out: &mut String, depth: usize| {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    };
    match value {
        Json::Array(items) if items.is_empty() => out.push_str("[]"),
        Json::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                indent(out, depth + 1);
                write_canonical(item, depth + 1, out);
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
                write_canonical(&map[key], depth + 1, out);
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

    #[test]
    fn canonical_text_sorts_keys_and_indents() {
        let value = json!({ "b": [1, { "d": null, "c": "x\"y" }], "a": {}, "e": [] });
        let mut out = String::new();
        write_canonical(&value, 0, &mut out);
        assert_eq!(
            out,
            "{\n  \"a\": {},\n  \"b\": [\n    1,\n    {\n      \"c\": \"x\\\"y\",\n      \"d\": null\n    }\n  ],\n  \"e\": []\n}"
        );
    }

    #[test]
    fn an_empty_registry_exports_an_empty_document() {
        let registry = TypeRegistry::new();
        assert_eq!(
            registry.schema_export().to_json(),
            "{\n  \"format\": \"euc.reflect.schema_export\",\n  \"functions\": [],\n  \"script_types\": [],\n  \"types\": [],\n  \"version\": 1\n}\n"
        );
    }

    #[test]
    fn primitives_map_to_json_types() {
        assert_eq!(primitive_schema("f32"), json!({ "type": "number" }));
        assert_eq!(primitive_schema("i64"), json!({ "type": "integer" }));
        assert_eq!(primitive_schema("bool"), json!({ "type": "boolean" }));
        assert_eq!(primitive_schema("String"), json!({ "type": "string" }));
        assert_eq!(primitive_schema("Entity"), json!({}));
    }
}
