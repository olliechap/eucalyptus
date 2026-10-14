//! Milestone 1 slice of `mer_reflect`: RON round-trip, a cvar table, and a small JSON Schema export.
//!
//! The derive macro, binary patches, and migrations from the reflection spec are later work.
//! Types that already implement `serde` can be stored and loaded.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::Serialize;

#[derive(Debug)]
pub enum ReflectError {
    Ron(String),
    Missing { name: String },
    Type { name: String, expected: String, found: String },
}

impl std::fmt::Display for ReflectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ron(msg) => write!(f, "ron: {msg}"),
            Self::Missing { name } => write!(f, "no cvar named {name}"),
            Self::Type { name, expected, found } => {
                write!(f, "cvar {name} is {found}, not {expected}")
            }
        }
    }
}

impl std::error::Error for ReflectError {}

pub fn to_ron<T: Serialize>(value: &T) -> Result<String, ReflectError> {
    ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default())
        .map_err(|err| ReflectError::Ron(err.to_string()))
}

pub fn from_ron<T: DeserializeOwned>(text: &str) -> Result<T, ReflectError> {
    ron::from_str(text).map_err(|err| ReflectError::Ron(err.to_string()))
}

#[derive(Clone, Debug)]
struct CVarEntry {
    type_name: &'static str,
    ron: String,
}

#[derive(Default)]
pub struct CVarRegistry {
    values: BTreeMap<String, CVarEntry>,
}

impl CVarRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set<T: Serialize>(
        &mut self,
        name: impl Into<String>,
        type_name: &'static str,
        value: &T,
    ) -> Result<(), ReflectError> {
        let ron = to_ron(value)?;
        self.values.insert(name.into(), CVarEntry { type_name, ron });
        Ok(())
    }

    pub fn get<T: DeserializeOwned>(&self, name: &str) -> Result<T, ReflectError> {
        let entry = self.values.get(name).ok_or_else(|| ReflectError::Missing { name: name.to_string() })?;
        from_ron(&entry.ron)
    }

    pub fn type_name(&self, name: &str) -> Option<&'static str> {
        self.values.get(name).map(|entry| entry.type_name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.values.keys().map(String::as_str)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FieldSchema {
    pub name: &'static str,
    pub ty: &'static str,
}

pub fn reflect_tag() -> mer_memory::MemTag {
    let _size = std::mem::size_of::<mer_math::Vec3>();
    mer_memory::MemTag::Reflect
}

pub fn json_schema(type_name: &str, fields: &[FieldSchema]) -> String {
    let mut props = String::new();
    let mut required = String::new();
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            props.push(',');
            required.push(',');
        }
        let json_ty = match field.ty {
            "f32" | "f64" => "number",
            "i32" | "i64" | "u32" | "u64" => "integer",
            "bool" => "boolean",
            _ => "string",
        };
        props.push_str(&format!("\"{}\":{{\"type\":\"{json_ty}\"}}", field.name));
        required.push_str(&format!("\"{}\"", field.name));
    }
    format!(
        "{{\"title\":\"{type_name}\",\"type\":\"object\",\"properties\":{{{props}}},\"required\":[{required}]}}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Volume {
        value: f32,
        muted: bool,
    }

    #[test]
    fn ron_round_trip() {
        let value = Volume { value: 0.5, muted: false };
        let text = to_ron(&value).unwrap();
        let back: Volume = from_ron(&text).unwrap();
        assert_eq!(back, value);
    }

    #[test]
    fn cvars_store_and_reject_missing() {
        let mut cvars = CVarRegistry::new();
        cvars.set("audio.volume", "f32", &0.8_f32).unwrap();
        assert_eq!(cvars.get::<f32>("audio.volume").unwrap(), 0.8);
        assert_eq!(cvars.type_name("audio.volume"), Some("f32"));
        assert!(cvars.get::<f32>("missing").is_err());
        assert_eq!(cvars.names().collect::<Vec<_>>(), vec!["audio.volume"]);
    }

    #[test]
    fn schema_names_fields() {
        let schema = json_schema(
            "Volume",
            &[
                FieldSchema { name: "value", ty: "f32" },
                FieldSchema { name: "muted", ty: "bool" },
            ],
        );
        assert!(schema.contains("\"title\":\"Volume\""));
        assert!(schema.contains("\"value\":{\"type\":\"number\"}"));
        assert!(schema.contains("\"muted\":{\"type\":\"boolean\"}"));
    }
}
