//! `euc_procgen_nodes_offline`: the heavy nodes that run only in tools and on the cook farm
//! (erosion, later city layout). A game client or server never links this crate, so a graph
//! that uses one of its nodes is `OfflineOnly` and the graph compiler rejects it at runtime.
//!
//! The node batches arrive with their work packages (PROC-06 onward). Until then
//! [`register`] adds nothing; hosts call it already so they need no change when nodes land.

#![forbid(unsafe_code)]

use euc_procgen::{NodeRegistry, ProcError};

/// Adds every offline node to `registry`. Call it once, after `euc_procgen`'s own nodes.
pub fn register(_registry: &mut NodeRegistry) -> Result<(), ProcError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_adds_no_nodes_yet() {
        let mut registry = NodeRegistry::default();
        register(&mut registry).expect("registers");
        assert_eq!(registry.schemas().count(), 0);
    }
}
