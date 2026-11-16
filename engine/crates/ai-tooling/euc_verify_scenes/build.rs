//! The build identity (MCP-23, PR 2 layering addendum L4): `xtask soak net --transport udp`
//! sets `EUC_BUILD_IDENTITY` (HEAD, and whether the tree was dirty) for both of its cargo
//! builds, and a UDP session refuses a child whose identity differs from its host's, so a stale
//! `eucalyptus-session` never produces gate evidence. Any other build has none (`unset`).
//!
//! Cost: this crate, and the crates above it, rebuild only when the variable changes, that is
//! when a gate run starts from a new commit; ordinary builds never set it and never rebuild for
//! it.

fn main() {
    println!("cargo:rerun-if-env-changed=EUC_BUILD_IDENTITY");
    println!("cargo:rerun-if-changed=build.rs");
}
