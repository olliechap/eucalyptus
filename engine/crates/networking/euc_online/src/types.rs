//! The SDK's types (the online services spec's Public API sketch) and their conversions to and
//! from the wire. Converting to the wire never fails; converting from it checks every id
//! length, enum value, address and required field, and returns [`OnlineError::BadReply`].

use std::net::SocketAddr;

use euc_transport::{ConnectToken, ConnectTokenPublic, Key};

use crate::social::{
    BlockedAccount, InviteRecord, PartyMembership, Presence, PresenceState, SocialExport,
};
use crate::{wire, OnlineError};

pub use euc_asset_db::AssetId;

/// An account: an opaque 128-bit id the account service mints at random. It holds nothing
/// personal and means nothing: no timestamp, region or sequence (so not a UUIDv7), and its only
/// order is the one that makes it a map key. It never enters telemetry, which joins on an id of
/// its own, and it is not the transport `ClientId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountId(pub u128);

/// Telemetry's pseudonym for an account (TELE-13): random, never 0, the same at every login,
/// destroyed with the account, and never derived from the [`AccountId`]. The online SDK never
/// sends it anywhere; the code that owns both clients hands it to telemetry, whose consent gate
/// decides whether it is used. `Debug` does not print it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TelemetryId(pub u64);

impl std::fmt::Debug for TelemetryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TelemetryId(..)")
    }
}

/// A party.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PartyId(pub u128);

/// A matchmaking ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TicketId(pub u128);

/// A session: the same guid as anti-cheat's `MatchId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u128);

/// A game mode, as the game numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModeId(pub u32);

/// A fleet region, by the name `online.fleet_regions` lists ("eu-west").
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RegionId(pub String);

/// A fleet resource class ("standard-150").
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceClass(pub String);

/// The SHA-256 of the server image packaging published.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImageDigest(pub [u8; 32]);

/// A voice channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VoiceChannelId(pub u64);

/// The `LoginRequest.platform` names a service knows. A known platform a build or run has off
/// refuses sign-in (`Unauthenticated`); any other name is `InvalidArgument`.
pub const PLATFORMS: &[&str] = &["dev", "steam", "psn", "xbox", "epic"];

/// A platform sign-in token for [`crate::OnlineClient::login`]. Its bytes are never logged:
/// `Debug` shows only the platform.
#[derive(Clone, PartialEq, Eq)]
pub struct PlatformToken {
    /// "dev", "steam", ...
    pub platform: String,
    pub token: Vec<u8>,
}

impl std::fmt::Debug for PlatformToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlatformToken")
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

/// What a party asks the matchmaker for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchRequest {
    pub party: PartyId,
    pub mode: ModeId,
    /// Preference order; empty means every region under the RTT cap.
    pub regions: Vec<RegionId>,
    pub crossplay: bool,
    /// How the client reaches its server (ONLN-31).
    pub transport: PlayTransport,
}

/// How a client reaches its server (ONLN-31). A browser cannot send UDP: it plays through the
/// WebTransport gateway beside the server (TRAN-35, TRAN-43).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PlayTransport {
    /// UDP to the allocation's `endpoint`.
    #[default]
    Udp,
    /// WebTransport to the allocation's `web_gateway`.
    WebTransport,
}

/// The longest `ServerAllocation::web_gateway` URL a reply may carry.
pub const WEB_GATEWAY_URL_MAX: usize = 512;

/// Whether `url` is a gateway URL an allocation may carry: `https://`, printable ASCII, no
/// spaces, at most [`WEB_GATEWAY_URL_MAX`] bytes, and a host after the scheme.
pub fn valid_web_gateway(url: &str) -> bool {
    url.len() <= WEB_GATEWAY_URL_MAX
        && url
            .strip_prefix("https://")
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
        && url.bytes().all(|b| b.is_ascii_graphic())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TicketState {
    Queued,
    Proposed,
    Accepted,
    Allocated,
    Failed,
    Cancelled,
}

/// OpenSkill's μ and σ for one mode, and how many matches made them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkillRating {
    pub mu: f64,
    pub sigma: f64,
    pub matches: u32,
}

