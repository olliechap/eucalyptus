//! The verification scenes, and the networked-session process runtime, that
//! `eucalyptus-session`'s UDP sessions, `euc_engine_mcp` and the net soak share (MCP-23). Not
//! shipped: a tool crate, so a verification scene never lives in a shipping gameplay crate.
//!
//! - [`soak`]: `harness:soak`, the net soak's scene (VER-05): `euc_gameplay_net`'s harness with
//!   anti-cheat's server plugin on a dev server and the integrity plugin on every client, the
//!   players in pairs in a walled yard on a 600-tick script.
//! - [`process`]: the one launcher of `eucalyptus-session` children (C4 as amended by the PR 2
//!   layering addendum, L3).
//! - [`udp`]: the host side of a networked session over UDP, and its stdin protocol (L1).

#![forbid(unsafe_code)]

mod wire;

pub mod gateway;
pub mod link;
pub mod process;
pub mod soak;
pub mod udp;
pub mod udp_client;

pub use wire::Wire;

/// This build's identity: what `xtask soak net --transport udp` set in `EUC_BUILD_IDENTITY`
/// (HEAD, and `+dirty` for a dirty tree), or `unset` for any other build (L4).
pub const BUILD_IDENTITY: &str = match option_env!("EUC_BUILD_IDENTITY") {
    Some(identity) => identity,
    None => "unset",
};
