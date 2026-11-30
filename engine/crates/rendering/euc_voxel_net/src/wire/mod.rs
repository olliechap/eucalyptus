//! The wire types, in a module whose path names the wire version (V7).
//!
//! An RPC's name is `module_path!()` and its type (`Rpc::NAME`), and a component's is its
//! reflected path, so every name here holds `wire::v1` and enters replication's schema hash. A
//! hand-written field codec hashes no type name of its own, so a change of the `MVED` or `MVCE`
//! encoding or of a page's layout must make a `wire::v2` module, which moves the hash and
//! refuses mixed builds at Hello instead of as `Malformed` later.

pub mod v1;