impl Default for SkillRating {
    /// OpenSkill's starting rating: μ 25, σ 25/3.
    fn default() -> Self {
        Self {
            mu: 25.0,
            sigma: 25.0 / 3.0,
            matches: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatchTicket {
    pub id: TicketId,
    pub request: MatchRequest,
    pub state: TicketState,
    /// Unix seconds.
    pub queued_at_s: u64,
    pub rating: SkillRating,
}

/// Where to connect for an accepted match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerAllocation {
    pub region: RegionId,
    pub endpoint: SocketAddr,
    pub token: ConnectToken,
    pub resource_class: ResourceClass,
    /// The server image packaging published.
    pub image: ImageDigest,
    /// The server's WebTransport gateway (an https URL), for a WebTransport request only
    /// (ONLN-31). It never carries certificate hashes: a deployed gateway uses the web PKI.
    pub web_gateway: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: SessionId,
    pub mode: ModeId,
    pub region: RegionId,
    /// 60, or 128 only when `player_cap` ≤ 48 until P7.
    pub tick_hz: u16,
    pub player_cap: u16,
    pub players: Vec<AccountId>,
}

/// A platform identity linked to an account. `Debug` shows the platform, not the account on it.
#[derive(Clone, PartialEq, Eq)]
pub struct PlatformLink {
    pub platform: String,
    pub platform_account: String,
}

impl std::fmt::Debug for PlatformLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlatformLink")
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SanctionKind {
    RankedBan,
    Ban,
    VoiceMute,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sanction {
    pub kind: SanctionKind,
    /// Unix seconds; `None` is permanent.
    pub until_s: Option<u64>,
    pub reason: String,
}

/// A player's profile. Profile settings are opaque versioned bytes beside it
/// ([`ProfileBytes`]), owned by player-settings; machine settings are not stored here. `Debug`
/// shows the account and counts, never the name or the platform accounts, so a game that logs
/// a profile logs nothing personal.
#[derive(Clone, PartialEq)]
pub struct PlayerProfile {
    pub account: AccountId,
    pub name: String,
    pub platforms: Vec<PlatformLink>,
    pub ratings: Vec<(ModeId, SkillRating)>,
    pub sanctions: Vec<Sanction>,
}

impl std::fmt::Debug for PlayerProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlayerProfile")
            .field("account", &self.account)
            .field("platforms", &self.platforms)
            .field("ratings", &self.ratings.len())
            .field("sanctions", &self.sanctions.len())
            .finish_non_exhaustive()
    }
}

/// The most profile bytes an account stores: player-settings' roaming document. The SDK
/// refuses a larger write before sending it, and the service refuses it again
/// (`ResourceExhausted`).
pub const PROFILE_BYTES_MAX: usize = 64 * 1024;

/// An account's profile bytes as stored: player-settings' roaming document, which the service
/// never reads. `Debug` shows the length, not the bytes.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProfileBytes {
    pub data: Vec<u8>,
    /// Assigned by the service: 0 means nothing stored, the first write gives 1, and each write
    /// adds 1. A write names the revision it read.
    pub revision: u64,
    /// The service's Unix time of the write, in milliseconds; for display and support only.
    /// Merging uses the stamps inside the document.
    pub stamp_ms: u64,
}

impl std::fmt::Debug for ProfileBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProfileBytes")
            .field("data", &format_args!("<{} bytes>", self.data.len()))
            .field("revision", &self.revision)
            .field("stamp_ms", &self.stamp_ms)
            .finish()
    }
}

/// Everything the account service stores for an account, as one export (the online services
/// spec, "Account export"). Ledger entries, inventory snapshots and voice metadata join it when
/// those stores exist (ONLN-09). `Debug` prints neither the profile's personal fields nor the
/// telemetry id.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountExport {
    pub profile: PlayerProfile,
    pub profile_bytes: ProfileBytes,
    pub telemetry_id: Option<TelemetryId>,
    /// Block list, party membership, presence and live invites (ONLN-03).
    pub social: SocialExport,
    /// The account's data residency region, as login returns it; empty for none (ONLN-13).
    pub residency_region: String,
    /// The caller's party's live private session, if it has one (ONLN-04).
    pub session: Option<SessionRecord>,
}

/// A private session as an account export holds it (ONLN-04). `Debug` prints the number of
/// players, never their ids.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub id: SessionId,
    pub mode: ModeId,
    pub region: RegionId,
    /// The party members given a join token.
    pub players: Vec<AccountId>,
}

impl std::fmt::Debug for SessionRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionRecord")
            .field("mode", &self.mode)
            .field("region", &self.region)
            .field("players", &self.players.len())
            .finish_non_exhaustive()
    }
}

impl From<&Session> for SessionRecord {
    fn from(s: &Session) -> Self {
        Self {
            id: s.id,
            mode: s.mode,
            region: s.region.clone(),
            players: s.players.clone(),
        }
    }
}

impl From<&SessionRecord> for wire::SessionRecord {
    fn from(s: &SessionRecord) -> Self {
        Self {
            id: id128_to_wire(s.id.0),
            mode: s.mode.0,
            region: s.region.0.clone(),
            players: s.players.iter().map(|a| id128_to_wire(a.0)).collect(),
        }
    }
}

impl TryFrom<wire::SessionRecord> for SessionRecord {
    type Error = OnlineError;
    fn try_from(w: wire::SessionRecord) -> Result<Self, OnlineError> {
        Ok(Self {
            id: SessionId(id128_from_wire(&w.id, "session id")?),
            mode: ModeId(w.mode),
            region: RegionId(w.region),
            players: w
                .players
                .iter()
                .map(|p| Ok(AccountId(id128_from_wire(p, "account")?)))
                .collect::<Result<_, OnlineError>>()?,
        })
    }
}

