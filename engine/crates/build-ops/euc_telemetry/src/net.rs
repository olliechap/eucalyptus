//! Network and session events (TELE-04): `net.stats`, `net.connect`, `net.disconnect`,
//! `net.prediction`, `net.server`, `online.session` and `online.error`.
//!
//! The reporters here take plain numbers and this crate's own enums. No input type can hold an
//! address, a port, a connection id, a client id, an online session id or an account id, and
//! no code-like prop takes a string from the caller, so none of those can reach an event. The
//! registry declares each such prop's allowed values and ingest refuses any other.
//!
//! - A **client** reports its one link under the player's consent: [`NetReporter`]. It emits
//!   `net.stats` and `net.prediction` once per `1 / telemetry.perf_hz` seconds, each with the
//!   `window_ms` its counts cover, and `net.connect` and `net.disconnect` for its own
//!   connection.
//! - A **dedicated server** reports all its links together, once a second:
//!   [`ServerNetReporter`] emits `net.server` and nothing else. It never emits an event about
//!   one connection: the server cannot know a player's consent, and a per-connection event
//!   joined to the services' session records would name the player. A server's telemetry runs
//!   under the operator's configuration, and its telemetry [`SessionId`](crate::SessionId) is
//!   random per process run, never an online session id (which is anti-cheat's match id).
//! - Online calls: [`NetReporter::session`] and [`NetReporter::online_error`], fed by the game
//!   or by `euc_client`'s `online` mapping. Message text is never read.
//!
//! With the `net` feature, `From` impls and helpers build the inputs from `euc_transport` and
//! `euc_netcode` types, and two drivers step the reporters from a host's endpoint once a tick
//! (TELE-23): [`ClientNetTelemetry`] beside a client's connection and [`ServerNetTelemetry`] in a
//! dedicated server's loop. They emit only what the reporters emit, under the same consent
//! checks. Without the feature the crate links no networking crate.

use crate::{valid_region, EventClass, Prop, TelemetryClient, TelemetryError};

/// A link's counters as transport reports them. Totals since the connection began, except
/// the three gauges and the two rates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinkSample {
    /// Smoothed round-trip time (`TransportStats::srtt_ms`), a gauge.
    pub rtt_ms: f32,
    /// `TransportStats::jitter_ms`, a gauge.
    pub jitter_ms: f32,
    /// Lost share of packets over transport's last 5 s, as a percentage. A gauge, not a delta.
    pub loss_pct: f32,
    /// UDP payload bytes sent in total (`bytes_sent`): datagrams without their IP and UDP
    /// headers, path MTU probes included.
    pub up_bytes: u64,
    /// UDP payload bytes received in total (`bytes_received`).
    pub down_bytes: u64,
    /// Reliable fragments sent again in total, over every channel.
    pub resends: u64,
    /// The largest datagram sent on the link now.
    pub mtu: u16,
    /// UDP payload bytes sent over about the last second (`send_bytes_per_sec`).
    pub up_bytes_per_s: u32,
    /// UDP payload bytes received over about the last second (`recv_bytes_per_sec`).
    pub down_bytes_per_s: u32,
}

/// A client's prediction and interpolation counters: totals, and the delay as a gauge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PredictionSample {
    pub rollbacks: u64,
    /// Ticks re-simulated by rollbacks.
    pub resimulated: u64,
    pub resyncs: u64,
    /// Server states older than the history ring.
    pub too_old: u64,
    /// Frames that drew at least one interpolated entity.
    pub interp_frames: u64,
    /// Of those, frames where render time ran past the newest server tick.
    pub interp_starved: u64,
    /// The interpolation delay now (`InterpolationClock::delay_ms`).
    pub interp_delay_ms: f32,
}

/// Why a connection ended, as `net.disconnect` reports it. Kicked and banned are one code: a
/// sanction is anti-cheat's record, not analytics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisconnectCode {
    Timeout,
    Closed,
    Removed,
    TokenExpired,
    ProtocolError,
    ServerFull,
    LayoutMismatch,
    /// A reason this build does not know.
    Other,
}

