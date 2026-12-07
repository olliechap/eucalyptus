//! The gameplay plugin ABI and the full-swap hot reload.
//!
//! A game crate implements [`GamePlugin`]. Shipping builds link it statically and hand it to
//! [`ScriptHost::add_plugin`]; development builds compile it as a `cdylib` with
//! [`export_plugin!`], and the host loads it with [`ScriptHost::load_plugin`] and swaps it with
//! [`ScriptHost::swap_plugin`].
//!
//! The library exports three symbols: a C-layout [`PluginHeader`] static, read before the host
//! calls into the library (the loader runs the library's initialisers first), a Rust-ABI
//! `fn() -> Box<dyn GamePlugin>`, and a `fn() -> &'static str` naming the type it returns. The
//! header carries [`PLUGIN_ABI`] and the [`BUILD_FINGERPRINT`] of the `euc_script` it was built
//! against; the host calls the entry point only when both equal its own and the type name is
//! its own. The fingerprint also hashes the source of the `euc_*` crates this crate links
//! (SCRIPT-29), so a library built against another checkout of the engine, with the same
//! `Cargo.lock`, is refused as a toolchain mismatch is: Rust types have one layout on both
//! sides only when both are built from the same engine source. Not covered yet: engine crates
//! a plugin links that `euc_script` does not (SCRIPT-30), files outside a crate's `src/` that
//! it includes, and hidden files and editor leftovers under `src/` (skipped, so a Finder or
//! editor dropping does not split a host from its plugins).
//!
//! A swap runs between ticks with no system running. It loads and checks the new library
//! first, so a library that fails to load leaves the old plugin running untouched. Then it
//! snapshots every reflected component by its registered name, lets the old plugin unregister,
//! and replaces the world with a fresh one from the host's world setup, which drops every
//! system, column and closure the old library's code made while that library is still loaded.
//! The new plugin registers into the fresh world and the snapshot is restored by name. If the
//! new plugin's `register` panics, the old plugin registers again into another fresh world and
//! the snapshot goes back, so the game keeps running the old code.
//!
//! A `register` that panics may already have put components and systems in the world. Their
//! code lives in the library, so a library is unloaded only explicitly, and only by the paths
//! that have just replaced the world that held its code with a fresh one: a refused first load,
//! a swap (the old library), a refused swap (the new one), a failed rollback and
//! [`ScriptHost::unload_plugin`]. Any other drop of a loaded plugin leaks its library instead
//! (SCRIPT-14): a panic that unwinds out of a load, swap or unload (from the world setup, a
//! migration or a component's `Deserialize`), or a host dropped before its world. The library
//! then stays mapped until the process exits, so a world that still holds its code keeps
//! running it.
//!
//! What a plugin allocates the host frees, which is sound only while both use one allocator.
//! A plugin library allocates with the system allocator, so a host whose global allocator is
//! `euc_memory::EucAllocator` refuses to load one (SCRIPT-14). A host that installs any other
//! global allocator must not load plugin libraries; that cannot be detected.
//!
//! Reflected components whose fields changed are migrated on the way back ([`crate::migrate`]):
//! renamed, added and removed fields follow the new type's declarations and
//! `script.migration_policy`, and a type with a missing migration refuses the swap.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use euc_ecs::{World, WorldDesc};
use euc_platform::{DynLib, PluginInstance, PluginSymbols};
pub use euc_platform::{PluginHeader, PLUGIN_MAGIC};

use crate::api::ApiVersion;
use crate::host::{ModuleInfo, ModuleKind, ModuleStatus, ScriptModuleId};
use crate::ir::CapabilitySet;
use crate::migrate::{migrate_snapshot, TypeMigration};
use crate::{ScriptError, ScriptHost};

include!(concat!(env!("OUT_DIR"), "/fingerprint.rs"));

/// Version of the plugin entry point: 1 is `fn() -> Box<dyn GamePlugin>` with
/// `register`/`unregister` on an `euc_ecs::World`; 2 adds [`PLUGIN_TYPE_NAME_SYMBOL`],
/// `fn() -> &'static str` (SCRIPT-13).
pub const PLUGIN_ABI: u32 = 2;
/// Name of the header static `export_plugin!` writes.
pub const PLUGIN_HEADER_SYMBOL: &[u8] = b"EUC_PLUGIN_HEADER";
/// Name of the entry point `export_plugin!` writes.
pub const PLUGIN_CREATE_SYMBOL: &[u8] = b"euc_plugin_create";
/// The `fn() -> &'static str` naming the type the entry point returns (SCRIPT-13).
pub const PLUGIN_TYPE_NAME_SYMBOL: &[u8] = b"euc_plugin_type_name";

/// The header this host accepts.
pub const HOST_PLUGIN_HEADER: PluginHeader = PluginHeader {
    magic: PLUGIN_MAGIC,
    abi_version: PLUGIN_ABI,
    fingerprint: BUILD_FINGERPRINT,
};

