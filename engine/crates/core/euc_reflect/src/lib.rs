//! Milestone 1 slice of `euc_reflect`: RON and JSON round-trip, a typed cvar table, a small JSON
//! Schema export, a `Value` tree with a binary encoding, field-level [`patch`]es over it,
//! [`LocKey`], and the module [`settings`] catalogue.
//!
//! The derive macro, `TypeInfo`, and migrations from the reflection spec are later work. Types
//! that already implement `serde` can be stored and loaded.

#![forbid(unsafe_code)]

// The derive names this crate as `::euc_reflect`, which must resolve inside it too.
extern crate self as euc_reflect;

mod call;
mod field;
mod function;
mod loc;
mod math;
mod migrate;
pub mod patch;
mod registry;
mod schema;
mod script_type;
pub mod settings;

/// `#[script_api]`: marks a public function, or the public methods of an inherent `impl` block,
/// as part of the script API, and records an [`FnInfo`] for each (REFL-07). Scripting's bindgen
/// reads them from a [`TypeRegistry`]; nothing is registered until a registry is given them, and
/// the function itself is unchanged. On a public struct or enum it marks the type (REFL-16):
/// see "Types" below.
///
/// Arguments, all optional: `stability = "stable" | "experimental" | "internal"`
/// (`experimental` when not given; `stable` needs `since`), `since = "MAJOR.MINOR[.PATCH]"`,
/// `path = "crate::module::name"` (pins the function's path, as `#[reflect(path)]` pins a
/// type's), and `attr(key)` / `attr(key = "value")` as in `#[reflect]`. On a block they apply to
/// every `pub fn` in it; a method's own `#[script_api(...)]` overrides them key by key, may pin
/// its `path`, and `#[script_api(skip)]` leaves a public method out. A method's path is its owner
/// type's reflected path, then `::name`. One type has one annotated block.
///
/// A parameter is passed by value, `&T` or `&mut T`, and `T` implements [`Reflect`]; `&str`
/// is recorded as a `String` by reference. The return type implements `Reflect`, or is `()`,
/// or is `Result<T, E>` with both arguments written, where `T` is one of those: the function
/// is then recorded as `fallible` with `T` as its return (REFL-17). Rust's `#[deprecated]` and
/// the doc comment are recorded.
///
/// `call` (on a function or a block) also generates the thunk behind [`FnInfo::call`], so a
/// tool can call the function with [`Value`]s in a [`CallFrame`]; then each parameter type
/// implements [`FromReflect`] and a `Result`'s error implements `Display`. Without `call`,
/// nothing is generated beyond the `FnInfo`. `#[script_api(context)]` on a `&T` or `&mut T`
/// parameter makes it a host context parameter: recorded in [`FnInfo::context`], not passed by
/// a script, and found by type among the frame's [`ContextSlot`]s; `T` need not be reflected.
///
/// ```
/// use euc_reflect::{fn_info, script_api, CallFrame, ContextSlot, Reflect, Value};
///
/// pub struct Score(pub i64); // a host value, not reflected
///
/// #[script_api(call)]
/// pub fn award(points: i64, #[script_api(context)] score: &mut Score) -> Result<i64, String> {
///     if points < 0 {
///         return Err(format!("{points} is negative"));
///     }
///     score.0 += points;
///     Ok(score.0)
/// }
///
/// let mut score = Score(10);
/// let mut slots = [ContextSlot::new(&mut score)];
/// let mut args = [5i64.as_value()];
/// let out = fn_info!(award)
///     .call(&mut CallFrame::new(&mut args).with_context(&mut slots))
///     .unwrap();
/// assert_eq!(out, 15i64.as_value());
/// assert!(fn_info!(award).signature().ends_with("award(points: i64) -> Result<i64>"));
/// ```
///
/// ```
/// use euc_reflect::{fn_info, script_api, Reflect, ScriptMethods, Stability, TypeRegistry};
///
/// #[derive(Reflect)]
/// #[reflect(path = "demo::Gauge")]
/// pub struct Gauge {
///     pub level: f32,
/// }
///
/// /// Clamps a level to 0..=1.
/// #[script_api(stability = "stable", since = "0.4")]
/// pub fn clamp_level(level: f32) -> f32 {
///     level.clamp(0.0, 1.0)
/// }
///
/// #[script_api(stability = "experimental")]
/// impl Gauge {
///     pub fn fill(&mut self, by: f32) {
///         self.level += by;
///     }
/// }
///
/// let mut registry = TypeRegistry::new();
/// registry.register_fn(fn_info!(clamp_level)).unwrap();
/// registry.register_methods::<Gauge>().unwrap();
/// let fill = registry.function("demo::Gauge::fill").unwrap();
/// assert_eq!(fill.signature(), "demo::Gauge::fill(&mut self, by: f32)");
/// assert_eq!(registry.resolve_function("clamp_level").unwrap().stability(), Stability::Stable);
/// assert!(registry.get("demo::Gauge").is_some());
/// ```
///
/// # Types
///
/// On a public, non-generic struct or enum that derives [`Reflect`], `#[script_api]` takes
/// `stability`, `since` and `attr(..)` as above, and at most one of `component`, `resource` and
/// `event` ([`ScriptTypeKind`]; a plain [`ScriptTypeKind::Value`] without one). It implements
/// [`ScriptType`], whose [`ScriptTypeInfo`] holds the kind, the attrs, the doc comment and Rust's
/// `#[deprecated]`; [`TypeRegistry::register_script_type`] lists it in
/// [`TypeRegistry::script_types`], in path order. The type's path is its reflected path (pin it
/// with `#[reflect(path)]`), and the attribute may go above or below `#[derive(Reflect)]`.
///
/// ```
/// use euc_reflect::{script_api, Reflect, ScriptTypeKind, Stability, TypeRegistry};
///
/// /// Seconds since the level started.
/// #[script_api(resource, stability = "stable", since = "0.4")]
/// #[derive(Reflect)]
/// #[reflect(path = "demo::LevelClock")]
/// pub struct LevelClock {
///     pub seconds: f32,
/// }
///
/// #[derive(Reflect)]
/// #[script_api(event)]
/// #[reflect(path = "demo::DoorOpened")]
/// pub struct DoorOpened {
///     pub door: u32,
/// }
///
/// let mut registry = TypeRegistry::new();
/// registry.register_script_type::<LevelClock>().unwrap();
/// registry.register_script_type::<DoorOpened>().unwrap();
/// let paths: Vec<_> = registry.script_types().map(|t| t.path()).collect();
/// assert_eq!(paths, ["demo::DoorOpened", "demo::LevelClock"]);
/// let clock = registry.resolve_script_type("LevelClock").unwrap();
/// assert_eq!(clock.kind, ScriptTypeKind::Resource);
/// assert_eq!(clock.stability(), Stability::Stable);
/// assert_eq!(clock.doc, "Seconds since the level started.");
/// ```
///
/// A marked type derives `Reflect` ("`Plain` is not a reflected type"):
///
/// ```compile_fail
/// #[euc_reflect::script_api]
/// pub struct Plain {
///     pub x: f32,
/// }
/// ```
///
/// is not generic (a script names one concrete type):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[euc_reflect::script_api]
/// pub struct Boxed<T> {
///     pub inner: T,
/// }
/// ```
///
/// is one kind at most:
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[euc_reflect::script_api(resource, event)]
/// pub struct Clock {
///     pub ticks: u32,
/// }
/// ```
///
/// takes its path from `#[reflect(path)]`, not from `#[script_api]`:
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[euc_reflect::script_api(path = "demo::Clock")]
/// pub struct Clock {
///     pub ticks: u32,
/// }
/// ```
///
/// and is `pub`:
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[euc_reflect::script_api]
/// struct Clock {
///     pub ticks: u32,
/// }
/// ```
///
/// A kind marks a type, not a function:
///
/// ```compile_fail
/// #[euc_reflect::script_api(event)]
/// pub fn fire() {}
/// ```
///
/// # Refusals
///
/// A generic function is refused (a script calls one concrete function):
///
/// ```compile_fail
/// #[euc_reflect::script_api]
/// pub fn pick<T>(value: T) -> T {
///     value
/// }
/// ```
///
/// and so are `async` functions:
///
/// ```compile_fail
/// #[euc_reflect::script_api]
/// pub async fn wait() {}
/// ```
///
/// A parameter whose type is not reflected is "`T` is not a reflected type":
///
/// ```compile_fail
/// pub struct Handle(u32);
///
/// #[euc_reflect::script_api]
/// pub fn close(handle: Handle) {}
/// ```
///
/// An unknown stability, and `stable` without `since`, are refused:
///
/// ```compile_fail
/// #[euc_reflect::script_api(stability = "beta")]
/// pub fn go() {}
/// ```
///
/// ```compile_fail
/// #[euc_reflect::script_api(stability = "stable")]
/// pub fn go() {}
/// ```
///
/// A `path` pin ends in the function's name:
///
/// ```compile_fail
/// #[euc_reflect::script_api(path = "demo::stop")]
/// pub fn go() {}
/// ```
///
/// A trait impl is refused; the attribute goes on an inherent block:
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect, Default)]
/// pub struct Gauge {
///     pub level: f32,
/// }
///
/// #[euc_reflect::script_api]
/// impl Clone for Gauge {
///     fn clone(&self) -> Self {
///         Gauge { level: self.level }
///     }
/// }
/// ```
///
/// A method marked `#[script_api]` must be `pub`:
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// pub struct Gauge {
///     pub level: f32,
/// }
///
/// #[euc_reflect::script_api]
/// impl Gauge {
///     #[script_api(stability = "internal")]
///     fn reset(&mut self) {}
/// }
/// ```
///
/// and a type has one annotated block:
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// pub struct Gauge {
///     pub level: f32,
/// }
///
/// #[euc_reflect::script_api]
/// impl Gauge {
///     pub fn empty(&mut self) {}
/// }
///
/// #[euc_reflect::script_api]
/// impl Gauge {
///     pub fn full(&mut self) {}
/// }
/// ```
///
/// A context parameter is lent, so it is a reference:
///
/// ```compile_fail
/// pub struct Score(pub i64);
///
/// #[euc_reflect::script_api]
/// pub fn award(points: i64, #[script_api(context)] score: Score) {}
/// ```
///
/// A `Result` names its error type, so an alias with one argument is refused:
///
/// ```compile_fail
/// #[euc_reflect::script_api]
/// pub fn load(name: &str) -> std::io::Result<i64> {
///     Ok(1)
/// }
/// ```
///
/// and with `call`, the error is `Display`, so the call can report it:
///
/// ```compile_fail
/// pub struct Opaque;
///
/// #[euc_reflect::script_api(call)]
/// pub fn load(n: i64) -> Result<i64, Opaque> {
///     Ok(n)
/// }
/// ```
pub use euc_reflect_macros::script_api;
/// `#[derive(Reflect)]`: see `euc_reflect_macros` for the attributes.
///
/// ```
/// use euc_reflect::Reflect;
///
/// #[derive(Reflect)]
/// struct Volume {
///     #[reflect(attr(unit = "dB"))]
///     gain: f32,
/// }
/// assert_eq!(Volume::type_info().fields[0].attr("unit"), Some(Some("dB")));
/// ```
///
/// An unknown attribute is an error that names it and the field:
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct Volume {
///     #[reflect(clamp)]
///     gain: f32,
/// }
/// ```
///
/// Two fields with one reflected name are refused, naming both (REFL-12): a round trip would
/// otherwise read the first for both.
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct Pair {
///     #[reflect(rename = "b")]
///     a: f32,
///     b: f32,
/// }
/// ```
///
/// and so are two variants:
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// enum Mode {
///     #[reflect(rename = "Walk")]
///     Run,
///     Walk,
/// }
/// ```
///
/// So is a range whose minimum is above its maximum:
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct Volume {
///     #[reflect(hint(range(min = 10, max = 0)))]
///     gain: f32,
/// }
/// ```
///
/// A skipped field is rebuilt with `Default`, so its type must have one:
///
/// ```compile_fail
/// struct Handle(u32);
///
/// #[derive(euc_reflect::Reflect)]
/// struct Sound {
///     gain: f32,
///     #[reflect(skip)]
///     handle: Handle,
/// }
/// ```
///
/// Foreign attributes (REFL-04) are checked for syntax and placement only. Each case below has
/// one thing wrong, named with the expected error.
///
/// `#[net]` goes on fields only, not on the type ("`#[net]` is not allowed on type `S`"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[net(bits = 8)]
/// struct S {
///     x: u8,
/// }
/// ```
///
/// nor on an enum variant ("`#[net]` is not allowed on variant `A`"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// enum E {
///     #[net(bits = 8)]
///     A,
/// }
/// ```
///
/// A `#[net]` value is a literal, a name or a range, not a call ("not a literal, a name or a
/// range"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct S {
///     #[net(range = foo(1))]
///     x: u8,
/// }
/// ```
///
/// nor a nested list ("not a nested list"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct S {
///     #[net(range(min = 0))]
///     x: u8,
/// }
/// ```
///
/// A key appears once per field ("key `bits` appears twice"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct S {
///     #[net(bits = 8)]
///     #[net(bits = 9)]
///     x: u8,
/// }
/// ```
///
/// An empty `#[net()]` is refused ("is empty"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct S {
///     #[net()]
///     x: u8,
/// }
/// ```
///
/// A skipped field takes no `#[net]` ("takes no other reflect or net attribute"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct S {
///     #[reflect(skip)]
///     #[net(bits = 8)]
///     x: u8,
/// }
/// ```
///
/// A `#[net]` key is one plain word ("one plain word"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct S {
///     #[net(a::b = 1)]
///     x: u8,
/// }
/// ```
///
/// Reflect reads `#[replicated]` on a type but does not declare it: replication's
/// `derive(Replicated)` does, so without that derive the attribute does not resolve ("cannot find
/// attribute `replicated`"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[replicated(condition = All)]
/// struct S;
/// ```
///
/// `replicated` and `net` are reserved: a reflect `attr` key cannot take either name.
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[reflect(attr(replicated))]
/// struct S;
/// ```
///
/// # Type paths
///
/// Every derived type has one path (ECS-22), its `TypeInfo::path`: `module_path!()::Ident` with
/// the ident unraw, or the pin `#[reflect(path = "...")]` on the type. The world, snapshots,
/// replication and tools name a reflected type by it. A pin keeps the name when the crate is
/// renamed or the module moves.
///
/// ```
/// #[derive(euc_reflect::Reflect)]
/// #[reflect(path = "my_game::Health")]
/// struct Health(u32);
///
/// use euc_reflect::Reflect as _;
/// assert_eq!(Health::type_info().path, "my_game::Health");
/// ```
///
/// A pin has two or more segments ("needs two or more"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[reflect(path = "Health")]
/// struct Health;
/// ```
///
/// It ends in the type's name ("must end in the type's name"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[reflect(path = "my_game::Hp")]
/// struct Health;
/// ```
///
/// No segment is empty ("empty segment"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[reflect(path = "my_game::::Health")]
/// struct Health;
/// ```
///
/// Each segment is an ASCII identifier without `r#` ("not an ASCII Rust identifier"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[reflect(path = "my-game::Health")]
/// struct Health;
/// ```
///
/// A type takes one path ("`path` twice"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// #[reflect(path = "a::Health", path = "b::Health")]
/// struct Health;
/// ```
///
/// A path goes on the type ("goes on the type"):
///
/// ```compile_fail
/// #[derive(euc_reflect::Reflect)]
/// struct Health {
///     #[reflect(path = "a::Health")]
///     x: u32,
/// }
/// ```
pub use euc_reflect_macros::Reflect;

pub use call::{CallError, CallFn, CallFrame, ContextInfo, ContextSlot};
/// `fn_info!(path::to::function)`: the `&'static FnInfo` that [`script_api`] wrote for a free
/// function, to give to [`TypeRegistry::register_fn`].
pub use euc_reflect_macros::fn_info;
/// What the thunk `#[script_api(call)]` generates calls. Not part of the public API.
#[doc(hidden)]
pub mod __call {
    pub use crate::call::{
        __arg, __ret, __ret_result, __ret_result_unit, __ret_unit, __write_back, CallParts,
        ContextPart, ReceiverPart, ResultPart,
    };
}
pub use field::{value_encodes, FieldError};
pub use function::{
    signature_type, Deprecation, FnId, FnInfo, FnRegisterError, ParamInfo, Pass, Receiver,
    ScriptApiError, ScriptMethods, Stability,
};
pub use loc::{with_loc_ids, LocIdError, LocIdSite, LocKey, LocKeyCollision, LocKeySet};
pub use migrate::{
    decode_versioned, encode_versioned, FieldWrites, Migration, MigrationSet, VERSIONED_FORMAT,
    VERSIONED_MAGIC,
};
pub use patch::{Patch, PatchOp, Path, PathSeg};
pub use registry::{
    detached, resolve_name, short_name, Attr, EditorHint, FieldInfo, NameError, TypeInfo, TypeKind,
    TypeRef, TypeRegistry, VariantInfo, OPAQUE_INFO,
};
pub use schema::{SchemaExport, JSON_SCHEMA_DIALECT};
pub use script_type::{ScriptType, ScriptTypeError, ScriptTypeId, ScriptTypeInfo, ScriptTypeKind};

use std::any::Any;
use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::Serialize;

#[derive(Debug)]
pub enum ReflectError {
    Ron(String),
    Missing {
        name: String,
    },
    Type {
        name: String,
        expected: String,
        found: String,
    },
    Binary(String),
    Json(String),
    /// A patch that does not fit the value it is applied to.
    Patch(String),
    /// Stored data is at a version with no migration to the next one. Never skipped.
    MissingMigration {
        type_name: String,
        from: u16,
        to: u16,
    },
    /// Stored data is at a version newer than this build's.
    FutureVersion {
        type_name: String,
        found: u16,
        current: u16,
    },
    /// A migration that cannot be registered or run.
    Migration(String),
    /// A field path that does not fit a live value, or a value that does not fit the field
    /// (REFL-15).
    Field(FieldError),
    /// A call through [`FnInfo::call`] that did not return a value (REFL-17).
    Call(CallError),
}

impl std::fmt::Display for ReflectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ron(msg) => write!(f, "ron: {msg}"),
            Self::Missing { name } => write!(f, "no cvar named {name}"),
            Self::Type {
                name,
                expected,
                found,
            } => {
                write!(f, "cvar {name} is {found}, not {expected}")
            }
            Self::Binary(msg) => write!(f, "binary: {msg}"),
            Self::Json(msg) => write!(f, "json: {msg}"),
            Self::Patch(msg) => write!(f, "patch: {msg}"),
            Self::MissingMigration {
                type_name,
                from,
                to,
            } => write!(f, "no migration {type_name} {from} -> {to}"),
            Self::FutureVersion {
                type_name,
                found,
                current,
            } => write!(
                f,
                "{type_name} is stored at version {found}, newer than this build's {current}"
            ),
            Self::Migration(msg) => write!(f, "migration: {msg}"),
            Self::Field(err) => write!(f, "field: {err}"),
            Self::Call(err) => write!(f, "call: {err}"),
        }
    }
}