impl DisconnectCode {
    pub const ALL: [DisconnectCode; 8] = [
        DisconnectCode::Timeout,
        DisconnectCode::Closed,
        DisconnectCode::Removed,
        DisconnectCode::TokenExpired,
        DisconnectCode::ProtocolError,
        DisconnectCode::ServerFull,
        DisconnectCode::LayoutMismatch,
        DisconnectCode::Other,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            DisconnectCode::Timeout => "timeout",
            DisconnectCode::Closed => "closed",
            DisconnectCode::Removed => "removed",
            DisconnectCode::TokenExpired => "token_expired",
            DisconnectCode::ProtocolError => "protocol_error",
            DisconnectCode::ServerFull => "server_full",
            DisconnectCode::LayoutMismatch => "layout_mismatch",
            DisconnectCode::Other => "other",
        }
    }
}

/// What a client did with a session, as `online.session` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionAction {
    /// A private session was created.
    Create,
    /// A session was joined.
    Join,
    /// A queue ended in a match. The only action with a `wait_ms`.
    Matched,
    Leave,
    End,
}

impl SessionAction {
    pub const ALL: [SessionAction; 5] = [
        SessionAction::Create,
        SessionAction::Join,
        SessionAction::Matched,
        SessionAction::Leave,
        SessionAction::End,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            SessionAction::Create => "create",
            SessionAction::Join => "join",
            SessionAction::Matched => "matched",
            SessionAction::Leave => "leave",
            SessionAction::End => "end",
        }
    }
}

/// A successful session call, for `online.session`. No ids: not the session's, a ticket's, a
/// party's or anything from the server allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionEvent<'a> {
    pub action: SessionAction,
    /// The mode's numeric id.
    pub mode_id: u32,
    /// The match's fleet region (for example `eu-west`), never the account's residency region.
    /// It must be a region id ([`valid_region`]).
    pub region: &'a str,
    pub players: u32,
    /// With [`SessionAction::Matched`], the time from queueing to the match. Reported as 0 for
    /// every other action.
    pub wait_ms: u32,
}

/// An online service, as `online.error` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OnlineService {
    Accounts,
    Parties,
    Social,
    Matchmaker,
    Sessions,
    Regions,
}

impl OnlineService {
    pub const fn as_str(self) -> &'static str {
        match self {
            OnlineService::Accounts => "accounts",
            OnlineService::Parties => "parties",
            OnlineService::Social => "social",
            OnlineService::Matchmaker => "matchmaker",
            OnlineService::Sessions => "sessions",
            OnlineService::Regions => "regions",
        }
    }
}

/// An online call, as `online.error` reports it: one per method of the online SDK.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OnlineCall {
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

impl OnlineCall {
    pub const ALL: [OnlineCall; 26] = [
        OnlineCall::Login,
        OnlineCall::GetProfile,
        OnlineCall::GetProfileBytes,
        OnlineCall::PutProfileBytes,
        OnlineCall::ExportAccount,
        OnlineCall::DeleteAccount,
        OnlineCall::CreateParty,
        OnlineCall::GetParty,
        OnlineCall::InviteToParty,
        OnlineCall::ListInvites,
        OnlineCall::AcceptInvite,
        OnlineCall::DeclineInvite,
        OnlineCall::LeaveParty,
        OnlineCall::KickMember,
        OnlineCall::SetPresence,
        OnlineCall::GetPresence,
        OnlineCall::Block,
        OnlineCall::Unblock,
        OnlineCall::ListBlocked,
        OnlineCall::Queue,
        OnlineCall::Accept,
        OnlineCall::CreatePrivateSession,
        OnlineCall::JoinSession,
        OnlineCall::GetSession,
        OnlineCall::EndSession,
        OnlineCall::ListRegions,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            OnlineCall::Login => "login",
            OnlineCall::GetProfile => "get_profile",
            OnlineCall::GetProfileBytes => "get_profile_bytes",
            OnlineCall::PutProfileBytes => "put_profile_bytes",
            OnlineCall::ExportAccount => "export_account",
            OnlineCall::DeleteAccount => "delete_account",
            OnlineCall::CreateParty => "create_party",
            OnlineCall::GetParty => "get_party",
            OnlineCall::InviteToParty => "invite_to_party",
            OnlineCall::ListInvites => "list_invites",
            OnlineCall::AcceptInvite => "accept_invite",
            OnlineCall::DeclineInvite => "decline_invite",
            OnlineCall::LeaveParty => "leave_party",
            OnlineCall::KickMember => "kick_member",
            OnlineCall::SetPresence => "set_presence",
            OnlineCall::GetPresence => "get_presence",
            OnlineCall::Block => "block",
            OnlineCall::Unblock => "unblock",
            OnlineCall::ListBlocked => "list_blocked",
            OnlineCall::Queue => "queue",
            OnlineCall::Accept => "accept",
            OnlineCall::CreatePrivateSession => "create_private_session",
            OnlineCall::JoinSession => "join_session",
            OnlineCall::GetSession => "get_session",
            OnlineCall::EndSession => "end_session",
            OnlineCall::ListRegions => "list_regions",
        }
    }

    /// The service the call belongs to.
    pub const fn service(self) -> OnlineService {
        match self {
            OnlineCall::Login
            | OnlineCall::GetProfile
            | OnlineCall::GetProfileBytes
            | OnlineCall::PutProfileBytes
            | OnlineCall::ExportAccount
            | OnlineCall::DeleteAccount => OnlineService::Accounts,
            OnlineCall::CreateParty
            | OnlineCall::GetParty
            | OnlineCall::InviteToParty
            | OnlineCall::ListInvites
            | OnlineCall::AcceptInvite
            | OnlineCall::DeclineInvite
            | OnlineCall::LeaveParty
            | OnlineCall::KickMember => OnlineService::Parties,
            OnlineCall::SetPresence
            | OnlineCall::GetPresence
            | OnlineCall::Block
            | OnlineCall::Unblock
            | OnlineCall::ListBlocked => OnlineService::Social,
            OnlineCall::Queue | OnlineCall::Accept => OnlineService::Matchmaker,
            OnlineCall::CreatePrivateSession
            | OnlineCall::JoinSession
            | OnlineCall::GetSession
            | OnlineCall::EndSession => OnlineService::Sessions,
            OnlineCall::ListRegions => OnlineService::Regions,
        }
    }
}

