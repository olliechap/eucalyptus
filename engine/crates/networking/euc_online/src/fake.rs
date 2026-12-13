//! [`FakeOnline`]: the services in process, for tests. No sockets and no threads: a call is
//! answered when it starts, and its reply is handed out after a set number of polls.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use web_time::Instant;

use euc_transport::{ClientId, Key};
use prost::Message;

use crate::client::{CallId, CallPoll, Method, OnlineTransport, StatusCode, REPLY_LINGER};
use crate::join::{JoinKey, JOIN_KEY_ID};
use crate::session::{
    MintConfig, MintLimits, SessionError, SessionHost, NO_WEB_GATEWAY, UNKNOWN_TRANSPORT,
};
use crate::social::{Social, SocialError, BAD_ID, BAD_PRESENCE};
use crate::types::{id128_from_wire, id128_to_wire};
use crate::{
    wire, AccountId, ImageDigest, MatchRequest, MatchTicket, ModeId, OnlineError, PartyId,
    PlatformLink, PlayTransport, PlayerProfile, Presence, ProfileBytes, Region, RegionId,
    RegionTable, ResourceClass, ServerAllocation, SessionId, SessionRecord, SkillRating, TicketId,
    TicketState, PLATFORMS, PROFILE_BYTES_MAX,
};

/// What the fake's matchmaker and fleet hand out.
#[derive(Clone, Debug)]
pub struct FakeConfig {
    /// The game's protocol id, minted into connect tokens.
    pub protocol_id: u64,
    /// The server-shared key the dedicated server opens connect tokens with.
    pub token_key: Key,
    /// The one dedicated server every allocation names.
    pub server_addr: SocketAddr,
    /// The one server's fleet region, when `regions` is empty.
    pub region: RegionId,
    /// The fleet's regions and their beacons (ONLN-15). Not empty: the first is the default
    /// and replaces `region`. Empty: `ListRegions` lists none and only `region` is accepted.
    pub regions: Vec<Region>,
    pub resource_class: ResourceClass,
    pub image: ImageDigest,
    /// Unix seconds the fake's clock reads: tickets' queue times and tokens' creation.
    pub now_s: u64,
    /// How long a connect token lives (`online.token_ttl_s`).
    pub token_lifetime_s: u64,
    /// The connection timeout minted into tokens.
    pub token_timeout_s: u16,
    /// The residency region new accounts get, empty for none (ONLN-13). Never the fleet
    /// `region` above.
    pub residency_region: String,
    /// The master join key join tokens are derived from (ONLN-04). A test opens a token with
    /// `join_key.session_key(session)`, as the server hosting it would.
    pub join_key: JoinKey,
    /// The mint limits ([`FakeOnline::set_mint_limits`] applies a change).
    pub mint: MintConfig,
    /// Each region's WebTransport gateway URL, as a fleet records its servers' gateway sidecars
    /// (ONLN-31). A WebTransport request in a region with none is `FailedPrecondition`.
    pub web_gateways: BTreeMap<RegionId, String>,
}

impl FakeConfig {
    /// A fake for `protocol_id` whose allocations name `server_addr`, opened with `token_key`.
    pub fn new(protocol_id: u64, token_key: Key, server_addr: SocketAddr) -> Self {
        Self {
            protocol_id,
            token_key,
            server_addr,
            region: RegionId("local".into()),
            regions: Vec::new(),
            resource_class: ResourceClass("standard".into()),
            image: ImageDigest([0; 32]),
            now_s: 1_700_000_000,
            token_lifetime_s: 30,
            token_timeout_s: 10,
            residency_region: String::new(),
            join_key: JoinKey::from_bytes(
                JOIN_KEY_ID,
                blake3::derive_key("euc_online fake join key", &token_key.0),
            ),
            mint: MintConfig::default(),
            web_gateways: BTreeMap::new(),
        }
    }

    /// What a mint names, from this configuration.
    fn host(&self) -> SessionHost {
        let host = SessionHost::new(
            self.protocol_id,
            self.token_key,
            self.join_key.clone(),
            self.server_addr,
            self.region.clone(),
            self.token_lifetime_s,
            self.token_timeout_s,
        );
        match RegionTable::new(self.regions.clone()) {
            Ok(regions) => host.with_regions(regions),
            Err(_) => host,
        }
    }
}

