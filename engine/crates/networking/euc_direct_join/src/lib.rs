//! `euc_direct_join`: joining a server through a store, with no online services between.
//!
//! A game connection starts from a connect token, which holds the keys of the connection. Online
//! services hand those out. A server that a player hosts has none beside it, so here the server
//! makes the token itself, for a player the store vouches for:
//!
//! 1. The player picks a server from the store's list, or accepts an invite. [`DirectJoin`] asks
//!    the store for a ticket made out to that server, and sends it there over the store's own
//!    messages, which are encrypted and say who sent them.
//! 2. The server's [`JoinDesk`] looks at the request, has the store check the ticket, and waits
//!    for its last word. Then it makes a connect token with a key only this process knows, and
//!    sends it back the same way.
//! 3. The player connects with it as with any other. [`JoinDesk::admit_events`] lets the
//!    connection in and knows who it is. [`DirectJoinPlugin`] runs it in a server's frame.
//!
//! Nothing here knows a particular store: the channel is
//! [`StoreMessages`](euc_platform::joining::StoreMessages) and the check
//! [`TicketChecks`](euc_platform::joining::TicketChecks).

mod client;
mod desk;
mod plugin;
mod wire;

pub use client::{DirectJoin, JoinFailed, JoinStep};
pub use desk::{identity, DeskDesc, DeskNews, JoinDesk, Left};
pub use plugin::{DeskHandle, DirectJoinPlugin, DIRECT_JOIN_PLUGIN};
pub use wire::{Refusal, JOIN_MESSAGE_VERSION, MAX_PASSWORD_BYTES};