/// A gRPC status, as `online.error` reports it. [`OnlineStatus::None`] when the failure was
/// not a status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OnlineStatus {
    None,
    Cancelled,
    Unknown,
    InvalidArgument,
    DeadlineExceeded,
    NotFound,
    AlreadyExists,
    PermissionDenied,
    ResourceExhausted,
    FailedPrecondition,
    Aborted,
    OutOfRange,
    Unimplemented,
    Internal,
    Unavailable,
    DataLoss,
    Unauthenticated,
}

impl OnlineStatus {
    pub const ALL: [OnlineStatus; 17] = [
        OnlineStatus::None,
        OnlineStatus::Cancelled,
        OnlineStatus::Unknown,
        OnlineStatus::InvalidArgument,
        OnlineStatus::DeadlineExceeded,
        OnlineStatus::NotFound,
        OnlineStatus::AlreadyExists,
        OnlineStatus::PermissionDenied,
        OnlineStatus::ResourceExhausted,
        OnlineStatus::FailedPrecondition,
        OnlineStatus::Aborted,
        OnlineStatus::OutOfRange,
        OnlineStatus::Unimplemented,
        OnlineStatus::Internal,
        OnlineStatus::Unavailable,
        OnlineStatus::DataLoss,
        OnlineStatus::Unauthenticated,
    ];

    /// The status for a gRPC code; 0 (OK) and unknown numbers read as `None` and `Unknown`.
    pub const fn from_grpc(code: u32) -> OnlineStatus {
        match code {
            0 => OnlineStatus::None,
            1 => OnlineStatus::Cancelled,
            3 => OnlineStatus::InvalidArgument,
            4 => OnlineStatus::DeadlineExceeded,
            5 => OnlineStatus::NotFound,
            6 => OnlineStatus::AlreadyExists,
            7 => OnlineStatus::PermissionDenied,
            8 => OnlineStatus::ResourceExhausted,
            9 => OnlineStatus::FailedPrecondition,
            10 => OnlineStatus::Aborted,
            11 => OnlineStatus::OutOfRange,
            12 => OnlineStatus::Unimplemented,
            13 => OnlineStatus::Internal,
            14 => OnlineStatus::Unavailable,
            15 => OnlineStatus::DataLoss,
            16 => OnlineStatus::Unauthenticated,
            _ => OnlineStatus::Unknown,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            OnlineStatus::None => "none",
            OnlineStatus::Cancelled => "cancelled",
            OnlineStatus::Unknown => "unknown",
            OnlineStatus::InvalidArgument => "invalid_argument",
            OnlineStatus::DeadlineExceeded => "deadline_exceeded",
            OnlineStatus::NotFound => "not_found",
            OnlineStatus::AlreadyExists => "already_exists",
            OnlineStatus::PermissionDenied => "permission_denied",
            OnlineStatus::ResourceExhausted => "resource_exhausted",
            OnlineStatus::FailedPrecondition => "failed_precondition",
            OnlineStatus::Aborted => "aborted",
            OnlineStatus::OutOfRange => "out_of_range",
            OnlineStatus::Unimplemented => "unimplemented",
            OnlineStatus::Internal => "internal",
            OnlineStatus::Unavailable => "unavailable",
            OnlineStatus::DataLoss => "data_loss",
            OnlineStatus::Unauthenticated => "unauthenticated",
        }
    }
}

