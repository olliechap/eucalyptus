//! Scripting: the visual-script compiler and interpreter, and hot reload of a gameplay library.
//!
//! A graph asset ([`ScriptGraph`], RON) is type-checked and lowered by [`GraphCompiler`] to a
//! [`GraphProgram`], which [`ScriptHost`] runs on the fixed tick with an op budget per module.
//! Games expose values and functions to graphs through [`HostBindings`]. The host also loads a
//! game crate as a [`GamePlugin`], statically or from a `cdylib` built with
//! [`export_plugin!`], and swaps the library while the world's components are restored by name.
//!
//! [`ScriptHost::debug`] serves the graph debugger: breakpoints on nodes, stepping on the tick
//! and pin values, as [`DebugRequest`] and [`DebugResponse`].
//!
//! [`GraphCompiler::emit_rust`] is the Rust back end (SCRIPT-06): it writes a graph's program as
//! a Rust module a game compiles into its crate and adds to its bindings
//! ([`HostBindings::add_compiled`]); the host runs that code in place of the interpreter when
//! [`ScriptSettings::graph_backend`] asks for compiled graphs, with the same results. The WASM
//! sandbox is `euc_script_wasm`, a crate of its own so a game without mods never links it
//! (SCRIPT-07); [`wit`] holds the names it shares with bindgen.
//!
//! **Shipping (SCRIPT-25).** The interpreter is the `interpreter` feature, on by default for
//! development and refused in a shipped build by the shipping feature check. Without it a graph
//! runs only as compiled code: [`ScriptHost::load_compiled`] loads one from its code alone (its
//! [`compiled::GraphLayout`], no program), and a module with no matching code faults with a
//! message naming its fingerprint instead of being interpreted. Compiled code keeps a register
//! no other block reads in a Rust local ([`WriteBack::Live`]); development builds can write
//! every register back ([`ScriptHost::set_write_back`]), as a module with a breakpoint does.

// README §7.3 allows `unsafe` here at the host boundary: one `#[allow(unsafe_code)]`, where a
// loaded plugin's library is unmapped (`PluginInstance::unload`, SCRIPT-14). Nothing else.
#![deny(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_call;
#[cfg(feature = "tools")]
mod agent_surface;
pub mod api;
pub mod compile;
pub mod compiled;
pub mod debug;
pub mod emit_rust;
// The build script's engine source walk (SCRIPT-29), compiled here only for its tests.
#[cfg(test)]
mod engine_source;
mod events;
pub mod graph;
mod host;
pub mod interp;
pub mod ir;
pub mod migrate;
pub mod nodes;
mod plugin;
pub mod reflected;
mod rotation;
pub mod wit;

use std::collections::VecDeque;
use std::path::Path;

use euc_ecs::World;
use euc_platform::DynLib;
use euc_reflect::settings::SettingValue;

#[cfg(feature = "tools")]
pub use agent_surface::ScriptSurface;
pub use api::{ApiItem, ApiItemKind, ApiVersion, CompatReport, HostBindings, ScriptApi, Stability};
pub use compile::{DiagnosticSite, GraphCompiler, GraphDiagnostic, Severity};
pub use compiled::{CompiledGraph, Frame, GraphLayout, Lend, WriteBack, EMIT_VERSION};
pub use debug::{BreakpointHit, DebugRequest, DebugResponse, DebugValue, PinValue, VariableValue};
pub use emit_rust::RustEmit;
pub use graph::{
    GraphLink, GraphNode, GraphVariable, Literal, NodeId, PinId, PinRef, PinType, ScriptGraph,
    Value, GRAPH_EXTENSION, GRAPH_VERSION,
};
pub use host::{
    variable_type, GraphReloadReport, ModuleInfo, ModuleKind, ModuleStats, ModuleStatus,
    ScriptModuleId, TickReport,
};
pub use interp::{GraphState, ScriptEvent, SlotState, TickEnv};
pub use ir::{CapabilitySet, GraphProgram, HostCapability, PinRegister};
pub use plugin::{
    GamePlugin, PluginHeader, PluginReport, BUILD_FINGERPRINT, HOST_PLUGIN_HEADER, PLUGIN_ABI,
    PLUGIN_CREATE_SYMBOL, PLUGIN_HEADER_SYMBOL, PLUGIN_LINK_SYMBOL, PLUGIN_MAGIC,
    PLUGIN_TYPE_NAME_SYMBOL,
};
pub use reflected::{lend_self, reflected_pin_type, LendContext};

