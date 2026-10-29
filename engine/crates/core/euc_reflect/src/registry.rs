//! Type descriptions: what a reflected type is made of (its kind, fields, variants and
//! attributes), readable without a value, and a registry of them in name order so dumps are the
//! same on every link.

use std::collections::BTreeMap;

use crate::Reflect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeKind {
    Primitive,
    Struct,
    TupleStruct,
    Enum,
    List,
    Map,
    Option,
    /// A type that implements [`Reflect`] by hand and does not describe itself.
    Opaque,
}

/// An attribute from `#[reflect(attr(key))]` or `#[reflect(attr(key = "value"))]`, or one
/// reflection stores for another module: `replicated` (a marker with no value) and
/// `replicated.<k>` from a type's `#[replicated(..)]`, and `net.<k>` from a field's `#[net(..)]`,
/// with values as canonical text in the attribute value grammar. `replicated` and `net` are
/// reserved, so no reflect `attr` key takes either name. Reflection does not interpret any of
/// them: each module reads its own keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attr {
    pub key: &'static str,
    pub value: Option<&'static str>,
}

/// A typed hint for the studio's inspector and the JSON schema, from `#[reflect(hint(...))]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditorHint {
    /// The values allowed. An open end is infinite: `range(min = 0)` has `max` of
    /// `f64::INFINITY`.
    Range {
        min: f64,
        max: f64,
    },
    Step(f64),
    Unit(&'static str),
    Tooltip(&'static str),
    Hidden,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldInfo {
    /// The name in a [`crate::Value`]: the field's name or its `rename`, `0`, `1`... for a
    /// tuple field.
    pub name: &'static str,
    /// The field's type as written in the source.
    pub type_name: &'static str,
    pub attrs: &'static [Attr],
    /// From `#[reflect(hint(...))]`; read them with [`FieldInfo::hints`].
    pub editor_hints: &'static [EditorHint],
    /// `#[reflect(default)]`: a value without this field loads with the field's `Default`.
    pub optional: bool,
    /// The field's doc comment, its lines joined by spaces; empty without one. Tool schemas use
    /// it as the field's description.
    pub doc: &'static str,
}

impl FieldInfo {
    pub fn hints(&self) -> impl Iterator<Item = EditorHint> + '_ {
        self.editor_hints.iter().copied()
    }

    /// The value of attribute `key`, `Some(None)` for a key without a value.
    pub fn attr(&self, key: &str) -> Option<Option<&'static str>> {
        find_attr(self.attrs, key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VariantInfo {
    pub name: &'static str,
    pub fields: &'static [FieldInfo],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeInfo {
    pub name: &'static str,
    pub kind: TypeKind,
    /// A struct's fields; empty for other kinds.
    pub fields: &'static [FieldInfo],
    /// An enum's variants; empty for other kinds.
    pub variants: &'static [VariantInfo],
    pub attrs: &'static [Attr],
}

impl TypeInfo {
    /// A type with no fields, variants or attributes.
    pub const fn leaf(name: &'static str, kind: TypeKind) -> Self {
        Self {
            name,
            kind,
            fields: &[],
            variants: &[],
            attrs: &[],
        }
    }

    pub fn field(&self, name: &str) -> Option<&'static FieldInfo> {
        self.fields.iter().find(|field| field.name == name)
    }

    pub fn attr(&self, key: &str) -> Option<Option<&'static str>> {
        find_attr(self.attrs, key)
    }
}

/// The JSON type a field's Rust type maps to: numbers, integers, booleans, and strings for
/// anything else.
pub(crate) fn json_type(type_name: &str) -> &'static str {
    match type_name {
        "f32" | "f64" => "number",
        "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32" | "u64" | "usize" => {
            "integer"
        }
        "bool" => "boolean",
        _ => "string",
    }
}