/// How an online call failed, as `online.error` reports it. A status carries its code; the
/// others carry none, and never a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OnlineFailure {
    Status(OnlineStatus),
    Timeout,
    Transport,
    BadReply,
    NotLoggedIn,
    Cancelled,
}

impl OnlineFailure {
    /// The `kind` prop.
    pub const fn kind(self) -> &'static str {
        match self {
            OnlineFailure::Status(_) => "status",
            OnlineFailure::Timeout => "timeout",
            OnlineFailure::Transport => "transport",
            OnlineFailure::BadReply => "bad_reply",
            OnlineFailure::NotLoggedIn => "not_logged_in",
            OnlineFailure::Cancelled => "cancelled",
        }
    }

    /// The `status` prop: the code of a status, `none` otherwise.
    pub const fn status(self) -> OnlineStatus {
        match self {
            OnlineFailure::Status(status) => status,
            _ => OnlineStatus::None,
        }
    }
}

fn int(value: u64) -> Prop {
    Prop::Int(i64::try_from(value).unwrap_or(i64::MAX))
}

/// `now` minus `before` for a counter that only grows. A smaller `now` means the counter
/// started again (a reconnect), so everything it holds is new.
fn delta(now: u64, before: u64) -> u64 {
    now.checked_sub(before).unwrap_or(now)
}

fn window_ms(now_s: f64, since_s: f64) -> u64 {
    ((now_s - since_s).max(0.0) * 1000.0).round() as u64
}

/// A client's network reporter: one per client, for its one connection.
#[derive(Clone, Debug, Default)]
pub struct NetReporter {
    /// When the handshake began.
    connecting_s: Option<f64>,
    /// When the connection was made.
    connected_s: Option<f64>,
    /// The start of the window the next sample covers, and the totals then.
    window: Option<(f64, LinkSample, PredictionSample)>,
}

impl NetReporter {
    pub fn new() -> Self {
        Self::default()
    }

    /// The client began connecting: `net.connect`'s `handshake_ms` is measured from here.
    pub fn connecting(&mut self, now_s: f64) {
        self.connecting_s = Some(now_s);
        self.connected_s = None;
        self.window = None;
    }

    /// The connection is up: emits `net.connect`. `handshake_ms` is 0 without a
    /// [`connecting`](Self::connecting) call before it.
    pub fn connected(
        &mut self,
        telemetry: &TelemetryClient,
        now_s: f64,
        mtu: u16,
    ) -> Result<bool, TelemetryError> {
        let handshake = self.connecting_s.take().map_or(0, |t| window_ms(now_s, t));
        self.connected_s = Some(now_s);
        self.window = None;
        if !telemetry.consent().allows(EventClass::Session) {
            return Ok(false);
        }
        telemetry.emit(
            "net.connect",
            now_s,
            &[
                ("handshake_ms", int(handshake)),
                ("mtu", Prop::Int(i64::from(mtu))),
            ],
        )
    }

    /// The connection ended: emits `net.disconnect` with how long it lasted (0 for one that
    /// never connected).
    pub fn disconnected(
        &mut self,
        telemetry: &TelemetryClient,
        now_s: f64,
        reason: DisconnectCode,
    ) -> Result<bool, TelemetryError> {
        let seconds = self
            .connected_s
            .take()
            .map_or(0.0, |t| (now_s - t).max(0.0));
        self.connecting_s = None;
        self.window = None;
        if !telemetry.consent().allows(EventClass::Session) {
            return Ok(false);
        }
        telemetry.emit(
            "net.disconnect",
            now_s,
            &[
                ("reason", Prop::Str(reason.as_str().into())),
                ("seconds", Prop::Float(seconds)),
            ],
        )
    }

    /// Whether a sample is due at `now_s`: call it every frame and build the samples only when
    /// it is true. It reads two numbers and builds nothing.
    pub fn due(&self, telemetry: &TelemetryClient, now_s: f64) -> bool {
        let step = 1.0 / f64::from(telemetry.settings().perf_hz.max(1));
        self.window
            .as_ref()
            .is_none_or(|(since, _, _)| now_s - since >= step)
    }