/// A party member, as its party sees it. `Debug` prints the account, never the name.
#[derive(Clone, PartialEq, Eq)]
pub struct PartyMember {
    pub account: AccountId,
    pub name: String,
    /// Unix seconds.
    pub joined_at_s: u64,
}

impl std::fmt::Debug for PartyMember {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartyMember")
            .field("account", &self.account)
            .field("joined_at_s", &self.joined_at_s)
            .finish_non_exhaustive()
    }
}

/// A party (ONLN-03): its leader, its members in join order, its cap, and a counter the
/// service bumps at every change of members or leader, for cheap change detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Party {
    pub id: PartyId,
    pub leader: AccountId,
    pub members: Vec<PartyMember>,
    pub cap: u32,
    pub revision: u64,
}

/// A live invite to a party. `Debug` prints the ids, never the inviter's name.
#[derive(Clone, PartialEq, Eq)]
pub struct PartyInvite {
    pub party: PartyId,
    pub inviter: AccountId,
    pub inviter_name: String,
    /// Unix seconds.
    pub expires_at_s: u64,
}

impl std::fmt::Debug for PartyInvite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartyInvite")
            .field("party", &self.party)
            .field("inviter", &self.inviter)
            .field("expires_at_s", &self.expires_at_s)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoiceKind {
    Party,
    Proximity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VoiceChannel {
    pub id: VoiceChannelId,
    pub kind: VoiceKind,
    /// 8.
    pub speakers_cap: u8,
}

/// One 20 ms Opus packet from one speaker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceFrame {
    pub speaker: u64,
    pub seq: u32,
    pub opus: Vec<u8>,
}

/// What the fleet gives a dedicated server at allocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchConfig {
    pub session: Session,
    pub tick_hz: u16,
    pub map: AssetId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Placement {
    pub account: AccountId,
    pub team: u32,
    pub place: u32,
}

/// A match result, signed by the dedicated server's key for its build. The client never
/// submits one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchResult {
    pub session: SessionId,
    pub placements: Vec<Placement>,
    pub schema_hash: u64,
    pub signature: Vec<u8>,
}

/// One append-only ledger entry. The same idempotency key appends once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerEntry {
    pub account: AccountId,
    pub currency: u32,
    pub delta: i64,
    pub reason: String,
    pub idempotency_key: Vec<u8>,
    pub schema_hash: u64,
}

// ---- conversions ----

fn bad(what: impl Into<String>) -> OnlineError {
    OnlineError::BadReply(what.into())
}

#[doc(hidden)]
pub fn id128_to_wire(id: u128) -> Vec<u8> {
    id.to_le_bytes().to_vec()
}

#[doc(hidden)]
pub fn id128_from_wire(bytes: &[u8], what: &str) -> Result<u128, OnlineError> {
    let bytes: [u8; 16] = bytes
        .try_into()
        .map_err(|_| bad(format!("{what} is {} bytes, not 16", bytes.len())))?;
    Ok(u128::from_le_bytes(bytes))
}

fn array<const N: usize>(bytes: &[u8], what: &str) -> Result<[u8; N], OnlineError> {
    bytes
        .try_into()
        .map_err(|_| bad(format!("{what} is {} bytes, not {N}", bytes.len())))
}

fn u16_from(value: u32, what: &str) -> Result<u16, OnlineError> {
    u16::try_from(value).map_err(|_| bad(format!("{what} {value} is over 65535")))
}

fn required<T>(value: Option<T>, what: &str) -> Result<T, OnlineError> {
    value.ok_or_else(|| bad(format!("{what} is missing")))
}

impl From<&MatchRequest> for wire::MatchRequest {
    fn from(r: &MatchRequest) -> Self {
        Self {
            party: id128_to_wire(r.party.0),
            mode: r.mode.0,
            regions: r.regions.iter().map(|r| r.0.clone()).collect(),
            crossplay: r.crossplay,
            transport: wire::PlayTransport::from(r.transport) as i32,
        }
    }
}

impl From<PlayTransport> for wire::PlayTransport {
    fn from(t: PlayTransport) -> Self {
        match t {
            PlayTransport::Udp => Self::Udp,
            PlayTransport::WebTransport => Self::WebTransport,
        }
    }
}

/// A wire transport value: an unknown one is refused, never read as UDP.
pub fn play_transport(value: i32) -> Result<PlayTransport, OnlineError> {
    match wire::PlayTransport::try_from(value) {
        Ok(wire::PlayTransport::Udp) => Ok(PlayTransport::Udp),
        Ok(wire::PlayTransport::WebTransport) => Ok(PlayTransport::WebTransport),
        Err(_) => Err(bad(crate::session::UNKNOWN_TRANSPORT)),
    }
}