/// The online services, faked in process: dev login, parties, a queue the test matches by hand,
/// and allocations with real connect tokens that a loopback `euc_transport` server accepts. It
/// reads and writes the same wire messages a service does, so the client's encoding is tested
/// against an independent decoder.
///
/// It enforces none of the service's per-account budgets (ONLN-16's reads, ONLN-17's writes
/// and exports): a test against it can make calls the service would refuse with
/// `ResourceExhausted`, such as a third `ExportAccount` within the hour.
pub struct FakeOnline {
    config: FakeConfig,
    calls: BTreeMap<CallId, FakeCall>,
    next_call: u64,
    latency_polls: u32,
    held: BTreeSet<Method>,
    log: Vec<Method>,
    cancelled: usize,
    accounts: BTreeMap<Vec<u8>, AccountId>,
    stored: BTreeMap<AccountId, FakeAccount>,
    auth: BTreeMap<Vec<u8>, AccountId>,
    social: Social,
    tickets: BTreeMap<TicketId, (AccountId, MatchTicket)>,
    next_id: u64,
    next_client: u64,
    limits: MintLimits,
}

/// What the fake stores for an account.
struct FakeAccount {
    identity: Vec<u8>,
    name: String,
    telemetry_id: u64,
    residency_region: String,
    bytes: ProfileBytes,
}

/// A call in flight: polls left before its reply arrives (`u32::MAX` never), the reply, and its
/// deadline.
struct FakeCall {
    polls: u32,
    reply: Result<Vec<u8>, OnlineError>,
    deadline: Instant,
}

impl FakeCall {
    /// Whether the reply has arrived. It can only arrive while the call is kept, so by its
    /// deadline: `start` and `poll` reap first.
    fn arrived(&self) -> bool {
        self.polls == 0
    }

    /// Whether the transport still keeps the call at `now`.
    fn kept_at(&self, now: Instant) -> bool {
        if self.arrived() {
            now < self.deadline + REPLY_LINGER
        } else {
            now < self.deadline
        }
    }
}

impl FakeOnline {
    pub fn new(config: FakeConfig) -> Self {
        Self {
            calls: BTreeMap::new(),
            next_call: 1,
            latency_polls: 0,
            held: BTreeSet::new(),
            log: Vec::new(),
            cancelled: 0,
            accounts: BTreeMap::new(),
            stored: BTreeMap::new(),
            auth: BTreeMap::new(),
            social: Social::default(),
            tickets: BTreeMap::new(),
            next_id: 1,
            next_client: 1,
            limits: MintLimits::new(config.mint),
            config,
        }
    }

    /// Sets the mint limits, with fresh buckets.
    pub fn set_mint_limits(&mut self, mint: MintConfig) {
        self.config.mint = mint;
        self.limits = MintLimits::new(mint);
    }

    /// Mints through the one mint function, with the next client id, for a client over
    /// `transport` in `region`: a WebTransport client gets the region's gateway, and a region
    /// with none refuses it before anything is minted (ONLN-31).
    fn mint(
        &mut self,
        account: AccountId,
        session: SessionId,
        region: &RegionId,
        transport: PlayTransport,
    ) -> Result<ServerAllocation, OnlineError> {
        let web_gateway = match transport {
            PlayTransport::Udp => None,
            PlayTransport::WebTransport => Some(
                self.config
                    .web_gateways
                    .get(region)
                    .cloned()
                    .ok_or_else(|| status(StatusCode::FailedPrecondition, NO_WEB_GATEWAY))?,
            ),
        };
        // The connection id is per allocation, never the account: the join token is what tells
        // a server which account a connection is.
        let client = ClientId(self.next_client);
        let host = self.config.host();
        let token = self
            .limits
            .mint(&host, account, session, client, self.config.now_s * 1000)
            .map_err(session_status)?;
        self.next_client += 1;
        Ok(ServerAllocation {
            region: host.region.clone(),
            endpoint: host.server,
            token,
            resource_class: self.config.resource_class.clone(),
            image: self.config.image,
            web_gateway,
        })
    }