impl TypeInfo {
    /// JSON Schema for a struct's fields, with each field's editor hints: a range becomes
    /// `minimum` and `maximum`, a tooltip `description`, and read-only `readOnly`.
    pub fn json_schema(&self) -> serde_json::Value {
        let properties: serde_json::Map<String, serde_json::Value> = self
            .fields
            .iter()
            .map(|field| {
                let mut property = serde_json::json!({ "type": json_type(field.type_name) });
                for hint in field.hints() {
                    match hint {
                        EditorHint::Range { min, max } => {
                            if min.is_finite() {
                                property["minimum"] = min.into();
                            }
                            if max.is_finite() {
                                property["maximum"] = max.into();
                            }
                        }
                        EditorHint::Tooltip(text) => property["description"] = text.into(),
                        EditorHint::ReadOnly => property["readOnly"] = true.into(),
                        EditorHint::Step(_) | EditorHint::Unit(_) | EditorHint::Hidden => {}
                    }
                }
                (field.name.to_string(), property)
            })
            .collect();
        let required: Vec<&str> = self.fields.iter().map(|field| field.name).collect();
        serde_json::json!({
            "title": self.name,
            "type": "object",
            "properties": properties,
            "required": required,
        })
    }
}

fn find_attr(attrs: &'static [Attr], key: &str) -> Option<Option<&'static str>> {
    attrs
        .iter()
        .find(|attr| attr.key == key)
        .map(|attr| attr.value)
}

/// What [`Reflect::type_info`] returns for a type that does not describe itself.
pub static OPAQUE_INFO: TypeInfo = TypeInfo::leaf("opaque", TypeKind::Opaque);

/// Reflected types by name, in name order.
#[derive(Clone, Debug, Default)]
pub struct TypeRegistry {
    types: BTreeMap<&'static str, &'static TypeInfo>,
}

impl TypeRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `T`. Registering a type twice keeps one entry.
    pub fn register<T: Reflect>(&mut self) {
        let info = T::type_info();
        self.types.insert(info.name, info);
    }

    pub fn get(&self, name: &str) -> Option<&'static TypeInfo> {
        self.types.get(name).copied()
    }

    /// Every registered type, in name order.
    pub fn iter(&self) -> impl Iterator<Item = &'static TypeInfo> + '_ {
        self.types.values().copied()
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ReflectError, Value};

    struct Handmade;

    impl Reflect for Handmade {
        fn type_name(&self) -> &'static str {
            "Handmade"
        }
        fn to_value(&self) -> Value {
            Value::Unit
        }
        fn from_value(_: &Value) -> Result<Self, ReflectError> {
            Ok(Handmade)
        }
    }

    #[test]
    fn registry_lists_registered_types_in_name_order() {
        let mut registry = TypeRegistry::new();
        registry.register::<String>();
        registry.register::<bool>();
        registry.register::<f32>();
        registry.register::<Vec<i32>>();
        let names: Vec<&str> = registry.iter().map(|info| info.name).collect();
        assert_eq!(names, ["String", "Vec", "bool", "f32"]);
        assert_eq!(registry.get("f32").unwrap().kind, TypeKind::Primitive);
        assert!(registry.get("u128").is_none());
    }

    #[test]
    fn primitive_type_info() {
        for (info, name) in [
            (bool::type_info(), "bool"),
            (i32::type_info(), "i32"),
            (u32::type_info(), "u32"),
            (f64::type_info(), "f64"),
            (String::type_info(), "String"),
        ] {
            assert_eq!(info.name, name);
            assert_eq!(info.kind, TypeKind::Primitive);
            assert!(info.fields.is_empty() && info.variants.is_empty());
        }
        assert_eq!(Vec::<f32>::type_info().kind, TypeKind::List);
        assert_eq!(Option::<f32>::type_info().kind, TypeKind::Option);
        assert_eq!(Handmade::type_info().kind, TypeKind::Opaque);
    }

    #[test]
    fn duplicate_registration_is_idempotent() {
        let mut registry = TypeRegistry::new();
        registry.register::<i64>();
        registry.register::<i64>();
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.get("i64"), Some(i64::type_info()));
    }
}
