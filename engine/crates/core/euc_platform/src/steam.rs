//! Steam, over the library Valve ships with the Steamworks SDK: `SteamStore` while a game runs
//! (PLAT-46, the `steam` feature), a [`PlatformServices`](crate::PlatformServices), and
//! `SteamServer` for a dedicated server (PLAT-54, the `steam-server` feature). A client turns on
//! the first and a server the second, never the other's.
//!
//! **No Valve material is here.** The game's developer takes the redistributable library
//! (`steam_api64.dll`, `libsteam_api.so` or `libsteam_api.dylib`) from the SDK under their own
//! agreement with Valve and ships it beside the executable. This module opens it by its full path
//! and calls the flat C functions, declared below from public documentation:
//!
//! - Start, restart and shut down, and the rule to pump often:
//!   <https://partner.steamgames.com/doc/api/steam_api>.
//! - The flat functions, named `SteamAPI_<Interface>_<Method>`:
//!   <https://partner.steamgames.com/doc/sdk/api>.
//! - Methods, their arguments, enums and the fields of the answers:
//!   <https://partner.steamgames.com/doc/api/ISteamUserStats>,
//!   <https://partner.steamgames.com/doc/api/ISteamRemoteStorage>,
//!   <https://partner.steamgames.com/doc/api/ISteamFriends>,
//!   <https://partner.steamgames.com/doc/api/ISteamUtils>.
//!   <https://partner.steamgames.com/doc/api/ISteamUser>,
//!   <https://partner.steamgames.com/doc/api/ISteamMatchmaking>,
//!   <https://partner.steamgames.com/doc/api/ISteamMatchmakingServers>,
//!   <https://partner.steamgames.com/doc/api/ISteamGameServer>,
//!   <https://partner.steamgames.com/doc/api/ISteamNetworkingMessages>,
//!   <https://partner.steamgames.com/doc/api/steamnetworkingtypes>.
//! - `SteamAPI_InitFlat`, manual dispatch and the versioned accessors: the MIT-licensed
//!   `steamworks` crate's source, <https://docs.rs/steamworks>.
//! - Callback ids: <https://wiki.facepunch.com/steamworks/CallbackType>; 168, 1251 and the
//!   fields of `gameserveritem_t`: <https://docs.rs/steamworks-sys/0.13.0>.
//!
//! **Checked against the bindings generated from the SDK** (PLAT-51, 2026-12-26):
//! `steamworks-sys` 0.13.0, <https://docs.rs/steamworks-sys/0.13.0>, has every accessor in
//! [`SUPPORTED`] as it was before PLAT-47, the same `InitFlat` result numbers, the same score upload, and packs an answer
//! to 4 bytes on Linux. Valve says older interface versions keep working in a newer client.
//!
//! **Messages between users carry a game's keys**, so they must be encrypted and say truly who
//! sent them. Valve says of its relay "All traffic you receive is authenticated, encrypted, and
//! rate-limited", and that a player's certificate is tied to who they are
//! (<https://partner.steamgames.com/doc/features/multiplayer/steamdatagramrelay>). Its page on
//! these messages does not repeat it: a person check.
//!
//! **Unverified**, because Valve's public pages do not state it: the callback ids; the packing of
//! the answers on Windows (8 bytes) and macOS (4); that Steam's own id type is packed tighter than
//! a number, so no gap comes before it; the shape of the server list's filters; that 0 is the store overlay's "only show the page"; and
//! that the newest SDK still exports the accessors in [`SUPPORTED`]. The tests run against a fake
//! library built from the same reading. This has never run against Steam: PLAT-46 lists the
//! person checks.
//!
//! Unverified too: that Steam is content with a C++ listener whose methods do nothing
//! ([`PlatformServices::find_servers`](crate::PlatformServices::find_servers)) while the list is
//! read by asking, and the longest presence text.

// Each half leaves some of it unused.
#[cfg_attr(
    not(all(feature = "steam", feature = "steam-server")),
    allow(dead_code)
)]
mod flat;

#[cfg(feature = "steam")]
mod finding;
#[cfg(feature = "steam-server")]
mod server;
#[cfg(feature = "steam")]
mod store;

pub use flat::LIBRARY_NAME;
#[cfg(feature = "steam-server")]
pub use server::{
    run_with_app_id, AccountToken, SteamServer, SteamServerDesc, SteamServerNews, SERVER_SUPPORTED,
};
#[cfg(feature = "steam")]
pub use store::{SteamDesc, SteamStart, SteamStore, SUPPORTED};
