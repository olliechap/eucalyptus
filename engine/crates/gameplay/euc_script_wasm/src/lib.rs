//! The WASM sandbox (SCRIPT-07): runs script modules the host does not trust.
//!
//! A guest is a core WASM module that implements the WIT world `euc:game/mod`
//! (`euc_script_bindgen` writes the package) through the canonical ABI's standard names, which is
//! what `wit-bindgen` emits. [`WasmHost::load`] checks the bytes, links only the functions whose
//! capability group is in both the module's [`ModManifest`] and its [`CapabilityGrant`], and
//! [`WasmHost::tick`] calls the guest's `run-system` once per system on the fixed tick, under a
//! fuel and a memory limit. A guest that breaks a rule is stopped, its instance is dropped and
//! never entered again, and the fault policy decides whether it restarts.
//!
//! What the host relies on:
//! - **Capabilities are enforced when a module links.** A function that is not linked cannot be
//!   called, so nothing checks permission at call time. A grant covers a whole group.
//! - **Nothing a guest says is trusted.** Every guest pointer is checked for alignment, overflow
//!   and bounds against the memory's size at that moment (the crate's one checked range).
//! - **Results do not depend on the machine.** Modules are limited by fuel, never by time, and
//!   every NaN is made canonical on its way in and out. Time is reported, never acted on.
//! - **No guest code runs inside `load`.**
//!
//! Limits of this version: guest memory lives outside the ECS, so it is not in saves or rollback
//! (SCRIPT-37) and a module must not run in predicted resimulation; text and lists cannot be
//! parameters (SCRIPT-34); and it is not cleared for mods from strangers until SCRIPT-36 and a
//! week of clean nightly fuzzing. Where a panic aborts the process instead of unwinding (a
//! browser, or a game built with `panic = "abort"`), a panicking host function still ends it.
//!
//! `wasmi` runs the guests and `wasmparser` checks them first; neither appears in this crate's
//! API. Ruling: `reviews/script07-ruling.md`.

#![forbid(unsafe_code)]

pub mod abi;
mod bindings;
mod error;
mod host;
mod load;
mod manifest;
mod settings;

pub use bindings::WasmBindings;
pub use error::{WasmError, WasmFault};
pub use euc_script::wit::CapabilityGroup;
pub use host::{WasmHost, WasmModuleInfo, WasmStats, WasmTickReport};
pub use manifest::{CapabilityGrant, ModManifest, MAX_MANIFEST_BYTES, MAX_SYSTEMS};
pub use settings::{
    WasmSettings, FUEL_PER_CALL_KEY, MAX_MEMORY_MB_KEY, TRAP_LIMIT_KEY, TRAP_WINDOW_S_KEY,
};

/// The largest module the host reads, in bytes.
pub const MAX_MODULE_BYTES: usize = 8 << 20;
/// The most elements a module's one table may hold.
pub const MAX_TABLE_ELEMENTS: usize = 10_000;
/// How deep a guest's calls may nest.
pub const MAX_RECURSION: usize = 1_000;
/// The most bytes a guest's calls may keep on the value stack.
pub const MAX_VALUE_STACK_BYTES: usize = 1 << 20;
/// Fuel a host call costs, taken before the function runs.
/// A function bound for guests does small, bounded work, never work that grows with the world or
/// with an argument: every call costs the same fuel, so a costly one would escape the limit.
pub const HOST_CALL_FUEL: u64 = 500;
/// The longest error text a guest is given, in bytes.
pub const MAX_ERROR_TEXT_BYTES: usize = 1024;
