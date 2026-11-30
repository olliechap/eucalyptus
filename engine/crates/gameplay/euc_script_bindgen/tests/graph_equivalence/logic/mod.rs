//! Graphs compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graphs and generate the code again.

#[rustfmt::skip]
pub mod logic_float_loop;
#[rustfmt::skip]
pub mod logic_int_branches;
#[rustfmt::skip]
pub mod logic_long_block;
#[rustfmt::skip]
pub mod logic_vector_loop;

/// Adds every graph here to the host's bindings.
pub fn add_all(bindings: &mut euc_script::HostBindings<crate::probe::Probe>) {
    bindings.add_compiled(logic_float_loop::GRAPH);
    bindings.add_compiled(logic_int_branches::GRAPH);
    bindings.add_compiled(logic_long_block::GRAPH);
    bindings.add_compiled(logic_vector_loop::GRAPH);
}
