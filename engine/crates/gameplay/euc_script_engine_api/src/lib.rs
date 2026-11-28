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
//! A tool crate (side `tool`, not shipped): a game links its own registration code, and the
//! engine crates it uses register into the game's registry the same way.

use euc_reflect::{ScriptApiError, TypeRegistry};
use euc_script::ApiVersion;
use euc_script_bindgen::{Bindgen, Generated};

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

/// Bindgen's files for [`engine_registry`]: schemas, the Markdown reference and the graph node
/// descriptors.
pub fn generate() -> Generated {
    let registry = engine_registry();
    Bindgen::new(&registry, ENGINE_API_VERSION)
        .with_title(ENGINE_API_TITLE)
        .generate()
}
