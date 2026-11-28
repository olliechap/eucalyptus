//! Function reflection for the script API (REFL-07): what `#[script_api]` records about a free
//! function or a public method, so scripting's bindgen can describe and bind it without this
//! crate generating anything.
//!
//! A function is described by a `'static` [`FnInfo`] the attribute writes beside it. Nothing is
//! collected before `main`: a function is listed only once a [`crate::TypeRegistry`] is given it
//! (`register_fn`, or `register_methods` for an annotated `impl` block).

use crate::call::{CallFn, ContextInfo};
use crate::registry::{find_attr, Attr, TypeInfo};
use crate::LocKey;

/// How a parameter is passed: by value, `&T` or `&mut T`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Value,
    Ref,
    Mut,
}

/// A method's receiver; `None` for a free function or an associated function without `self`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receiver {
    None,
    /// `&self`
    Ref,
    /// `&mut self`
    Mut,
    /// `self`
    Value,
}

/// The scripting spec's stability levels. `#[script_api]` without `stability` is
/// `Experimental`, so nothing becomes stable by accident.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stability {
    Stable,
    Experimental,
    Internal,
}

impl Stability {
    /// The spelling in `#[script_api(stability = "...")]` and in the `stability` attr.
    pub const fn as_str(self) -> &'static str {
        match self {
            Stability::Stable => "stable",
            Stability::Experimental => "experimental",
            Stability::Internal => "internal",
        }
    }

    /// The level a spelling names.
    pub fn parse(text: &str) -> Option<Stability> {
        match text {
            "stable" => Some(Stability::Stable),
            "experimental" => Some(Stability::Experimental),
            "internal" => Some(Stability::Internal),
            _ => None,
        }
    }
}

/// Rust's own `#[deprecated]` on the function, read by `#[script_api]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Deprecation {
    pub since: Option<&'static str>,
    pub note: Option<&'static str>,
}

/// A function's stable id: FNV-1a 64 of its [`FnInfo::path`]'s UTF-8 bytes, with [`LocKey`]'s
/// constants (offset basis and prime; no seed), so
/// it depends on neither compile, link nor hasher order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FnId(pub u64);

impl FnId {
    /// The id of a function whose path is `path`.
    pub const fn of_path(path: &str) -> FnId {
        FnId(fnv1a_64(path))
    }
}

/// FNV-1a 64 of `text`'s UTF-8 bytes with [`LocKey`]'s constants: the one hash contract behind
/// [`FnId`] and [`crate::ScriptTypeId`].
pub(crate) const fn fnv1a_64(text: &str) -> u64 {
    let bytes = text.as_bytes();
    let mut hash = LocKey::OFFSET_BASIS;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(LocKey::PRIME);
        i += 1;
    }
    hash
}

impl std::fmt::Display for FnId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// A parameter or a return value. Built with [`ParamInfo::new`]; `#[non_exhaustive]` like
/// [`crate::FieldInfo`].
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct ParamInfo {
    /// The parameter's name; `return` for a return value.
    pub name: &'static str,
    /// The type as written, without the reference (`Self` replaced by the block's type).
    pub type_name: &'static str,
    pub pass: Pass,
    /// The type itself, as `<T as Reflect>::type_info`: a function, as
    /// [`crate::FieldInfo::type_info`], so a constant can hold it.
    pub type_info: fn() -> &'static TypeInfo,
}

impl ParamInfo {
    pub const fn new(
        name: &'static str,
        type_name: &'static str,
        pass: Pass,
        type_info: fn() -> &'static TypeInfo,
    ) -> Self {
        Self {
            name,
            type_name,
            pass,
            type_info,
        }
    }

    /// The parameter's reflected type.
    pub fn param_type(&self) -> &'static TypeInfo {
        (self.type_info)()
    }
}

/// `type_info` is shown as the type's path: a function pointer prints as an address.
impl std::fmt::Debug for ParamInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParamInfo")
            .field("name", &self.name)
            .field("type_name", &self.type_name)
            .field("pass", &self.pass)
            .field("type_path", &self.param_type().path)
            .finish()
    }
}

/// Equal when the names, passing and the types' paths are equal.
impl PartialEq for ParamInfo {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.type_name == other.type_name
            && self.pass == other.pass
            && self.param_type().path == other.param_type().path
    }
}