impl TryFrom<wire::MatchRequest> for MatchRequest {
    type Error = OnlineError;
    fn try_from(w: wire::MatchRequest) -> Result<Self, OnlineError> {
        Ok(Self {
            party: PartyId(id128_from_wire(&w.party, "party")?),
            mode: ModeId(w.mode),
            regions: w.regions.into_iter().map(RegionId).collect(),
            crossplay: w.crossplay,
            transport: play_transport(w.transport)?,
        })
    }
}

impl From<TicketState> for wire::TicketState {
    fn from(s: TicketState) -> Self {
        match s {
            TicketState::Queued => Self::Queued,
            TicketState::Proposed => Self::Proposed,
            TicketState::Accepted => Self::Accepted,
            TicketState::Allocated => Self::Allocated,
            TicketState::Failed => Self::Failed,
            TicketState::Cancelled => Self::Cancelled,
        }
    }
}

fn ticket_state(value: i32) -> Result<TicketState, OnlineError> {
    Ok(
        match wire::TicketState::try_from(value).map_err(|_| bad("unknown ticket state"))? {
            wire::TicketState::Queued => TicketState::Queued,
            wire::TicketState::Proposed => TicketState::Proposed,
            wire::TicketState::Accepted => TicketState::Accepted,
            wire::TicketState::Allocated => TicketState::Allocated,
            wire::TicketState::Failed => TicketState::Failed,
            wire::TicketState::Cancelled => TicketState::Cancelled,
            wire::TicketState::Unspecified => return Err(bad("ticket state is unset")),
        },
    )
}

impl From<SkillRating> for wire::SkillRating {
    fn from(r: SkillRating) -> Self {
        Self {
            mu: r.mu,
            sigma: r.sigma,
            matches: r.matches,
        }
    }
}

impl TryFrom<wire::SkillRating> for SkillRating {
    type Error = OnlineError;
    fn try_from(w: wire::SkillRating) -> Result<Self, OnlineError> {
        if !w.mu.is_finite() || !w.sigma.is_finite() || w.sigma < 0.0 {
            return Err(bad("rating is not finite, or σ is negative"));
        }
        Ok(Self {
            mu: w.mu,
            sigma: w.sigma,
            matches: w.matches,
        })
    }
}

impl From<&MatchTicket> for wire::MatchTicket {
    fn from(t: &MatchTicket) -> Self {
        Self {
            id: id128_to_wire(t.id.0),
            request: Some((&t.request).into()),
            state: wire::TicketState::from(t.state) as i32,
            queued_at_s: t.queued_at_s,
            rating: Some(t.rating.into()),
        }
    }
}

impl TryFrom<wire::MatchTicket> for MatchTicket {
    type Error = OnlineError;
    fn try_from(w: wire::MatchTicket) -> Result<Self, OnlineError> {
        Ok(Self {
            id: TicketId(id128_from_wire(&w.id, "ticket id")?),
            request: required(w.request, "ticket request")?.try_into()?,
            state: ticket_state(w.state)?,
            queued_at_s: w.queued_at_s,
            rating: required(w.rating, "ticket rating")?.try_into()?,
        })
    }
}

impl From<&ConnectToken> for wire::ConnectToken {
    fn from(t: &ConnectToken) -> Self {
        let p = &t.public;
        Self {
            protocol_id: p.protocol_id,
            created: p.created,
            expires: p.expires,
            nonce: p.nonce.to_vec(),
            server_addrs: p.server_addrs.iter().map(|a| a.to_string()).collect(),
            timeout_s: u32::from(p.timeout_s),
            client_to_server_key: p.client_to_server_key.0.to_vec(),
            server_to_client_key: p.server_to_client_key.0.to_vec(),
            private_sealed: t.private_sealed.to_vec(),
        }
    }
}

fn addr(text: &str, what: &str) -> Result<SocketAddr, OnlineError> {
    text.parse()
        .map_err(|_| bad(format!("{what} `{text}` is not ip:port")))
}

impl TryFrom<wire::ConnectToken> for ConnectToken {
    type Error = OnlineError;
    fn try_from(w: wire::ConnectToken) -> Result<Self, OnlineError> {
        if w.server_addrs.is_empty() || w.server_addrs.len() > 32 {
            return Err(bad("a connect token names 1 to 32 server addresses"));
        }
        Ok(Self {
            public: ConnectTokenPublic {
                protocol_id: w.protocol_id,
                created: w.created,
                expires: w.expires,
                nonce: array(&w.nonce, "token nonce")?,
                server_addrs: w
                    .server_addrs
                    .iter()
                    .map(|a| addr(a, "token server address"))
                    .collect::<Result<_, _>>()?,
                timeout_s: u16_from(w.timeout_s, "token timeout")?,
                client_to_server_key: Key(array(&w.client_to_server_key, "token key")?),
                server_to_client_key: Key(array(&w.server_to_client_key, "token key")?),
            },
            private_sealed: Box::new(array(&w.private_sealed, "sealed token")?),
        })
    }
}

