//! [`FakeOnline`]: the services in process, for tests. No sockets and no threads: a call is
//! answered when it starts, and its reply is handed out after a set number of polls.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::time::Instant;

use euc_transport::{ClientId, Key, TokenMinter, USER_DATA_BYTES};
use prost::Message;

use crate::client::{CallId, CallPoll, Method, OnlineTransport, StatusCode, REPLY_LINGER};
use crate::types::{id128_from_wire, id128_to_wire};
use crate::{
    wire, AccountId, ImageDigest, MatchRequest, MatchTicket, OnlineError, PartyId, PlatformLink,
    PlayerProfile, RegionId, ResourceClass, ServerAllocation, SkillRating, TicketId, TicketState,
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
    pub region: RegionId,
    pub resource_class: ResourceClass,
    pub image: ImageDigest,
    /// Unix seconds the fake's clock reads: tickets' queue times and tokens' creation.
    pub now_s: u64,
    /// How long a connect token lives (`online.token_ttl_s`).
    pub token_lifetime_s: u64,
    /// The connection timeout minted into tokens.
    pub token_timeout_s: u16,
}

impl FakeConfig {
    /// A fake for `protocol_id` whose allocations name `server_addr`, opened with `token_key`.
    pub fn new(protocol_id: u64, token_key: Key, server_addr: SocketAddr) -> Self {
        Self {
            protocol_id,
            token_key,
            server_addr,
            region: RegionId("local".into()),
            resource_class: ResourceClass("standard".into()),
            image: ImageDigest([0; 32]),
            now_s: 1_700_000_000,
            token_lifetime_s: 30,
            token_timeout_s: 10,
        }
    }
}

/// The online services, faked in process: dev login, parties, a queue the test matches by hand,
/// and allocations with real connect tokens that a loopback `euc_transport` server accepts. It
/// reads and writes the same wire messages a service does, so the client's encoding is tested
/// against an independent decoder.
pub struct FakeOnline {
    config: FakeConfig,
    calls: BTreeMap<CallId, FakeCall>,
    next_call: u64,
    latency_polls: u32,
    held: BTreeSet<Method>,
    log: Vec<Method>,
    cancelled: usize,
    accounts: BTreeMap<Vec<u8>, AccountId>,
    auth: BTreeMap<Vec<u8>, AccountId>,
    parties: BTreeMap<PartyId, AccountId>,
    tickets: BTreeMap<TicketId, (AccountId, MatchTicket)>,
    next_id: u64,
    next_client: u64,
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
            config,
            calls: BTreeMap::new(),
            next_call: 1,
            latency_polls: 0,
            held: BTreeSet::new(),
            log: Vec::new(),
            cancelled: 0,
            accounts: BTreeMap::new(),
            auth: BTreeMap::new(),
            parties: BTreeMap::new(),
            tickets: BTreeMap::new(),
            next_id: 1,
            next_client: 1,
        }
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
                if request.platform != "dev" || request.token.is_empty() {
                    return Err(status(
                        StatusCode::Unauthenticated,
                        "the fake signs in only dev tokens",
                    ));
                }
                let account = match self.accounts.get(&request.token) {
                    Some(account) => *account,
                    None => {
                        let account = AccountId(self.fresh_id());
                        self.accounts.insert(request.token, account);
                        account
                    }
                };
                let auth_token = self.fresh_id().to_le_bytes().to_vec();
                self.auth.insert(auth_token.clone(), account);
                let profile = PlayerProfile {
                    account,
                    name: format!("dev-{:x}", account.0),
                    platforms: vec![PlatformLink {
                        platform: "dev".into(),
                        platform_account: account.0.to_string(),
                    }],
                    ratings: Vec::new(),
                    sanctions: Vec::new(),
                };
                wire::LoginResponse {
                    profile: Some((&profile).into()),
                    auth_token,
                }
                .encode_to_vec()
            }
            Method::CreateParty => {
                wire::CreatePartyRequest::decode(request).map_err(invalid)?;
                let party = PartyId(self.fresh_id());
                self.parties.insert(party, caller.expect("needs login"));
                wire::CreatePartyResponse {
                    party: id128_to_wire(party.0),
                }
                .encode_to_vec()
            }
            Method::Queue => {
                let request: MatchRequest = wire::MatchRequest::decode(request)
                    .map_err(invalid)?
                    .try_into()
                    .map_err(|err: OnlineError| {
                        status(StatusCode::InvalidArgument, err.to_string())
                    })?;
                let caller = caller.expect("needs login");
                if self.parties.get(&request.party) != Some(&caller) {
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
                ticket.state = TicketState::Allocated;
                // The connection id is per allocation, never the account: ONLN-04's join token
                // is what tells a server which account a connection is.
                let client = ClientId(self.next_client);
                self.next_client += 1;
                let c = &self.config;
                let token = TokenMinter::new(c.protocol_id, c.token_key)
                    .mint_random(
                        client,
                        &[c.server_addr],
                        c.now_s,
                        c.token_lifetime_s,
                        c.token_timeout_s,
                        // The join token (ONLN-04) rides here; the fake sends none.
                        [0; USER_DATA_BYTES],
                    )
                    .map_err(|err| status(StatusCode::Internal, err.to_string()))?;
                let allocation = ServerAllocation {
                    region: c.region.clone(),
                    endpoint: c.server_addr,
                    token,
                    resource_class: c.resource_class.clone(),
                    image: c.image,
                };
                wire::ServerAllocation::from(&allocation).encode_to_vec()
            }
        })
    }

    fn fresh_id(&mut self) -> u128 {
        let id = u128::from(self.next_id) | (0xFA4E << 64);
        self.next_id += 1;
        id
    }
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
