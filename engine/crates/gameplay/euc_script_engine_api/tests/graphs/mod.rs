//! Graphs compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graphs and generate the code again.

#[rustfmt::skip]
pub mod clock;
#[rustfmt::skip]
pub mod damage;
#[rustfmt::skip]
pub mod wind;

/// Adds every graph here to the host's bindings.
pub fn add_all(bindings: &mut euc_script::HostBindings<euc_ecs::World>) {
    bindings.add_compiled(clock::GRAPH);
    bindings.add_compiled(damage::GRAPH);
    bindings.add_compiled(wind::GRAPH);
}