    pub fn config_mut(&mut self) -> &mut FakeConfig {
        &mut self.config
    }

    /// Replies arrive on the `polls + 1`th poll; before that, polls are pending.
    pub fn set_latency_polls(&mut self, polls: u32) {
        self.latency_polls = polls;
    }

    /// Calls to `method` are never answered, so they time out.
    pub fn hold(&mut self, method: Method) {
        self.held.insert(method);
    }

    /// Every call started, in order.
    pub fn log(&self) -> &[Method] {
        &self.log
    }

    /// Calls in flight.
    pub fn in_flight(&self) -> usize {
        self.calls.len()
    }

    /// Forgets, as of `now`, every call with no reply by its deadline, and every reply left
    /// unpolled [`REPLY_LINGER`] past its deadline, as a real transport does whether or not
    /// anyone polls. `start` and `poll` do this against the clock.
    pub fn reap(&mut self, now: Instant) {
        self.calls.retain(|_, call| call.kept_at(now));
    }

    fn reap_now(&mut self) {
        // The fake keeps real time for call deadlines, off the fixed tick.
        #[allow(clippy::disallowed_methods)]
        let now = Instant::now();
        self.reap(now);
    }

    /// Calls the client cancelled while they were in flight.
    pub fn cancelled(&self) -> usize {
        self.cancelled
    }

    /// The matcher: proposes every queued ticket. Returns how many.
    pub fn propose_all(&mut self) -> usize {
        let mut n = 0;
        for (_, ticket) in self.tickets.values_mut() {
            if ticket.state == TicketState::Queued {
                ticket.state = TicketState::Proposed;
                n += 1;
            }
        }
        n
    }

    /// A ticket's state, as the service holds it.
    pub fn ticket(&self, id: TicketId) -> Option<&MatchTicket> {
        self.tickets.get(&id).map(|(_, t)| t)
    }

