//! Online data for the UI's session browser (UI-09). `euc_ui` makes no service call and knows
//! no online type: the game client asks online services and passes the answers in, through
//! these conversions, and maps a [`SessionKey`] the browser hands back to its [`SessionId`].

use euc_online::{AccountId, Party, Presence, PresenceState, Session, SessionId};
use euc_ui::{LobbyMember, MemberPresence, SessionKey, SessionRow};

/// The browser's key for a session.
pub fn session_key(id: SessionId) -> SessionKey {
    SessionKey(id.0)
}

/// The session a browser key names.
pub fn session_id(key: SessionKey) -> SessionId {
    SessionId(key.0)
}

/// A session as the browser lists it. `name` and `mode` are the game's display text for the
/// session and its mode; `ping_ms` is the region's measured round trip, when the client has
/// one. Party members already in the session are counted from `party`.
pub fn session_row(
    session: &Session,
    name: &str,
    mode: &str,
    ping_ms: Option<u32>,
    party: Option<&Party>,
) -> SessionRow {
    let in_party = |account: &AccountId| {
        party.is_some_and(|p| p.members.iter().any(|m| m.account == *account))
    };
    SessionRow {
        key: session_key(session.id),
        name: name.to_string(),
        mode: mode.to_string(),
        region: session.region.0.clone(),
        players: session.players.len().min(usize::from(u16::MAX)) as u16,
        player_cap: session.player_cap,
        ping_ms,
        party_members: session.players.iter().filter(|a| in_party(a)).count() as u16,
    }
}

/// A party as the browser's lobby shows it. `local` is this player's account, `ready` whether
/// a member passed the game's ready check, and `presence` each member's presence as the
/// service gave it (a member it gave none for reads as offline).
pub fn lobby_members(
    party: &Party,
    local: AccountId,
    ready: impl Fn(AccountId) -> bool,
    presence: impl Fn(AccountId) -> Option<Presence>,
) -> Vec<LobbyMember> {
    party
        .members
        .iter()
        .map(|m| LobbyMember {
            key: m.account.0,
            name: m.name.clone(),
            leader: m.account == party.leader,
            local: m.account == local,
            ready: ready(m.account),
            presence: match presence(m.account).map(|p| p.shown().state) {
                Some(PresenceState::Online) => MemberPresence::Online,
                Some(PresenceState::InMatch) => MemberPresence::InMatch,
                Some(PresenceState::Offline) | None => MemberPresence::Offline,
            },
        })
        .collect()
}