/// What `export_plugin!` expands to reaches through here. Not API.
#[doc(hidden)]
pub mod __private {
    pub use euc_kernel::code_pin;
}

/// Setting key: hot reload on or off.
pub const HOT_RELOAD_KEY: &str = "script.hot_reload";
/// Setting key: what a reload does when a changed type has no migration.
pub const MIGRATION_POLICY_KEY: &str = "script.migration_policy";
/// Setting key: what happens to a module that faults.
pub const FAULT_POLICY_KEY: &str = "script.fault_policy";
/// Setting key: per-tick cost of one graph above which it counts as slow, in ms.
pub const GRAPH_WARN_MS_KEY: &str = "script.graph.warn_ms";
/// Setting key: graphs run on the interpreter in Play.
pub const INTERPRET_IN_PIE_KEY: &str = "script.graph.interpret_in_pie";

/// How graphs run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphBackend {
    /// [`ScriptHost`]'s interpreter: edits apply at once.
    Interpreter,
    /// Code from the Rust back end ([`GraphCompiler::emit_rust`]), which the game adds to its
    /// bindings. A module whose program has no such code runs on the interpreter, and
    /// [`ScriptHost::graph_backend`] and [`ScriptHost::module_backend`] say so.
    Compiled,
}

/// Errors from loading, compiling, reloading and running scripts.
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    #[error("API version {wanted:?} not supported (host supports {supported:?})")]
    ApiVersion {
        wanted: ApiVersion,
        supported: Vec<ApiVersion>,
    },
    #[error("migration missing for {type_path}")]
    MigrationMissing { type_path: String },
    #[error("graph has {0} errors")]
    Graph(usize),
    #[error("graph version {0} is newer than this build reads")]
    GraphVersion(u16),
    #[error("graph does not parse: {0}")]
    Parse(String),
    #[error("bad host binding: {0}")]
    Binding(String),
    #[error("no script module {0:?}")]
    UnknownModule(ScriptModuleId),
    #[error("no graph variable named {0}")]
    UnknownVariable(String),
    #[error("{name} is {want}, not {found}")]
    WrongType {
        name: String,
        want: &'static str,
        found: &'static str,
    },
    #[error("hot reload is off (script.hot_reload)")]
    HotReloadOff,
    #[error("game library: {0}")]
    Load(String),
    #[error(
        "module {0:?} is the running game plugin: unload it with ScriptHost::unload_plugin, \
         which rebuilds the world"
    )]
    PluginNeedsWorld(ScriptModuleId),
    #[error("world snapshot: {0}")]
    Snapshot(String),
    #[error("node {0:?} has no exec input to break on")]
    NoBreakTarget(NodeId),
}

/// What a reload does when a changed type has no migration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationPolicy {
    /// Refuse the reload and keep the old code running.
    Reject,
    /// Reset the changed type to its default.
    DefaultInit,
}

/// What happens to a module that faults or runs over its budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultPolicy {
    DisableModule,
    SkipThisTick,
    ReloadLastGood,
}

