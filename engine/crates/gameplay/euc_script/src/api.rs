//! What scripts may call: the [`ScriptApi`] catalogue and the [`HostBindings`] a game registers.
//!
//! A game registers named properties and functions with closures over its own context type.
//! The `#[script_api]` attribute and generated bindings come in a later phase; until then this
//! registration API is how a game exposes values to graphs.

use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use euc_reflect::{FnInfo, TypeRegistry};

use crate::compiled::CompiledGraph;
use crate::graph::{PinType, Value};
use crate::reflected::{self, LendContext, ReflectedFn};
use crate::ScriptError;

/// Version of the scripting API a graph was written against.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct ApiVersion {
    pub major: u16,
    pub minor: u16,
}

impl ApiVersion {
    pub const fn new(major: u16, minor: u16) -> Self {
        Self { major, minor }
    }

    /// A graph written for `wanted` runs on an API of this version: same major, same or newer
    /// minor.
    pub fn supports(self, wanted: ApiVersion) -> bool {
        self.major == wanted.major && self.minor >= wanted.minor
    }
}

/// How settled an API item is. Only `Stable` items are held to compatibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stability {
    Stable,
    Experimental,
    Internal,
}

/// What an API item is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ApiItemKind {
    /// A value graphs read with `host.get`, and write with `host.set` when `writable`.
    Property { ty: PinType, writable: bool },
    /// A function graphs call with `host.call`. Pure functions have no exec pins.
    Function {
        params: Vec<(String, PinType)>,
        ret: Option<PinType>,
        pure: bool,
    },
}

/// One callable item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApiItem {
    pub name: String,
    pub kind: ApiItemKind,
    pub stability: Stability,
    pub docs: String,
}

impl ApiItem {
    /// The catalogue item of a `#[script_api(call)]` function (SCRIPT-18), named by its
    /// [`FnInfo::path`], with pins from its parameters and return
    /// ([`crate::reflected_pin_type`]). A function a graph cannot call is refused, with the
    /// reason, as [`HostBindings::add_reflected`] refuses it. For tools that check graphs
    /// against a catalogue without the host's bindings.
    pub fn from_reflected(info: &'static FnInfo) -> Result<ApiItem, ScriptError> {
        reflected::plan(info).map(|plan| plan.item)
    }
}

/// Everything callable from scripts, with a version.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptApi {
    version: ApiVersion,
    items: Vec<ApiItem>,
}

/// Result of [`ScriptApi::check_compat`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompatReport {
    /// Stable items removed or changed without a major version bump.
    pub breaking: Vec<String>,
    /// Items new in the newer API.
    pub added: Vec<String>,
}

impl CompatReport {
    pub fn is_compatible(&self) -> bool {
        self.breaking.is_empty()
    }
}

impl ScriptApi {
    pub fn new(version: ApiVersion) -> Self {
        Self {
            version,
            items: Vec::new(),
        }
    }

    pub fn version(&self) -> ApiVersion {
        self.version
    }

    pub fn items(&self) -> impl Iterator<Item = &ApiItem> {
        self.items.iter()
    }

    pub fn item(&self, name: &str) -> Option<&ApiItem> {
        self.items.iter().find(|item| item.name == name)
    }

    fn index_of(&self, name: &str) -> Option<usize> {
        self.items.iter().position(|item| item.name == name)
    }

    /// Adds an item, replacing one of the same name.
    pub fn insert(&mut self, item: ApiItem) {
        match self.index_of(&item.name) {
            Some(index) => self.items[index] = item,
            None => self.items.push(item),
        }
    }

    /// Compares two versions of the API. Removing or changing a `Stable` item breaks
    /// compatibility unless the major version went up.
    pub fn check_compat(old: &ScriptApi, new: &ScriptApi) -> CompatReport {
        let mut report = CompatReport::default();
        let major_bump = new.version.major > old.version.major;
        for item in &old.items {
            if item.stability != Stability::Stable || major_bump {
                continue;
            }
            match new.item(&item.name) {
                None => report.breaking.push(format!("{} was removed", item.name)),
                Some(next) if next.kind != item.kind => report
                    .breaking
                    .push(format!("{} changed its signature", item.name)),
                Some(next) if next.stability != Stability::Stable => report
                    .breaking
                    .push(format!("{} is no longer stable", item.name)),
                Some(_) => {}
            }
        }
        for item in &new.items {
            if old.item(&item.name).is_none() {
                report.added.push(item.name.clone());
            }
        }
        if !major_bump && new.version.minor < old.version.minor && !report.added.is_empty() {
            report
                .breaking
                .push("items were added without a minor version bump".into());
        }
        report
    }
}

type Getter<C> = Box<dyn Fn(&C) -> Value + Send>;
type Setter<C> = Box<dyn FnMut(&mut C, Value) + Send>;
type HostFn<C> = Box<dyn FnMut(&mut C, &[Value]) -> Result<Option<Value>, String> + Send>;