/// A gameplay crate: static in shipping, a `cdylib` in development.
///
/// `register` adds the game's components (by name, through `register_reflected` or
/// `register_reflect`, so snapshots carry them across a reload), resources and systems.
/// `unregister` runs before the swap; the world is replaced after it, so it only needs to
/// release what lives outside the world. Do not keep statics, thread-locals or `'static`
/// references into the library: they dangle once it unloads. Start no thread that outlives
/// `unregister`: a library is unloaded after it, and a thread still running its code would
/// call into unmapped memory.
pub trait GamePlugin: Send + Sync + 'static {
    /// The game's name. For a library plugin the text lives in the library, so it is borrowed
    /// from the plugin and the host copies it (SCRIPT-15); an implementation may still return
    /// a `&'static str`.
    fn name(&self) -> &str;
    fn version(&self) -> u32;
    fn register(&self, world: &mut World);
    fn unregister(&self, _world: &mut World) {}

    /// [`Self::register`] with a panic caught and returned as text. The host calls this. A
    /// library has its own copy of `std`, and a panic unwinding out of it cannot be caught by
    /// the host's, so the catch must run in the plugin's code: a provided method is compiled
    /// into the crate that implements the trait. Do not override it.
    fn try_register(&self, world: &mut World) -> Result<(), String> {
        catch_unwind(AssertUnwindSafe(|| self.register(world))).map_err(|err| panic_text(&*err))
    }

    /// [`Self::unregister`] with a panic caught, as [`Self::try_register`].
    fn try_unregister(&self, world: &mut World) -> Result<(), String> {
        catch_unwind(AssertUnwindSafe(|| self.unregister(world))).map_err(|err| panic_text(&*err))
    }
}

/// Exports a [`GamePlugin`] from a `cdylib`: `export_plugin!(MyGame)`, where `MyGame` is a
/// unit struct or a constant expression.
#[macro_export]
macro_rules! export_plugin {
    ($plugin:expr) => {
        #[unsafe(no_mangle)]
        pub static EUC_PLUGIN_HEADER: $crate::PluginHeader = $crate::HOST_PLUGIN_HEADER;

        #[unsafe(no_mangle)]
        pub fn euc_plugin_create() -> ::std::boxed::Box<dyn $crate::GamePlugin> {
            ::std::boxed::Box::new($plugin)
        }

        #[unsafe(no_mangle)]
        pub fn euc_plugin_type_name() -> &'static str {
            ::std::any::type_name::<dyn $crate::GamePlugin>()
        }
    };
}

/// What a plugin load or swap did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginReport {
    pub name: String,
    pub version: u32,
    /// Component columns restored from the snapshot by name.
    pub types_restored: u32,
    /// Columns in the snapshot that the new plugin no longer registers, dropped.
    pub types_dropped: Vec<String>,
    /// Reflected component types whose fields changed, and how their saved values moved
    /// (SCRIPT-02). A [`TypeMigration::lossy`] entry lost data.
    pub migrations: Vec<TypeMigration>,
    /// Entities alive after the swap.
    pub entities: usize,
    /// Time to check and load the new library.
    pub load_us: u64,
    /// Time from the snapshot to the restored world.
    pub swap_us: u64,
}

/// A running plugin: statically linked, or made by a library it holds, which drops the plugin
/// before the library ([`PluginInstance`]). Dropping it leaks the library; only
/// [`LoadedPlugin::unload`] unmaps it (SCRIPT-14).
pub(crate) enum LoadedPlugin {
    Static(Box<dyn GamePlugin>),
    Library(PluginInstance<dyn GamePlugin>),
}

impl LoadedPlugin {
    /// Drops the plugin and unmaps its library. Only a path that has just replaced the world
    /// the plugin registered into calls this, so none of the library's code is left anywhere.
    #[allow(unsafe_code)]
    fn unload(self) {
        match self {
            Self::Static(plugin) => drop(plugin),
            // SAFETY: every caller has just replaced (and so dropped) the world the plugin
            // registered into, which held every closure, vtable and `'static` reference from
            // the library; `intern` copied the names the host keeps, panic payloads were turned
            // into owned text while the library was mapped, and the `GamePlugin` contract says a
            // plugin starts no thread that outlives `unregister` (SCRIPT-14). Exercised by `tests/plugin_reload.rs` with the fixture library.
            Self::Library(instance) => unsafe { instance.unload() },
        }
    }
}

impl std::ops::Deref for LoadedPlugin {
    type Target = dyn GamePlugin;

    fn deref(&self) -> &(dyn GamePlugin + 'static) {
        match self {
            Self::Static(plugin) => &**plugin,
            Self::Library(plugin) => &**plugin,
        }
    }
}