/// Scripting settings the host reads.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptSettings {
    pub hot_reload: bool,
    pub migration_policy: MigrationPolicy,
    pub fault_policy: FaultPolicy,
    /// A graph tick costing more than this counts as slow in [`ModuleStats::slow_ticks`].
    pub graph_warn_ms: f64,
    /// Ops one graph module may run per tick before it faults. Not a player setting.
    pub max_ops_per_tick: u64,
    /// `script.graph.interpret_in_pie`.
    pub interpret_in_pie: bool,
}

impl Default for ScriptSettings {
    fn default() -> Self {
        Self {
            hot_reload: true,
            migration_policy: MigrationPolicy::Reject,
            fault_policy: FaultPolicy::DisableModule,
            graph_warn_ms: 0.1,
            max_ops_per_tick: 100_000,
            interpret_in_pie: true,
        }
    }
}

impl ScriptSettings {
    /// Reads the scripting settings through `get`, such as a resolved settings catalogue.
    /// Missing or ill-typed values keep their defaults.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut settings = Self::default();
        if let Some(v) = get(HOT_RELOAD_KEY).and_then(|v| v.as_bool()) {
            settings.hot_reload = v;
        }
        match get(MIGRATION_POLICY_KEY).as_ref().and_then(|v| v.as_str()) {
            Some("reject") => settings.migration_policy = MigrationPolicy::Reject,
            Some("default_init") => settings.migration_policy = MigrationPolicy::DefaultInit,
            _ => {}
        }
        match get(FAULT_POLICY_KEY).as_ref().and_then(|v| v.as_str()) {
            Some("disable_module") => settings.fault_policy = FaultPolicy::DisableModule,
            Some("skip_this_tick") => settings.fault_policy = FaultPolicy::SkipThisTick,
            Some("reload_last_good") => settings.fault_policy = FaultPolicy::ReloadLastGood,
            _ => {}
        }
        if let Some(v) = get(INTERPRET_IN_PIE_KEY).and_then(|v| v.as_bool()) {
            settings.interpret_in_pie = v;
        }
        if let Some(v) = get(GRAPH_WARN_MS_KEY).and_then(|v| v.as_f64())
            && v.is_finite()
            && v > 0.0
        {
            settings.graph_warn_ms = v;
        }
        settings
    }

    /// The back end graphs should run on: the interpreter in Play while
    /// `script.graph.interpret_in_pie` is on, compiled otherwise.
    pub fn graph_backend(&self, in_play: bool) -> GraphBackend {
        if in_play && self.interpret_in_pie {
            GraphBackend::Interpreter
        } else {
            GraphBackend::Compiled
        }
    }
}

/// Runs script modules: graph programs on the fixed tick, and the native gameplay library.
pub struct ScriptHost {
    generation: u64,
    preserved: Option<String>,
    loaded_version: Option<u32>,
    loaded: Option<DynLib>,
    native: Option<ModuleInfo>,
    settings: ScriptSettings,
    next_id: u64,
    graphs: Vec<host::GraphModule>,
    queue: VecDeque<events::Queued>,
    /// Every event name a loaded graph names, with its id (SCRIPT-28).
    event_names: events::EventNames,
    debugger: debug::Debugger,
    in_play: bool,
    /// Which registers compiled graphs write back (SCRIPT-25).
    write_back: compiled::WriteBack,
    /// The running game plugin, with the library that holds its code.
    plugin: Option<plugin::LoadedPlugin>,
    world_setup: Option<WorldSetup>,
    /// Why plugin loads and swaps are refused: a library was left loaded because code in it
    /// was still held outside the world (SCRIPT-31).
    plugin_poisoned: Option<String>,
}

/// Builds the fresh world a plugin swap registers into.
type WorldSetup = Box<dyn Fn() -> World + Send + Sync>;

impl Default for ScriptHost {
    fn default() -> Self {
        Self::with_settings(ScriptSettings::default())
    }
}

