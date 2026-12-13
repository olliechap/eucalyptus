//! [`OnlineClient`]: calls that return at once and are polled, over an [`OnlineTransport`].

use std::marker::PhantomData;
use std::task::Poll;
use std::time::Duration;
use web_time::Instant;

use prost::Message;

use crate::types::{id128_from_wire, id128_to_wire, telemetry_id_from_wire};
use crate::wiped::Wiped;
use crate::{
    wire, AccountExport, AccountId, BlockedAccount, MatchRequest, MatchTicket, ModeId, OnlineError,
    Party, PartyId, PartyInvite, PlatformToken, PlayTransport, PlayerProfile, Presence,
    ProfileBytes, Region, RegionId, ServerAllocation, Session, SessionId, TelemetryId, TicketId,
    PROFILE_BYTES_MAX,
};

/// How often an owner polls [`OnlineClient::party`] while a party screen is open.
pub const PARTY_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
/// How often a signed-in owner polls [`OnlineClient::invites`].
pub const INVITES_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
/// How often an owner polls [`OnlineClient::presence`] for the accounts on screen.
pub const PRESENCE_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);
/// How often a signed-in owner sets its presence again.
pub const PRESENCE_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// A call the SDK makes, by its gRPC path from the protos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Method {
    Login,
    GetProfile,
    GetProfileBytes,
    PutProfileBytes,
    ExportAccount,
    DeleteAccount,
    CreateParty,
    GetParty,
    InviteToParty,
    ListInvites,
    AcceptInvite,
    DeclineInvite,
    LeaveParty,
    KickMember,
    SetPresence,
    GetPresence,
    Block,
    Unblock,
    ListBlocked,
    Queue,
    Accept,
    CreatePrivateSession,
    JoinSession,
    GetSession,
    EndSession,
    ListRegions,
}

impl Method {
    /// The gRPC path, `/euc.online.v1.<Service>/<Method>`, generated from the protos.
    pub fn path(self) -> &'static str {
        match self {
            Method::Login => wire::accounts::LOGIN,
            Method::GetProfile => wire::accounts::GET_PROFILE,
            Method::GetProfileBytes => wire::accounts::GET_PROFILE_BYTES,
            Method::PutProfileBytes => wire::accounts::PUT_PROFILE_BYTES,
            Method::ExportAccount => wire::accounts::EXPORT_ACCOUNT,
            Method::DeleteAccount => wire::accounts::DELETE_ACCOUNT,
            Method::CreateParty => wire::parties::CREATE_PARTY,
            Method::GetParty => wire::parties::GET_PARTY,
            Method::InviteToParty => wire::parties::INVITE_TO_PARTY,
            Method::ListInvites => wire::parties::LIST_INVITES,
            Method::AcceptInvite => wire::parties::ACCEPT_INVITE,
            Method::DeclineInvite => wire::parties::DECLINE_INVITE,
            Method::LeaveParty => wire::parties::LEAVE_PARTY,
            Method::KickMember => wire::parties::KICK_MEMBER,
            Method::SetPresence => wire::social::SET_PRESENCE,
            Method::GetPresence => wire::social::GET_PRESENCE,
            Method::Block => wire::social::BLOCK,
            Method::Unblock => wire::social::UNBLOCK,
            Method::ListBlocked => wire::social::LIST_BLOCKED,
            Method::Queue => wire::matchmaker::QUEUE,
            Method::Accept => wire::matchmaker::ACCEPT,
            Method::CreatePrivateSession => wire::sessions::CREATE_PRIVATE_SESSION,
            Method::JoinSession => wire::sessions::JOIN_SESSION,
            Method::GetSession => wire::sessions::GET_SESSION,
            Method::EndSession => wire::sessions::END_SESSION,
            Method::ListRegions => wire::regions::LIST_REGIONS,
        }
    }

    /// Whether the call needs the auth token a login returned.
    pub fn needs_login(self) -> bool {
        self != Method::Login
    }

    /// The method's place in [`Self::ALL`]. The `match` has no wildcard, so a new method does
    /// not compile until it has a place, and `ALL` is checked against it (#302 review, note 3).
    pub const fn index(self) -> usize {
        match self {
            Method::Login => 0,
            Method::GetProfile => 1,
            Method::GetProfileBytes => 2,
            Method::PutProfileBytes => 3,
            Method::ExportAccount => 4,
            Method::DeleteAccount => 5,
            Method::CreateParty => 6,
            Method::GetParty => 7,
            Method::InviteToParty => 8,
            Method::ListInvites => 9,
            Method::AcceptInvite => 10,
            Method::DeclineInvite => 11,
            Method::LeaveParty => 12,
            Method::KickMember => 13,
            Method::SetPresence => 14,
            Method::GetPresence => 15,
            Method::Block => 16,
            Method::Unblock => 17,
            Method::ListBlocked => 18,
            Method::Queue => 19,
            Method::Accept => 20,
            Method::CreatePrivateSession => 21,
            Method::JoinSession => 22,
            Method::GetSession => 23,
            Method::EndSession => 24,
            Method::ListRegions => 25,
        }
    }

    /// Every method, for transports and fakes that route by path.
    pub const ALL: [Method; 26] = [
        Method::Login,
        Method::GetProfile,
        Method::GetProfileBytes,
        Method::PutProfileBytes,
        Method::ExportAccount,
        Method::DeleteAccount,
        Method::CreateParty,
        Method::GetParty,
        Method::InviteToParty,
        Method::ListInvites,
        Method::AcceptInvite,
        Method::DeclineInvite,
        Method::LeaveParty,
        Method::KickMember,
        Method::SetPresence,
        Method::GetPresence,
        Method::Block,
        Method::Unblock,
        Method::ListBlocked,
        Method::Queue,
        Method::Accept,
        Method::CreatePrivateSession,
        Method::JoinSession,
        Method::GetSession,
        Method::EndSession,
        Method::ListRegions,
    ];
}