impl std::error::Error for ReflectError {}

/// Pretty RON with `\n` line endings on every system. `ron`'s default writes `\r\n` on
/// Windows, which made files the studio saved differ by platform and put comments the graph
/// tools keep after the `\r` of their line.
pub fn to_ron<T: Serialize>(value: &T) -> Result<String, ReflectError> {
    ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default().new_line("\n"))
        .map_err(|err| ReflectError::Ron(err.to_string()))
}

pub fn from_ron<T: DeserializeOwned>(text: &str) -> Result<T, ReflectError> {
    ron::from_str(text).map_err(|err| ReflectError::Ron(err.to_string()))
}

/// Pretty JSON, for documents other tools also read.
pub fn to_json<T: Serialize>(value: &T) -> Result<String, ReflectError> {
    serde_json::to_string_pretty(value).map_err(|err| ReflectError::Json(err.to_string()))
}

pub fn from_json<T: DeserializeOwned>(text: &str) -> Result<T, ReflectError> {
    serde_json::from_str(text).map_err(|err| ReflectError::Json(err.to_string()))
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

    /// Set a cvar. A cvar keeps the type it was first set with.
    pub fn set<T: Serialize>(
        &mut self,
        name: impl Into<String>,
        type_name: &'static str,
        value: &T,
    ) -> Result<(), ReflectError> {
        let name = name.into();
        if let Some(existing) = self.values.get(&name)
            && existing.type_name != type_name
        {
            return Err(ReflectError::Type {
                name,
                expected: existing.type_name.to_string(),
                found: type_name.to_string(),
            });
        }
        let ron = to_ron(value)?;
        self.values.insert(name, CVarEntry { type_name, ron });
        Ok(())
    }

    pub fn get<T: DeserializeOwned>(&self, name: &str) -> Result<T, ReflectError> {
        let entry = self.values.get(name).ok_or_else(|| ReflectError::Missing {
            name: name.to_string(),
        })?;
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

/// JSON Schema for a flat struct. Rust scalar names map to JSON types; anything else is a string.
pub fn json_schema(type_name: &str, fields: &[FieldSchema]) -> serde_json::Value {
    let properties: serde_json::Map<String, serde_json::Value> = fields
        .iter()
        .map(|field| {
            let json_ty = registry::json_type(field.ty);
            (
                field.name.to_string(),
                serde_json::json!({ "type": json_ty }),
            )
        })
        .collect();
    let required: Vec<&str> = fields.iter().map(|field| field.name).collect();
    serde_json::json!({
        "title": type_name,
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Unit,
    Bool(bool),
    I32(i32),
    F32(f32),
    Str(String),
    List(Vec<Value>),
    Struct {
        name: String,
        fields: Vec<(String, Value)>,
    },
    I64(i64),
    F64(f64),
    /// An enum variant and its data; `Unit` for a variant without data.
    Enum {
        variant: String,
        payload: Box<Value>,
    },
}

impl Value {
    /// A short name for the kind of value, for error messages: `a number`, `a list`.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Value::Unit => "nothing",
            Value::Bool(_) => "a toggle",
            Value::I32(_) | Value::I64(_) => "a whole number",
            Value::F32(_) | Value::F64(_) => "a number",
            Value::Str(_) => "text",
            Value::List(_) => "a list",
            Value::Struct { .. } => "a struct",
            Value::Enum { .. } => "an enum",
        }
    }

    /// The value as an `f64`, for any number.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::I32(v) => Some(f64::from(*v)),
            Value::I64(v) => Some(*v as f64),
            Value::F32(v) => Some(f64::from(*v)),
            Value::F64(v) => Some(*v),
            _ => None,
        }
    }

    /// A struct's field by name.
    pub fn field(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Struct { fields, .. } => fields
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, value)| value),
            _ => None,
        }
    }
}

