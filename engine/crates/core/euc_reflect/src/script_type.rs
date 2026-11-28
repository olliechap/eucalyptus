//! Types in the script API (REFL-16): what `#[script_api]` records about a public struct or
//! enum that derives `Reflect`, so scripting's bindgen, the graph editor and agent tools can
//! list the types a script may name, at what stability, and which of them are components,
//! resources or events.
//!
//! A type is described by a `'static` [`ScriptTypeInfo`] the attribute writes as
//! [`ScriptType::SCRIPT_TYPE`]. It is separate from the type's [`TypeInfo`], which the derive
//! writes, so neither macro reads the other's output and their order does not matter. Nothing
//! is collected before `main`: a type is listed once a [`crate::TypeRegistry`] is given it
//! (`register_script_type`).

use crate::function::{fnv1a_64, Deprecation, Stability};
use crate::registry::{find_attr, Attr, TypeInfo};
use crate::Reflect;

/// What a script type is to the ECS and to scripts. Reflection does not check it against the
/// ECS's own traits (`euc_ecs` depends on this crate, not the other way round); it records what
/// the attribute says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ScriptTypeKind {
    /// Plain data a script passes, returns or holds in a field. The default.
    Value,
    /// An ECS component a script reads or writes on an entity: `#[script_api(component)]`.
    Component,
    /// An ECS resource a script reads or writes by type: `#[script_api(resource)]`.
    Resource,
    /// An ECS event a script handles or sends: `#[script_api(event)]`.
    Event,
}

impl ScriptTypeKind {
    /// Every kind, in order.
    pub const ALL: [ScriptTypeKind; 4] = [
        ScriptTypeKind::Value,
        ScriptTypeKind::Component,
        ScriptTypeKind::Resource,
        ScriptTypeKind::Event,
    ];

    /// The spelling a schema or a tool uses: the attribute's word, `value` for the default.
    pub const fn as_str(self) -> &'static str {
        match self {
            ScriptTypeKind::Value => "value",
            ScriptTypeKind::Component => "component",
            ScriptTypeKind::Resource => "resource",
            ScriptTypeKind::Event => "event",
        }
    }

    /// The kind a spelling names.
    pub fn parse(text: &str) -> Option<ScriptTypeKind> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

/// A script type's stable id: FNV-1a 64 of its type's reflected path, with the same constants
/// as [`crate::FnId`], so it depends on neither compile, link nor hasher order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScriptTypeId(pub u64);

impl ScriptTypeId {
    /// The id of the script type whose path is `path`.
    pub const fn of_path(path: &str) -> ScriptTypeId {
        ScriptTypeId(fnv1a_64(path))
    }
}

impl std::fmt::Display for ScriptTypeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// What `#[script_api]` records about one type. Built with [`ScriptTypeInfo::new`] and the
/// `with_*` builders; `#[non_exhaustive]`, so a new field does not break code outside this
/// crate.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct ScriptTypeInfo {
    /// The type itself, as `<T as Reflect>::type_info`: a function, as
    /// [`crate::FieldInfo::type_info`], so a constant can hold it.
    pub type_info: fn() -> &'static TypeInfo,
    pub kind: ScriptTypeKind,
    /// `stability` (always), `since` (when given), then the `attr(...)`s in source order.
    pub attrs: &'static [Attr],
    /// The type's doc comment, lines trimmed and joined by spaces; empty without one.
    pub doc: &'static str,
    /// Rust's own `#[deprecated]` on the type.
    pub deprecated: Option<Deprecation>,
}

impl ScriptTypeInfo {
    /// A [`ScriptTypeKind::Value`] with no attrs, doc or deprecation.
    pub const fn new(type_info: fn() -> &'static TypeInfo) -> Self {
        Self {
            type_info,
            kind: ScriptTypeKind::Value,
            attrs: &[],
            doc: "",
            deprecated: None,
        }
    }

    pub const fn with_kind(mut self, kind: ScriptTypeKind) -> Self {
        self.kind = kind;
        self
    }

    pub const fn with_attrs(mut self, attrs: &'static [Attr]) -> Self {
        self.attrs = attrs;
        self
    }