impl ScriptHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_settings(settings: ScriptSettings) -> Self {
        Self {
            generation: 0,
            preserved: None,
            loaded_version: None,
            loaded: None,
            native: None,
            settings,
            next_id: 0,
            graphs: Vec::new(),
            queue: VecDeque::new(),
            event_names: events::EventNames::default(),
            debugger: debug::Debugger::default(),
            in_play: false,
            write_back: compiled::WriteBack::Live,
            plugin: None,
            world_setup: None,
            plugin_poisoned: None,
        }
    }

    pub fn settings(&self) -> &ScriptSettings {
        &self.settings
    }

    pub fn set_settings(&mut self, settings: ScriptSettings) {
        self.settings = settings;
    }

    /// Which registers compiled graphs write back to their state. A module with a breakpoint
    /// writes back every register whatever this says.
    pub fn write_back(&self) -> WriteBack {
        self.write_back
    }

    /// Makes compiled graphs write back every register ([`WriteBack::All`]), so their whole
    /// state matches the interpreter's after every tick, or only the registers another block
    /// reads ([`WriteBack::Live`], the default and what a shipped build runs). The debug switch
    /// of SCRIPT-25: development builds only.
    #[cfg(feature = "interpreter")]
    pub fn set_write_back(&mut self, write_back: WriteBack) {
        self.write_back = write_back;
    }

    /// Whether the host runs inside the studio's Play.
    pub fn set_in_play(&mut self, in_play: bool) {
        self.in_play = in_play;
    }

    /// `(asked, running)`: the back end the settings ask for here, and the one graphs ran on
    /// at the last tick: compiled when every graph module ran compiled code, else the
    /// interpreter (some or all modules have none; [`ScriptHost::module_backend`] says which).
    pub fn graph_backend(&self) -> (GraphBackend, GraphBackend) {
        let running = if self.all_graphs_compiled() {
            GraphBackend::Compiled
        } else {
            GraphBackend::Interpreter
        };
        (self.settings.graph_backend(self.in_play), running)
    }

    pub fn capture(&mut self, entities_ron: &str) {
        self.preserved = Some(entities_ron.to_string());
    }

    pub fn reload(&mut self) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.generation
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn preserved(&self) -> Option<&str> {
        self.preserved.as_deref()
    }

    pub fn loaded_version(&self) -> Option<u32> {
        self.loaded_version
    }

    /// Load a gameplay cdylib that exports `euc_game_version() -> u32`.
    pub fn load_game(&mut self, path: &Path) -> Result<u32, ScriptError> {
        self.refuse_if_poisoned()?;
        let lib = DynLib::open(path).map_err(|err| ScriptError::Load(err.to_string()))?;
        let version = lib
            .symbol_u32(b"euc_game_version")
            .map_err(|err| ScriptError::Load(err.to_string()))?;
        self.loaded = Some(lib);
        self.loaded_version = Some(version);
        self.generation = self.generation.saturating_add(1);
        let id = match &self.native {
            Some(info) => info.id,
            None => {
                self.next_id += 1;
                ScriptModuleId(self.next_id)
            }
        };
        self.native = Some(ModuleInfo {
            id,
            name: path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            kind: ModuleKind::Native,
            version,
            api: ApiVersion::default(),
            capabilities: CapabilitySet::default(),
            deterministic: false,
            status: ModuleStatus::Running,
        });
        Ok(version)
    }

    /// Snapshot the world, swap the library, then restore the snapshot.
    pub fn reload_preserving(
        &mut self,
        path: &Path,
        world: &mut World,
    ) -> Result<u32, ScriptError> {
        if !self.settings.hot_reload {
            return Err(ScriptError::HotReloadOff);
        }
        let snap = world
            .snapshot_ron()
            .map_err(|err| ScriptError::Snapshot(err.to_string()))?;
        self.capture(&snap);
        self.loaded = None;
        let version = self.load_game(path)?;
        world
            .restore_ron(&snap)
            .map_err(|err| ScriptError::Snapshot(err.to_string()))?;
        Ok(version)
    }
}

#[cfg(test)]
mod tests;