#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a reflected type",
    note = "add #[derive(euc_reflect::Reflect)] to it"
)]
pub trait Reflect: ReflectAny + Send + Sync {
    fn type_name(&self) -> &'static str;

    /// The value as a [`Value`]: the hook each type implements. Callers outside a `Reflect`
    /// impl use [`Reflect::as_value`], which is counted.
    fn to_value(&self) -> Value;

    /// Writes the value into `out`, reusing `out`'s storage where its shape already matches: the
    /// hook behind a call's reused argument and result values (REFL-19). The default is
    /// `*out = self.to_value()`; the math types override it, so writing one over a value of the
    /// same type changes only its numbers and allocates nothing. Callers outside a `Reflect`
    /// impl count it as they would [`Reflect::as_value`].
    fn to_value_in(&self, out: &mut Value) {
        *out = self.to_value();
    }

    /// What the type is made of. A hand-written impl that does not override it is
    /// [`TypeKind::Opaque`]. Behind a `&dyn Reflect`, [`ReflectAny::reflect_type`] returns it.
    fn type_info() -> &'static TypeInfo
    where
        Self: Sized,
    {
        &OPAQUE_INFO
    }

    /// A field by its reflected name: a struct's or tuple struct's field (`"0"` for the first of
    /// a tuple), or a field of the variant an enum holds. Skipped fields are not there. The
    /// default has none; `#[derive(Reflect)]` answers every reflected field, and `Option`
    /// passes the question to its `Some` value.
    fn reflect_field(&self, name: &str) -> Option<&dyn Reflect> {
        let _ = name;
        None
    }

