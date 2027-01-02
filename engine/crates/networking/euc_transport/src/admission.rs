//! Who a connection is, and the check that lets it into the game.
//!
//! Transport proves that a connection holds a token the server's key sealed. Whoever minted the
//! token put in its `user_data` who the player is; [`Admission`] runs a server's own reading of it
//! on each poll's events before the game sees them. Online services (`euc_online`'s `JoinGate`)
//! and a server that lets a store's players in by itself (`euc_direct_join`) share it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use crate::{Connection, ConnectionId, DisconnectReason, Endpoint, TransportEvents};

/// Who a player is, whichever way they joined. Bans and a game's own records go by this.
///
/// Its text form, such as `steam:1234` or `account:` and 32 hex digits, is for a
/// file a server's operator keeps. `Debug` never shows the number, which is personal: it stays
/// out of logs at info level and above and out of telemetry.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum PlayerIdentity {
    /// An account of the game's own online services.
    Account(u128),
    /// A Steam account.
    Steam(u64),
    /// A player of the stand-in for a store: tests and a developer's own runs.
    Local(u64),
}

impl fmt::Debug for PlayerIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PlayerIdentity::Account(_) => "Account(..)",
            PlayerIdentity::Steam(_) => "Steam(..)",
            PlayerIdentity::Local(_) => "Local(..)",
        })
    }
}

impl fmt::Display for PlayerIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayerIdentity::Account(id) => write!(f, "account:{id:032x}"),
            PlayerIdentity::Steam(id) => write!(f, "steam:{id}"),
            PlayerIdentity::Local(id) => write!(f, "local:{id}"),
        }
    }
}

/// The text names no player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("this names no player; write steam:<number>, or account:<32 hex digits>")]
pub struct BadPlayerIdentity;

impl FromStr for PlayerIdentity {
    type Err = BadPlayerIdentity;

    fn from_str(text: &str) -> Result<Self, BadPlayerIdentity> {
        let (kind, id) = text.split_once(':').ok_or(BadPlayerIdentity)?;
        let number = || id.parse().map_err(|_| BadPlayerIdentity);
        match kind {
            "account" if id.len() == 32 => u128::from_str_radix(id, 16)
                .map(PlayerIdentity::Account)
                .map_err(|_| BadPlayerIdentity),
            "steam" => number().map(PlayerIdentity::Steam),
            "local" => number().map(PlayerIdentity::Local),
            _ => Err(BadPlayerIdentity),
        }
    }
}

/// What [`Admission::admit`] did with one poll's events. Counts and reasons only, never who.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Admitted<R> {
    /// Connections admitted.
    pub admitted: u32,
    /// Why each refused connection was.
    pub refused: Vec<R>,
    /// Older connections closed because their player connected again.
    pub replaced: u32,
    /// Messages removed because their connection was not admitted.
    pub dropped_messages: u32,
}

/// The connections a server let in, by player. It keeps one live connection for each player, and
/// removes everything a connection it has not admitted sent before the game sees it.
#[derive(Default)]
pub struct Admission {
    admitted: BTreeMap<ConnectionId, PlayerIdentity>,
    by_player: BTreeMap<PlayerIdentity, ConnectionId>,
    /// Admitted connections closed here, whose disconnect the game still sees.
    closing: BTreeSet<ConnectionId>,
}

impl fmt::Debug for Admission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Admission")
            .field("admitted", &self.admitted.len())
            .finish_non_exhaustive()
    }
}