/// The message a panic carried.
fn panic_text(err: &(dyn std::any::Any + Send)) -> String {
    err.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| err.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

/// Whether the process's global allocator is `euc_memory::EucAllocator`: an allocation on this
/// thread moves its counters. Without it installed nothing ever adds to them.
fn host_allocator_is_euc() -> bool {
    let tag = euc_memory::current_tag();
    euc_memory::flush_thread_counters();
    let before = euc_memory::tag_stats(tag).allocations;
    drop(std::hint::black_box(Box::new(0u64)));
    euc_memory::flush_thread_counters();
    euc_memory::tag_stats(tag).allocations != before
}

fn open(path: &Path) -> Result<LoadedPlugin, ScriptError> {
    if host_allocator_is_euc() {
        return Err(ScriptError::Load(
            "this host's global allocator is euc_memory's EucAllocator, and a plugin library \
             allocates with the system allocator: the host would free the plugin's memory with \
             the wrong allocator. Load plugin libraries from a host on the system allocator"
                .into(),
        ));
    }
    let lib = DynLib::open(path).map_err(|err| ScriptError::Load(err.to_string()))?;
    let symbols = PluginSymbols {
        header: PLUGIN_HEADER_SYMBOL,
        create: PLUGIN_CREATE_SYMBOL,
        type_name: PLUGIN_TYPE_NAME_SYMBOL,
    };
    let plugin = lib
        .create_plugin::<dyn GamePlugin>(&symbols, &HOST_PLUGIN_HEADER)
        .map_err(|err| ScriptError::Load(err.to_string()))?;
    Ok(LoadedPlugin::Library(plugin))
}

fn register(plugin: &dyn GamePlugin, world: &mut World) -> Result<(), ScriptError> {
    plugin
        .try_register(world)
        .map_err(|err| ScriptError::Load(format!("{} register panicked: {err}", plugin.name())))
}

fn snapshot_err(err: euc_ecs::EcsError) -> ScriptError {
    ScriptError::Snapshot(err.to_string())
}

impl ScriptHost {
    /// How the host builds a fresh world for a swap: the engine's own components, resources
    /// and systems. Without one, a swap starts from `World::new(WorldDesc::default())`.
    pub fn set_world_setup(&mut self, setup: impl Fn() -> World + Send + Sync + 'static) {
        self.world_setup = Some(Box::new(setup));
    }

    fn fresh_world(&self) -> World {
        match &self.world_setup {
            Some(setup) => setup(),
            None => World::new(WorldDesc::default()),
        }
    }

    /// The running plugin's name and version. The name lives in the plugin's library, so it is
    /// borrowed from the host (SCRIPT-13).
    pub fn plugin(&self) -> Option<(&str, u32)> {
        self.plugin.as_ref().map(|p| (p.name(), p.version()))
    }

    fn set_plugin(&mut self, loaded: LoadedPlugin, kind: ModuleKind) {
        let id = match &self.native {
            Some(info) => info.id,
            None => {
                self.next_id += 1;
                ScriptModuleId(self.next_id)
            }
        };
        self.native = Some(ModuleInfo {
            id,
            name: loaded.name().to_string(),
            kind,
            version: loaded.version(),
            api: ApiVersion::default(),
            capabilities: CapabilitySet::default(),
            deterministic: false,
            status: ModuleStatus::Running,
        });
        self.loaded_version = Some(loaded.version());
        self.generation = self.generation.saturating_add(1);
        self.plugin = Some(loaded);
    }

    /// Registers a statically linked plugin into `world`. A running plugin is unregistered
    /// first.
    pub fn add_plugin(
        &mut self,
        plugin: Box<dyn GamePlugin>,
        world: &mut World,
    ) -> Result<PluginReport, ScriptError> {
        self.install(LoadedPlugin::Static(plugin), world, ModuleKind::Native, 0)
    }

    /// Loads a plugin library and registers it into `world`. A library that fails its
    /// header check is refused and nothing changes. A library whose `register` panics is
    /// refused too, but it may have registered components and systems before it panicked, and
    /// none of its code may outlive it: the world is replaced with a fresh one from the host's
    /// world setup, with the snapshot taken before `register` restored into it, before the
    /// library unloads. As after a swap, what the snapshot does not carry (resources, and
    /// systems and components the world setup does not add) is gone.
    ///
    /// A host dropped while a library plugin runs leaks the library rather than unloading it,
    /// so the world can outlive the host; [`Self::unload_plugin`] unloads it. A host whose
    /// global allocator is `euc_memory::EucAllocator` refuses every library.
    pub fn load_plugin(
        &mut self,
        path: &Path,
        world: &mut World,
    ) -> Result<PluginReport, ScriptError> {
        let started = euc_kernel::Stopwatch::start();
        let loaded = open(path)?;
        let load_us = started.elapsed().as_micros() as u64;
        self.install(loaded, world, ModuleKind::Native, load_us)
    }

    fn install(
        &mut self,
        loaded: LoadedPlugin,
        world: &mut World,
        kind: ModuleKind,
        load_us: u64,
    ) -> Result<PluginReport, ScriptError> {
        if self.plugin.is_some() {
            return self.swap_to(loaded, world, load_us);
        }
        let started = euc_kernel::Stopwatch::start();
        let snap = world.snapshot_ron().map_err(snapshot_err)?;
        if let Err(err) = register(&*loaded, world) {
            // What `register` added before it panicked drops here, while its library is loaded.
            *world = self.fresh_world();
            loaded.unload();
            world.restore_ron_known(&snap).map_err(snapshot_err)?;
            return Err(err);
        }
        let report = PluginReport {
            name: loaded.name().into(),
            version: loaded.version(),
            entities: world.alive_count(),
            load_us,
            swap_us: started.elapsed().as_micros() as u64,
            ..PluginReport::default()
        };
        self.set_plugin(loaded, kind);
        Ok(report)
    }

    /// The full swap: check and load the library at `path`, snapshot the world by component
    /// name, unregister the running plugin, rebuild the world, register the new plugin and
    /// restore. On any failure the old plugin keeps running with the world as it was. The one
    /// exception: if the old plugin's `register` panics when it is put back, no plugin runs
    /// afterwards, and the world is a fresh one with the snapshot restored.
    pub fn swap_plugin(
        &mut self,
        path: &Path,
        world: &mut World,
    ) -> Result<PluginReport, ScriptError> {
        if !self.settings.hot_reload {
            return Err(ScriptError::HotReloadOff);
        }
        let started = euc_kernel::Stopwatch::start();
        let loaded = open(path)?;
        let load_us = started.elapsed().as_micros() as u64;
        self.swap_to(loaded, world, load_us)
    }

    fn swap_to(
        &mut self,
        new: LoadedPlugin,
        world: &mut World,
        load_us: u64,
    ) -> Result<PluginReport, ScriptError> {
        let started = euc_kernel::Stopwatch::start();
        let snap = world.snapshot_ron().map_err(snapshot_err)?;
        self.capture(&snap);
        let old = self.plugin.take();
        if let Some(old) = &old {
            let _ = old.try_unregister(world);
        }
        // Everything the old code put in the world drops here, while its library is loaded.
        *world = self.fresh_world();
        let policy = self.settings.migration_policy;
        let outcome = register(&*new, world).and_then(|()| {
            let (migrated, migrations) = migrate_snapshot(world, &snap, policy)?;
            let (restored, dropped) = world.restore_ron_known(&migrated).map_err(snapshot_err)?;
            Ok((restored, dropped, migrations))
        });
        match outcome {
            Ok((restored, dropped, migrations)) => {
                let report = PluginReport {
                    name: new.name().into(),
                    version: new.version(),
                    types_restored: restored as u32,
                    types_dropped: dropped,
                    migrations,
                    entities: world.alive_count(),
                    load_us,
                    swap_us: started.elapsed().as_micros() as u64,
                };
                // The world holding the old code was replaced before `register`.
                if let Some(old) = old {
                    old.unload();
                }
                self.set_plugin(new, ModuleKind::Native);
                Ok(report)
            }
            Err(err) => {
                *world = self.fresh_world();
                new.unload();
                if let Some(old) = old {
                    if let Err(rollback) = register(&*old, world) {
                        // The old plugin cannot come back. What its second `register` added
                        // drops here, before its library unloads, and no plugin runs.
                        *world = self.fresh_world();
                        old.unload();
                        self.native = None;
                        self.loaded_version = None;
                        world.restore_ron_known(&snap).map_err(snapshot_err)?;
                        return Err(ScriptError::Load(format!(
                            "{err}; and the plugin that was running could not be put back, \
                             so none runs now: {rollback}"
                        )));
                    }
                    self.plugin = Some(old);
                }
                world.restore_ron_known(&snap).map_err(snapshot_err)?;
                Err(err)
            }
        }
    }

    /// Unregisters and unloads the running plugin. The world is rebuilt from the host's
    /// world setup with the snapshot of the components that are still registered.
    pub fn unload_plugin(&mut self, world: &mut World) -> Result<(), ScriptError> {
        if self.plugin.is_none() {
            return Ok(());
        }
        // Snapshot before the plugin is taken: an error here leaves it running and loaded.
        let snap = world.snapshot_ron().map_err(snapshot_err)?;
        let Some(old) = self.plugin.take() else {
            return Ok(());
        };
        let _ = old.try_unregister(world);
        *world = self.fresh_world();
        old.unload();
        self.native = None;
        self.loaded_version = None;
        world.restore_ron_known(&snap).map_err(snapshot_err)?;
        Ok(())
    }
}