    /// [`Reflect::reflect_field`], for writing.
    fn reflect_field_mut(&mut self, name: &str) -> Option<&mut dyn Reflect> {
        let _ = name;
        None
    }

    /// A list element: `Vec<T>` and `[T; N]` answer theirs, and `Option` passes the question to
    /// its `Some` value. The default has none.
    fn reflect_element(&self, index: usize) -> Option<&dyn Reflect> {
        let _ = index;
        None
    }

    /// [`Reflect::reflect_element`], for writing.
    fn reflect_element_mut(&mut self, index: usize) -> Option<&mut dyn Reflect> {
        let _ = index;
        None
    }

    /// Writes `value` over this value in place. The derive, the primitives and the containers
    /// build the new value first and refuse one that does not fit before writing anything; a
    /// derived type then writes its reflected fields one by one, so `#[reflect(skip)]` fields at
    /// every depth keep their values. The default refuses with [`FieldError::NotWritable`]:
    /// [`Reflect::set_field`] then writes through the nearest holder that can be written.
    fn set_value(&mut self, value: &Value) -> Result<(), ReflectError> {
        let _ = value;
        Err(ReflectError::Field(FieldError::NotWritable {
            path: String::new(),
            type_name: self.type_name(),
        }))
    }

    /// The whole value as a [`Value`], counted in [`value_encodes`]. This is the slow path for
    /// tools, loading, undo and agents; per-tick code never calls it (REFL-D4). Not meant to be
    /// overridden.
    fn as_value(&self) -> Value {
        field::count_encode();
        self.to_value()
    }

    /// The value at `path` (`/field/0/field`), walked through the hooks above. A path passes
    /// through an enum, or an `Option`, to the value it holds, as a [`Patch`] path does. An
    /// unknown step is a [`FieldError`] naming it. Not meant to be overridden.
    fn get_field(&self, path: &Path) -> Result<&dyn Reflect, ReflectError> {
        field::get(self.as_reflect(), path)
    }

    /// [`Reflect::get_field`], for writing. Not meant to be overridden.
    fn get_field_mut(&mut self, path: &Path) -> Result<&mut dyn Reflect, ReflectError> {
        field::get_mut(self.as_reflect_mut(), path)
    }

    /// Writes `value` at `path`. A value that does not fit is [`FieldError::Mismatch`], and
    /// nothing changes. A target that cannot be written itself (a hand-written impl without
    /// `set_value`) is written through its nearest holder that can. Not meant to be overridden.
    fn set_field(&mut self, path: &Path, value: &Value) -> Result<(), ReflectError> {
        field::set(self.as_reflect_mut(), path, value)
    }

    /// Applies `patch` in place, all or nothing: the ops are applied to the [`Value`] of the
    /// deepest value they all lie in, which is then written back with `set_value`. The result
    /// equals [`Patch::apply`] on [`Reflect::as_value`] followed by a rebuild, except that
    /// skipped fields keep their values. Not meant to be overridden.
    fn apply_patch(&mut self, patch: &Patch) -> Result<(), ReflectError> {
        field::apply_patch(self.as_reflect_mut(), patch)
    }
}

