//! How players find each other through a store: lobbies, invites, the list of servers, and the
//! two things a server needs to let a store's player in, a message channel and a check of the
//! player's ticket (PLAT-47, PLAT-54). The calls themselves are on
//! [`PlatformServices`](crate::PlatformServices); this is what they speak of.
//!
//! Everything a store relays from another player or server (a name, a map, a tag, a lobby's data,
//! a join string) was written by a stranger. What arrives is cut to length and stripped of control
//! characters here; the game shows it as text and never runs it.

use std::fmt;
use std::net::SocketAddrV4;
use std::str::FromStr;
use std::time::Duration;

use crate::services::{ServiceError, ServiceRequest};

/// The most bytes one store message may hold ([`StoreMessages`]). Longer ones are dropped.
pub const MAX_STORE_MESSAGE: usize = 8 * 1024;
/// The longest ticket a store gives or a server takes.
pub const MAX_TICKET_BYTES: usize = 4 * 1024;
/// The most players one lobby takes, Steam's limit.
pub const MAX_LOBBY_MEMBERS: u32 = 250;
/// The most bytes of one lobby data value that the engine writes or hands over.
pub const MAX_LOBBY_VALUE: usize = 1024;
/// The most servers one search hands over.
pub const MAX_LISTED_SERVERS: usize = 5_000;
/// The longest name of another player that the engine hands over, in bytes: Steam's limit.
pub const MAX_PLAYER_NAME: usize = 128;
/// The longest server name, and the longest line that describes the game, in bytes.
pub const MAX_SERVER_NAME: usize = 63;
/// The longest map name in a listing, in bytes.
pub const MAX_SERVER_MAP: usize = 31;
/// The longest the tags of a listing may be together, with a comma between each, in bytes.
pub const MAX_SERVER_TAGS: usize = 127;

/// A player's, a server's or a lobby's id in the store. `Debug` never shows it, because a
/// player's id is personal: it stays out of logs and telemetry. Read `.0` where it is needed,
/// such as a server's ban file.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StoreId(pub u64);

impl fmt::Debug for StoreId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoreId(..)")
    }
}

/// A ticket's or a sign-in token's bytes. Whoever holds them can pass for the player, so `Debug`
/// never shows them.
#[derive(Clone, PartialEq, Eq)]
pub struct Ticket(pub Vec<u8>);

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket(..)")
    }
}

/// A server to join: its id in the store, and where its game traffic goes.
///
/// Its text form, `euc1/<id>/<address>`, is what the store shows nobody and hands to the game
/// when a friend presses "Join game"; anything that is not exactly that does not parse.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct JoinTarget {
    pub server: StoreId,
    pub address: SocketAddrV4,
}

/// Shows neither: a server at home has its owner's address.
impl fmt::Debug for JoinTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JoinTarget(..)")
    }
}

impl fmt::Display for JoinTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "euc1/{}/{}", self.server.0, self.address)
    }
}

/// The text is no [`JoinTarget`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("this is no server to join")]
pub struct BadJoinTarget;

impl FromStr for JoinTarget {
    type Err = BadJoinTarget;

    fn from_str(text: &str) -> Result<Self, BadJoinTarget> {
        let mut parts = text.split('/');
        let (Some("euc1"), Some(id), Some(address), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(BadJoinTarget);
        };
        let target = Self {
            server: StoreId(id.parse().map_err(|_| BadJoinTarget)?),
            address: address.parse().map_err(|_| BadJoinTarget)?,
        };
        // One way to write each target, and only one that can be joined.
        if target.to_string() == text && target.can_be_joined() {
            Ok(target)
        } else {
            Err(BadJoinTarget)
        }
    }
}

impl JoinTarget {
    /// Whether the address can be one server's: a port, and no broadcast or unset address.
    pub fn can_be_joined(&self) -> bool {
        let ip = self.address.ip();
        self.server.0 != 0
            && self.address.port() != 0
            && !ip.is_unspecified()
            && !ip.is_multicast()
            && !ip.is_broadcast()
    }
}

/// What the player asked to join: they accepted an invite or pressed "Join game" on a friend.
/// The player chose it in the store, and the game still asks before it leaves a match for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinAsk {
    Lobby(StoreId),
    Server(JoinTarget),
}

impl JoinAsk {
    /// What a store put on the command line when it started the game for an invite:
    /// `+connect_lobby <id>`, or a [`JoinTarget`]. Pass it `std::env::args()`.
    pub fn from_args<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> Option<Self> {
        let mut lobby_next = false;
        for arg in args {
            let arg = arg.as_ref();
            if lobby_next {
                return arg
                    .parse()
                    .ok()
                    .filter(|&id| id != 0)
                    .map(|id| JoinAsk::Lobby(StoreId(id)));
            }
            lobby_next = arg == "+connect_lobby";
            if let Ok(target) = arg.parse() {
                return Some(JoinAsk::Server(target));
            }
        }
        None
    }
}