    /// Reports the link, and prediction when the client predicts: `net.stats` and
    /// `net.prediction` once per `1 / telemetry.perf_hz` seconds, each over the window since
    /// the last one. The first call after a connect only starts the window. Returns how many
    /// events the sink kept. Without full consent nothing is built and the window is dropped,
    /// so a later window never covers time the player had not consented to.
    pub fn sample(
        &mut self,
        telemetry: &TelemetryClient,
        now_s: f64,
        link: &LinkSample,
        prediction: Option<&PredictionSample>,
    ) -> usize {
        if !telemetry.consent().allows(EventClass::Perf) {
            self.window = None;
            return 0;
        }
        if !self.due(telemetry, now_s) {
            return 0;
        }
        let now = (now_s, *link, prediction.copied().unwrap_or_default());
        let Some((since, link0, prediction0)) = self.window.replace(now) else {
            return 0;
        };
        let window = int(window_ms(now_s, since));
        let mut kept = 0;
        let stats = telemetry.emit(
            "net.stats",
            now_s,
            &[
                ("rtt_ms", Prop::Float(f64::from(link.rtt_ms))),
                ("loss_pct", Prop::Float(f64::from(link.loss_pct))),
                ("down_bytes", int(delta(link.down_bytes, link0.down_bytes))),
                ("up_bytes", int(delta(link.up_bytes, link0.up_bytes))),
                ("jitter_ms", Prop::Float(f64::from(link.jitter_ms))),
                ("resends", int(delta(link.resends, link0.resends))),
                ("mtu", Prop::Int(i64::from(link.mtu))),
                ("window_ms", window.clone()),
            ],
        );
        kept += usize::from(stats == Ok(true));
        if let Some(p) = prediction {
            let frames = delta(p.interp_frames, prediction0.interp_frames);
            let starved = delta(p.interp_starved, prediction0.interp_starved);
            let starved_pct = if frames == 0 {
                0.0
            } else {
                starved.min(frames) as f64 * 100.0 / frames as f64
            };
            let out = telemetry.emit(
                "net.prediction",
                now_s,
                &[
                    ("rollbacks", int(delta(p.rollbacks, prediction0.rollbacks))),
                    (
                        "resimulated",
                        int(delta(p.resimulated, prediction0.resimulated)),
                    ),
                    ("resyncs", int(delta(p.resyncs, prediction0.resyncs))),
                    ("too_old", int(delta(p.too_old, prediction0.too_old))),
                    ("interp_starved_pct", Prop::Float(starved_pct)),
                    ("interp_delay_ms", Prop::Float(f64::from(p.interp_delay_ms))),
                    ("window_ms", window),
                ],
            );
            kept += usize::from(out == Ok(true));
        }
        kept
    }

    /// Emits `online.session` for a session call that succeeded. A `region` that is not a
    /// region id is refused ([`TelemetryError::BadRegion`]) and nothing is emitted.
    pub fn session(
        telemetry: &TelemetryClient,
        now_s: f64,
        event: &SessionEvent<'_>,
    ) -> Result<bool, TelemetryError> {
        if !valid_region(event.region) {
            return Err(TelemetryError::BadRegion(event.region.to_string()));
        }
        if !telemetry.consent().allows(EventClass::Session) {
            return Ok(false);
        }
        let wait = match event.action {
            SessionAction::Matched => event.wait_ms,
            _ => 0,
        };
        telemetry.emit(
            "online.session",
            now_s,
            &[
                ("action", Prop::Str(event.action.as_str().into())),
                ("mode_id", Prop::Int(i64::from(event.mode_id))),
                ("region", Prop::Str(event.region.into())),
                ("players", Prop::Int(i64::from(event.players))),
                ("wait_ms", Prop::Int(i64::from(wait))),
            ],
        )
    }

    /// Emits `online.error` for a service call that failed: which call and how, never why in
    /// words.
    pub fn online_error(
        telemetry: &TelemetryClient,
        now_s: f64,
        call: OnlineCall,
        failure: OnlineFailure,
    ) -> Result<bool, TelemetryError> {
        if !telemetry.consent().allows(EventClass::Session) {
            return Ok(false);
        }
        telemetry.emit(
            "online.error",
            now_s,
            &[
                ("service", Prop::Str(call.service().as_str().into())),
                ("call", Prop::Str(call.as_str().into())),
                ("kind", Prop::Str(failure.kind().into())),
                ("status", Prop::Str(failure.status().as_str().into())),
            ],
        )
    }
}