impl Method {
    /// The method whose gRPC path is `path`, if any.
    pub fn from_path(path: &str) -> Option<Method> {
        Method::ALL.into_iter().find(|m| m.path() == path)
    }

    /// The per-account bucket a call is charged to (ONLN-17). The `match` has no wildcard, so a
    /// new method does not compile until it names its bucket.
    pub const fn budget(self) -> Budget {
        match self {
            Method::Login => Budget::Open,
            Method::GetProfile
            | Method::GetProfileBytes
            | Method::GetParty
            | Method::ListInvites
            | Method::GetPresence
            | Method::ListBlocked
            | Method::GetSession
            | Method::ListRegions => Budget::Read,
            Method::ExportAccount => Budget::Export,
            Method::PutProfileBytes
            | Method::DeleteAccount
            | Method::CreateParty
            | Method::InviteToParty
            | Method::AcceptInvite
            | Method::DeclineInvite
            | Method::LeaveParty
            | Method::KickMember
            | Method::SetPresence
            | Method::Block
            | Method::Unblock
            | Method::Queue
            | Method::Accept
            | Method::CreatePrivateSession
            | Method::JoinSession
            | Method::EndSession => Budget::Write,
        }
    }
}

/// The per-account bucket a call is charged to (ONLN-17): each signed-in account has one of
/// each, and running one dry refuses that class of call with `ResourceExhausted` while the
/// others still serve it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Budget {
    /// Needs no sign-in and is charged to no account (`Login`).
    Open,
    /// The read bucket ([`crate::social::READ_BURST`]).
    Read,
    /// The write bucket ([`crate::social::WRITE_BURST`]).
    Write,
    /// `ExportAccount`'s own small bucket ([`crate::social::EXPORT_BURST`]).
    Export,
}

// `ALL` lists each method at its own index, so none is listed twice or out of place.
const _: () = {
    let mut i = 0;
    while i < Method::ALL.len() {
        assert!(Method::ALL[i].index() == i);
        i += 1;
    }
};

/// gRPC status codes other than OK.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatusCode {
    Cancelled = 1,
    Unknown = 2,
    InvalidArgument = 3,
    DeadlineExceeded = 4,
    NotFound = 5,
    AlreadyExists = 6,
    PermissionDenied = 7,
    ResourceExhausted = 8,
    FailedPrecondition = 9,
    Aborted = 10,
    OutOfRange = 11,
    Unimplemented = 12,
    Internal = 13,
    Unavailable = 14,
    DataLoss = 15,
    Unauthenticated = 16,
}

impl StatusCode {
    /// The code a `grpc-status` trailer names; `None` for 0 (OK). Unknown numbers read as
    /// `Unknown`, as gRPC says.
    pub fn from_grpc(code: u32) -> Option<Self> {
        use StatusCode::*;
        Some(match code {
            0 => return None,
            1 => Cancelled,
            3 => InvalidArgument,
            4 => DeadlineExceeded,
            5 => NotFound,
            6 => AlreadyExists,
            7 => PermissionDenied,
            8 => ResourceExhausted,
            9 => FailedPrecondition,
            10 => Aborted,
            11 => OutOfRange,
            12 => Unimplemented,
            13 => Internal,
            14 => Unavailable,
            15 => DataLoss,
            16 => Unauthenticated,
            _ => Unknown,
        })
    }
}

/// One call in flight on a transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CallId(pub u64);

/// What a transport has for a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallPoll {
    /// No reply yet.
    Pending,
    /// The reply message's bytes, or why the call failed. A transport forgets the call once it
    /// has returned this.
    Ready(Result<Vec<u8>, OnlineError>),
}