/// Who finds a lobby.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LobbyKind {
    /// Only players who were invited.
    Private,
    /// Friends of the members too.
    Friends,
    /// Anyone, and searches find it.
    Public,
}

/// One player in a lobby.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LobbyMember {
    pub id: StoreId,
    pub name: String,
    pub is_owner: bool,
    /// The player of this game.
    pub is_player: bool,
}

/// Which public lobbies to look for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LobbyQuery {
    /// Each key's data must be exactly this.
    pub with: Vec<(String, String)>,
    /// At least this many free places.
    pub places: u32,
}

/// Why the store let the player into no lobby.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LobbyRefusal {
    #[error("the lobby is full")]
    Full,
    #[error("the lobby is gone")]
    Gone,
    #[error("the lobby does not let this player in")]
    NotAllowed,
    #[error("too many tries; wait a little")]
    TooManyTries,
    #[error("the store could not open the lobby")]
    Failed,
}

/// Where to look for servers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ServerScope {
    /// Every server that told the store it is open.
    #[default]
    Internet,
    /// The ones on the player's own network.
    LocalNetwork,
}

/// Which servers to look for ([`PlatformServices::find_servers`](crate::PlatformServices)).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerQuery {
    pub scope: ServerScope,
    /// This map only.
    pub map: Option<String>,
    /// Every one of these tags.
    pub tags: Vec<String>,
    /// None of these tags.
    pub without_tags: Vec<String>,
    /// Leave out the ones that say they are full.
    pub not_full: bool,
    /// Leave out the ones that say they are empty.
    pub not_empty: bool,
}

/// A server as the store lists it. All of it is what the server says of itself: a count of
/// players is a claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedServer {
    pub server: JoinTarget,
    pub name: String,
    pub map: String,
    pub description: String,
    pub players: u32,
    pub max_players: u32,
    /// How many of the players are bots.
    pub bots: u32,
    pub password: bool,
    pub tags: Vec<String>,
    pub ping: Duration,
}

/// What a server says of itself in the store's list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerListing {
    pub name: String,
    pub map: String,
    pub max_players: u32,
    pub bots: u32,
    /// Joining needs a password. The password itself is never listed.
    pub password: bool,
    /// Short words players filter by, such as a mode: lower-case letters, digits and `-_.`.
    pub tags: Vec<String>,
}

/// Small reliable messages between two of the store's users, such as a player and a server. The
/// store carries them encrypted and says who sent each; a store that cannot promise both must not
/// implement this, because the keys of a game connection travel over it.
pub trait StoreMessages {
    /// Sends `data` (at most [`MAX_STORE_MESSAGE`]) to `to`.
    fn send_message(&mut self, to: StoreId, data: &[u8]) -> Result<(), ServiceError>;

    /// Appends what arrived since the last call, with who sent it as the store says.
    fn take_messages(&mut self, out: &mut Vec<(StoreId, Vec<u8>)>);

    /// Nothing more is to be said to `with`: the store may forget the two were talking.
    fn end_messages(&mut self, _with: StoreId) {}
}

/// Why a store does not vouch for a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum TicketRefusal {
    #[error("the ticket is not valid")]
    Invalid,
    #[error("the ticket is for another game or server")]
    WrongPlace,
    #[error("the ticket is too old or was used before")]
    Used,
    #[error("the player has no licence for the game")]
    NoLicence,
    #[error("the player is banned from the game")]
    Banned,
    #[error("the player is signed in somewhere else")]
    SignedInElsewhere,
    /// The player took the ticket back: their game closed.
    #[error("the player took the ticket back")]
    TakenBack,
    /// The store has lost the player. It may be the store's own trouble, so it is no reason to
    /// send away a player who was let in.
    #[error("the store cannot reach the player")]
    Unreachable,
}

impl TicketRefusal {
    /// Whether this ends the stay of a player who was already let in. Trouble at the store does
    /// not.
    pub fn ends_a_stay(self) -> bool {
        self != TicketRefusal::Unreachable
    }
}

/// A store's word on one player's ticket. It comes once after [`TicketChecks::begin_ticket`],
/// and again when it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicketVerdict {
    pub player: StoreId,
    /// Who owns the game: another player when it is lent within a family. A ban covers both.
    pub owner: StoreId,
    pub result: Result<(), TicketRefusal>,
}

/// A server's side of a store's tickets.
pub trait TicketChecks {
    /// Whether the store can check tickets now.
    fn can_check(&self) -> bool;

    /// Starts the check of `player`'s ticket, and their stay. `player` is who sent it, as the
    /// store said, never an id from inside a message. The answer comes from
    /// [`Self::take_verdicts`]. An error starts nothing.
    fn begin_ticket(&mut self, player: StoreId, ticket: &[u8]) -> Result<(), TicketRefusal>;

    /// Ends a stay that [`Self::begin_ticket`] started. Called once for each.
    fn end_ticket(&mut self, player: StoreId);

