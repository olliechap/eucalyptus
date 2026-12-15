//! The engine's own script API (SCRIPT-22): every engine crate's `#[script_api]` items in one
//! [`TypeRegistry`], and bindgen's files for it, checked in under [`API_DIR`].
//!
//! Each adopting crate registers its own items with one `register_script_api` function;
//! [`engine_registry`] is the one place that calls them all. `tests/api.rs` keeps the
//! checked-in files fresh through [`Generated::sync`]: it fails when they are stale, naming the
//! first differing line, and `EUC_BLESS=1` (or `cargo run -p xtask -- codegen`) rewrites them.
//! Never edit those files by hand.
//!
//! Every engine function takes the ECS `World` as its one host context, so a graph host whose
//! context is the world adds the whole API with
//! `bindings.add_registry(&engine_registry(), euc_script::lend_self::<World>)`.
//!
//! The engine's own graphs (SCRIPT-24) are a graph set like a game's: `.mgraph` sources and a
//! manifest under [`GRAPHS_DIR`], compiled against the engine API with the `World` as context
//! and emitted through the cook's step runner by [`build_engine_graphs`]. The module is checked
//! in under `tests/graphs/`; `tests/graphs.rs` keeps it fresh and `cargo run -p xtask --
//! codegen` writes it again under `target/codegen/script/graphs`.
//!
//! A tool crate (side `tool`, not shipped): a game links its own registration code, and the
//! engine crates it uses register into the game's registry the same way.

use std::path::Path;

use euc_ddc::StepRunner;
use euc_ecs::World;
use euc_reflect::{ScriptApiError, TypeRegistry};
use euc_script::{lend_self, ApiVersion, HostBindings};
use euc_script_bindgen::{Bindgen, Generated, GraphBuild, GraphSet, RustGraphs, GRAPHS_MANIFEST};

/// The engine script API's version, written into the generated files.
pub const ENGINE_API_VERSION: ApiVersion = ApiVersion::new(0, 1);

/// The heading of the generated Markdown reference.
pub const ENGINE_API_TITLE: &str = "Eucalyptus engine script API";

/// Where the generated files live, relative to this crate's `Cargo.toml`.
pub const API_DIR: &str = "api";

/// A crate's `register_script_api`.
pub type RegisterFn = fn(&mut TypeRegistry) -> Result<(), ScriptApiError>;

/// Each adopting crate's registration function, in crate name order. Add a crate here when it
/// marks its first `#[script_api]` item.
pub const ADOPTERS: &[(&str, RegisterFn)] = &[
    ("euc_gameplay", euc_gameplay::register_script_api),
    ("euc_weather", euc_weather::register_script_api),
];

/// Every engine crate's script API, in one registry.
///
/// # Panics
/// When two engine crates register different items at one path or with one id: a bug in the
/// engine that the tests catch, never a run-time condition.
pub fn engine_registry() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    for (name, register) in ADOPTERS {
        if let Err(e) = register(&mut registry) {
            panic!("{name}'s script API does not register: {e}");
        }
    }
    registry
}

/// One adopting crate's script API alone, as its `register_script_api` writes it: `None` for a
/// crate that is not in [`ADOPTERS`]. A crate whose registration fails panics, as in
/// [`engine_registry`].
pub fn crate_registry(name: &str) -> Option<TypeRegistry> {
    let (name, register) = ADOPTERS.iter().find(|(n, _)| *n == name)?;
    let mut registry = TypeRegistry::new();
    if let Err(e) = register(&mut registry) {
        panic!("{name}'s script API does not register: {e}");
    }
    Some(registry)
}

/// The cvar export's file, written by `euc-cvar-export` (REFL-23).
pub const CVARS_FILE: &str = "cvars.json";

/// The merged registry's file in [`schema_files`].
pub const MERGED_REGISTRY_FILE: &str = "registry.json";

/// The schema export's files (REFL-23, reflection item 14), as `(file name, text)` in name
/// order: `<crate>.registry.json` for each adopter's registry alone, and
/// [`MERGED_REGISTRY_FILE`] for [`engine_registry`]. Each is REFL-18's
/// [`euc_reflect::SchemaExport`] document, the same bytes on every run.
pub fn schema_files() -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = ADOPTERS
        .iter()
        .filter_map(|(name, _)| {
            let registry = crate_registry(name)?;
            Some((
                format!("{name}.registry.json"),
                registry.schema_export().to_json(),
            ))
        })
        .collect();
    files.push((
        MERGED_REGISTRY_FILE.to_string(),
        engine_registry().schema_export().to_json(),
    ));
    files.sort();
    files
}

/// Writes `files` under `dir`, making it first; a file already holding the bytes is left alone.
pub fn write_files(dir: &Path, files: &[(String, String)]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, text) in files {
        let path = dir.join(name);
        if std::fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
            std::fs::write(&path, text)?;
        }
    }
    Ok(())
}

/// Bindgen's files for [`engine_registry`]: schemas, the Markdown reference and the graph node
/// descriptors.
pub fn generate() -> Generated {
    let registry = engine_registry();
    Bindgen::new(&registry, ENGINE_API_VERSION)
        .with_title(ENGINE_API_TITLE)
        .generate()
}

/// Where the engine's own graph set lives, relative to this crate's `Cargo.toml`.
pub const GRAPHS_DIR: &str = "graphs";

/// The engine's own graph set: its manifest under [`GRAPHS_DIR`].
pub fn engine_graph_set() -> Result<GraphSet, String> {
    GraphSet::load(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(GRAPHS_DIR)
            .join(GRAPHS_MANIFEST),
    )
}

/// Bindings with the whole engine API for a host whose context is the `World`.
///
/// # Panics
/// When the engine registry has an item the bindings refuse: a bug the tests catch.
pub fn engine_bindings() -> HostBindings<World> {
    let mut bindings = HostBindings::new(ENGINE_API_VERSION);
    let refused = bindings.add_registry(&engine_registry(), lend_self::<World>);
    assert!(
        refused.is_empty(),
        "engine script API items refused: {refused:?}"
    );
    bindings
}

/// The engine set's [`RustGraphs`]: the manifest's, with every engine function callable
/// directly. Weather's functions are in a private module, re-exported at their pinned paths, so
/// each is called at its script path.
pub fn engine_rust_graphs(set: &GraphSet, registry: &TypeRegistry) -> RustGraphs {
    let mut graphs = set.rust_graphs().with_registry(registry);
    for info in registry.functions() {
        let path = info.path();
        if path.starts_with("euc_weather::") && !set.manifest().rust_paths.contains_key(&path) {
            graphs = graphs.with_rust_path(&path, &path);
        }
    }
    graphs
}

/// Compiles and emits the engine's own graphs through `runner`.
pub fn build_engine_graphs(runner: &StepRunner) -> Result<GraphBuild, String> {
    let set = engine_graph_set()?;
    let registry = engine_registry();
    set.build(
        engine_rust_graphs(&set, &registry),
        engine_bindings().api(),
        runner,
    )
}