    /// Serves one call: decodes the request, applies it, and encodes the reply.
    fn serve(
        &mut self,
        method: Method,
        auth: Option<&[u8]>,
        request: &[u8],
    ) -> Result<Vec<u8>, OnlineError> {
        let caller = match (method.needs_login(), auth) {
            (false, _) => None,
            (true, Some(token)) => Some(
                *self
                    .auth
                    .get(token)
                    .ok_or_else(|| status(StatusCode::Unauthenticated, "unknown auth token"))?,
            ),
            (true, None) => {
                return Err(status(StatusCode::Unauthenticated, "no auth token"));
            }
        };
        let invalid =
            |err: prost::DecodeError| status(StatusCode::InvalidArgument, err.to_string());
        Ok(match method {
            Method::Login => {
                let request = wire::LoginRequest::decode(request).map_err(invalid)?;
                if !PLATFORMS.contains(&request.platform.as_str()) {
                    return Err(status(StatusCode::InvalidArgument, "unknown platform"));
                }
                if request.platform != "dev" {
                    // A known platform the fake has off, as a service build without it.
                    return Err(status(StatusCode::Unauthenticated, "sign-in refused"));
                }
                // Keyless (no tag is checked): a dev token's name is the identity, or the
                // whole token when it is not a dev sign-in token.
                let identity = dev_token_name(&request.token)
                    .map(<[u8]>::to_vec)
                    .unwrap_or_else(|| request.token.clone());
                if identity.is_empty() {
                    return Err(status(StatusCode::Unauthenticated, "sign-in refused"));
                }
                let account = match self.accounts.get(&identity) {
                    Some(account) => *account,
                    None => {
                        let account = AccountId(self.fresh_id());
                        let name = match dev_token_name(&request.token) {
                            Some(name) => String::from_utf8_lossy(name).into_owned(),
                            None => format!("dev-{:x}", account.0),
                        };
                        let telemetry_id = self.fresh_id() as u64;
                        self.accounts.insert(identity.clone(), account);
                        self.stored.insert(
                            account,
                            FakeAccount {
                                identity,
                                name,
                                telemetry_id,
                                residency_region: self.config.residency_region.clone(),
                                bytes: ProfileBytes::default(),
                            },
                        );
                        account
                    }
                };
                let auth_token = self.fresh_id().to_le_bytes().to_vec();
                self.auth.insert(auth_token.clone(), account);
                wire::LoginResponse {
                    profile: Some((&self.profile(account)).into()),
                    auth_token,
                    telemetry_id: self.stored[&account].telemetry_id,
                    residency_region: self.stored[&account].residency_region.clone(),
                }
                .encode_to_vec()
            }
            Method::GetProfile => {
                wire::GetProfileRequest::decode(request).map_err(invalid)?;
                wire::GetProfileResponse {
                    profile: Some((&self.profile(caller.expect("needs login"))).into()),
                }
                .encode_to_vec()
            }
            Method::GetProfileBytes => {
                wire::GetProfileBytesRequest::decode(request).map_err(invalid)?;
                let stored = &self.stored[&caller.expect("needs login")];
                wire::GetProfileBytesResponse {
                    profile_bytes: Some((&stored.bytes).into()),
                }
                .encode_to_vec()
            }
            Method::PutProfileBytes => {
                let request = wire::PutProfileBytesRequest::decode(request).map_err(invalid)?;
                if request.data.len() > PROFILE_BYTES_MAX {
                    return Err(status(
                        StatusCode::ResourceExhausted,
                        "profile bytes over the cap",
                    ));
                }
                let now_ms = self.config.now_s * 1000;
                let stored = self
                    .stored
                    .get_mut(&caller.expect("needs login"))
                    .expect("a live account");
                if stored.bytes.revision != request.expected_revision {
                    return Err(status(StatusCode::Aborted, "stale revision"));
                }
                stored.bytes = ProfileBytes {
                    data: request.data,
                    revision: stored.bytes.revision + 1,
                    stamp_ms: now_ms,
                };
                wire::PutProfileBytesResponse {
                    profile_bytes: Some(wire::ProfileBytes {
                        data: Vec::new(),
                        revision: stored.bytes.revision,
                        stamp_ms: stored.bytes.stamp_ms,
                    }),
                }
                .encode_to_vec()
            }
            Method::ExportAccount => {
                wire::ExportAccountRequest::decode(request).map_err(invalid)?;
                let account = caller.expect("needs login");
                let stored = &self.stored[&account];
                wire::AccountExport {
                    profile: Some((&self.profile(account)).into()),
                    profile_bytes: Some((&stored.bytes).into()),
                    telemetry_id: stored.telemetry_id,
                    social: Some((&self.social.export(account, self.config.now_s)).into()),
                    residency_region: stored.residency_region.clone(),
                    session: self
                        .social
                        .session_export(account, self.config.now_s)
                        .map(|s| (&SessionRecord::from(&s)).into()),
                }
                .encode_to_vec()
            }
            Method::DeleteAccount => {
                let request = wire::DeleteAccountRequest::decode(request).map_err(invalid)?;
                let account = caller.expect("needs login");
                if request.confirm_account != id128_to_wire(account.0) {
                    return Err(status(
                        StatusCode::InvalidArgument,
                        "confirm_account is not the caller's account",
                    ));
                }
                if let Some(stored) = self.stored.remove(&account) {
                    self.accounts.remove(&stored.identity);
                }
                self.auth.retain(|_, a| *a != account);
                self.social.remove_account(account);
                wire::DeleteAccountResponse {}.encode_to_vec()
            }
            Method::CreateParty => {
                wire::CreatePartyRequest::decode(request).map_err(invalid)?;
                let id = PartyId(self.fresh_id());
                let party = self
                    .social
                    .create_party(caller.expect("needs login"), id, self.config.now_s)
                    .map_err(social)?;
                wire::CreatePartyResponse {
                    party: id128_to_wire(party.id.0),
                }
                .encode_to_vec()
            }
            Method::GetParty => {
                wire::GetPartyRequest::decode(request).map_err(invalid)?;
                let party = self
                    .social
                    .party(caller.expect("needs login"), self.config.now_s)
                    .map_err(social)?;
                wire::GetPartyResponse {
                    party: Some((&party.with_names(|a| self.name(a))).into()),
                }
                .encode_to_vec()
            }
            Method::InviteToParty => {
                let request = wire::InviteToPartyRequest::decode(request).map_err(invalid)?;
                let invitee = AccountId(id_arg(&request.account, "account")?);
                let exists = self.stored.contains_key(&invitee);
                self.social
                    .invite(
                        caller.expect("needs login"),
                        invitee,
                        exists,
                        self.config.now_s,
                    )
                    .map_err(social)?;
                wire::InviteToPartyResponse {}.encode_to_vec()
            }
            Method::ListInvites => {
                wire::ListInvitesRequest::decode(request).map_err(invalid)?;
                let invites = self
                    .social
                    .invites(caller.expect("needs login"), self.config.now_s);
                wire::ListInvitesResponse {
                    invites: invites
                        .iter()
                        .map(|i| (&i.with_name(|a| self.name(a))).into())
                        .collect(),
                }
                .encode_to_vec()
            }
            Method::AcceptInvite => {
                let request = wire::AcceptInviteRequest::decode(request).map_err(invalid)?;
                let party = PartyId(id_arg(&request.party, "party")?);
                let view = self
                    .social
                    .accept(caller.expect("needs login"), party, self.config.now_s)
                    .map_err(social)?;
                wire::AcceptInviteResponse {
                    party: Some((&view.with_names(|a| self.name(a))).into()),
                }
                .encode_to_vec()
            }
            Method::DeclineInvite => {
                let request = wire::DeclineInviteRequest::decode(request).map_err(invalid)?;
                let party = PartyId(id_arg(&request.party, "party")?);
                self.social
                    .decline(caller.expect("needs login"), party, self.config.now_s);
                wire::DeclineInviteResponse {}.encode_to_vec()
            }
            Method::LeaveParty => {
                wire::LeavePartyRequest::decode(request).map_err(invalid)?;
                self.social
                    .leave(caller.expect("needs login"), self.config.now_s);
                wire::LeavePartyResponse {}.encode_to_vec()
            }
            Method::KickMember => {
                let request = wire::KickMemberRequest::decode(request).map_err(invalid)?;
                let member = AccountId(id_arg(&request.account, "account")?);
                self.social
                    .kick(caller.expect("needs login"), member, self.config.now_s)
                    .map_err(social)?;
                wire::KickMemberResponse {}.encode_to_vec()
            }
            Method::SetPresence => {
                let request = wire::SetPresenceRequest::decode(request).map_err(invalid)?;
                let presence = request
                    .presence
                    .as_ref()
                    .and_then(|p| Presence::from_wire_strict(p).ok())
                    .ok_or_else(|| status(StatusCode::InvalidArgument, BAD_PRESENCE))?;
                let expires_at_s = self.social.set_presence(
                    caller.expect("needs login"),
                    presence,
                    self.config.now_s,
                );
                wire::SetPresenceResponse { expires_at_s }.encode_to_vec()
            }
            Method::GetPresence => {
                let request = wire::GetPresenceRequest::decode(request).map_err(invalid)?;
                let accounts = request
                    .accounts
                    .iter()
                    .map(|a| id_arg(a, "account").map(AccountId))
                    .collect::<Result<Vec<_>, _>>()?;
                let presence = self
                    .social
                    .presence(caller.expect("needs login"), &accounts, self.config.now_s)
                    .map_err(social)?;
                wire::GetPresenceResponse {
                    presences: accounts
                        .iter()
                        .zip(presence)
                        .map(|(a, p)| wire::AccountPresence {
                            account: id128_to_wire(a.0),
                            presence: Some(p.into()),
                        })
                        .collect(),
                }
                .encode_to_vec()
            }
            Method::Block => {
                let request = wire::BlockRequest::decode(request).map_err(invalid)?;
                let account = AccountId(id_arg(&request.account, "account")?);
                self.social
                    .block(caller.expect("needs login"), account, self.config.now_s)
                    .map_err(social)?;
                wire::BlockResponse {}.encode_to_vec()
            }
            Method::Unblock => {
                let request = wire::UnblockRequest::decode(request).map_err(invalid)?;
                let account = AccountId(id_arg(&request.account, "account")?);
                self.social
                    .unblock(caller.expect("needs login"), account, self.config.now_s);
                wire::UnblockResponse {}.encode_to_vec()
            }
            Method::ListBlocked => {
                wire::ListBlockedRequest::decode(request).map_err(invalid)?;
                wire::ListBlockedResponse {
                    blocked: self
                        .social
                        .blocked(caller.expect("needs login"), self.config.now_s)
                        .iter()
                        .map(Into::into)
                        .collect(),
                }
                .encode_to_vec()
            }
            Method::Queue => {
                let request = wire::MatchRequest::decode(request).map_err(invalid)?;
                crate::types::play_transport(request.transport)
                    .map_err(|_| status(StatusCode::InvalidArgument, UNKNOWN_TRANSPORT))?;
                let request: MatchRequest = request.try_into().map_err(|err: OnlineError| {
                    status(StatusCode::InvalidArgument, err.to_string())
                })?;
                let caller = caller.expect("needs login");
                if self.social.leader(request.party) != Some(caller) {
                    return Err(status(
                        StatusCode::PermissionDenied,
                        "only the party's leader queues it",
                    ));
                }
                let ticket = MatchTicket {
                    id: TicketId(self.fresh_id()),
                    request,
                    state: TicketState::Queued,
                    queued_at_s: self.config.now_s,
                    rating: SkillRating::default(),
                };
                self.tickets.insert(ticket.id, (caller, ticket.clone()));
                wire::MatchTicket::from(&ticket).encode_to_vec()
            }
            Method::Accept => {
                let request = wire::AcceptRequest::decode(request).map_err(invalid)?;
                let id = TicketId(
                    id128_from_wire(&request.ticket, "ticket")
                        .map_err(|err| status(StatusCode::InvalidArgument, err.to_string()))?,
                );
                let caller = caller.expect("needs login");
                let Some((owner, ticket)) = self.tickets.get_mut(&id) else {
                    return Err(status(StatusCode::NotFound, "no such ticket"));
                };
                if *owner != caller {
                    return Err(status(StatusCode::PermissionDenied, "not your ticket"));
                }
                if ticket.state != TicketState::Proposed {
                    return Err(status(
                        StatusCode::FailedPrecondition,
                        "the ticket has no proposed match",
                    ));
                }
                let transport = ticket.request.transport;
                // A session for the match, through the one mint function (ONLN-04), in the
                // fake's default region.
                let region = self.config.host().region.clone();
                let session = SessionId(self.fresh_id());
                let allocation = self.mint(caller, session, &region, transport)?;
                if let Some((_, ticket)) = self.tickets.get_mut(&id) {
                    ticket.state = TicketState::Allocated;
                }
                wire::ServerAllocation::from(&allocation).encode_to_vec()
            }
            Method::CreatePrivateSession => {
                let request =
                    wire::CreatePrivateSessionRequest::decode(request).map_err(invalid)?;
                let region = self
                    .config
                    .host()
                    .pick_region(&request.region)
                    .map_err(session_status)?;
                let id = SessionId(self.fresh_id());
                let session = self
                    .social
                    .create_private_session(
                        caller.expect("needs login"),
                        id,
                        ModeId(request.mode),
                        region,
                        self.config.now_s,
                    )
                    .map_err(session_status)?;
                wire::CreatePrivateSessionResponse {
                    session: Some((&session).into()),
                }
                .encode_to_vec()
            }
            Method::JoinSession => {
                let request = wire::JoinSessionRequest::decode(request).map_err(invalid)?;
                let id = SessionId(id_arg(&request.session, "session")?);
                let transport = crate::types::play_transport(request.transport)
                    .map_err(|_| status(StatusCode::InvalidArgument, UNKNOWN_TRANSPORT))?;
                let caller = caller.expect("needs login");
                let session = self
                    .social
                    .joinable_session(caller, id, self.config.now_s)
                    .map_err(session_status)?;
                let mut allocation = self.mint(caller, id, &session.region, transport)?;
                allocation.region = session.region;
                self.social.add_player(caller, id);
                wire::ServerAllocation::from(&allocation).encode_to_vec()
            }
            Method::GetSession => {
                wire::GetSessionRequest::decode(request).map_err(invalid)?;
                wire::GetSessionResponse {
                    session: self
                        .social
                        .session(caller.expect("needs login"), self.config.now_s)
                        .as_ref()
                        .map(Into::into),
                }
                .encode_to_vec()
            }
            Method::ListRegions => {
                wire::ListRegionsRequest::decode(request).map_err(invalid)?;
                self.config.host().list_regions().encode_to_vec()
            }
            Method::EndSession => {
                wire::EndSessionRequest::decode(request).map_err(invalid)?;
                self.social
                    .end_session(caller.expect("needs login"), self.config.now_s)
                    .map_err(session_status)?;
                wire::EndSessionResponse {}.encode_to_vec()
            }
        })
    }