/// What `#[script_api]` records about one function. Built with [`FnInfo::new`] and the
/// `with_*` builders; `#[non_exhaustive]`, so a new field does not break code outside this
/// crate.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct FnInfo {
    /// The function's own name, as written (without `r#`).
    pub name: &'static str,
    /// `module_path!()` where the function is written.
    pub module: &'static str,
    /// `#[script_api(path = "...")]`: the whole path, ending in `name`.
    pub path_pin: Option<&'static str>,
    /// The `impl` block's type, for a method or an associated function.
    pub owner: Option<fn() -> &'static TypeInfo>,
    pub receiver: Receiver,
    /// What a script passes, in order. Host context parameters are in `context` instead.
    pub params: &'static [ParamInfo],
    /// `None` for a function that returns `()`; for a fallible one, the `Ok` type (REFL-17).
    pub ret: Option<ParamInfo>,
    /// Host context parameters (`#[script_api(context)]`), in order (REFL-17).
    pub context: &'static [ContextInfo],
    /// The function returns `Result<ret, E>` (REFL-17).
    pub fallible: bool,
    /// The thunk behind [`FnInfo::call`]; only with `#[script_api(call)]` (REFL-17).
    pub call: Option<CallFn>,
    /// `stability` (always), `since` (when given), then the `attr(...)`s in source order.
    pub attrs: &'static [Attr],
    /// The doc comment, lines trimmed and joined by spaces; empty without one.
    pub doc: &'static str,
    pub deprecated: Option<Deprecation>,
}

impl FnInfo {
    /// A free function with no parameters, return, attrs or doc.
    pub const fn new(name: &'static str, module: &'static str) -> Self {
        Self {
            name,
            module,
            path_pin: None,
            owner: None,
            receiver: Receiver::None,
            params: &[],
            ret: None,
            context: &[],
            fallible: false,
            call: None,
            attrs: &[],
            doc: "",
            deprecated: None,
        }
    }

    pub const fn with_path_pin(mut self, path: &'static str) -> Self {
        self.path_pin = Some(path);
        self
    }

    pub const fn with_owner(mut self, owner: fn() -> &'static TypeInfo) -> Self {
        self.owner = Some(owner);
        self
    }

    pub const fn with_receiver(mut self, receiver: Receiver) -> Self {
        self.receiver = receiver;
        self
    }

    pub const fn with_params(mut self, params: &'static [ParamInfo]) -> Self {
        self.params = params;
        self
    }

    pub const fn with_ret(mut self, ret: ParamInfo) -> Self {
        self.ret = Some(ret);
        self
    }

    pub const fn with_context(mut self, context: &'static [ContextInfo]) -> Self {
        self.context = context;
        self
    }

    pub const fn with_fallible(mut self) -> Self {
        self.fallible = true;
        self
    }

    pub const fn with_call(mut self, call: CallFn) -> Self {
        self.call = Some(call);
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

    /// The type of the `impl` block the function is in.
    pub fn owner_type(&self) -> Option<&'static TypeInfo> {
        self.owner.map(|owner| owner())
    }

    /// The function's one stable name: its pin; else, for a method, the owner type's path
    /// (its own pin when it has one), or the module, then `::` and the name.
    pub fn path(&self) -> String {
        if let Some(pin) = self.path_pin {
            return pin.to_string();
        }
        let prefix = match self.owner_type() {
            Some(owner) => owner.path,
            None => self.module,
        };
        format!("{prefix}::{}", self.name)
    }

    /// FNV-1a 64 of [`FnInfo::path`].
    pub fn id(&self) -> FnId {
        FnId::of_path(&self.path())
    }

    /// From the `stability` attr; `Experimental` if a hand-built `FnInfo` has none.
    pub fn stability(&self) -> Stability {
        self.attr("stability")
            .flatten()
            .and_then(Stability::parse)
            .unwrap_or(Stability::Experimental)
    }

    /// The `since` attr: the API version the function was added in.
    pub fn since(&self) -> Option<&'static str> {
        self.attr("since").flatten()
    }

    /// The value of attribute `key`, `Some(None)` for a key without a value.
    pub fn attr(&self, key: &str) -> Option<Option<&'static str>> {
        find_attr(self.attrs, key)
    }

    /// One line of canonical text built from paths, the same on every build of the same
    /// source: `path(&self, name: &type::Path, ...) -> type::Path`, each type as
    /// [`signature_type`] writes it. A fallible function ends `-> Result<type::Path>` (or
    /// `-> Result<()>`). Host context parameters are not in it: a script does not pass them. A
    /// compat checker compares these without Rust types.
    pub fn signature(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(self.params.len() + 1);
        match self.receiver {
            Receiver::None => {}
            Receiver::Ref => parts.push("&self".into()),
            Receiver::Mut => parts.push("&mut self".into()),
            Receiver::Value => parts.push("self".into()),
        }
        for param in self.params {
            parts.push(format!(
                "{}: {}{}",
                param.name,
                pass_prefix(param.pass),
                signature_type(param.param_type())
            ));
        }
        let mut out = format!("{}({})", self.path(), parts.join(", "));
        let ret = self
            .ret
            .as_ref()
            .map(|ret| signature_type(ret.param_type()));
        match (ret, self.fallible) {
            (Some(ret), false) => {
                out.push_str(" -> ");
                out.push_str(&ret);
            }
            (None, false) => {}
            (ret, true) => {
                out.push_str(" -> Result<");
                out.push_str(ret.as_deref().unwrap_or("()"));
                out.push('>');
            }
        }
        out
    }
}

