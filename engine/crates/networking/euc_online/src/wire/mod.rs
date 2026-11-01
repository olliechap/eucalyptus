//! The protobuf wire types, generated from `proto/online/*.proto` by `cargo run -p xtask --
//! proto` and checked in. For `euc_online_svc` and tests: games use the crate's own types,
//! which convert to and from these.

#[allow(clippy::all, missing_docs)]
#[rustfmt::skip]
mod online;

pub use online::*;