impl From<&ServerAllocation> for wire::ServerAllocation {
    fn from(a: &ServerAllocation) -> Self {
        Self {
            region: a.region.0.clone(),
            endpoint: a.endpoint.to_string(),
            token: Some((&a.token).into()),
            resource_class: a.resource_class.0.clone(),
            image: a.image.0.to_vec(),
            web_gateway: a.web_gateway.clone(),
        }
    }
}

impl TryFrom<wire::ServerAllocation> for ServerAllocation {
    type Error = OnlineError;
    fn try_from(w: wire::ServerAllocation) -> Result<Self, OnlineError> {
        Ok(Self {
            region: RegionId(w.region),
            endpoint: addr(&w.endpoint, "allocation endpoint")?,
            token: required(w.token, "allocation token")?.try_into()?,
            resource_class: ResourceClass(w.resource_class),
            image: ImageDigest(array(&w.image, "image digest")?),
            web_gateway: match w.web_gateway {
                Some(url) if valid_web_gateway(&url) => Some(url),
                Some(_) => return Err(bad("allocation web gateway is not an https URL")),
                None => None,
            },
        })
    }
}

impl From<&Session> for wire::Session {
    fn from(s: &Session) -> Self {
        Self {
            id: id128_to_wire(s.id.0),
            mode: s.mode.0,
            region: s.region.0.clone(),
            tick_hz: u32::from(s.tick_hz),
            player_cap: u32::from(s.player_cap),
            players: s.players.iter().map(|a| id128_to_wire(a.0)).collect(),
        }
    }
}

impl TryFrom<wire::Session> for Session {
    type Error = OnlineError;
    fn try_from(w: wire::Session) -> Result<Self, OnlineError> {
        Ok(Self {
            id: SessionId(id128_from_wire(&w.id, "session id")?),
            mode: ModeId(w.mode),
            region: RegionId(w.region),
            tick_hz: u16_from(w.tick_hz, "tick rate")?,
            player_cap: u16_from(w.player_cap, "player cap")?,
            players: w
                .players
                .iter()
                .map(|p| Ok(AccountId(id128_from_wire(p, "account")?)))
                .collect::<Result<_, OnlineError>>()?,
        })
    }
}

impl From<SanctionKind> for wire::SanctionKind {
    fn from(k: SanctionKind) -> Self {
        match k {
            SanctionKind::RankedBan => Self::RankedBan,
            SanctionKind::Ban => Self::Ban,
            SanctionKind::VoiceMute => Self::VoiceMute,
        }
    }
}

impl From<&PlayerProfile> for wire::PlayerProfile {
    fn from(p: &PlayerProfile) -> Self {
        Self {
            account: id128_to_wire(p.account.0),
            name: p.name.clone(),
            platforms: p
                .platforms
                .iter()
                .map(|l| wire::PlatformLink {
                    platform: l.platform.clone(),
                    platform_account: l.platform_account.clone(),
                })
                .collect(),
            ratings: p
                .ratings
                .iter()
                .map(|(mode, rating)| wire::ModeRating {
                    mode: mode.0,
                    rating: Some((*rating).into()),
                })
                .collect(),
            sanctions: p
                .sanctions
                .iter()
                .map(|s| wire::Sanction {
                    kind: wire::SanctionKind::from(s.kind) as i32,
                    until_s: s.until_s.unwrap_or(0),
                    reason: s.reason.clone(),
                })
                .collect(),
        }
    }
}

impl TryFrom<wire::PlayerProfile> for PlayerProfile {
    type Error = OnlineError;
    fn try_from(w: wire::PlayerProfile) -> Result<Self, OnlineError> {
        Ok(Self {
            account: AccountId(id128_from_wire(&w.account, "account")?),
            name: w.name,
            platforms: w
                .platforms
                .into_iter()
                .map(|l| PlatformLink {
                    platform: l.platform,
                    platform_account: l.platform_account,
                })
                .collect(),
            ratings: w
                .ratings
                .into_iter()
                .map(|r| Ok((ModeId(r.mode), required(r.rating, "rating")?.try_into()?)))
                .collect::<Result<_, OnlineError>>()?,
            sanctions: w
                .sanctions
                .into_iter()
                .map(|s| {
                    let kind = match wire::SanctionKind::try_from(s.kind)
                        .map_err(|_| bad("unknown sanction kind"))?
                    {
                        wire::SanctionKind::RankedBan => SanctionKind::RankedBan,
                        wire::SanctionKind::Ban => SanctionKind::Ban,
                        wire::SanctionKind::VoiceMute => SanctionKind::VoiceMute,
                        wire::SanctionKind::Unspecified => {
                            return Err(bad("sanction kind is unset"));
                        }
                    };
                    Ok(Sanction {
                        kind,
                        until_s: (s.until_s != 0).then_some(s.until_s),
                        reason: s.reason,
                    })
                })
                .collect::<Result<_, OnlineError>>()?,
        })
    }
}