/// A type in a signature: its path, and a container's element in angle brackets
/// (`Option<game::Meter>`, `Vec<u32>`). A fixed-size array is `array<T>`: its length is not in
/// its `TypeInfo`.
pub fn signature_type(info: &TypeInfo) -> String {
    match info.element_type() {
        Some(element) => format!("{}<{}>", info.path, signature_type(element)),
        None => info.path.to_string(),
    }
}

fn pass_prefix(pass: Pass) -> &'static str {
    match pass {
        Pass::Value => "",
        Pass::Ref => "&",
        Pass::Mut => "&mut ",
    }
}

/// Function pointers are shown as the types' paths, and the path is computed.
impl std::fmt::Debug for FnInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FnInfo")
            .field("path", &self.path())
            .field("receiver", &self.receiver)
            .field("params", &self.params)
            .field("ret", &self.ret)
            .field("context", &self.context)
            .field("fallible", &self.fallible)
            .field("callable", &self.call.is_some())
            .field("attrs", &self.attrs)
            .field("doc", &self.doc)
            .field("deprecated", &self.deprecated)
            .finish()
    }
}

/// Equal when the paths and everything else are equal, the owner and the types by path, and
/// the call thunk by whether there is one.
impl PartialEq for FnInfo {
    fn eq(&self, other: &Self) -> bool {
        self.path() == other.path()
            && self.name == other.name
            && self.module == other.module
            && self.owner_type().map(|o| o.path) == other.owner_type().map(|o| o.path)
            && self.receiver == other.receiver
            && self.params == other.params
            && self.ret == other.ret
            && self.context == other.context
            && self.fallible == other.fallible
            && self.call.is_some() == other.call.is_some()
            && self.attrs == other.attrs
            && self.doc == other.doc
            && self.deprecated == other.deprecated
    }
}

/// The public methods of a type's `#[script_api] impl` block. The attribute implements it; one
/// type has one annotated block.
pub trait ScriptMethods {
    const SCRIPT_METHODS: &'static [FnInfo];
}

/// Why [`crate::TypeRegistry::register_fn`] refused a function.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FnRegisterError {
    #[error("a different function is already registered as `{path}`")]
    DuplicatePath { path: String },
    #[error("functions `{first}` and `{second}` have the same id {id}")]
    IdCollision {
        id: FnId,
        first: String,
        second: String,
    },
}

/// Why a crate's script API registration function (`register_script_api`, SCRIPT-22) failed:
/// one of its functions or script types was refused. Each refusal names the item's path.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ScriptApiError {
    #[error("script API function refused: {0}")]
    Function(#[from] FnRegisterError),
    #[error("script API type refused: {0}")]
    Type(#[from] crate::ScriptTypeError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Reflect;

    #[test]
    fn the_id_is_fnv1a_64_of_the_path() {
        assert_eq!(FnId::of_path("").0, LocKey::OFFSET_BASIS);
        // FNV-1a 64 of "a", one step: (basis ^ 0x61) * prime.
        assert_eq!(
            FnId::of_path("a").0,
            (LocKey::OFFSET_BASIS ^ 0x61).wrapping_mul(LocKey::PRIME)
        );
        assert_eq!(FnId(0x0123_4567_89ab_cdef).to_string(), "0123456789abcdef");
    }

    #[test]
    fn a_hand_built_info_reads_back() {
        static INFO: FnInfo = FnInfo::new("scale", "fixture")
            .with_params(&[ParamInfo::new(
                "by",
                "f32",
                Pass::Value,
                <f32 as Reflect>::type_info,
            )])
            .with_ret(ParamInfo::new(
                "return",
                "f32",
                Pass::Value,
                <f32 as Reflect>::type_info,
            ));
        assert_eq!(INFO.path(), "fixture::scale");
        assert_eq!(INFO.stability(), Stability::Experimental);
        assert_eq!(INFO.since(), None);
        assert_eq!(INFO.signature(), "fixture::scale(by: f32) -> f32");
        assert_eq!(INFO, INFO.with_doc(""));
        assert_ne!(INFO, INFO.with_path_pin("other::scale"));
    }

    #[test]
    fn stability_spellings_round_trip() {
        for level in [
            Stability::Stable,
            Stability::Experimental,
            Stability::Internal,
        ] {
            assert_eq!(Stability::parse(level.as_str()), Some(level));
        }
        assert_eq!(Stability::parse("Stable"), None);
    }
}