    fn take_verdicts(&mut self, out: &mut Vec<TicketVerdict>);
}

/// What finding and joining adds to [`ServiceEvent`](crate::ServiceEvent).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinNews {
    /// The answer to a question for a ticket or a sign-in token. Send it to the server or
    /// service it was asked for, never log it, and keep `request` to take the ticket back.
    Ticket {
        request: ServiceRequest,
        result: Result<Ticket, ServiceError>,
    },
    /// The player is in the lobby they made or joined, or is not.
    LobbyEntered {
        request: ServiceRequest,
        result: Result<StoreId, ServiceError>,
    },
    /// The answer to a search for lobbies, nearest first.
    Lobbies {
        request: ServiceRequest,
        result: Result<Vec<StoreId>, ServiceError>,
    },
    /// A lobby's members or data changed. Read them again.
    LobbyChanged(StoreId),
    /// The lobby's owner picked the server to play on.
    LobbyServer { lobby: StoreId, server: JoinTarget },
    /// More servers the search found. `done` with the last ones, which may be none.
    Servers {
        request: ServiceRequest,
        found: Vec<ListedServer>,
        done: bool,
    },
    /// The player accepted an invite or pressed "Join game".
    JoinAsked(JoinAsk),
}

/// Text from a stranger: no control characters, at most `most` bytes, cut between characters.
pub fn clean_text(text: &str, most: usize) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| !is_hidden(*c)) {
        if out.len() + c.len_utf8() > most {
            break;
        }
        out.push(c);
    }
    out.trim().to_owned()
}

/// Control characters, and the marks that turn or hide the text around them.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Checks a listing's tag: it goes in a comma-separated list that others filter by.
fn tag(tag: &str) -> Result<&str, ServiceError> {
    let ok = tag
        .bytes()
        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.'));
    if ok && !tag.is_empty() && tag.len() <= MAX_SERVER_TAGS {
        Ok(tag)
    } else {
        Err(ServiceError::BadName(tag.into()))
    }
}

/// A listing's tags as the one line a store keeps, or why they are none: each is lower-case
/// letters, digits and `-_.`, and together they fit in [`MAX_SERVER_TAGS`].
pub fn tag_line(tags: &[String]) -> Result<String, ServiceError> {
    for t in tags {
        tag(t)?;
    }
    let line = tags.join(",");
    if line.len() > MAX_SERVER_TAGS {
        return Err(ServiceError::BadName(line));
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_join_target_reads_back_only_as_it_was_written() {
        let target = JoinTarget {
            server: StoreId(90_071_992_547_409_921),
            address: "203.0.113.5:40000".parse().unwrap(),
        };
        let text = target.to_string();
        assert_eq!(text, "euc1/90071992547409921/203.0.113.5:40000");
        assert_eq!(text.parse(), Ok(target));
        for bad in [
            "",
            "euc2/1/203.0.113.5:40000",
            "euc1/1/203.0.113.5:40000/",
            "euc1/01/203.0.113.5:40000",
            "euc1/0/203.0.113.5:40000",
            "euc1/1/203.0.113.5:0",
            "euc1/1/0.0.0.0:40000",
            "euc1/1/224.0.0.1:40000",
            "euc1/1/255.255.255.255:40000",
            "euc1/1/203.0.113.5:40000 +exec",
        ] {
            assert_eq!(bad.parse::<JoinTarget>(), Err(BadJoinTarget), "{bad}");
        }
    }

    #[test]
    fn the_command_line_says_what_to_join() {
        let lobby = Some(JoinAsk::Lobby(StoreId(7)));
        assert_eq!(JoinAsk::from_args(["game", "+connect_lobby", "7"]), lobby);
        assert_eq!(JoinAsk::from_args(["game", "+connect_lobby", "x"]), None);
        assert_eq!(JoinAsk::from_args(["game", "+connect_lobby"]), None);
        let server = JoinAsk::from_args(["game", "euc1/9/203.0.113.5:40000"]);
        assert!(matches!(server, Some(JoinAsk::Server(t)) if t.server == StoreId(9)));
        assert_eq!(JoinAsk::from_args(["game", "--windowed"]), None);
    }

    #[test]
    fn a_strangers_text_is_cut_and_stripped() {
        assert_eq!(clean_text(" a\nb\u{202e}c\u{1b}[31m ", 63), "abc[31m");
        assert_eq!(clean_text("éé", 3), "é");
    }

    #[test]
    fn an_id_stays_out_of_logs() {
        let shown = format!("{:?}", StoreId(1234567));
        assert!(!shown.contains("1234567"));
    }

    #[test]
    fn tags_are_plain_words() {
        assert_eq!(
            tag_line(&["duel".into(), "eu-1".into()]).unwrap(),
            "duel,eu-1"
        );
        assert!(tag_line(&["a,b".into()]).is_err());
        assert!(tag_line(&["Duel".into()]).is_err());
        assert!(tag_line(&vec!["abcdefgh".to_string(); 15]).is_err());
    }
}