/// Builds a value of the type from its [`Value`]: the half of reflection that needs `Self` by
/// value, so [`Reflect`] stays object safe (REFL-11). `#[derive(Reflect)]` implements both.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be built from a reflected value",
    note = "add #[derive(euc_reflect::Reflect)] to it, or implement `FromReflect` beside a hand-written `Reflect`"
)]
pub trait FromReflect: Reflect + Sized {
    fn from_value(value: &Value) -> Result<Self, ReflectError>;
}

/// The object-safe half of [`Reflect`] that every reflected type gets for free: what a
/// `&dyn Reflect` reports about the value behind it and how to downcast it. It is implemented
/// for every `Reflect` type and cannot be implemented by hand.
pub trait ReflectAny: Any {
    /// The value's [`TypeInfo`]: `<T as Reflect>::type_info()` for the concrete `T` behind it.
    fn reflect_type(&self) -> &'static TypeInfo;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    /// The value as a `&dyn Reflect`, for a caller that holds it by a generic `T: Reflect`.
    fn as_reflect(&self) -> &dyn Reflect;
    fn as_reflect_mut(&mut self) -> &mut dyn Reflect;
}

impl<T: Reflect> ReflectAny for T {
    fn reflect_type(&self) -> &'static TypeInfo {
        T::type_info()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_reflect(&self) -> &dyn Reflect {
        self
    }
    fn as_reflect_mut(&mut self) -> &mut dyn Reflect {
        self
    }
}

impl dyn Reflect {
    /// Whether the value behind this reference is a `T`.
    pub fn is<T: Reflect>(&self) -> bool {
        self.as_any().is::<T>()
    }

    /// The value as a `T`, if it is one.
    pub fn downcast_ref<T: Reflect>(&self) -> Option<&T> {
        self.as_any().downcast_ref::<T>()
    }

    /// The value as a `T`, if it is one.
    pub fn downcast_mut<T: Reflect>(&mut self) -> Option<&mut T> {
        self.as_any_mut().downcast_mut::<T>()
    }
}

impl std::fmt::Debug for dyn Reflect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}({:?})", self.type_name(), self.to_value())
    }
}

/// `set_value` for a leaf: build the new value, then write it.
macro_rules! set_by_building {
    () => {
        fn set_value(&mut self, value: &Value) -> Result<(), ReflectError> {
            *self = <Self as FromReflect>::from_value(value)?;
            Ok(())
        }
    };
}

/// The `type_info` of a primitive.
macro_rules! primitive_info {
    ($name:expr) => {
        fn type_info() -> &'static TypeInfo {
            static INFO: TypeInfo = TypeInfo::leaf($name, TypeKind::Primitive);
            &INFO
        }
    };
}

impl Reflect for bool {
    fn type_name(&self) -> &'static str {
        "bool"
    }
    primitive_info!("bool");
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
    set_by_building!();
}

impl FromReflect for bool {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::Bool(v) => Ok(*v),
            _ => Err(ReflectError::Binary("expected bool".into())),
        }
    }
}

impl Reflect for i32 {
    fn type_name(&self) -> &'static str {
        "i32"
    }
    primitive_info!("i32");
    fn to_value(&self) -> Value {
        Value::I32(*self)
    }
    set_by_building!();
}

impl FromReflect for i32 {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::I32(v) => Ok(*v),
            _ => Err(ReflectError::Binary("expected i32".into())),
        }
    }
}

impl Reflect for f32 {
    fn type_name(&self) -> &'static str {
        "f32"
    }
    primitive_info!("f32");
    fn to_value(&self) -> Value {
        Value::F32(*self)
    }
    set_by_building!();
}

impl FromReflect for f32 {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::F32(v) => Ok(*v),
            _ => Err(ReflectError::Binary("expected f32".into())),
        }
    }
}

impl Reflect for i64 {
    fn type_name(&self) -> &'static str {
        "i64"
    }
    primitive_info!("i64");
    fn to_value(&self) -> Value {
        Value::I64(*self)
    }
    set_by_building!();
}

impl FromReflect for i64 {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::I64(v) => Ok(*v),
            Value::I32(v) => Ok(i64::from(*v)),
            _ => Err(ReflectError::Binary("expected i64".into())),
        }
    }
}

impl Reflect for f64 {
    fn type_name(&self) -> &'static str {
        "f64"
    }
    primitive_info!("f64");
    fn to_value(&self) -> Value {
        Value::F64(*self)
    }
    set_by_building!();
}

impl FromReflect for f64 {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::F64(v) => Ok(*v),
            Value::F32(v) => Ok(f64::from(*v)),
            _ => Err(ReflectError::Binary("expected f64".into())),
        }
    }
}

impl Reflect for String {
    fn type_name(&self) -> &'static str {
        "String"
    }
    primitive_info!("String");
    fn to_value(&self) -> Value {
        Value::Str(self.clone())
    }
    set_by_building!();
}

impl FromReflect for String {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::Str(v) => Ok(v.clone()),
            _ => Err(ReflectError::Binary("expected string".into())),
        }
    }
}

/// Unsigned integers are stored as `Value::I64`, which holds every value they can take.
macro_rules! reflect_unsigned {
    ($($ty:ident),+) => {
        $(
            impl Reflect for $ty {
                fn type_name(&self) -> &'static str {
                    stringify!($ty)
                }
                primitive_info!(stringify!($ty));
                fn to_value(&self) -> Value {
                    Value::I64(i64::from(*self))
                }
                set_by_building!();
            }

            impl FromReflect for $ty {
                fn from_value(value: &Value) -> Result<Self, ReflectError> {
                    let wide = match value {
                        Value::I64(v) => *v,
                        Value::I32(v) => i64::from(*v),
                        _ => return Err(ReflectError::Binary(concat!("expected ", stringify!($ty)).into())),
                    };
                    $ty::try_from(wide).map_err(|_| {
                        ReflectError::Binary(format!(concat!("{} is out of range for ", stringify!($ty)), wide))
                    })
                }
            }
        )+
    };
}

reflect_unsigned!(u8, u16, u32);

/// The narrow signed integers are stored as `Value::I32`, which holds every value they can take;
/// either integer value reads back when it is in range (VOX-08b: `EditOp::Raise` holds an `i16`).
macro_rules! reflect_signed {
    ($($ty:ident),+) => {
        $(
            impl Reflect for $ty {
                fn type_name(&self) -> &'static str {
                    stringify!($ty)
                }
                primitive_info!(stringify!($ty));
                fn to_value(&self) -> Value {
                    Value::I32(i32::from(*self))
                }
                set_by_building!();
            }

            impl FromReflect for $ty {
                fn from_value(value: &Value) -> Result<Self, ReflectError> {
                    let wide = match value {
                        Value::I32(v) => i64::from(*v),
                        Value::I64(v) => *v,
                        _ => return Err(ReflectError::Binary(concat!("expected ", stringify!($ty)).into())),
                    };
                    $ty::try_from(wide).map_err(|_| {
                        ReflectError::Binary(format!(concat!("{} is out of range for ", stringify!($ty)), wide))
                    })
                }
            }
        )+
    };
}