/// Carries encoded request messages to the services and their replies back. It never blocks:
/// `start` queues the call, and `poll` says whether its reply has arrived.
/// [`crate::GrpcWebTransport`] implements it over gRPC-Web on `euc_tls` (ONLN-11), with its IO
/// driven from `Background` kernel jobs; [`crate::FakeOnline`] implements it in process.
pub trait OnlineTransport {
    /// Queues a call to `method` with an encoded request and, after a login, the auth token.
    /// A call with no reply by `deadline` is forgotten then, whether or not anyone polls it. A
    /// reply that arrived by `deadline` is kept until it is polled or cancelled, or until
    /// [`REPLY_LINGER`] past the deadline, so a late poll still gets it and a dropped [`Call`]
    /// holds nothing for long. A forgotten call polls as `Ready(Err(Cancelled))`. gRPC-Web
    /// sends the deadline as the `grpc-timeout` header.
    fn start(
        &mut self,
        method: Method,
        auth: Option<&[u8]>,
        request: Vec<u8>,
        deadline: Instant,
    ) -> Result<CallId, OnlineError>;
    /// The call's reply, if it has arrived. Does not block.
    fn poll(&mut self, call: CallId) -> CallPoll;
    /// Drops a call; its reply, if one comes, is discarded.
    fn cancel(&mut self, call: CallId);
}

/// How long a call may wait for its reply before it fails with [`OnlineError::Timeout`].
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long past its deadline a transport keeps a reply that arrived in time but has not been
/// polled, so an owner that stalls (a loading hitch) still gets a login or an allocation the
/// service answered.
pub const REPLY_LINGER: Duration = Duration::from_secs(10);

/// What a login leaves on the client: the auth token later calls carry (wiped when a logout,
/// a deletion, another login or the client's drop lets it go, ONLN-30), the account it is for,
/// and telemetry's pseudonym for it. `generation` counts logins and survives a logout, so a
/// reply to a call started under an older session cannot log out a newer one.
#[derive(Default)]
struct SessionState {
    auth: Option<Wiped>,
    account: Option<AccountId>,
    telemetry_id: Option<TelemetryId>,
    /// The account's residency region from the last login, exactly as received (ONLN-13).
    residency_region: Option<String>,
    generation: u64,
}

impl SessionState {
    /// Logs out, if the session is still the one `generation` names.
    fn clear_if(&mut self, generation: u64) {
        if self.generation == generation {
            *self = SessionState {
                generation: self.generation,
                ..SessionState::default()
            };
        }
    }
}

/// Reads a reply's bytes; a login stores its session, and a deletion clears it if it is still
/// the session the call was started under (the third argument, that session's generation).
type Decode<R> = fn(&[u8], &mut SessionState, u64) -> Result<R, OnlineError>;

/// A call in flight. Poll it with [`OnlineClient::poll`] until it is ready. To give up, pass it
/// to [`OnlineClient::cancel`], which frees it on the transport at once; dropping it abandons
/// it, and the transport forgets it at its deadline.
#[must_use = "a call does nothing unless it is polled"]
pub struct Call<R> {
    id: CallId,
    method: Method,
    deadline: Instant,
    finished: bool,
    /// The session generation the call was started under.
    generation: u64,
    decode: Decode<R>,
    _reply: PhantomData<fn() -> R>,
}

impl<R> Call<R> {
    pub fn id(&self) -> CallId {
        self.id
    }

    pub fn method(&self) -> Method {
        self.method
    }

    /// When the call times out.
    pub fn deadline(&self) -> Instant {
        self.deadline
    }
}

impl<R> std::fmt::Debug for Call<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Call")
            .field("id", &self.id)
            .field("method", &self.method)
            .field("finished", &self.finished)
            .finish()
    }
}

/// The client SDK. Every call returns a [`Call`] at once and never blocks; the owner polls it
/// from an IO job or a kernel phase, never on the sim tick. There is no async runtime
/// (KERNEL-D8).
pub struct OnlineClient<T> {
    transport: T,
    session: SessionState,
    timeout: Duration,
}

