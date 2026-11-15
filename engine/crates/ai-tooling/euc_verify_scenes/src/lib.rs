//! The verification scenes that `eucalyptus-session`'s UDP sessions and the net soak share
//! (MCP-23). Not shipped: a tool crate, so a verification scene never lives in a shipping
//! gameplay crate.
//!
//! - [`soak`]: `harness:soak`, the net soak's scene (VER-05): `euc_gameplay_net`'s harness with
//!   anti-cheat's server plugin on a dev server and the integrity plugin on every client, the
//!   players in pairs in a walled yard on a 600-tick script.

#![forbid(unsafe_code)]

pub mod soak;