    /// An account's profile, as the service builds it.
    fn profile(&self, account: AccountId) -> PlayerProfile {
        let stored = &self.stored[&account];
        PlayerProfile {
            account,
            name: stored.name.clone(),
            platforms: vec![PlatformLink {
                platform: "dev".into(),
                platform_account: stored.name.clone(),
            }],
            ratings: Vec::new(),
            sanctions: Vec::new(),
        }
    }

    /// An account's display name; empty for one that is gone.
    fn name(&self, account: AccountId) -> String {
        self.stored
            .get(&account)
            .map(|s| s.name.clone())
            .unwrap_or_default()
    }

    /// The fake's social rules, for tests that change the party cap.
    pub fn social_mut(&mut self) -> &mut Social {
        &mut self.social
    }

    /// Moves the fake's clock: invites, presence and idle members expire by it.
    pub fn set_now_s(&mut self, now_s: u64) {
        self.config.now_s = now_s;
    }

    fn fresh_id(&mut self) -> u128 {
        let id = u128::from(self.next_id) | (0xFA4E << 64);
        self.next_id += 1;
        id
    }
}

/// The name a dev sign-in token (format v1, `euc_online::dev` with `tools`) carries, read
/// without checking its tag or expiry: the fake holds no key.
fn dev_token_name(token: &[u8]) -> Option<&[u8]> {
    let (&version, rest) = token.split_first()?;
    let (&len, rest) = rest.split_first()?;
    let len = usize::from(len);
    (version == 1 && rest.len() == len + 8 + 32).then(|| &rest[..len])
}

