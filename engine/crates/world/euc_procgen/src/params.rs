//! Node parameters: a small closed set of value kinds, so a graph file is plain to read and
//! every parameter hashes the same way on every machine.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ProcError;

/// One parameter value. `Exposed` stands for one of the graph's exposed parameters and is
/// replaced by its value when the graph is compiled.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum ParamValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    List(Vec<ParamValue>),
    Exposed(String),
}

/// The kind of a [`ParamValue`], for schemas and error messages.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ParamKind {
    Bool,
    Int,
    Float,
    Text,
    List,
    Exposed,
}

impl ParamValue {
    pub fn kind(&self) -> ParamKind {
        match self {
            ParamValue::Bool(_) => ParamKind::Bool,
            ParamValue::Int(_) => ParamKind::Int,
            ParamValue::Float(_) => ParamKind::Float,
            ParamValue::Text(_) => ParamKind::Text,
            ParamValue::List(_) => ParamKind::List,
            ParamValue::Exposed(_) => ParamKind::Exposed,
        }
    }

    /// A number as `f64`. A whole number counts, so `Int(2)` reads as `2.0`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            ParamValue::Float(v) => Some(*v),
            ParamValue::Int(v) => Some(*v as f64),
            _ => None,
        }
    }
}

/// A node's parameters by name. Ordered, so two nodes with the same parameters hash the same
/// whatever order the file lists them in.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Params(pub BTreeMap<String, ParamValue>);

impl Params {
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder form of [`Params::set`], for tests and code that writes graphs.
    pub fn with(mut self, name: &str, value: ParamValue) -> Self {
        self.set(name, value);
        self
    }

    pub fn set(&mut self, name: &str, value: ParamValue) {
        self.0.insert(name.to_string(), value);
    }

    pub fn get(&self, name: &str) -> Option<&ParamValue> {
        self.0.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &ParamValue)> {
        self.0.iter().map(|(name, value)| (name.as_str(), value))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn want<'a>(&'a self, name: &str, kind: &str) -> Result<&'a ParamValue, ProcError> {
        self.0.get(name).ok_or_else(|| ProcError::Param {
            name: name.to_string(),
            reason: format!("missing (want {kind})"),
        })
    }

    fn wrong(name: &str, kind: &str, found: &ParamValue) -> ProcError {
        ProcError::Param {
            name: name.to_string(),
            reason: format!("want {kind}, found {:?}", found.kind()),
        }
    }

    /// A number; a whole number is accepted.
    pub fn f64(&self, name: &str) -> Result<f64, ProcError> {
        let value = self.want(name, "a number")?;
        value
            .as_f64()
            .ok_or_else(|| Self::wrong(name, "a number", value))
    }

    /// A number as `f32`, for nodes that work in single precision.
    pub fn f32(&self, name: &str) -> Result<f32, ProcError> {
        self.f64(name).map(|v| v as f32)
    }

    pub fn i64(&self, name: &str) -> Result<i64, ProcError> {
        match self.want(name, "a whole number")? {
            ParamValue::Int(v) => Ok(*v),
            other => Err(Self::wrong(name, "a whole number", other)),
        }
    }

    pub fn bool(&self, name: &str) -> Result<bool, ProcError> {
        match self.want(name, "a toggle")? {
            ParamValue::Bool(v) => Ok(*v),
            other => Err(Self::wrong(name, "a toggle", other)),
        }
    }

    pub fn text(&self, name: &str) -> Result<&str, ProcError> {
        match self.want(name, "text")? {
            ParamValue::Text(v) => Ok(v),
            other => Err(Self::wrong(name, "text", other)),
        }
    }

    pub fn list(&self, name: &str) -> Result<&[ParamValue], ProcError> {
        match self.want(name, "a list")? {
            ParamValue::List(v) => Ok(v),
            other => Err(Self::wrong(name, "a list", other)),
        }
    }
}