reflect_signed!(i8, i16);

/// The containers bound their element on [`FromReflect`]: writing a list or an option in place
/// may build new elements (REFL-15).
impl<T: FromReflect> Reflect for Vec<T> {
    fn type_name(&self) -> &'static str {
        "Vec"
    }
    fn type_info() -> &'static TypeInfo {
        // One description per element type: a `static` here would be shared by every `T`.
        const { &TypeInfo::leaf("Vec", TypeKind::List).with_element(T::type_info) }
    }
    fn to_value(&self) -> Value {
        Value::List(self.iter().map(Reflect::to_value).collect())
    }
    fn reflect_element(&self, index: usize) -> Option<&dyn Reflect> {
        self.get(index).map(|item| item as &dyn Reflect)
    }
    fn reflect_element_mut(&mut self, index: usize) -> Option<&mut dyn Reflect> {
        self.get_mut(index).map(|item| item as &mut dyn Reflect)
    }
    fn set_value(&mut self, value: &Value) -> Result<(), ReflectError> {
        let mut built = Self::from_value(value)?;
        let Value::List(items) = value else {
            return Err(ReflectError::Binary("expected list".into()));
        };
        for ((slot, new), item) in self.iter_mut().zip(built.iter_mut()).zip(items) {
            __derive::assign(slot, new, Some(item))?;
        }
        let kept = self.len().min(built.len());
        self.truncate(kept);
        self.extend(built.drain(kept..));
        Ok(())
    }
}

impl<T: FromReflect> FromReflect for Vec<T> {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::List(items) => items.iter().map(T::from_value).collect(),
            _ => Err(ReflectError::Binary("expected list".into())),
        }
    }
}

/// A fixed-size array is a list of exactly `N` items, such as a position as `[f64; 3]`.
impl<T: FromReflect, const N: usize> Reflect for [T; N] {
    fn type_name(&self) -> &'static str {
        "array"
    }
    fn type_info() -> &'static TypeInfo {
        // One description per element type: a `static` here would be shared by every `T`.
        const { &TypeInfo::leaf("array", TypeKind::List).with_element(T::type_info) }
    }
    fn to_value(&self) -> Value {
        Value::List(self.iter().map(Reflect::to_value).collect())
    }
    fn reflect_element(&self, index: usize) -> Option<&dyn Reflect> {
        self.get(index).map(|item| item as &dyn Reflect)
    }
    fn reflect_element_mut(&mut self, index: usize) -> Option<&mut dyn Reflect> {
        self.get_mut(index).map(|item| item as &mut dyn Reflect)
    }
    fn set_value(&mut self, value: &Value) -> Result<(), ReflectError> {
        let mut built = Self::from_value(value)?;
        let Value::List(items) = value else {
            return Err(ReflectError::Binary(format!("expected a list of {N}")));
        };
        for ((slot, new), item) in self.iter_mut().zip(built.iter_mut()).zip(items) {
            __derive::assign(slot, new, Some(item))?;
        }
        Ok(())
    }
}

impl<T: FromReflect, const N: usize> FromReflect for [T; N] {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        let Value::List(items) = value else {
            return Err(ReflectError::Binary(format!("expected a list of {N}")));
        };
        if items.len() != N {
            return Err(ReflectError::Binary(format!(
                "expected {N} items, found {}",
                items.len()
            )));
        }
        let items: Vec<T> = items.iter().map(T::from_value).collect::<Result<_, _>>()?;
        items
            .try_into()
            .map_err(|_| ReflectError::Binary(format!("expected {N} items")))
    }
}

/// `Some(x)` is `Value::Enum { variant: "Some", payload: x }` and `None` has a `Unit` payload.
impl<T: FromReflect> Reflect for Option<T> {
    fn type_name(&self) -> &'static str {
        "Option"
    }
    fn type_info() -> &'static TypeInfo {
        // One description per element type: a `static` here would be shared by every `T`.
        const { &TypeInfo::leaf("Option", TypeKind::Option).with_element(T::type_info) }
    }
    fn to_value(&self) -> Value {
        match self {
            Some(value) => Value::Enum {
                variant: "Some".into(),
                payload: Box::new(value.to_value()),
            },
            None => Value::Enum {
                variant: "None".into(),
                payload: Box::new(Value::Unit),
            },
        }
    }
    fn reflect_field(&self, name: &str) -> Option<&dyn Reflect> {
        self.as_ref()?.reflect_field(name)
    }
    fn reflect_field_mut(&mut self, name: &str) -> Option<&mut dyn Reflect> {
        self.as_mut()?.reflect_field_mut(name)
    }
    fn reflect_element(&self, index: usize) -> Option<&dyn Reflect> {
        self.as_ref()?.reflect_element(index)
    }
    fn reflect_element_mut(&mut self, index: usize) -> Option<&mut dyn Reflect> {
        self.as_mut()?.reflect_element_mut(index)
    }
    fn set_value(&mut self, value: &Value) -> Result<(), ReflectError> {
        let mut built = Self::from_value(value)?;
        if let (Some(slot), Some(new), Value::Enum { payload, .. }) =
            (self.as_mut(), built.as_mut(), value)
        {
            return __derive::assign(slot, new, Some(payload));
        }
        *self = built;
        Ok(())
    }
}

impl<T: FromReflect> FromReflect for Option<T> {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::Enum { variant, payload } if variant == "Some" => {
                T::from_value(payload).map(Some)
            }
            Value::Enum { variant, .. } if variant == "None" => Ok(None),
            _ => Err(ReflectError::Binary("expected Some or None".into())),
        }
    }
}

/// What `#[derive(Reflect)]` expands to calls. Not for other code.
#[doc(hidden)]
pub mod __derive {
    use crate::{FieldError, Reflect, ReflectError, Value};

    /// Writes a field that `built` already holds, checked, from `value`: in place through the
    /// field's own `set_value`, so its skipped fields keep their values, or by taking `built`'s
    /// when the field cannot be written in place or `value` lacks it (an optional field).
    pub fn assign<T: Reflect>(
        slot: &mut T,
        built: &mut T,
        value: Option<&Value>,
    ) -> Result<(), ReflectError> {
        let Some(value) = value else {
            ::core::mem::swap(slot, built);
            return Ok(());
        };
        match slot.set_value(value) {
            Err(ReflectError::Field(FieldError::NotWritable { .. })) => {
                ::core::mem::swap(slot, built);
                Ok(())
            }
            other => other,
        }
    }