/// A 16-byte id from a request, or `InvalidArgument` [`BAD_ID`].
fn id_arg(bytes: &[u8], what: &str) -> Result<u128, OnlineError> {
    id128_from_wire(bytes, what).map_err(|_| status(StatusCode::InvalidArgument, BAD_ID))
}

/// The status a service answers a session rule or a mint refusal with.
fn session_status(err: SessionError) -> OnlineError {
    status(err.code(), err.message())
}

/// The status a service answers a social rule with.
fn social(err: SocialError) -> OnlineError {
    status(err.code(), err.message())
}

fn status(code: StatusCode, message: impl Into<String>) -> OnlineError {
    OnlineError::Status {
        code,
        message: message.into(),
    }
}

impl OnlineTransport for FakeOnline {
    fn start(
        &mut self,
        method: Method,
        auth: Option<&[u8]>,
        request: Vec<u8>,
        deadline: Instant,
    ) -> Result<CallId, OnlineError> {
        self.reap_now();
        let id = CallId(self.next_call);
        self.next_call += 1;
        self.log.push(method);
        let (polls, reply) = if self.held.contains(&method) {
            (u32::MAX, Err(OnlineError::Cancelled))
        } else {
            (self.latency_polls, self.serve(method, auth, &request))
        };
        self.calls.insert(
            id,
            FakeCall {
                polls,
                reply,
                deadline,
            },
        );
        Ok(id)
    }

    fn poll(&mut self, call: CallId) -> CallPoll {
        self.reap_now();
        let Some(fake) = self.calls.get_mut(&call) else {
            return CallPoll::Ready(Err(OnlineError::Cancelled));
        };
        if !fake.arrived() {
            if fake.polls != u32::MAX {
                fake.polls -= 1;
            }
            return CallPoll::Pending;
        }
        let fake = self.calls.remove(&call).expect("present");
        CallPoll::Ready(fake.reply)
    }

    fn cancel(&mut self, call: CallId) {
        if self.calls.remove(&call).is_some() {
            self.cancelled += 1;
        }
    }
}