impl From<VoiceChannel> for wire::VoiceChannel {
    fn from(c: VoiceChannel) -> Self {
        Self {
            id: c.id.0,
            kind: match c.kind {
                VoiceKind::Party => wire::VoiceKind::Party,
                VoiceKind::Proximity => wire::VoiceKind::Proximity,
            } as i32,
            speakers_cap: u32::from(c.speakers_cap),
        }
    }
}

impl TryFrom<wire::VoiceChannel> for VoiceChannel {
    type Error = OnlineError;
    fn try_from(w: wire::VoiceChannel) -> Result<Self, OnlineError> {
        Ok(Self {
            id: VoiceChannelId(w.id),
            kind: match wire::VoiceKind::try_from(w.kind).map_err(|_| bad("unknown voice kind"))? {
                wire::VoiceKind::Party => VoiceKind::Party,
                wire::VoiceKind::Proximity => VoiceKind::Proximity,
                wire::VoiceKind::Unspecified => return Err(bad("voice kind is unset")),
            },
            speakers_cap: u8::try_from(w.speakers_cap)
                .map_err(|_| bad("speaker cap is over 255"))?,
        })
    }
}

impl From<&VoiceFrame> for wire::VoiceFrame {
    fn from(f: &VoiceFrame) -> Self {
        Self {
            speaker: f.speaker,
            seq: f.seq,
            opus: f.opus.clone(),
        }
    }
}

impl From<wire::VoiceFrame> for VoiceFrame {
    fn from(w: wire::VoiceFrame) -> Self {
        Self {
            speaker: w.speaker,
            seq: w.seq,
            opus: w.opus,
        }
    }
}

impl From<&MatchConfig> for wire::MatchConfig {
    fn from(c: &MatchConfig) -> Self {
        Self {
            session: Some((&c.session).into()),
            tick_hz: u32::from(c.tick_hz),
            map: id128_to_wire(c.map.0),
        }
    }
}

impl TryFrom<wire::MatchConfig> for MatchConfig {
    type Error = OnlineError;
    fn try_from(w: wire::MatchConfig) -> Result<Self, OnlineError> {
        Ok(Self {
            session: required(w.session, "match session")?.try_into()?,
            tick_hz: u16_from(w.tick_hz, "tick rate")?,
            map: AssetId(id128_from_wire(&w.map, "map")?),
        })
    }
}

impl From<&MatchResult> for wire::MatchResult {
    fn from(r: &MatchResult) -> Self {
        Self {
            session: id128_to_wire(r.session.0),
            placements: r
                .placements
                .iter()
                .map(|p| wire::Placement {
                    account: id128_to_wire(p.account.0),
                    team: p.team,
                    place: p.place,
                })
                .collect(),
            schema_hash: r.schema_hash,
            signature: r.signature.clone(),
        }
    }
}

impl TryFrom<wire::MatchResult> for MatchResult {
    type Error = OnlineError;
    fn try_from(w: wire::MatchResult) -> Result<Self, OnlineError> {
        Ok(Self {
            session: SessionId(id128_from_wire(&w.session, "session id")?),
            placements: w
                .placements
                .into_iter()
                .map(|p| {
                    Ok(Placement {
                        account: AccountId(id128_from_wire(&p.account, "account")?),
                        team: p.team,
                        place: p.place,
                    })
                })
                .collect::<Result<_, OnlineError>>()?,
            schema_hash: w.schema_hash,
            signature: w.signature,
        })
    }
}

impl From<&LedgerEntry> for wire::LedgerEntry {
    fn from(e: &LedgerEntry) -> Self {
        Self {
            account: id128_to_wire(e.account.0),
            currency: e.currency,
            delta: e.delta,
            reason: e.reason.clone(),
            idempotency_key: e.idempotency_key.clone(),
            schema_hash: e.schema_hash,
        }
    }
}

impl TryFrom<wire::LedgerEntry> for LedgerEntry {
    type Error = OnlineError;
    fn try_from(w: wire::LedgerEntry) -> Result<Self, OnlineError> {
        if w.idempotency_key.is_empty() {
            return Err(bad("a ledger entry needs an idempotency key"));
        }
        Ok(Self {
            account: AccountId(id128_from_wire(&w.account, "account")?),
            currency: w.currency,
            delta: w.delta,
            reason: w.reason,
            idempotency_key: w.idempotency_key,
            schema_hash: w.schema_hash,
        })
    }
}

impl From<&ProfileBytes> for wire::ProfileBytes {
    fn from(p: &ProfileBytes) -> Self {
        Self {
            data: p.data.clone(),
            revision: p.revision,
            stamp_ms: p.stamp_ms,
        }
    }
}