    /// The type's path as a constant, from the same tokens as its `TypeInfo::path`, so
    /// `derive(Replicated)` names it without a second parse of `#[reflect(path)]` (ECS-22).
    #[diagnostic::on_unimplemented(
        message = "`{Self}` has no type path",
        note = "derive `Reflect` on `{Self}`; `Replicated` takes its `NAME` from the reflected path"
    )]
    pub trait TypePath {
        const PATH: &'static str;
    }

    pub fn struct_fields<'a>(
        value: &'a Value,
        type_name: &str,
    ) -> Result<&'a [(String, Value)], ReflectError> {
        match value {
            Value::Struct { fields, .. } => Ok(fields),
            other => Err(ReflectError::Binary(format!(
                "{type_name} is a struct, not {}",
                other.kind_name()
            ))),
        }
    }

    pub fn enum_parts<'a>(
        value: &'a Value,
        type_name: &str,
    ) -> Result<(&'a str, &'a Value), ReflectError> {
        match value {
            Value::Enum { variant, payload } => Ok((variant, payload)),
            other => Err(ReflectError::Binary(format!(
                "{type_name} is an enum, not {}",
                other.kind_name()
            ))),
        }
    }

    pub fn field<'a>(fields: &'a [(String, Value)], name: &str) -> Option<&'a Value> {
        fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value)
    }

    pub fn missing(name: &str) -> ReflectError {
        ReflectError::Missing { name: name.into() }
    }

    pub fn unknown_variant(type_name: &str, variant: &str) -> ReflectError {
        ReflectError::Binary(format!("{type_name} has no variant {variant}"))
    }
}

/// Implements [`Reflect`] for a struct whose fields already implement it.
#[deprecated(note = "use #[derive(Reflect)]")]
#[macro_export]
macro_rules! derive_reflect {
    ($ty:ident { $($field:ident),+ $(,)? }) => {
        impl $crate::Reflect for $ty {
            fn type_name(&self) -> &'static str {
                stringify!($ty)
            }

            fn to_value(&self) -> $crate::Value {
                $crate::Value::Struct {
                    name: stringify!($ty).to_string(),
                    fields: vec![
                        $(
                            (stringify!($field).to_string(), $crate::Reflect::to_value(&self.$field))
                        ),+
                    ],
                }
            }
        }

        impl $crate::FromReflect for $ty {
            fn from_value(value: &$crate::Value) -> Result<Self, $crate::ReflectError> {
                let $crate::Value::Struct { fields, .. } = value else {
                    return Err($crate::ReflectError::Binary("expected struct".into()));
                };
                Ok(Self {
                    $(
                        $field: {
                            let found = fields.iter().find(|(name, _)| name == stringify!($field)).ok_or_else(|| {
                                $crate::ReflectError::Missing { name: stringify!($field).into() }
                            })?;
                            $crate::FromReflect::from_value(&found.1)?
                        }
                    ),+
                })
            }
        }
    };
}

pub fn to_binary(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_value(&mut out, value);
    out
}

/// Lists and structs may nest this deep. Deeper input is rejected, not recursed into.
const MAX_DEPTH: u32 = 64;

/// Decode untrusted bytes. Bad input returns an error; it never panics or over-allocates.
pub fn from_binary(bytes: &[u8]) -> Result<Value, ReflectError> {
    let (value, used) = read_value(bytes, 0, 0)?;
    if used != bytes.len() {
        return Err(ReflectError::Binary("trailing bytes".into()));
    }
    Ok(value)
}

fn write_str(out: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
}

fn write_value(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Unit => out.push(0),
        Value::Bool(v) => {
            out.push(1);
            out.push(u8::from(*v));
        }
        Value::I32(v) => {
            out.push(2);
            out.extend(v.to_le_bytes());
        }
        Value::F32(v) => {
            out.push(3);
            out.extend(v.to_le_bytes());
        }
        Value::Str(text) => {
            out.push(4);
            write_str(out, text);
        }
        Value::List(items) => {
            out.push(5);
            out.extend((items.len() as u32).to_le_bytes());
            for item in items {
                write_value(out, item);
            }
        }
        Value::Struct { name, fields } => {
            out.push(6);
            write_str(out, name);
            out.extend((fields.len() as u32).to_le_bytes());
            for (field, value) in fields {
                write_str(out, field);
                write_value(out, value);
            }
        }
        Value::I64(v) => {
            out.push(7);
            out.extend(v.to_le_bytes());
        }
        Value::F64(v) => {
            out.push(8);
            out.extend(v.to_le_bytes());
        }
        Value::Enum { variant, payload } => {
            out.push(9);
            write_str(out, variant);
            write_value(out, payload);
        }
    }
}

fn read_4(bytes: &[u8], at: usize, what: &str) -> Result<([u8; 4], usize), ReflectError> {
    let slice = bytes
        .get(at..at.saturating_add(4))
        .ok_or_else(|| ReflectError::Binary(format!("truncated {what}")))?;
    let mut out = [0; 4];
    out.copy_from_slice(slice);
    Ok((out, at + 4))
}

fn read_8(bytes: &[u8], at: usize, what: &str) -> Result<([u8; 8], usize), ReflectError> {
    let slice = bytes
        .get(at..at.saturating_add(8))
        .ok_or_else(|| ReflectError::Binary(format!("truncated {what}")))?;
    let mut out = [0; 8];
    out.copy_from_slice(slice);
    Ok((out, at + 8))
}

fn read_u32(bytes: &[u8], at: usize) -> Result<(u32, usize), ReflectError> {
    let (raw, at) = read_4(bytes, at, "length")?;
    Ok((u32::from_le_bytes(raw), at))
}

fn read_str(bytes: &[u8], at: usize) -> Result<(String, usize), ReflectError> {
    let (len, at) = read_u32(bytes, at)?;
    let end = at.saturating_add(len as usize);
    let slice = bytes
        .get(at..end)
        .ok_or_else(|| ReflectError::Binary("truncated string".into()))?;
    let text = std::str::from_utf8(slice).map_err(|err| ReflectError::Binary(err.to_string()))?;
    Ok((text.to_string(), end))
}

/// The most items a list or struct reserves before it reads them; the rest grow as they are read.
const MAX_RESERVED_ITEMS: usize = 1024;

/// Every encoded item takes at least one byte, so a count cannot exceed the bytes left. The
/// reservation is also capped at [`MAX_RESERVED_ITEMS`]: each open ancestor keeps its own while
/// the reader descends, so without the cap a damaged input of n bytes could reserve about
/// n × 72 bytes at every level of nesting (REFL-13).
fn capacity(len: u32, bytes: &[u8], at: usize) -> usize {
    (len as usize)
        .min(bytes.len().saturating_sub(at))
        .min(MAX_RESERVED_ITEMS)
}