impl Admission {
    /// Runs on the events of one `endpoint.poll`, before the game reads them:
    ///
    /// - `open` says who each new connection is, or why not; one that is refused is disconnected
    ///   (`Closed`) and removed from `events.connected`;
    /// - a player who connects again keeps only the newest connection: the older one is
    ///   disconnected;
    /// - every message, ack and loss of a connection that is not admitted is removed;
    /// - disconnects are passed on only for connections the game saw connect, and forgotten.
    pub fn admit<R>(
        &mut self,
        endpoint: &mut Endpoint,
        events: &mut TransportEvents,
        mut open: impl FnMut(&Connection) -> Result<PlayerIdentity, R>,
    ) -> Admitted<R> {
        let mut report = Admitted {
            admitted: 0,
            refused: Vec::new(),
            replaced: 0,
            dropped_messages: 0,
        };
        let mut connected = Vec::with_capacity(events.connected.len());
        for &id in &events.connected {
            let Some(conn) = endpoint.connection(id) else {
                continue;
            };
            match open(conn) {
                Ok(player) => {
                    if let Some(old) = self.by_player.insert(player, id)
                        && old != id
                    {
                        self.admitted.remove(&old);
                        // The game hears of `old`'s disconnect only if it saw `old` connect:
                        // one admitted earlier in this poll never reaches it (ONLN-23).
                        if !connected.contains(&old) {
                            self.closing.insert(old);
                        }
                        endpoint.disconnect(old, DisconnectReason::Closed);
                        connected.retain(|c| *c != old);
                        report.replaced += 1;
                    }
                    self.admitted.insert(id, player);
                    connected.push(id);
                    report.admitted += 1;
                }
                Err(reason) => {
                    endpoint.disconnect(id, DisconnectReason::Closed);
                    report.refused.push(reason);
                }
            }
        }
        events.connected = connected;

        let before = events.messages.len();
        events
            .messages
            .retain(|m| self.admitted.contains_key(&m.connection));
        report.dropped_messages = (before - events.messages.len()) as u32;
        events.acked.retain(|(c, _)| self.admitted.contains_key(c));
        events.lost.retain(|(c, _)| self.admitted.contains_key(c));

        let (admitted, by_player, closing) =
            (&mut self.admitted, &mut self.by_player, &mut self.closing);
        events.disconnected.retain(|(id, _)| {
            if let Some(player) = admitted.remove(id) {
                if by_player.get(&player) == Some(id) {
                    by_player.remove(&player);
                }
                true
            } else {
                closing.remove(id)
            }
        });
        report
    }

    /// Closes `player`'s connection, if they have one. The game sees the disconnect.
    pub fn close(&mut self, endpoint: &mut Endpoint, player: PlayerIdentity) -> bool {
        let Some(id) = self.by_player.remove(&player) else {
            return false;
        };
        self.admitted.remove(&id);
        self.closing.insert(id);
        endpoint.disconnect(id, DisconnectReason::Closed);
        true
    }

    /// Who an admitted connection is.
    pub fn player(&self, connection: ConnectionId) -> Option<PlayerIdentity> {
        self.admitted.get(&connection).copied()
    }

    /// The connection of an admitted player.
    pub fn connection(&self, player: PlayerIdentity) -> Option<ConnectionId> {
        self.by_player.get(&player).copied()
    }

    /// Every admitted connection that is live, with who it is.
    pub fn players(&self) -> impl Iterator<Item = (ConnectionId, PlayerIdentity)> + '_ {
        self.admitted.iter().map(|(c, p)| (*c, *p))
    }

    /// Connections admitted and still live.
    pub fn len(&self) -> usize {
        self.admitted.len()
    }

    pub fn is_empty(&self) -> bool {
        self.admitted.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_reads_back_from_a_ban_file_and_stays_out_of_logs() {
        for player in [
            PlayerIdentity::Account(0xabc),
            PlayerIdentity::Steam(1234),
            PlayerIdentity::Local(7),
        ] {
            assert_eq!(player.to_string().parse(), Ok(player));
        }
        assert!(!format!("{:?}", PlayerIdentity::Steam(987654)).contains("987654"));
        for bad in ["", "steam:", "steam:x", "account:12", "xbox:1", "1234"] {
            assert!(bad.parse::<PlayerIdentity>().is_err(), "{bad}");
        }
    }
}