    pub const fn with_doc(mut self, doc: &'static str) -> Self {
        self.doc = doc;
        self
    }

    pub const fn with_deprecated(mut self, deprecated: Deprecation) -> Self {
        self.deprecated = Some(deprecated);
        self
    }

    /// The type's reflected description.
    pub fn reflected(&self) -> &'static TypeInfo {
        (self.type_info)()
    }

    /// The type's one stable name: its reflected path (its `#[reflect(path)]` pin when it has
    /// one).
    pub fn path(&self) -> &'static str {
        self.reflected().path
    }

    /// FNV-1a 64 of [`ScriptTypeInfo::path`].
    pub fn id(&self) -> ScriptTypeId {
        ScriptTypeId::of_path(self.path())
    }

    /// From the `stability` attr; `Experimental` if a hand-built info has none.
    pub fn stability(&self) -> Stability {
        self.attr("stability")
            .flatten()
            .and_then(Stability::parse)
            .unwrap_or(Stability::Experimental)
    }

    /// The `since` attr: the API version the type was added in.
    pub fn since(&self) -> Option<&'static str> {
        self.attr("since").flatten()
    }

    /// The value of attribute `key`, `Some(None)` for a key without a value.
    pub fn attr(&self, key: &str) -> Option<Option<&'static str>> {
        find_attr(self.attrs, key)
    }
}

/// `type_info` is shown as the type's path: a function pointer prints as an address.
impl std::fmt::Debug for ScriptTypeInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptTypeInfo")
            .field("path", &self.path())
            .field("kind", &self.kind)
            .field("attrs", &self.attrs)
            .field("doc", &self.doc)
            .field("deprecated", &self.deprecated)
            .finish()
    }
}

/// Equal when the types' paths and everything else are equal.
impl PartialEq for ScriptTypeInfo {
    fn eq(&self, other: &Self) -> bool {
        self.path() == other.path()
            && self.kind == other.kind
            && self.attrs == other.attrs
            && self.doc == other.doc
            && self.deprecated == other.deprecated
    }
}

/// A type marked `#[script_api]`. The attribute implements it; a type without [`Reflect`]
/// fails the supertrait bound.
pub trait ScriptType: Reflect {
    const SCRIPT_TYPE: &'static ScriptTypeInfo;
}

/// Why [`crate::TypeRegistry::register_script_type`] refused a type.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ScriptTypeError {
    #[error("a different script type is already registered as `{path}`")]
    DuplicatePath { path: String },
    #[error("script types `{first}` and `{second}` have the same id {id}")]
    IdCollision {
        id: ScriptTypeId,
        first: String,
        second: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TypeKind;

    static METER: TypeInfo = TypeInfo::leaf("Meter", TypeKind::Struct).with_path("fixture::Meter");

    fn meter() -> &'static TypeInfo {
        &METER
    }

    #[test]
    fn the_id_is_fnv1a_64_of_the_path() {
        assert_eq!(
            ScriptTypeId::of_path("a").0,
            crate::FnId::of_path("a").0,
            "one hash contract in the crate"
        );
        assert_eq!(ScriptTypeId(0xab).to_string(), "00000000000000ab");
    }

    #[test]
    fn a_hand_built_info_reads_back() {
        static INFO: ScriptTypeInfo = ScriptTypeInfo::new(meter).with_attrs(&[Attr {
            key: "since",
            value: Some("0.4"),
        }]);
        assert_eq!(INFO.path(), "fixture::Meter");
        assert_eq!(INFO.kind, ScriptTypeKind::Value);
        assert_eq!(INFO.stability(), Stability::Experimental);
        assert_eq!(INFO.since(), Some("0.4"));
        assert_eq!(INFO.id(), ScriptTypeId::of_path("fixture::Meter"));
        assert_eq!(INFO, INFO.with_doc(""));
        assert_ne!(INFO, INFO.with_kind(ScriptTypeKind::Resource));
        assert!(format!("{INFO:?}").contains("fixture::Meter"));
    }

    #[test]
    fn kind_spellings_round_trip() {
        for kind in ScriptTypeKind::ALL {
            assert_eq!(ScriptTypeKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(ScriptTypeKind::parse("Resource"), None);
    }
}