fn read_value(bytes: &[u8], at: usize, depth: u32) -> Result<(Value, usize), ReflectError> {
    if depth > MAX_DEPTH {
        return Err(ReflectError::Binary("nested too deep".into()));
    }
    let tag = *bytes
        .get(at)
        .ok_or_else(|| ReflectError::Binary("truncated".into()))?;
    let at = at + 1;
    match tag {
        0 => Ok((Value::Unit, at)),
        1 => {
            let bit = *bytes
                .get(at)
                .ok_or_else(|| ReflectError::Binary("truncated bool".into()))?;
            Ok((Value::Bool(bit != 0), at + 1))
        }
        2 => {
            let (raw, at) = read_4(bytes, at, "i32")?;
            Ok((Value::I32(i32::from_le_bytes(raw)), at))
        }
        3 => {
            let (raw, at) = read_4(bytes, at, "f32")?;
            Ok((Value::F32(f32::from_le_bytes(raw)), at))
        }
        4 => {
            let (text, at) = read_str(bytes, at)?;
            Ok((Value::Str(text), at))
        }
        5 => {
            let (len, mut at) = read_u32(bytes, at)?;
            let mut items = Vec::with_capacity(capacity(len, bytes, at));
            for _ in 0..len {
                let (item, next) = read_value(bytes, at, depth + 1)?;
                items.push(item);
                at = next;
            }
            Ok((Value::List(items), at))
        }
        6 => {
            let (name, at) = read_str(bytes, at)?;
            let (len, mut at) = read_u32(bytes, at)?;
            let mut fields = Vec::with_capacity(capacity(len, bytes, at));
            for _ in 0..len {
                let (field, next) = read_str(bytes, at)?;
                let (value, next) = read_value(bytes, next, depth + 1)?;
                fields.push((field, value));
                at = next;
            }
            Ok((Value::Struct { name, fields }, at))
        }
        7 => {
            let (raw, at) = read_8(bytes, at, "i64")?;
            Ok((Value::I64(i64::from_le_bytes(raw)), at))
        }
        8 => {
            let (raw, at) = read_8(bytes, at, "f64")?;
            Ok((Value::F64(f64::from_le_bytes(raw)), at))
        }
        9 => {
            let (variant, at) = read_str(bytes, at)?;
            let (payload, at) = read_value(bytes, at, depth + 1)?;
            Ok((
                Value::Enum {
                    variant,
                    payload: Box::new(payload),
                },
                at,
            ))
        }
        other => Err(ReflectError::Binary(format!("unknown tag {other}"))),
    }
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
        let value = Volume {
            value: 0.5,
            muted: false,
        };
        let text = to_ron(&value).unwrap();
        let back: Volume = from_ron(&text).unwrap();
        assert_eq!(back, value);
    }

    #[test]
    fn arrays_are_lists_of_their_length() {
        let position = [1.0_f64, 2.0, 3.0];
        let value = position.to_value();
        assert_eq!(
            value,
            Value::List(vec![Value::F64(1.0), Value::F64(2.0), Value::F64(3.0)])
        );
        assert_eq!(<[f64; 3]>::from_value(&value).unwrap(), position);
        let short = Value::List(vec![Value::F64(1.0)]);
        assert!(matches!(
            <[f64; 3]>::from_value(&short),
            Err(ReflectError::Binary(m)) if m.contains("expected 3 items, found 1")
        ));
        assert_eq!(<[f64; 3]>::type_info().kind, TypeKind::List);
    }

    #[test]
    fn cvars_store_and_reject_missing() {
        let mut cvars = CVarRegistry::new();
        cvars.set("audio.volume", "f32", &0.8_f32).unwrap();
        assert_eq!(cvars.get::<f32>("audio.volume").unwrap(), 0.8);
        assert_eq!(cvars.type_name("audio.volume"), Some("f32"));
        assert!(cvars.get::<f32>("missing").is_err());
        assert!(matches!(
            cvars.set("audio.volume", "bool", &true),
            Err(ReflectError::Type { .. })
        ));
        assert_eq!(cvars.names().collect::<Vec<_>>(), vec!["audio.volume"]);
    }

    #[test]
    fn schema_names_fields() {
        let schema = json_schema(
            "Volume",
            &[
                FieldSchema {
                    name: "value",
                    ty: "f32",
                },
                FieldSchema {
                    name: "muted",
                    ty: "bool",
                },
            ],
        );
        assert_eq!(schema["title"], "Volume");
        assert_eq!(schema["properties"]["value"]["type"], "number");
        assert_eq!(schema["properties"]["muted"]["type"], "boolean");
        assert_eq!(schema["required"], serde_json::json!(["value", "muted"]));
        let quoted = json_schema("Say \"hi\"", &[]);
        let text = serde_json::to_string(&quoted).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            quoted
        );
    }

    #[derive(Reflect)]
    struct Gain {
        value: f32,
        muted: bool,
    }

    struct OldGain {
        value: f32,
        muted: bool,
    }
    #[allow(deprecated)]
    mod old_gain {
        crate::derive_reflect!(OldGain { value, muted });
        use super::OldGain;
    }

    #[test]
    fn derive_and_old_macro_write_the_same_bytes() {
        let new = Gain {
            value: 0.25,
            muted: true,
        };
        let old = OldGain {
            value: 0.25,
            muted: true,
        };
        // The same layout apart from the type's name.
        let Value::Struct { fields, .. } = old.to_value() else {
            panic!("a struct");
        };
        let old = Value::Struct {
            name: "Gain".into(),
            fields,
        };
        assert_eq!(to_binary(&new.to_value()), to_binary(&old));
    }

    #[test]
    fn reflect_and_binary_round_trip() {
        let value = Gain {
            value: 0.25,
            muted: true,
        };
        assert_eq!(value.type_name(), "Gain");
        let encoded = to_binary(&value.to_value());
        let decoded = from_binary(&encoded).unwrap();
        let back = Gain::from_value(&decoded).unwrap();
        assert_eq!(back.value, 0.25);
        assert!(back.muted);
        assert!(from_binary(&[9]).is_err());
    }

    #[test]
    fn wide_numbers_and_enums_round_trip() {
        let value = Value::Struct {
            name: "Wide".into(),
            fields: vec![
                ("big".into(), Value::I64(i64::MIN)),
                ("precise".into(), Value::F64(0.1)),
                (
                    "mode".into(),
                    Value::Enum {
                        variant: "Orbit".into(),
                        payload: Box::new(Value::List(vec![Value::F32(1.5)])),
                    },
                ),
            ],
        };
        assert_eq!(from_binary(&to_binary(&value)).unwrap(), value);
        assert_eq!(value.field("precise").and_then(Value::as_f64), Some(0.1));
        assert_eq!(f64::from_value(&Value::F64(0.1)).unwrap(), 0.1);
        assert_eq!(i64::from_value(&Value::I32(-3)).unwrap(), -3);
        // A truncated i64 and an enum with no payload are errors, not panics.
        assert!(from_binary(&[7, 1, 2, 3]).is_err());
        assert!(from_binary(&[9, 1, 0, 0, 0, b'A']).is_err());
    }

    #[test]
    fn hostile_binary_input_errors_without_panicking() {
        // A list that claims four billion items in five bytes.
        assert!(from_binary(&[5, 0xff, 0xff, 0xff, 0xff]).is_err());
        // A string longer than the input.
        assert!(from_binary(&[4, 0xff, 0xff, 0xff, 0x7f, b'a']).is_err());
        // Lists nested past the depth limit.
        let mut deep = Vec::new();
        for _ in 0..(MAX_DEPTH + 2) {
            deep.extend([5, 1, 0, 0, 0]);
        }
        deep.push(0);
        assert!(from_binary(&deep).is_err());
    }
}