/// Below this many connections `net.server` reports its round-trip percentiles, its loss and
/// its byte sums as 0, so one player's figures are never a row of their own.
pub const MIN_PERCENTILE_CONNECTIONS: usize = 5;

/// How often a server reports, in seconds: the spec's budget row, not a setting.
pub const SERVER_REPORT_S: f64 = 1.0;

/// A dedicated server's network reporter: every link together, once a second, as `net.server`.
/// It has no call that emits an event about one connection.
#[derive(Clone, Debug, Default)]
pub struct ServerNetReporter {
    last_s: Option<f64>,
    connects: u64,
    disconnects: u64,
    timeouts: u64,
    /// Reused across reports.
    rtts: Vec<f32>,
}

impl ServerNetReporter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Counts a remote client that connected. Emits nothing.
    pub fn connected(&mut self) {
        self.connects += 1;
    }

    /// Counts a remote client that left; a timeout is counted as both. Emits nothing.
    pub fn disconnected(&mut self, reason: DisconnectCode) {
        self.disconnects += 1;
        if reason == DisconnectCode::Timeout {
            self.timeouts += 1;
        }
    }

    /// Whether a report is due: call it every tick and gather the links only when it is true.
    pub fn due(&self, now_s: f64) -> bool {
        self.last_s.is_none_or(|t| now_s - t >= SERVER_REPORT_S)
    }

    /// Emits `net.server` when one is due: `links` are the connected remote clients (never a
    /// connecting slot or a local seat) and `bots` the live local seats, counted apart so they
    /// are never averaged into a player figure. Byte counts are the links' rates over about the
    /// last second, summed. Returns whether the sink kept an event.
    pub fn report(
        &mut self,
        telemetry: &TelemetryClient,
        now_s: f64,
        links: impl IntoIterator<Item = LinkSample>,
        bots: u32,
    ) -> bool {
        if !self.due(now_s) {
            return false;
        }
        self.last_s = Some(now_s);
        let counts = (self.connects, self.disconnects, self.timeouts);
        (self.connects, self.disconnects, self.timeouts) = (0, 0, 0);
        if !telemetry.consent().allows(EventClass::Perf) {
            return false;
        }
        self.rtts.clear();
        let (mut loss, mut up, mut down) = (0.0f64, 0u64, 0u64);
        for link in links {
            self.rtts.push(link.rtt_ms);
            loss += f64::from(link.loss_pct);
            up += u64::from(link.up_bytes_per_s);
            down += u64::from(link.down_bytes_per_s);
        }
        let n = self.rtts.len();
        self.rtts.sort_unstable_by(f32::total_cmp);
        let percentile = |p: usize| {
            if n < MIN_PERCENTILE_CONNECTIONS {
                return 0.0;
            }
            // Nearest rank: the smallest value with at least p% of the values at or below it.
            let rank = (n * p).div_ceil(100).max(1);
            f64::from(self.rtts[rank - 1])
        };
        // Below the floor every per-link figure is 0, not only the percentiles: with one or two
        // players the mean loss and the byte sums are a player's own figures (TELE-17).
        let floor = n < MIN_PERCENTILE_CONNECTIONS;
        let mean_loss = if floor || n == 0 {
            0.0
        } else {
            loss / n as f64
        };
        let (up, down) = if floor { (0, 0) } else { (up, down) };
        telemetry
            .emit(
                "net.server",
                now_s,
                &[
                    ("connections", int(n as u64)),
                    ("bots", Prop::Int(i64::from(bots))),
                    ("rtt_p50_ms", Prop::Float(percentile(50))),
                    ("rtt_p95_ms", Prop::Float(percentile(95))),
                    ("loss_pct", Prop::Float(mean_loss)),
                    ("up_bytes", int(up)),
                    ("down_bytes", int(down)),
                    ("connects", int(counts.0)),
                    ("disconnects", int(counts.1)),
                    ("timeouts", int(counts.2)),
                ],
            )
            .unwrap_or(false)
    }
}

#[cfg(feature = "net")]
mod adapters {
    use euc_netcode::{InterpolationClock, LocalSeats, PredictionStats};
    use euc_transport::{
        ConnectionId, ConnectionState, DisconnectReason, Endpoint, TransportEvents, TransportStats,
    };