impl<T> std::fmt::Debug for OnlineClient<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Neither the auth token nor the telemetry id is printed.
        f.debug_struct("OnlineClient")
            .field("logged_in", &self.session.auth.is_some())
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl<T: OnlineTransport> OnlineClient<T> {
    /// A client whose calls time out after [`DEFAULT_TIMEOUT`].
    pub fn new(transport: T) -> Self {
        Self::with_timeout(transport, DEFAULT_TIMEOUT)
    }

    pub fn with_timeout(transport: T, timeout: Duration) -> Self {
        Self {
            transport,
            session: SessionState::default(),
            timeout,
        }
    }

    /// Whether a login has succeeded, so calls carry an auth token. A call the service
    /// answers `Unauthenticated` (the token expired, or the account was deleted) logs out.
    pub fn is_logged_in(&self) -> bool {
        self.session.auth.is_some()
    }

    /// Telemetry's pseudonym for the signed-in account, from the last login: `None` before a
    /// login, after a deletion, or when the service issued none. Holding it is not collection;
    /// the owner hands it to telemetry, whose consent gate decides whether it is used.
    pub fn telemetry_id(&self) -> Option<TelemetryId> {
        self.session.telemetry_id
    }

    /// The account's data residency region from the last login: `None` without a session, and
    /// `Some("")` for an account with none. Returned exactly as the service sent it: the SDK never
    /// trims, checks or replaces it, so telemetry's own check can pause uploads on a bad one.
    ///
    /// After every successful login, and again after a logout or a deletion, the owner tells
    /// telemetry:
    ///
    /// ```ignore
    /// let account = online.telemetry_id().map(|t| euc_telemetry::TelemetryAccount(t.0));
    /// let region = online.residency_region().unwrap_or("");
    /// // Err(BadRegion) pauses uploads until a valid or empty region is set. That is the intended
    /// // effect: never retry it with "" or any other region.
    /// let _ = telemetry.set_account(account, region);
    /// ```
    ///
    /// Pass the telemetry id, never [`OnlineClient::account`]: the account id never enters
    /// telemetry.
    pub fn residency_region(&self) -> Option<&str> {
        self.session.residency_region.as_deref()
    }

    /// The signed-in account, from the last login.
    pub fn account(&self) -> Option<AccountId> {
        self.session.account
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Signs in with a platform token. When the call succeeds, later calls carry the auth token
    /// the service returned.
    pub fn login(&mut self, token: PlatformToken) -> Result<Call<PlayerProfile>, OnlineError> {
        let mut request = wire::LoginRequest {
            platform: token.platform,
            token: token.token,
        };
        let call = self.start(Method::Login, &request, |bytes, session, _| {
            let reply = wire::LoginResponse::decode(bytes).map_err(decode_error)?;
            // The token moves into a buffer wiped on drop at once, so a reply refused below
            // leaves no copy (ONLN-30); the caller wipes the reply's bytes.
            let auth = Wiped::new("session token", reply.auth_token);
            if auth.is_empty() {
                return Err(OnlineError::BadReply("login returned no auth token".into()));
            }
            let profile: PlayerProfile = reply
                .profile
                .ok_or_else(|| OnlineError::BadReply("login returned no profile".into()))?
                .try_into()?;
            *session = SessionState {
                auth: Some(auth),
                account: Some(profile.account),
                telemetry_id: telemetry_id_from_wire(reply.telemetry_id),
                residency_region: Some(reply.residency_region),
                generation: session.generation + 1,
            };
            Ok(profile)
        });
        // The platform token is in the encoded bytes the transport holds now; the message's
        // copy is wiped whether or not the call started (ONLN-30).
        #[cfg(test)]
        crate::join::wipe_hook::wiping("login request", &request.token);
        zeroize::Zeroize::zeroize(&mut request.token);
        call
    }

    /// The caller's profile.
    pub fn get_profile(&mut self) -> Result<Call<PlayerProfile>, OnlineError> {
        self.start(
            Method::GetProfile,
            &wire::GetProfileRequest {},
            |bytes, _, _| {
                wire::GetProfileResponse::decode(bytes)
                    .map_err(decode_error)?
                    .profile
                    .ok_or_else(|| OnlineError::BadReply("no profile".into()))?
                    .try_into()
            },
        )
    }

    /// The caller's profile bytes; revision 0 and no data when none are stored.
    pub fn profile_bytes(&mut self) -> Result<Call<ProfileBytes>, OnlineError> {
        self.start(
            Method::GetProfileBytes,
            &wire::GetProfileBytesRequest {},
            |bytes, _, _| {
                Ok(wire::GetProfileBytesResponse::decode(bytes)
                    .map_err(decode_error)?
                    .profile_bytes
                    .map(Into::into)
                    .unwrap_or_default())
            },
        )
    }

    /// Replaces the caller's profile bytes, if the stored revision is still `expected_revision`
    /// (0: only if none are stored). The reply has the new revision and stamp, and no data.
    ///
    /// A stale revision fails with `Status { code: Aborted, .. }`: someone else wrote first.
    /// Read again ([`Self::profile_bytes`]), merge with player-settings' `import_roaming`,
    /// `export_roaming` the result and put it with the revision just read; give up after 3
    /// tries. More than [`PROFILE_BYTES_MAX`] is refused here, before anything is sent.
    pub fn put_profile_bytes(
        &mut self,
        data: Vec<u8>,
        expected_revision: u64,
    ) -> Result<Call<ProfileBytes>, OnlineError> {
        if data.len() > PROFILE_BYTES_MAX {
            return Err(OnlineError::Status {
                code: StatusCode::ResourceExhausted,
                message: format!("profile bytes over {PROFILE_BYTES_MAX}"),
            });
        }
        let request = wire::PutProfileBytesRequest {
            data,
            expected_revision,
        };
        self.start(Method::PutProfileBytes, &request, |bytes, _, _| {
            Ok(wire::PutProfileBytesResponse::decode(bytes)
                .map_err(decode_error)?
                .profile_bytes
                .map(Into::into)
                .unwrap_or_default())
        })
    }

    /// Everything the service stores for the caller's account.
    pub fn export_account(&mut self) -> Result<Call<AccountExport>, OnlineError> {
        self.start(
            Method::ExportAccount,
            &wire::ExportAccountRequest {},
            |bytes, _, _| {
                wire::AccountExport::decode(bytes)
                    .map_err(decode_error)?
                    .try_into()
            },
        )
    }

    /// Deletes the caller's account. `confirm` must be the signed-in account
    /// ([`Self::account`]), as a guard against deleting from the wrong client. When it succeeds
    /// the client is logged out and [`Self::telemetry_id`] is `None`; the owner then clears the
    /// id on telemetry too. This cannot be undone.
    pub fn delete_account(&mut self, confirm: AccountId) -> Result<Call<()>, OnlineError> {
        let request = wire::DeleteAccountRequest {
            confirm_account: id128_to_wire(confirm.0),
        };
        self.start(
            Method::DeleteAccount,
            &request,
            |bytes, session, generation| {
                wire::DeleteAccountResponse::decode(bytes).map_err(decode_error)?;
                session.clear_if(generation);
                Ok(())
            },
        )
    }

    /// Makes a party with the caller as its only member and leader.
    pub fn create_party(&mut self) -> Result<Call<PartyId>, OnlineError> {
        self.start(
            Method::CreateParty,
            &wire::CreatePartyRequest {},
            |bytes, _, _| {
                let reply = wire::CreatePartyResponse::decode(bytes).map_err(decode_error)?;
                Ok(PartyId(id128_from_wire(&reply.party, "party")?))
            },
        )
    }

    /// The caller's own party; `NotFound` "not in a party" when in none. Poll it every
    /// [`PARTY_POLL_INTERVAL`] while a party screen is open, and compare
    /// [`Party::revision`] to see a change; there is no push.
    pub fn party(&mut self) -> Result<Call<Party>, OnlineError> {
        self.start(
            Method::GetParty,
            &wire::GetPartyRequest {},
            |bytes, _, _| {
                wire::GetPartyResponse::decode(bytes)
                    .map_err(decode_error)?
                    .party
                    .ok_or_else(|| OnlineError::BadReply("no party".into()))?
                    .try_into()
            },
        )
    }

    /// The leader invites `account` to their party. `Ok` does not mean delivered: an invite a
    /// block stops, one to an account that does not exist and one the invitee already
    /// declined all answer the same. At most [`crate::social::INVITE_BURST`] at once, then one
    /// every [`crate::social::INVITE_REFILL_S`]; past that, `ResourceExhausted`.
    pub fn invite(&mut self, account: AccountId) -> Result<Call<()>, OnlineError> {
        let request = wire::InviteToPartyRequest {
            account: id128_to_wire(account.0),
        };
        self.start(Method::InviteToParty, &request, |bytes, _, _| {
            wire::InviteToPartyResponse::decode(bytes).map_err(decode_error)?;
            Ok(())
        })
    }

    /// The caller's live invites, newest first. Poll it every [`INVITES_POLL_INTERVAL`] while
    /// signed in; that poll also keeps the caller's party membership from going idle.
    pub fn invites(&mut self) -> Result<Call<Vec<PartyInvite>>, OnlineError> {
        self.start(
            Method::ListInvites,
            &wire::ListInvitesRequest {},
            |bytes, _, _| {
                wire::ListInvitesResponse::decode(bytes)
                    .map_err(decode_error)?
                    .invites
                    .into_iter()
                    .map(TryInto::try_into)
                    .collect()
            },
        )
    }

    /// Joins the party an invite is for. Safe to retry: a caller already in that party gets
    /// it again. Any reason it cannot is one `FailedPrecondition` "invite is no longer valid".
    pub fn accept_invite(&mut self, party: PartyId) -> Result<Call<Party>, OnlineError> {
        let request = wire::AcceptInviteRequest {
            party: id128_to_wire(party.0),
        };
        self.start(Method::AcceptInvite, &request, |bytes, _, _| {
            wire::AcceptInviteResponse::decode(bytes)
                .map_err(decode_error)?
                .party
                .ok_or_else(|| OnlineError::BadReply("no party".into()))?
                .try_into()
        })
    }

    /// Declines the invites to `party`. The inviter is never told. `Ok` if there are none.
    pub fn decline_invite(&mut self, party: PartyId) -> Result<Call<()>, OnlineError> {
        let request = wire::DeclineInviteRequest {
            party: id128_to_wire(party.0),
        };
        self.start(Method::DeclineInvite, &request, |bytes, _, _| {
            wire::DeclineInviteResponse::decode(bytes).map_err(decode_error)?;
            Ok(())
        })
    }

    /// Leaves the caller's party; `Ok` if in none. If they led it, the earliest remaining
    /// member leads.
    pub fn leave_party(&mut self) -> Result<Call<()>, OnlineError> {
        self.start(
            Method::LeaveParty,
            &wire::LeavePartyRequest {},
            |bytes, _, _| {
                wire::LeavePartyResponse::decode(bytes).map_err(decode_error)?;
                Ok(())
            },
        )
    }

    /// The leader removes a member; `Ok` if the account is not one.
    pub fn kick(&mut self, account: AccountId) -> Result<Call<()>, OnlineError> {
        let request = wire::KickMemberRequest {
            account: id128_to_wire(account.0),
        };
        self.start(Method::KickMember, &request, |bytes, _, _| {
            wire::KickMemberResponse::decode(bytes).map_err(decode_error)?;
            Ok(())
        })
    }

    /// Sets the caller's presence, which the members of their party see, until the returned
    /// Unix second ([`crate::social::PRESENCE_TTL_S`] on). Set it again every
    /// [`PRESENCE_REFRESH_INTERVAL`] while signed in. [`crate::PresenceState::Offline`] while
    /// signed in is "appear offline", and the service honours it. Before logging out or
    /// shutting down, the owner sets it offline, best effort; the TTL covers a crash.
    pub fn set_presence(&mut self, presence: Presence) -> Result<Call<u64>, OnlineError> {
        let request = wire::SetPresenceRequest {
            presence: Some(presence.into()),
        };
        self.start(Method::SetPresence, &request, |bytes, _, _| {
            Ok(wire::SetPresenceResponse::decode(bytes)
                .map_err(decode_error)?
                .expires_at_s)
        })
    }

    /// The presence of each account, in the order asked, at most
    /// [`crate::social::MAX_PRESENCE_QUERY`]. Only the caller's party members show; every
    /// other account reads as [`Presence::OFFLINE`], as does a state this build does not know.
    /// Poll it every [`PRESENCE_POLL_INTERVAL`] for the accounts on screen.
    pub fn presence(&mut self, accounts: &[AccountId]) -> Result<Call<Vec<Presence>>, OnlineError> {
        let request = wire::GetPresenceRequest {
            accounts: accounts.iter().map(|a| id128_to_wire(a.0)).collect(),
        };
        self.start(Method::GetPresence, &request, |bytes, _, _| {
            Ok(wire::GetPresenceResponse::decode(bytes)
                .map_err(decode_error)?
                .presences
                .iter()
                .map(|p| {
                    p.presence
                        .as_ref()
                        .map_or(Presence::OFFLINE, Presence::from_wire)
                })
                .collect())
        })
    }

    /// Blocks an account, which need not exist: no invites or joins either way, and once the
    /// two share no party, no presence. `Ok` if already blocked.
    pub fn block(&mut self, account: AccountId) -> Result<Call<()>, OnlineError> {
        let request = wire::BlockRequest {
            account: id128_to_wire(account.0),
        };
        self.start(Method::Block, &request, |bytes, _, _| {
            wire::BlockResponse::decode(bytes).map_err(decode_error)?;
            Ok(())
        })
    }

    /// Unblocks an account; `Ok` if it was not blocked.
    pub fn unblock(&mut self, account: AccountId) -> Result<Call<()>, OnlineError> {
        let request = wire::UnblockRequest {
            account: id128_to_wire(account.0),
        };
        self.start(Method::Unblock, &request, |bytes, _, _| {
            wire::UnblockResponse::decode(bytes).map_err(decode_error)?;
            Ok(())
        })
    }

    /// The caller's block list, oldest first: ids and block times only. The service never
    /// serves names here, so the game keeps the name it showed when the player blocked.
    pub fn blocked(&mut self) -> Result<Call<Vec<BlockedAccount>>, OnlineError> {
        self.start(
            Method::ListBlocked,
            &wire::ListBlockedRequest {},
            |bytes, _, _| {
                wire::ListBlockedResponse::decode(bytes)
                    .map_err(decode_error)?
                    .blocked
                    .iter()
                    .map(TryInto::try_into)
                    .collect()
            },
        )
    }

    /// Puts a party in the matchmaking queue.
    pub fn queue(&mut self, request: &MatchRequest) -> Result<Call<MatchTicket>, OnlineError> {
        self.start(
            Method::Queue,
            &wire::MatchRequest::from(request),
            |bytes, _, _| {
                wire::MatchTicket::decode(bytes)
                    .map_err(decode_error)?
                    .try_into()
            },
        )
    }

    /// Accepts a proposed match; the reply says where to connect.
    pub fn accept(&mut self, ticket: TicketId) -> Result<Call<ServerAllocation>, OnlineError> {
        let request = wire::AcceptRequest {
            ticket: id128_to_wire(ticket.0),
        };
        self.start(Method::Accept, &request, |bytes, _, _| {
            wire::ServerAllocation::decode(bytes)
                .map_err(decode_error)?
                .try_into()
        })
    }

    /// The leader makes the party's private session, or gets the one it has (ONLN-04). Its
    /// `players` lists the members given a join token so far.
    /// It runs in the services' first region; [`Self::create_private_session_in`] names one.
    pub fn create_private_session(&mut self, mode: ModeId) -> Result<Call<Session>, OnlineError> {
        self.create_session(mode, String::new())
    }

    /// [`Self::create_private_session`] in `region`, an id [`Self::list_regions`] returned
    /// (ONLN-15). `InvalidArgument` "unknown region" for any other. A party that already has a
    /// session gets that one, in the region it was made with.
    pub fn create_private_session_in(
        &mut self,
        mode: ModeId,
        region: &RegionId,
    ) -> Result<Call<Session>, OnlineError> {
        self.create_session(mode, region.0.clone())
    }

    fn create_session(
        &mut self,
        mode: ModeId,
        region: String,
    ) -> Result<Call<Session>, OnlineError> {
        let request = wire::CreatePrivateSessionRequest {
            mode: mode.0,
            region,
        };
        self.start(Method::CreatePrivateSession, &request, |bytes, _, _| {
            wire::CreatePrivateSessionResponse::decode(bytes)
                .map_err(decode_error)?
                .session
                .ok_or_else(|| OnlineError::BadReply("no session".into()))?
                .try_into()
        })
    }

    /// Joins the caller's party's session `session`: a connect token for the server it names,
    /// with a join token the server checks locally (ONLN-04). `NotFound` "no such session" for
    /// a session the caller may not join; `ResourceExhausted` over a mint limit. Each call mints
    /// a new token: call it to connect, not to poll.
    pub fn join_session(
        &mut self,
        session: SessionId,
    ) -> Result<Call<ServerAllocation>, OnlineError> {
        self.join_session_over(session, PlayTransport::Udp)
    }

    /// [`Self::join_session`] for a client over `transport` (ONLN-31): a WebTransport join gets
    /// the server's `web_gateway`, and `FailedPrecondition` where the server has none.
    pub fn join_session_over(
        &mut self,
        session: SessionId,
        transport: PlayTransport,
    ) -> Result<Call<ServerAllocation>, OnlineError> {
        let request = wire::JoinSessionRequest {
            session: id128_to_wire(session.0),
            transport: wire::PlayTransport::from(transport) as i32,
        };
        self.start(Method::JoinSession, &request, |bytes, _, _| {
            wire::ServerAllocation::decode(bytes)
                .map_err(decode_error)?
                .try_into()
        })
    }

    /// The caller's party's session; `None` when it has none or the caller is in no party.
    pub fn get_session(&mut self) -> Result<Call<Option<Session>>, OnlineError> {
        self.start(
            Method::GetSession,
            &wire::GetSessionRequest {},
            |bytes, _, _| {
                wire::GetSessionResponse::decode(bytes)
                    .map_err(decode_error)?
                    .session
                    .map(TryInto::try_into)
                    .transpose()
            },
        )
    }

    /// The leader ends the party's session. Tokens already minted stay valid until they expire.
    pub fn end_session(&mut self) -> Result<Call<()>, OnlineError> {
        self.start(
            Method::EndSession,
            &wire::EndSessionRequest {},
            |bytes, _, _| {
                wire::EndSessionResponse::decode(bytes).map_err(decode_error)?;
                Ok(())
            },
        )
    }

    /// The fleet's regions and their ping beacons, in the services' order (ONLN-15).
    /// [`RegionChoice`](crate::RegionChoice) pings them and picks one.
    pub fn list_regions(&mut self) -> Result<Call<Vec<Region>>, OnlineError> {
        self.start(
            Method::ListRegions,
            &wire::ListRegionsRequest {},
            |bytes, _, _| {
                crate::region::regions_from_wire(
                    wire::ListRegionsResponse::decode(bytes).map_err(decode_error)?,
                )
            },
        )
    }

    /// Polls a call against the clock.
    pub fn poll<R>(&mut self, call: &mut Call<R>) -> Poll<Result<R, OnlineError>> {
        // The client SDK keeps real time for call deadlines, off the fixed tick.
        #[allow(clippy::disallowed_methods)]
        let now = Instant::now();
        self.poll_at(call, now)
    }

    /// Polls a call as of `now`. Ready once, with the reply or the error; after that every
    /// poll is `Ready(Err(Cancelled))`. A reply that arrived by the deadline is returned even
    /// when the poll comes later. With no reply by its deadline, the call is cancelled on the
    /// transport (or the transport has forgotten it) and fails with [`OnlineError::Timeout`].
    pub fn poll_at<R>(&mut self, call: &mut Call<R>, now: Instant) -> Poll<Result<R, OnlineError>> {
        if call.finished {
            return Poll::Ready(Err(OnlineError::Cancelled));
        }
        match self.transport.poll(call.id) {
            // The transport forgot a call this client never cancelled: no reply came in time.
            CallPoll::Ready(Err(OnlineError::Cancelled)) if now >= call.deadline => {
                call.finished = true;
                Poll::Ready(Err(OnlineError::Timeout))
            }
            CallPoll::Ready(result) => {
                call.finished = true;
                let wipe_reply = call.method == Method::Login;
                if call.method.needs_login()
                    && matches!(
                        result,
                        Err(OnlineError::Status {
                            code: StatusCode::Unauthenticated,
                            ..
                        })
                    )
                {
                    // The token expired or the account is gone: the client is logged out,
                    // unless it has logged in again since the call started.
                    self.session.clear_if(call.generation);
                }
                Poll::Ready(result.and_then(|mut bytes| {
                    let decoded = (call.decode)(&bytes, &mut self.session, call.generation);
                    // A login reply's bytes held the account token (ONLN-30).
                    if wipe_reply {
                        #[cfg(test)]
                        crate::join::wipe_hook::wiping("login reply", &bytes);
                        zeroize::Zeroize::zeroize(&mut bytes);
                    }
                    decoded
                }))
            }
            CallPoll::Pending if now >= call.deadline => {
                call.finished = true;
                self.transport.cancel(call.id);
                Poll::Ready(Err(OnlineError::Timeout))
            }
            CallPoll::Pending => Poll::Pending,
        }
    }

    /// Gives up on a call.
    pub fn cancel<R>(&mut self, call: Call<R>) {
        if !call.finished {
            self.transport.cancel(call.id);
        }
    }

    fn start<R>(
        &mut self,
        method: Method,
        request: &impl Message,
        decode: Decode<R>,
    ) -> Result<Call<R>, OnlineError> {
        let auth = if method.needs_login() {
            Some(
                self.session
                    .auth
                    .as_deref()
                    .ok_or(OnlineError::NotLoggedIn)?,
            )
        } else {
            None
        };
        // The client SDK keeps real time for call deadlines, off the fixed tick.
        #[allow(clippy::disallowed_methods)]
        let deadline = Instant::now() + self.timeout;
        let id = self
            .transport
            .start(method, auth, request.encode_to_vec(), deadline)?;
        Ok(Call {
            id,
            method,
            deadline,
            finished: false,
            generation: self.session.generation,
            decode,
            _reply: PhantomData,
        })
    }
}

fn decode_error(err: prost::DecodeError) -> OnlineError {
    OnlineError::BadReply(err.to_string())
}

/// ONLN-30: the client's copies of the account token and the platform token are wiped.
#[cfg(test)]
mod wipe_tests {
    use super::*;
    use crate::join::wipe_hook;

    /// Answers every call at once with the next scripted reply.
    #[derive(Default)]
    struct Scripted {
        replies: Vec<Result<Vec<u8>, OnlineError>>,
        next: u64,
    }

    impl OnlineTransport for Scripted {
        fn start(
            &mut self,
            _: Method,
            _: Option<&[u8]>,
            _: Vec<u8>,
            _: Instant,
        ) -> Result<CallId, OnlineError> {
            self.next += 1;
            Ok(CallId(self.next))
        }
        fn poll(&mut self, _: CallId) -> CallPoll {
            CallPoll::Ready(self.replies.remove(0))
        }
        fn cancel(&mut self, _: CallId) {}
    }

    // Obviously fake tokens, not ones any service issued.
    const AUTH: &[u8] = b"fake-auth-0a7e";
    const PLATFORM: &[u8] = b"fake-platform-5c1d";

    fn login_reply() -> Vec<u8> {
        wire::LoginResponse {
            profile: Some(wire::PlayerProfile {
                account: vec![7; 16],
                ..Default::default()
            }),
            auth_token: AUTH.to_vec(),
            telemetry_id: 3,
            residency_region: "eu".into(),
        }
        .encode_to_vec()
    }

    fn logged_in(more: Vec<Result<Vec<u8>, OnlineError>>) -> OnlineClient<Scripted> {
        let mut replies = vec![Ok(login_reply())];
        replies.extend(more);
        let mut client = OnlineClient::new(Scripted { replies, next: 0 });
        wipe_hook::watch(PLATFORM);
        let mut call = client
            .login(PlatformToken {
                platform: "dev".into(),
                token: PLATFORM.to_vec(),
            })
            .unwrap();
        assert_eq!(
            wipe_hook::held(),
            ["login request"],
            "the Login message's platform token is wiped once encoded"
        );
        wipe_hook::watch(AUTH);
        assert!(matches!(client.poll(&mut call), Poll::Ready(Ok(_))));
        assert!(client.is_logged_in());
        assert_eq!(
            wipe_hook::held(),
            ["login reply"],
            "the reply's bytes are wiped; the token is stored, not copied"
        );
        client
    }

    #[test]
    fn a_client_drop_wipes_the_stored_token() {
        let client = logged_in(Vec::new());
        wipe_hook::watch(AUTH);
        drop(client);
        assert_eq!(wipe_hook::held(), ["session token"]);
    }

    #[test]
    fn a_sign_out_wipes_the_stored_token() {
        let mut client = logged_in(vec![Err(OnlineError::Status {
            code: StatusCode::Unauthenticated,
            message: String::new(),
        })]);
        wipe_hook::watch(AUTH);
        let mut call = client.get_profile().unwrap();
        assert!(client.poll(&mut call).is_ready());
        assert!(!client.is_logged_in());
        assert_eq!(wipe_hook::held(), ["session token"]);
    }

    #[test]
    fn a_refused_login_reply_leaves_no_token() {
        // A token with no profile: refused, and the token wiped with the reply.
        let reply = wire::LoginResponse {
            auth_token: AUTH.to_vec(),
            ..Default::default()
        }
        .encode_to_vec();
        let mut client = OnlineClient::new(Scripted {
            replies: vec![Ok(reply)],
            next: 0,
        });
        let mut call = client
            .login(PlatformToken {
                platform: "dev".into(),
                token: PLATFORM.to_vec(),
            })
            .unwrap();
        wipe_hook::watch(AUTH);
        assert!(matches!(client.poll(&mut call), Poll::Ready(Err(_))));
        assert!(!client.is_logged_in());
        assert_eq!(wipe_hook::held(), ["login reply", "session token"]);
    }
}
