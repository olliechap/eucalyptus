//! [`OnlineClient`]: calls that return at once and are polled, over an [`OnlineTransport`].

use std::marker::PhantomData;
use std::task::Poll;
use std::time::{Duration, Instant};

use prost::Message;

use crate::types::id128_from_wire;
use crate::{
    wire, MatchRequest, MatchTicket, OnlineError, PartyId, PlatformToken, PlayerProfile,
    ServerAllocation, TicketId,
};

/// A call the SDK makes, by its gRPC path from the protos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Method {
    Login,
    CreateParty,
    Queue,
    Accept,
}

impl Method {
    /// The gRPC path, `/euc.online.v1.<Service>/<Method>`, generated from the protos.
    pub fn path(self) -> &'static str {
        match self {
            Method::Login => wire::accounts::LOGIN,
            Method::CreateParty => wire::parties::CREATE_PARTY,
            Method::Queue => wire::matchmaker::QUEUE,
            Method::Accept => wire::matchmaker::ACCEPT,
        }
    }

    /// Whether the call needs the auth token a login returned.
    pub fn needs_login(self) -> bool {
        self != Method::Login
    }

    /// Every method, for transports and fakes that route by path.
    pub const ALL: [Method; 4] = [
        Method::Login,
        Method::CreateParty,
        Method::Queue,
        Method::Accept,
    ];
}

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

/// Reads a reply's bytes; may store the auth token a login returned.
type Decode<R> = fn(&[u8], &mut Option<Vec<u8>>) -> Result<R, OnlineError>;

/// A call in flight. Poll it with [`OnlineClient::poll`] until it is ready. To give up, pass it
/// to [`OnlineClient::cancel`], which frees it on the transport at once; dropping it abandons
/// it, and the transport forgets it at its deadline.
#[must_use = "a call does nothing unless it is polled"]
pub struct Call<R> {
    id: CallId,
    method: Method,
    deadline: Instant,
    finished: bool,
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
    auth: Option<Vec<u8>>,
    timeout: Duration,
}

impl<T> std::fmt::Debug for OnlineClient<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The auth token is never printed.
        f.debug_struct("OnlineClient")
            .field("logged_in", &self.auth.is_some())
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
            auth: None,
            timeout,
        }
    }

    /// Whether a login has succeeded, so calls carry an auth token.
    pub fn is_logged_in(&self) -> bool {
        self.auth.is_some()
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
        let request = wire::LoginRequest {
            platform: token.platform,
            token: token.token,
        };
        self.start(Method::Login, &request, |bytes, auth| {
            let reply = wire::LoginResponse::decode(bytes).map_err(decode_error)?;
            if reply.auth_token.is_empty() {
                return Err(OnlineError::BadReply("login returned no auth token".into()));
            }
            let profile = reply
                .profile
                .ok_or_else(|| OnlineError::BadReply("login returned no profile".into()))?
                .try_into()?;
            *auth = Some(reply.auth_token);
            Ok(profile)
        })
    }

    /// Makes a party with the caller as its only member and leader.
    pub fn create_party(&mut self) -> Result<Call<PartyId>, OnlineError> {
        self.start(
            Method::CreateParty,
            &wire::CreatePartyRequest {},
            |bytes, _| {
                let reply = wire::CreatePartyResponse::decode(bytes).map_err(decode_error)?;
                Ok(PartyId(id128_from_wire(&reply.party, "party")?))
            },
        )
    }

    /// Puts a party in the matchmaking queue.
    pub fn queue(&mut self, request: &MatchRequest) -> Result<Call<MatchTicket>, OnlineError> {
        self.start(
            Method::Queue,
            &wire::MatchRequest::from(request),
            |bytes, _| {
                wire::MatchTicket::decode(bytes)
                    .map_err(decode_error)?
                    .try_into()
            },
        )
    }

    /// Accepts a proposed match; the reply says where to connect.
    pub fn accept(&mut self, ticket: TicketId) -> Result<Call<ServerAllocation>, OnlineError> {
        let request = wire::AcceptRequest {
            ticket: crate::types::id128_to_wire(ticket.0),
        };
        self.start(Method::Accept, &request, |bytes, _| {
            wire::ServerAllocation::decode(bytes)
                .map_err(decode_error)?
                .try_into()
        })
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
                Poll::Ready(result.and_then(|bytes| (call.decode)(&bytes, &mut self.auth)))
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
            Some(self.auth.as_deref().ok_or(OnlineError::NotLoggedIn)?)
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
            decode,
            _reply: PhantomData,
        })
    }
}

fn decode_error(err: prost::DecodeError) -> OnlineError {
    OnlineError::BadReply(err.to_string())
}