    use super::{DisconnectCode, LinkSample, NetReporter, PredictionSample, ServerNetReporter};
    use crate::TelemetryClient;

    impl From<&TransportStats> for LinkSample {
        fn from(s: &TransportStats) -> Self {
            Self {
                rtt_ms: s.srtt_ms,
                jitter_ms: s.jitter_ms,
                loss_pct: s.loss_ratio * 100.0,
                up_bytes: s.bytes_sent,
                down_bytes: s.bytes_received,
                resends: s.per_channel.iter().map(|c| c.resends).sum(),
                mtu: s.mtu,
                up_bytes_per_s: s.send_bytes_per_sec,
                down_bytes_per_s: s.recv_bytes_per_sec,
            }
        }
    }

    impl From<DisconnectReason> for DisconnectCode {
        fn from(reason: DisconnectReason) -> Self {
            match reason {
                DisconnectReason::Timeout => DisconnectCode::Timeout,
                DisconnectReason::Closed => DisconnectCode::Closed,
                DisconnectReason::Kicked | DisconnectReason::Banned => DisconnectCode::Removed,
                DisconnectReason::TokenExpired => DisconnectCode::TokenExpired,
                DisconnectReason::ProtocolError => DisconnectCode::ProtocolError,
                DisconnectReason::ServerFull => DisconnectCode::ServerFull,
                DisconnectReason::LayoutMismatch => DisconnectCode::LayoutMismatch,
                // The enum is non-exhaustive: a reason added later is `other` until it is
                // given a code here and in the registry.
                _ => DisconnectCode::Other,
            }
        }
    }

    impl PredictionSample {
        /// From the client's prediction counters and its interpolation clock, which holds the
        /// delay and the starved-frame counts.
        pub fn from_netcode(prediction: &PredictionStats, clock: &InterpolationClock) -> Self {
            let interp = clock.stats();
            Self {
                rollbacks: prediction.rollbacks,
                resimulated: prediction.ticks_resimulated,
                resyncs: prediction.resyncs,
                too_old: prediction.too_old,
                interp_frames: interp.frames,
                interp_starved: interp.starved_frames,
                interp_delay_ms: clock.delay_ms(),
            }
        }
    }