pub(crate) enum Binding<C> {
    Property {
        get: Getter<C>,
        set: Option<Setter<C>>,
    },
    Function(HostFn<C>),
    /// A `#[script_api(call)]` function (SCRIPT-18).
    Reflected(ReflectedFn<C>),
}

static NEXT_BINDINGS_ID: AtomicU64 = AtomicU64::new(1);

/// A game's script bindings: an API catalogue plus the closures behind each item.
///
/// `C` is the context the game passes to [`crate::ScriptHost::tick`], such as its world.
pub struct HostBindings<C> {
    api: ScriptApi,
    bindings: Vec<Binding<C>>,
    /// Graphs compiled to Rust for this context (SCRIPT-06), found by fingerprint.
    compiled: Vec<CompiledGraph<C>>,
    id: u64,
}

impl<C> HostBindings<C> {
    pub fn new(version: ApiVersion) -> Self {
        Self {
            api: ScriptApi::new(version),
            bindings: Vec::new(),
            compiled: Vec::new(),
            id: NEXT_BINDINGS_ID.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// The catalogue graphs are checked against.
    pub fn api(&self) -> &ScriptApi {
        &self.api
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn index_of(&self, name: &str) -> Option<usize> {
        self.api.index_of(name)
    }

    pub(crate) fn binding_mut(&mut self, index: usize) -> Option<&mut Binding<C>> {
        self.bindings.get_mut(index)
    }

    fn register(&mut self, item: ApiItem, binding: Binding<C>) {
        match self.api.index_of(&item.name) {
            Some(index) => {
                self.api.items[index] = item;
                self.bindings[index] = binding;
            }
            None => {
                self.api.items.push(item);
                self.bindings.push(binding);
            }
        }
        // A changed set of bindings must be resolved again by running modules.
        self.id = NEXT_BINDINGS_ID.fetch_add(1, Ordering::Relaxed);
    }

    fn check_type(name: &str, ty: PinType) -> Result<(), ScriptError> {
        if ty == PinType::Exec {
            return Err(ScriptError::Binding(format!(
                "{name}: Exec is not a value type"
            )));
        }
        Ok(())
    }

    /// Registers a read-only property, such as a pawn's height. Replaces one of the same name.
    pub fn property(
        &mut self,
        name: &str,
        ty: PinType,
        get: impl Fn(&C) -> Value + Send + 'static,
    ) -> Result<(), ScriptError> {
        Self::check_type(name, ty)?;
        self.register(
            ApiItem {
                name: name.to_string(),
                kind: ApiItemKind::Property {
                    ty,
                    writable: false,
                },
                stability: Stability::Stable,
                docs: String::new(),
            },
            Binding::Property {
                get: Box::new(get),
                set: None,
            },
        );
        Ok(())
    }

    /// Registers a property graphs can read and write.
    pub fn property_mut(
        &mut self,
        name: &str,
        ty: PinType,
        get: impl Fn(&C) -> Value + Send + 'static,
        set: impl FnMut(&mut C, Value) + Send + 'static,
    ) -> Result<(), ScriptError> {
        Self::check_type(name, ty)?;
        self.register(
            ApiItem {
                name: name.to_string(),
                kind: ApiItemKind::Property { ty, writable: true },
                stability: Stability::Stable,
                docs: String::new(),
            },
            Binding::Property {
                get: Box::new(get),
                set: Some(Box::new(set)),
            },
        );
        Ok(())
    }

    /// Registers a function with exec pins. It returns `Err` with a message to fault the
    /// calling module.
    pub fn function(
        &mut self,
        name: &str,
        params: &[(&str, PinType)],
        ret: Option<PinType>,
        call: impl FnMut(&mut C, &[Value]) -> Result<Option<Value>, String> + Send + 'static,
    ) -> Result<(), ScriptError> {
        self.register_function(name, params, ret, false, Box::new(call))
    }

    /// Registers a pure function: no exec pins, run whenever a graph reads its result. It must
    /// not change the context.
    pub fn pure_function(
        &mut self,
        name: &str,
        params: &[(&str, PinType)],
        ret: PinType,
        call: impl FnMut(&mut C, &[Value]) -> Result<Option<Value>, String> + Send + 'static,
    ) -> Result<(), ScriptError> {
        self.register_function(name, params, Some(ret), true, Box::new(call))
    }

    fn register_function(
        &mut self,
        name: &str,
        params: &[(&str, PinType)],
        ret: Option<PinType>,
        pure: bool,
        call: HostFn<C>,
    ) -> Result<(), ScriptError> {
        for (param, ty) in params {
            Self::check_type(&format!("{name}.{param}"), *ty)?;
        }
        if let Some(ty) = ret {
            Self::check_type(name, ty)?;
        }
        self.register(
            ApiItem {
                name: name.to_string(),
                kind: ApiItemKind::Function {
                    params: params
                        .iter()
                        .map(|(param, ty)| ((*param).to_string(), *ty))
                        .collect(),
                    ret,
                    pure,
                },
                stability: Stability::Stable,
                docs: String::new(),
            },
            Binding::Function(call),
        );
        Ok(())
    }

    /// Adds a `#[script_api(call)]` function as a `host.call` item named by its path, lending
    /// the host context `C` itself to its context parameters ([`reflected::lend_self`]). Its
    /// pins come from its parameters and return, with stability and docs from its `FnInfo`;
    /// `attr(pure)` makes it a pure node. Refused, with nothing added, when a graph cannot call
    /// it: not marked `call`, a method with `self`, a `&mut` parameter, a parameter named `in`,
    /// or a parameter or return no pin carries ([`crate::reflected_pin_type`]). Replaces an
    /// item of the same name.
    pub fn add_reflected(&mut self, info: &'static FnInfo) -> Result<(), ScriptError>
    where
        C: 'static,
    {
        self.add_reflected_with(info, reflected::lend_self::<C>)
    }

    /// [`HostBindings::add_reflected`] with the host's own lender, which lends what the
    /// function's context parameters ask for: a world, resources, parts of `C`.
    pub fn add_reflected_with(
        &mut self,
        info: &'static FnInfo,
        lend: LendContext<C>,
    ) -> Result<(), ScriptError> {
        let plan = reflected::plan(info)?;
        self.register(
            plan.item,
            Binding::Reflected(ReflectedFn {
                info,
                params: plan.params,
                ret: plan.ret,
                lend,
            }),
        );
        Ok(())
    }

    /// Adds every function in `registry` marked `call`, in the registry's path order, each as
    /// [`HostBindings::add_reflected_with`]. Functions without `call` are skipped; the others
    /// a graph cannot call are left out and returned with the reason, in path order.
    pub fn add_registry(
        &mut self,
        registry: &TypeRegistry,
        lend: LendContext<C>,
    ) -> Vec<(String, ScriptError)> {
        let mut refused = Vec::new();
        for info in registry.functions() {
            if !info.is_callable() {
                continue;
            }
            if let Err(err) = self.add_reflected_with(info, lend) {
                refused.push((info.path(), err));
            }
        }
        refused
    }

    /// Adds a graph compiled to Rust by [`crate::GraphCompiler::emit_rust`] (the `GRAPH`
    /// constant of its module), replacing code with the same fingerprint. A graph module whose
    /// program has this fingerprint runs it in place of the interpreter when the back end asks
    /// for compiled graphs (SCRIPT-06).
    pub fn add_compiled(&mut self, code: CompiledGraph<C>) {
        match self
            .compiled
            .iter()
            .position(|c| c.fingerprint() == code.fingerprint())
        {
            Some(index) => self.compiled[index] = code,
            None => self.compiled.push(code),
        }
        // Running modules look their code up again.
        self.id = NEXT_BINDINGS_ID.fetch_add(1, Ordering::Relaxed);
    }

    /// The compiled graphs added, in the order they were first added.
    pub fn compiled_graphs(&self) -> &[CompiledGraph<C>] {
        &self.compiled
    }

    /// Sets the docs and stability of a registered item.
    pub fn describe(&mut self, name: &str, stability: Stability, docs: &str) {
        if let Some(index) = self.api.index_of(name) {
            self.api.items[index].stability = stability;
            self.api.items[index].docs = docs.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compat_flags_stable_changes_without_a_major_bump() {
        let mut old: HostBindings<()> = HostBindings::new(ApiVersion::new(1, 0));
        old.property("pawn.height", PinType::Float, |_| Value::Float(0.0))
            .unwrap();
        old.property("pawn.speed", PinType::Float, |_| Value::Float(0.0))
            .unwrap();
        old.describe("pawn.speed", Stability::Experimental, "");
        let mut new: HostBindings<()> = HostBindings::new(ApiVersion::new(1, 1));
        new.property("pawn.height", PinType::Int, |_| Value::Int(0))
            .unwrap();
        new.property("pawn.name_len", PinType::Int, |_| Value::Int(0))
            .unwrap();
        let report = ScriptApi::check_compat(old.api(), new.api());
        assert_eq!(report.breaking.len(), 1);
        assert!(report.breaking[0].contains("pawn.height"));
        assert_eq!(report.added, vec!["pawn.name_len".to_string()]);
        let mut major: HostBindings<()> = HostBindings::new(ApiVersion::new(2, 0));
        major
            .property("x", PinType::Bool, |_| Value::Bool(true))
            .unwrap();
        assert!(ScriptApi::check_compat(old.api(), major.api()).is_compatible());
        assert!(old
            .property("bad", PinType::Exec, |_| Value::Bool(false))
            .is_err());
        assert!(ApiVersion::new(1, 2).supports(ApiVersion::new(1, 1)));
        assert!(!ApiVersion::new(1, 2).supports(ApiVersion::new(1, 3)));
        assert!(!ApiVersion::new(2, 0).supports(ApiVersion::new(1, 0)));
    }
}