impl From<wire::ProfileBytes> for ProfileBytes {
    fn from(w: wire::ProfileBytes) -> Self {
        Self {
            data: w.data,
            revision: w.revision,
            stamp_ms: w.stamp_ms,
        }
    }
}

/// The longest residency region id.
pub const MAX_RESIDENCY_REGION_LEN: usize = 16;

/// Whether `region` is a residency region id: 1 to [`MAX_RESIDENCY_REGION_LEN`] characters of
/// `[a-z0-9-]`, starting with a letter or digit.
///
/// Telemetry owns this format (`euc_telemetry::valid_region`). This copy lets the services check
/// a region without a telemetry edge. `residency_region_rule_matches_telemetry` in
/// `euc_online_svc` compares the two.
pub fn valid_residency_region(region: &str) -> bool {
    let b = region.as_bytes();
    (1..=MAX_RESIDENCY_REGION_LEN).contains(&b.len())
        && b[0] != b'-'
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// A wire telemetry id: 0 means none was issued, which never fails a login.
pub(crate) fn telemetry_id_from_wire(id: u64) -> Option<TelemetryId> {
    (id != 0).then_some(TelemetryId(id))
}

impl From<&AccountExport> for wire::AccountExport {
    fn from(e: &AccountExport) -> Self {
        Self {
            profile: Some((&e.profile).into()),
            profile_bytes: Some((&e.profile_bytes).into()),
            telemetry_id: e.telemetry_id.map_or(0, |t| t.0),
            social: Some((&e.social).into()),
            residency_region: e.residency_region.clone(),
            session: e.session.as_ref().map(Into::into),
        }
    }
}

impl TryFrom<wire::AccountExport> for AccountExport {
    type Error = OnlineError;
    fn try_from(w: wire::AccountExport) -> Result<Self, OnlineError> {
        Ok(Self {
            profile: required(w.profile, "profile")?.try_into()?,
            profile_bytes: w.profile_bytes.map(Into::into).unwrap_or_default(),
            telemetry_id: telemetry_id_from_wire(w.telemetry_id),
            residency_region: w.residency_region,
            session: w.session.map(TryInto::try_into).transpose()?,
            social: w
                .social
                .map(TryInto::try_into)
                .transpose()?
                .unwrap_or_default(),
        })
    }
}

impl From<&PartyMember> for wire::PartyMember {
    fn from(m: &PartyMember) -> Self {
        Self {
            account: id128_to_wire(m.account.0),
            name: m.name.clone(),
            joined_at_s: m.joined_at_s,
        }
    }
}

impl TryFrom<wire::PartyMember> for PartyMember {
    type Error = OnlineError;
    fn try_from(w: wire::PartyMember) -> Result<Self, OnlineError> {
        Ok(Self {
            account: AccountId(id128_from_wire(&w.account, "member")?),
            name: w.name,
            joined_at_s: w.joined_at_s,
        })
    }
}

impl From<&Party> for wire::Party {
    fn from(p: &Party) -> Self {
        Self {
            id: id128_to_wire(p.id.0),
            leader: id128_to_wire(p.leader.0),
            members: p.members.iter().map(Into::into).collect(),
            cap: p.cap,
            revision: p.revision,
        }
    }
}

impl TryFrom<wire::Party> for Party {
    type Error = OnlineError;
    fn try_from(w: wire::Party) -> Result<Self, OnlineError> {
        let party = Self {
            id: PartyId(id128_from_wire(&w.id, "party")?),
            leader: AccountId(id128_from_wire(&w.leader, "leader")?),
            members: w
                .members
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, _>>()?,
            cap: w.cap,
            revision: w.revision,
        };
        if !party.members.iter().any(|m| m.account == party.leader) {
            return Err(bad("the party's leader is not a member"));
        }
        Ok(party)
    }
}

impl From<&PartyInvite> for wire::PartyInvite {
    fn from(i: &PartyInvite) -> Self {
        Self {
            party: id128_to_wire(i.party.0),
            inviter: id128_to_wire(i.inviter.0),
            inviter_name: i.inviter_name.clone(),
            expires_at_s: i.expires_at_s,
        }
    }
}

impl TryFrom<wire::PartyInvite> for PartyInvite {
    type Error = OnlineError;
    fn try_from(w: wire::PartyInvite) -> Result<Self, OnlineError> {
        Ok(Self {
            party: PartyId(id128_from_wire(&w.party, "party")?),
            inviter: AccountId(id128_from_wire(&w.inviter, "inviter")?),
            inviter_name: w.inviter_name,
            expires_at_s: w.expires_at_s,
        })
    }
}

impl From<Presence> for wire::Presence {
    fn from(p: Presence) -> Self {
        Self {
            state: match p.state {
                PresenceState::Offline => wire::PresenceState::Offline,
                PresenceState::Online => wire::PresenceState::Online,
                PresenceState::InMatch => wire::PresenceState::InMatch,
            } as i32,
            joinable: p.joinable,
            mode: p.mode.map_or(0, |m| m.0),
        }
    }
}

/// A presence state the reader does not know, `UNSPECIFIED` among them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownPresenceState;

impl Presence {
    /// A presence as sent, offline with a mode included: `UNSPECIFIED` or a state this build does not know is an error
    /// (the service answers `InvalidArgument`).
    pub fn from_wire_strict(w: &wire::Presence) -> Result<Presence, UnknownPresenceState> {
        let state = match wire::PresenceState::try_from(w.state) {
            Ok(wire::PresenceState::Offline) => PresenceState::Offline,
            Ok(wire::PresenceState::Online) => PresenceState::Online,
            Ok(wire::PresenceState::InMatch) => PresenceState::InMatch,
            _ => return Err(UnknownPresenceState),
        };
        Ok(Presence {
            state,
            joinable: w.joinable,
            mode: (w.mode != 0).then_some(ModeId(w.mode)),
        })
    }

    /// A presence the service sent: `UNSPECIFIED` or a state this build does not know reads as
    /// [`Presence::OFFLINE`], so an older client never fails on a newer service's state. A
    /// known state is read as sent (the service already sends every offline reply as
    /// [`Presence::OFFLINE`], which the contract suite checks).
    pub fn from_wire(w: &wire::Presence) -> Presence {
        Presence::from_wire_strict(w).unwrap_or(Presence::OFFLINE)
    }
}

impl From<&BlockedAccount> for wire::BlockedAccount {
    fn from(b: &BlockedAccount) -> Self {
        Self {
            account: id128_to_wire(b.account.0),
            since_s: b.since_s,
        }
    }
}

impl TryFrom<&wire::BlockedAccount> for BlockedAccount {
    type Error = OnlineError;
    fn try_from(w: &wire::BlockedAccount) -> Result<Self, OnlineError> {
        Ok(Self {
            account: AccountId(id128_from_wire(&w.account, "blocked account")?),
            since_s: w.since_s,
        })
    }
}

impl From<&InviteRecord> for wire::InviteRecord {
    fn from(i: &InviteRecord) -> Self {
        Self {
            party: id128_to_wire(i.party.0),
            account: id128_to_wire(i.account.0),
            expires_at_s: i.expires_at_s,
        }
    }
}

impl TryFrom<&wire::InviteRecord> for InviteRecord {
    type Error = OnlineError;
    fn try_from(w: &wire::InviteRecord) -> Result<Self, OnlineError> {
        Ok(Self {
            party: PartyId(id128_from_wire(&w.party, "party")?),
            account: AccountId(id128_from_wire(&w.account, "account")?),
            expires_at_s: w.expires_at_s,
        })
    }
}

impl From<&SocialExport> for wire::SocialExport {
    fn from(e: &SocialExport) -> Self {
        Self {
            blocked: e.blocked.iter().map(Into::into).collect(),
            party: e.party.map(|p| wire::PartyMembership {
                party: id128_to_wire(p.party.0),
                joined_at_s: p.joined_at_s,
                leader: p.leader,
            }),
            presence: e.presence.map(Into::into),
            invites_sent: e.invites_sent.iter().map(Into::into).collect(),
            invites_received: e.invites_received.iter().map(Into::into).collect(),
        }
    }
}

impl TryFrom<wire::SocialExport> for SocialExport {
    type Error = OnlineError;
    fn try_from(w: wire::SocialExport) -> Result<Self, OnlineError> {
        let records = |list: &[wire::InviteRecord]| {
            list.iter()
                .map(TryInto::try_into)
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(Self {
            blocked: w
                .blocked
                .iter()
                .map(TryInto::try_into)
                .collect::<Result<_, _>>()?,
            party: w
                .party
                .map(|p| {
                    Ok::<_, OnlineError>(PartyMembership {
                        party: PartyId(id128_from_wire(&p.party, "party")?),
                        joined_at_s: p.joined_at_s,
                        leader: p.leader,
                    })
                })
                .transpose()?,
            // The export holds the presence as set, offline with a mode included.
            presence: w
                .presence
                .as_ref()
                .map(|p| Presence::from_wire_strict(p).unwrap_or(Presence::OFFLINE)),
            invites_sent: records(&w.invites_sent)?,
            invites_received: records(&w.invites_received)?,
        })
    }
}

#[cfg(test)]
mod residency_tests {
    use super::*;

    /// The same table as `euc_telemetry`'s `region_ids_are_short_lowercase_tokens`.
    #[test]
    fn residency_regions_are_short_lowercase_tokens() {
        for ok in ["eu", "us-east-1", "a", "0123456789abcdef", "a-"] {
            assert!(valid_residency_region(ok), "{ok}");
        }
        for bad in [
            "",
            "-eu",
            "EU",
            "eu west",
            "eu/../x",
            "0123456789abcdefg",
            "é",
        ] {
            assert!(!valid_residency_region(bad), "{bad}");
        }
    }
}