    /// A server's links for [`ServerNetReporter::report`](super::ServerNetReporter::report):
    /// the endpoint's connected remote clients. Slots still connecting are left out, and so is
    /// a local seat, which is never a transport connection anyway.
    pub fn server_links(endpoint: &Endpoint) -> impl Iterator<Item = LinkSample> + '_ {
        endpoint
            .connections()
            .filter(|c| c.is_connected() && !c.id().is_local_seat())
            .map(|c| LinkSample::from(c.stats()))
    }

    /// The live local seats, for `net.server`'s `bots`.
    pub fn server_bots(seats: &LocalSeats) -> u32 {
        u32::try_from(seats.len()).unwrap_or(u32::MAX)
    }

    /// A client's network telemetry (TELE-23): a [`NetReporter`] stepped from the client's
    /// endpoint. The host owns one beside its connection and calls
    /// [`step`](Self::step) once a tick, after its `Endpoint::poll`. It finds the client's one
    /// connection on the endpoint and reports its life: `net.connect` when it comes up (with the
    /// handshake measured from the first step that saw it connecting), `net.stats` and, when
    /// the host passes its prediction counters, `net.prediction` once per
    /// `1 / telemetry.perf_hz` seconds while it is up, and `net.disconnect` with the
    /// [`DisconnectCode`] of transport's reason when it ends. A later connection is a new life.
    ///
    /// The connection id is a local handle: it is held here to follow the connection and never
    /// reaches an event, and neither does an address or a token. Consent is the reporter's:
    /// without it, or with `telemetry.upload` off, nothing is kept.
    #[derive(Clone, Debug, Default)]
    pub struct ClientNetTelemetry {
        reporter: NetReporter,
        /// The connection followed, and whether it has connected.
        link: Option<(ConnectionId, bool)>,
    }

    impl ClientNetTelemetry {
        pub fn new() -> Self {
            Self::default()
        }

        /// Steps the reporter once: `events` are what this tick's `Endpoint::poll` produced on
        /// `endpoint`, and `prediction` the client's prediction counters and interpolation
        /// clock when it predicts. They are read only when a sample is due. Returns how many
        /// events the sink kept.
        pub fn step(
            &mut self,
            telemetry: &TelemetryClient,
            endpoint: &Endpoint,
            events: &TransportEvents,
            prediction: Option<(&PredictionStats, &InterpolationClock)>,
            now_s: f64,
        ) -> usize {
            let mut kept = 0;
            if let Some((id, _)) = self.link
                && let Some((_, reason)) = events.disconnected.iter().find(|(d, _)| *d == id)
            {
                self.link = None;
                let code = DisconnectCode::from(*reason);
                kept += usize::from(self.reporter.disconnected(telemetry, now_s, code) == Ok(true));
            }
            // A followed connection gone from the endpoint with no `disconnected` event (transport
            // always sends one today) is let go, so a later connection is found as a new life
            // (TELE-23 review, N3). Its life sends no `net.disconnect`: there is no reason to give.
            if let Some((id, _)) = self.link
                && endpoint.connection(id).is_none()
            {
                self.link = None;
            }
            if self.link.is_none() {
                let Some(conn) = endpoint.connections().find(|c| !c.id().is_local_seat()) else {
                    return kept;
                };
                match conn.state() {
                    ConnectionState::Connecting | ConnectionState::Challenged => {
                        self.reporter.connecting(now_s);
                        self.link = Some((conn.id(), false));
                    }
                    // First seen up: connected now, with no handshake to measure.
                    ConnectionState::Connected => self.link = Some((conn.id(), false)),
                    _ => return kept,
                }
            }
            let Some((id, up)) = self.link else {
                return kept;
            };
            let Some(conn) = endpoint.connection(id).filter(|c| c.is_connected()) else {
                return kept;
            };
            if !up {
                self.link = Some((id, true));
                let mtu = conn.stats().mtu;
                kept += usize::from(self.reporter.connected(telemetry, now_s, mtu) == Ok(true));
                // The first sample after a connect only opens its window.
            }
            if self.reporter.due(telemetry, now_s) {
                let link = LinkSample::from(conn.stats());
                let prediction = prediction.map(|(p, c)| PredictionSample::from_netcode(p, c));
                kept += self
                    .reporter
                    .sample(telemetry, now_s, &link, prediction.as_ref());
            }
            kept
        }
    }

    /// A dedicated server's network telemetry (TELE-23): a [`ServerNetReporter`] stepped from
    /// the server's endpoint. The server loop owns one and calls [`step`](Self::step) once a
    /// tick, after its `Endpoint::poll`, with a [`TelemetryClient`] opened under the operator's
    /// configuration and [`SessionId::for_this_run`](crate::SessionId::for_this_run). It counts
    /// the remote clients that connected and left (a local seat is neither) and emits
    /// `net.server` once every [`SERVER_REPORT_S`](super::SERVER_REPORT_S) seconds over
    /// [`server_links`] and [`server_bots`]. It emits nothing about one connection.
    #[derive(Clone, Debug, Default)]
    pub struct ServerNetTelemetry {
        reporter: ServerNetReporter,
    }

    impl ServerNetTelemetry {
        pub fn new() -> Self {
            Self::default()
        }

        /// Steps the reporter once: `events` are what this tick's `Endpoint::poll` produced on
        /// `endpoint`, and `seats` the server's local seats. Returns whether the sink kept a
        /// `net.server` event.
        pub fn step(
            &mut self,
            telemetry: &TelemetryClient,
            endpoint: &Endpoint,
            events: &TransportEvents,
            seats: &LocalSeats,
            now_s: f64,
        ) -> bool {
            for id in &events.connected {
                if !id.is_local_seat() {
                    self.reporter.connected();
                }
            }
            for (id, reason) in &events.disconnected {
                if !id.is_local_seat() {
                    self.reporter.disconnected(DisconnectCode::from(*reason));
                }
            }
            if !self.reporter.due(now_s) {
                return false;
            }
            self.reporter
                .report(telemetry, now_s, server_links(endpoint), server_bots(seats))
        }
    }
}

#[cfg(feature = "net")]
pub use adapters::{server_bots, server_links, ClientNetTelemetry, ServerNetTelemetry};

/// Seconds on the endpoint's clock since `origin`: the time the telemetry drivers are stepped
/// with, so a handshake and a report window are measured on the clock the poll ran on.
#[cfg(feature = "net")]
pub fn seconds_since(origin: euc_transport::NetInstant, now: euc_transport::NetInstant) -> f64 {
    now.as_micros().saturating_sub(origin.as_micros()) as f64 / 1e6
}
