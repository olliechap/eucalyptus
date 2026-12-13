//! The contract test (ONLN-01): the SDK and an independent reader of the same wire messages, the
//! in-process fake, agree on every call; every type survives the wire; replies are polled,
//! time out and are cancelled without a runtime; bad replies are errors, never panics.

use std::net::SocketAddr;
use std::task::Poll;
use std::time::{Duration, Instant};

use euc_online::*;
use euc_transport::{
    Channel, ChannelLayout, ClientId, Endpoint, EndpointDesc, Key, LoopbackNet, NetInstant,
    TokenMinter, TransportEvents, USER_DATA_BYTES,
};
use prost::Message;

const PROTOCOL: u64 = 0x4555_435f_4f4e_4c4e;
const NOW_S: u64 = 1_000;

fn server_addr() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 40_000))
}

fn token_key() -> Key {
    Key::derive("euc online contract test", b"server")
}

fn fake() -> FakeOnline {
    let mut config = FakeConfig::new(PROTOCOL, token_key(), server_addr());
    config.now_s = NOW_S;
    config.image = ImageDigest([7; 32]);
    FakeOnline::new(config)
}

fn dev(token: &str) -> PlatformToken {
    PlatformToken {
        platform: "dev".into(),
        token: token.as_bytes().to_vec(),
    }
}

/// Starts a call on a client and waits for it.
macro_rules! run {
    ($client:ident, $call:expr) => {{
        let call = $call;
        wait(&mut $client, call)
    }};
}

/// Polls until ready, at most 100 times.
fn wait<T: OnlineTransport, R>(
    client: &mut OnlineClient<T>,
    mut call: Call<R>,
) -> Result<R, OnlineError> {
    for _ in 0..100 {
        if let Poll::Ready(result) = client.poll(&mut call) {
            return result;
        }
    }
    panic!("{:?} never finished", call.method());
}

fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("events", Channel::Reliable { ordered: true }, 6)
        .build()
        .unwrap()
}

#[test]
fn queue_allocate_and_join_end_to_end() {
    let mut client = OnlineClient::new(fake());
    client.transport_mut().set_latency_polls(2);
    let profile = run!(client, client_login(&mut client, "player-one")).unwrap();
    assert!(client.is_logged_in());
    assert_eq!(profile.name, format!("dev-{:x}", profile.account.0));
    // The same platform token is the same account.
    let again = run!(client, client_login(&mut client, "player-one")).unwrap();
    assert_eq!(again.account, profile.account);

    let party = run!(client, client.create_party().unwrap()).unwrap();
    let request = MatchRequest {
        party,
        mode: ModeId(3),
        regions: vec![RegionId("local".into())],
        crossplay: true,
        transport: PlayTransport::Udp,
    };
    let ticket = run!(client, client.queue(&request).unwrap()).unwrap();
    assert_eq!(ticket.request, request);
    assert_eq!(ticket.state, TicketState::Queued);
    assert_eq!(ticket.queued_at_s, NOW_S);
    assert_eq!(ticket.rating, SkillRating::default());

    // Nothing proposed yet: accepting fails the way a service does.
    let err = run!(client, client.accept(ticket.id).unwrap()).unwrap_err();
    assert!(matches!(
        err,
        OnlineError::Status {
            code: StatusCode::FailedPrecondition,
            ..
        }
    ));
    assert_eq!(client.transport_mut().propose_all(), 1);
    let allocation = run!(client, client.accept(ticket.id).unwrap()).unwrap();
    assert_eq!(allocation.endpoint, server_addr());
    assert_eq!(allocation.image, ImageDigest([7; 32]));
    assert_eq!(
        client.transport().ticket(ticket.id).unwrap().state,
        TicketState::Allocated
    );
    assert_eq!(
        client.transport().log(),
        [
            Method::Login,
            Method::Login,
            Method::CreateParty,
            Method::Queue,
            Method::Accept,
            Method::Accept
        ]
    );

    // The allocation's connect token, carried over the wire, opens a real server.
    let net = LoopbackNet::new();
    let mut server = Endpoint::loopback(
        EndpointDesc::server(PROTOCOL, layout(), token_key()),
        &net,
        server_addr(),
    )
    .unwrap();
    let mut player = Endpoint::loopback(
        EndpointDesc::client(PROTOCOL, layout()),
        &net,
        SocketAddr::from(([127, 0, 0, 1], 41_000)),
    )
    .unwrap();
    let start = NetInstant::from_secs(NOW_S);
    let id = player.connect(start, allocation.token).unwrap();
    let mut events = TransportEvents::default();
    for ms in 0..100 {
        let now = start.add_millis(ms * 10);
        player.flush(now).unwrap();
        server.poll(now, &mut events).unwrap();
        server.flush(now).unwrap();
        player.poll(now, &mut events).unwrap();
    }
    assert!(player.connection(id).is_some_and(|c| c.is_connected()));
    assert_eq!(server.connected_count(), 1);
}

fn client_login(client: &mut OnlineClient<FakeOnline>, token: &str) -> Call<PlayerProfile> {
    client.login(dev(token)).unwrap()
}

/// ONLN-31 on the matchmaker's path: a WebTransport match gets the region's gateway, a UDP one
/// none, and a region with none refuses a WebTransport match and leaves its ticket proposed.
#[test]
fn a_web_match_is_told_its_gateway() {
    let gateway = "https://127.0.0.1:4433/play";
    for (has_gateway, transport) in [
        (true, PlayTransport::WebTransport),
        (true, PlayTransport::Udp),
        (false, PlayTransport::WebTransport),
    ] {
        let mut fake = fake();
        if has_gateway {
            fake.config_mut()
                .web_gateways
                .insert(RegionId("local".into()), gateway.into());
        }
        let mut client = OnlineClient::new(fake);
        run!(client, client_login(&mut client, "web-player")).unwrap();
        let party = run!(client, client.create_party().unwrap()).unwrap();
        let request = MatchRequest {
            party,
            mode: ModeId(3),
            regions: vec![RegionId("local".into())],
            crossplay: false,
            transport,
        };
        let ticket = run!(client, client.queue(&request).unwrap()).unwrap();
        assert_eq!(ticket.request.transport, transport);
        assert_eq!(client.transport_mut().propose_all(), 1);
        let accepted = run!(client, client.accept(ticket.id).unwrap());
        let state = client.transport().ticket(ticket.id).unwrap().state;
        match (has_gateway, transport) {
            (true, PlayTransport::WebTransport) => {
                assert_eq!(accepted.unwrap().web_gateway.as_deref(), Some(gateway));
                assert_eq!(state, TicketState::Allocated);
            }
            (true, PlayTransport::Udp) => {
                assert_eq!(accepted.unwrap().web_gateway, None);
                assert_eq!(state, TicketState::Allocated);
            }
            _ => {
                assert!(
                    matches!(
                        &accepted,
                        Err(OnlineError::Status { code: StatusCode::FailedPrecondition, message })
                            if message == euc_online::session::NO_WEB_GATEWAY
                    ),
                    "{accepted:?}"
                );
                assert_eq!(state, TicketState::Proposed);
            }
        }
    }
}

/// A gateway URL that is not https, or an unknown transport, is refused from the wire.
#[test]
fn a_bad_gateway_or_transport_from_the_wire_is_refused() {
    let mut w = wire::ServerAllocation::from(&allocation());
    for bad in [
        "http://gw/play",
        "https://",
        "https:///play",
        "https://a b/",
        "",
    ] {
        w.web_gateway = Some(bad.into());
        assert!(ServerAllocation::try_from(w.clone()).is_err(), "{bad}");
    }
    w.web_gateway = Some(format!("https://{}", "a".repeat(WEB_GATEWAY_URL_MAX)));
    assert!(ServerAllocation::try_from(w.clone()).is_err());
    w.web_gateway = None;
    assert_eq!(ServerAllocation::try_from(w).unwrap().web_gateway, None);
    let mut m = wire::MatchRequest::from(&MatchRequest {
        party: PartyId(1),
        mode: ModeId(1),
        regions: vec![],
        crossplay: false,
        transport: PlayTransport::Udp,
    });
    m.transport = 7;
    assert!(MatchRequest::try_from(m).is_err());
}

#[test]
fn the_fake_refuses_what_a_service_refuses() {
    let mut client = OnlineClient::new(fake());
    // Calls that need a login start nothing before one.
    assert_eq!(client.create_party().unwrap_err(), OnlineError::NotLoggedIn);
    assert!(client.transport().log().is_empty());
    let steam = PlatformToken {
        platform: "steam".into(),
        token: b"ticket".to_vec(),
    };
    let err = run!(client, client.login(steam).unwrap()).unwrap_err();
    assert!(matches!(
        err,
        OnlineError::Status {
            code: StatusCode::Unauthenticated,
            ..
        }
    ));
    assert!(!client.is_logged_in());

    // Another player's party cannot be queued, and another player's ticket not accepted.
    let mut a = OnlineClient::new(fake());
    run!(a, a.login(dev("a")).unwrap()).unwrap();
    let party = run!(a, a.create_party().unwrap()).unwrap();
    let request = MatchRequest {
        party: PartyId(party.0 ^ 1),
        mode: ModeId(1),
        regions: Vec::new(),
        crossplay: false,
        transport: PlayTransport::Udp,
    };
    let err = run!(a, a.queue(&request).unwrap()).unwrap_err();
    assert!(matches!(
        err,
        OnlineError::Status {
            code: StatusCode::PermissionDenied,
            ..
        }
    ));
    let err = run!(a, a.accept(TicketId(42)).unwrap()).unwrap_err();
    assert!(matches!(
        err,
        OnlineError::Status {
            code: StatusCode::NotFound,
            ..
        }
    ));
}

/// Call deadlines are wall time, as the SDK stamps them.
#[allow(clippy::disallowed_methods)]
fn wall_now() -> Instant {
    Instant::now()
}

// The timing tests below use `blocked()` as their repeatable call: `create_party` succeeds
// once per account since ONLN-03.

#[test]
fn replies_are_polled_time_out_and_cancel() {
    let mut client = OnlineClient::with_timeout(fake(), Duration::from_secs(5));
    client.transport_mut().set_latency_polls(3);
    let mut call = client.login(dev("p")).unwrap();
    let now = wall_now();
    for _ in 0..3 {
        assert!(client.poll_at(&mut call, now).is_pending());
    }
    assert!(matches!(client.poll_at(&mut call, now), Poll::Ready(Ok(_))));
    // Polled again after it finished.
    assert_eq!(
        client.poll_at(&mut call, now),
        Poll::Ready(Err(OnlineError::Cancelled))
    );

    // A call the service never answers times out at its deadline and is cancelled.
    client.transport_mut().hold(Method::ListBlocked);
    let mut call = client.blocked().unwrap();
    assert!(client.poll_at(&mut call, wall_now()).is_pending());
    let deadline = call.deadline();
    assert_eq!(
        client.poll_at(&mut call, deadline),
        Poll::Ready(Err(OnlineError::Timeout))
    );
    assert_eq!(client.transport().cancelled(), 1);
    assert_eq!(client.transport().in_flight(), 0);

    // Giving up on a call cancels it on the transport.
    let call = client.blocked().unwrap();
    assert_eq!(client.transport().in_flight(), 1);
    client.cancel(call);
    assert_eq!(client.transport().in_flight(), 0);
    assert_eq!(client.transport().cancelled(), 2);

    // A dropped call is abandoned: with no reply, the transport holds it until its deadline,
    // then forgets it whether or not anyone polls it.
    let call = client.blocked().unwrap();
    let deadline = call.deadline();
    drop(call);
    assert_eq!(client.transport().in_flight(), 1);
    client
        .transport_mut()
        .reap(deadline - Duration::from_millis(1));
    assert_eq!(client.transport().in_flight(), 1);
    client.transport_mut().reap(deadline);
    assert_eq!(client.transport().in_flight(), 0);
    assert_eq!(client.transport().cancelled(), 2);
}

#[test]
fn a_reply_in_time_survives_a_late_poll() {
    let mut client = OnlineClient::with_timeout(fake(), Duration::from_secs(5));

    // The reply arrives at once; the owner stalls past the deadline, and still gets it.
    let mut call = client.login(dev("late")).unwrap();
    let deadline = call.deadline();
    client
        .transport_mut()
        .reap(deadline + Duration::from_secs(1));
    assert!(matches!(
        client.poll_at(&mut call, deadline + Duration::from_secs(1)),
        Poll::Ready(Ok(_))
    ));

    // A reply that arrives after a few polls, still by the deadline, is kept too.
    client.transport_mut().set_latency_polls(2);
    let mut call = client.blocked().unwrap();
    let deadline = call.deadline();
    let early = deadline - Duration::from_secs(1);
    assert!(client.poll_at(&mut call, early).is_pending());
    assert!(client.poll_at(&mut call, early).is_pending());
    client.transport_mut().reap(deadline);
    assert!(matches!(
        client.poll_at(&mut call, deadline),
        Poll::Ready(Ok(_))
    ));

    // No reply by the deadline: the transport forgets the call, and the client says Timeout,
    // not Cancelled.
    client.transport_mut().set_latency_polls(5);
    let mut call = client.blocked().unwrap();
    let deadline = call.deadline();
    client.transport_mut().reap(deadline);
    assert_eq!(client.transport().in_flight(), 0);
    assert_eq!(
        client.poll_at(&mut call, deadline),
        Poll::Ready(Err(OnlineError::Timeout))
    );
    assert_eq!(client.transport().cancelled(), 0);

    // An abandoned reply is kept for the linger past its deadline, then forgotten.
    client.transport_mut().set_latency_polls(0);
    let call = client.blocked().unwrap();
    let deadline = call.deadline();
    drop(call);
    client.transport_mut().reap(deadline);
    assert_eq!(client.transport().in_flight(), 1);
    client
        .transport_mut()
        .reap(deadline + REPLY_LINGER - Duration::from_millis(1));
    assert_eq!(client.transport().in_flight(), 1);
    client.transport_mut().reap(deadline + REPLY_LINGER);
    assert_eq!(client.transport().in_flight(), 0);
}

/// A transport that answers every call with fixed bytes.
struct Canned(Vec<u8>);

impl OnlineTransport for Canned {
    fn start(
        &mut self,
        _: Method,
        _: Option<&[u8]>,
        _: Vec<u8>,
        _: Instant,
    ) -> Result<CallId, OnlineError> {
        Ok(CallId(1))
    }
    fn poll(&mut self, _: CallId) -> CallPoll {
        CallPoll::Ready(Ok(self.0.clone()))
    }
    fn cancel(&mut self, _: CallId) {}
}

/// One allocation, minted once (minting draws fresh keys).
fn allocation() -> ServerAllocation {
    static ALLOCATION: std::sync::OnceLock<ServerAllocation> = std::sync::OnceLock::new();
    ALLOCATION.get_or_init(mint_allocation).clone()
}

fn mint_allocation() -> ServerAllocation {
    ServerAllocation {
        region: RegionId("eu-west".into()),
        endpoint: server_addr(),
        token: TokenMinter::new(PROTOCOL, token_key())
            .mint_random(
                ClientId(5),
                &[server_addr()],
                NOW_S,
                30,
                10,
                [3; USER_DATA_BYTES],
            )
            .unwrap(),
        resource_class: ResourceClass("standard-150".into()),
        image: ImageDigest([9; 32]),
        web_gateway: Some("https://gw.local.test:4433/play".into()),
    }
}

#[test]
fn bad_replies_are_errors_not_panics() {
    let good = euc_online::wire::ServerAllocation::from(&allocation()).encode_to_vec();
    let accept = |bytes: Vec<u8>| {
        let mut client = logged_in(bytes);
        run!(client, client.accept(TicketId(1)).unwrap())
    };
    assert_eq!(accept(good.clone()).unwrap(), allocation());
    // Every truncation either reads (a shorter message can still be valid protobuf) or is an
    // error; none panics, and none reads back as the full allocation.
    for len in 0..good.len() {
        match accept(good[..len].to_vec()) {
            Ok(a) => assert_ne!(a, allocation()),
            Err(OnlineError::BadReply(_)) => {}
            Err(other) => panic!("{other:?}"),
        }
    }
    // Byte flips at every offset.
    for at in 0..good.len() {
        for value in [0x00, 0xff, 0x80] {
            let mut bytes = good.clone();
            bytes[at] = value;
            let _ = accept(bytes);
        }
    }
    // Wrong lengths and missing fields are named.
    let mut w = euc_online::wire::ServerAllocation::from(&allocation());
    w.image.pop();
    assert_eq!(
        accept(w.encode_to_vec()).unwrap_err(),
        OnlineError::BadReply("image digest is 31 bytes, not 32".into())
    );
    let mut w = euc_online::wire::ServerAllocation::from(&allocation());
    w.token = None;
    assert_eq!(
        accept(w.encode_to_vec()).unwrap_err(),
        OnlineError::BadReply("allocation token is missing".into())
    );
    let mut w = euc_online::wire::ServerAllocation::from(&allocation());
    w.endpoint = "not an address".into();
    assert!(matches!(
        accept(w.encode_to_vec()),
        Err(OnlineError::BadReply(_))
    ));
    // Account ids of any length but 16 are refused, in a profile and in a session's players.
    for len in [0, 8, 15, 17] {
        let mut w = euc_online::wire::PlayerProfile::from(&profile());
        w.account = vec![1; len];
        let mut client = OnlineClient::new(Canned(
            euc_online::wire::LoginResponse {
                profile: Some(w),
                auth_token: vec![1],
                telemetry_id: 0,
                residency_region: String::new(),
            }
            .encode_to_vec(),
        ));
        assert_eq!(
            run!(client, client.login(dev("x")).unwrap()).unwrap_err(),
            OnlineError::BadReply(format!("account is {len} bytes, not 16"))
        );
        assert!(!client.is_logged_in());
        let mut session = euc_online::wire::Session::from(&session());
        session.players.push(vec![2; len]);
        assert_eq!(
            Session::try_from(session).unwrap_err(),
            OnlineError::BadReply(format!("account is {len} bytes, not 16"))
        );
    }
    // A login with no auth token does not log the client in.
    let mut client = OnlineClient::new(Canned(
        euc_online::wire::LoginResponse {
            profile: Some((&profile()).into()),
            auth_token: Vec::new(),
            telemetry_id: 0,
            residency_region: String::new(),
        }
        .encode_to_vec(),
    ));
    assert!(run!(client, client.login(dev("x")).unwrap()).is_err());
    assert!(!client.is_logged_in());
}

/// A client logged in over a canned transport that then answers every call with `bytes`.
fn logged_in(bytes: Vec<u8>) -> OnlineClient<Canned> {
    let login = euc_online::wire::LoginResponse {
        profile: Some((&profile()).into()),
        auth_token: vec![1],
        telemetry_id: 0,
        residency_region: String::new(),
    }
    .encode_to_vec();
    let mut client = OnlineClient::new(Canned(login));
    run!(client, client.login(dev("x")).unwrap()).unwrap();
    client.transport_mut().0 = bytes;
    client
}

fn session() -> Session {
    Session {
        id: SessionId(0x0123_4567_89ab_cdef_0011_2233_4455_6677),
        mode: ModeId(1),
        region: RegionId("eu-west".into()),
        tick_hz: 60,
        player_cap: 150,
        players: vec![AccountId(1), AccountId(u128::MAX)],
    }
}

fn profile() -> PlayerProfile {
    PlayerProfile {
        account: AccountId(77),
        name: "Ash".into(),
        platforms: vec![PlatformLink {
            platform: "steam".into(),
            platform_account: "7656".into(),
        }],
        ratings: vec![(
            ModeId(2),
            SkillRating {
                mu: 31.5,
                sigma: 2.25,
                matches: 40,
            },
        )],
        sanctions: vec![
            Sanction {
                kind: SanctionKind::RankedBan,
                until_s: Some(2_000_000_000),
                reason: "smurfing".into(),
            },
            Sanction {
                kind: SanctionKind::VoiceMute,
                until_s: None,
                reason: String::new(),
            },
        ],
    }
}

/// Encodes through the wire type and back.
fn round_trip<T, W>(value: &T) -> T
where
    W: Message + Default + for<'a> From<&'a T>,
    T: TryFrom<W, Error = OnlineError>,
{
    let bytes = W::from(value).encode_to_vec();
    T::try_from(W::decode(bytes.as_slice()).unwrap()).unwrap()
}

#[test]
fn every_type_survives_the_wire() {
    use euc_online::wire;
    let request = MatchRequest {
        party: PartyId(u128::MAX - 5),
        mode: ModeId(9),
        regions: vec![RegionId("eu-west".into()), RegionId("us-east".into())],
        crossplay: true,
        transport: PlayTransport::WebTransport,
    };
    assert_eq!(round_trip::<_, wire::MatchRequest>(&request), request);
    for state in [
        TicketState::Queued,
        TicketState::Proposed,
        TicketState::Accepted,
        TicketState::Allocated,
        TicketState::Failed,
        TicketState::Cancelled,
    ] {
        let ticket = MatchTicket {
            id: TicketId(1 << 100),
            request: request.clone(),
            state,
            queued_at_s: 123,
            rating: SkillRating::default(),
        };
        assert_eq!(round_trip::<_, wire::MatchTicket>(&ticket), ticket);
    }
    assert_eq!(
        round_trip::<_, wire::ServerAllocation>(&allocation()),
        allocation()
    );
    assert_eq!(round_trip::<_, wire::PlayerProfile>(&profile()), profile());
    let session = session();
    assert_eq!(round_trip::<_, wire::Session>(&session), session);
    let config = MatchConfig {
        session: session.clone(),
        tick_hz: 60,
        map: AssetId(99),
    };
    assert_eq!(round_trip::<_, wire::MatchConfig>(&config), config);
    let result = MatchResult {
        session: session.id,
        placements: vec![Placement {
            account: AccountId(1),
            team: 2,
            place: 1,
        }],
        schema_hash: 0xdead_beef,
        signature: vec![5; 64],
    };
    assert_eq!(round_trip::<_, wire::MatchResult>(&result), result);
    let entry = LedgerEntry {
        account: AccountId(8),
        currency: 1,
        delta: -250,
        reason: "store".into(),
        idempotency_key: vec![1, 2, 3],
        schema_hash: 4,
    };
    assert_eq!(round_trip::<_, wire::LedgerEntry>(&entry), entry);
    let channel = VoiceChannel {
        id: VoiceChannelId(3),
        kind: VoiceKind::Proximity,
        speakers_cap: 8,
    };
    assert_eq!(
        VoiceChannel::try_from(wire::VoiceChannel::from(channel)).unwrap(),
        channel
    );
    let frame = VoiceFrame {
        speaker: 4,
        seq: 9,
        opus: vec![0xfc; 60],
    };
    assert_eq!(VoiceFrame::from(wire::VoiceFrame::from(&frame)), frame);
    // An unset enum or a missing idempotency key is refused, not defaulted.
    let mut w = wire::MatchTicket::from(&MatchTicket {
        id: TicketId(1),
        request,
        state: TicketState::Queued,
        queued_at_s: 0,
        rating: SkillRating::default(),
    });
    w.state = 0;
    assert!(MatchTicket::try_from(w).is_err());
    let mut w = wire::LedgerEntry::from(&entry);
    w.idempotency_key.clear();
    assert!(LedgerEntry::try_from(w).is_err());
}

#[test]
fn method_paths_come_from_the_protos() {
    let paths: Vec<&str> = Method::ALL.iter().map(|m| m.path()).collect();
    assert_eq!(
        paths,
        [
            "/euc.online.v1.Accounts/Login",
            "/euc.online.v1.Accounts/GetProfile",
            "/euc.online.v1.Accounts/GetProfileBytes",
            "/euc.online.v1.Accounts/PutProfileBytes",
            "/euc.online.v1.Accounts/ExportAccount",
            "/euc.online.v1.Accounts/DeleteAccount",
            "/euc.online.v1.Parties/CreateParty",
            "/euc.online.v1.Parties/GetParty",
            "/euc.online.v1.Parties/InviteToParty",
            "/euc.online.v1.Parties/ListInvites",
            "/euc.online.v1.Parties/AcceptInvite",
            "/euc.online.v1.Parties/DeclineInvite",
            "/euc.online.v1.Parties/LeaveParty",
            "/euc.online.v1.Parties/KickMember",
            "/euc.online.v1.Social/SetPresence",
            "/euc.online.v1.Social/GetPresence",
            "/euc.online.v1.Social/Block",
            "/euc.online.v1.Social/Unblock",
            "/euc.online.v1.Social/ListBlocked",
            "/euc.online.v1.Matchmaker/Queue",
            "/euc.online.v1.Matchmaker/Accept",
            "/euc.online.v1.Sessions/CreatePrivateSession",
            "/euc.online.v1.Sessions/JoinSession",
            "/euc.online.v1.Sessions/GetSession",
            "/euc.online.v1.Sessions/EndSession",
            "/euc.online.v1.Regions/ListRegions",
        ]
    );
}

#[test]
fn the_sdk_has_no_service_dependencies() {
    // `xtask check-server` refuses an async runtime anywhere in the closure; this names the
    // service stack the review line means, in the SDK's own manifest.
    let manifest =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    let deps = manifest
        .split("[dependencies]")
        .nth(1)
        .unwrap()
        .split("\n[")
        .next()
        .unwrap();
    for name in [
        "tonic", "hyper", "http", "h2", "tower", "axum", "tokio", "reqwest",
    ] {
        assert!(
            !deps
                .lines()
                .any(|l| l.split([' ', '=']).next() == Some(name)),
            "{name}"
        );
    }
    // Debug output never shows a platform token or an auth token.
    let token = dev("secret-platform-token");
    assert!(!format!("{token:?}").contains("secret"));
}

/// One fake service shared by every client of a contract run.
#[derive(Clone)]
struct SharedFake(std::rc::Rc<std::cell::RefCell<FakeOnline>>);

impl OnlineTransport for SharedFake {
    fn start(
        &mut self,
        method: Method,
        auth: Option<&[u8]>,
        request: Vec<u8>,
        deadline: std::time::Instant,
    ) -> Result<CallId, OnlineError> {
        self.0.borrow_mut().start(method, auth, request, deadline)
    }
    fn poll(&mut self, call: CallId) -> CallPoll {
        self.0.borrow_mut().poll(call)
    }
    fn cancel(&mut self, call: CallId) {
        self.0.borrow_mut().cancel(call)
    }
}

struct FakeHarness(SharedFake);

impl euc_online::contract::Harness for FakeHarness {
    type Transport = SharedFake;
    fn client(&mut self) -> OnlineClient<SharedFake> {
        OnlineClient::new(self.0.clone())
    }
    fn token(&mut self, name: &str) -> PlatformToken {
        dev(name)
    }
    fn foreign_token(&mut self, _name: &str) -> Option<PlatformToken> {
        None
    }
    fn pump(&mut self, _client: &mut OnlineClient<SharedFake>) {}
    fn advance(&mut self, secs: u64) {
        let mut fake = self.0 .0.borrow_mut();
        let now = fake.config_mut().now_s;
        fake.set_now_s(now + secs);
    }
    fn set_party_cap(&mut self, cap: u32) {
        self.0 .0.borrow_mut().social_mut().set_cap(cap);
    }
    fn set_residency_region(&mut self, region: &str) {
        self.0 .0.borrow_mut().config_mut().residency_region = region.into();
    }
    fn set_mint_limits(&mut self, limits: MintConfig) {
        self.0 .0.borrow_mut().set_mint_limits(limits);
    }
    fn session_server(&mut self) -> (SocketAddr, String) {
        (server_addr(), "local".into())
    }
    fn regions(&mut self) -> Vec<Region> {
        contract_regions()
    }
    fn web_gateway(&mut self) -> String {
        CONTRACT_GATEWAY.into()
    }
}

/// The gateway the contract run's first region has (ONLN-31).
const CONTRACT_GATEWAY: &str = "https://127.0.0.1:4433/play";

/// The two regions the contract run's fake is configured with.
fn contract_regions() -> Vec<Region> {
    vec![
        Region::parse("local=127.0.0.1:40001").unwrap(),
        Region::parse("far-2=[::1]:40002").unwrap(),
    ]
}

#[test]
fn the_fake_keeps_the_contract() {
    let mut fake = fake();
    fake.config_mut().regions = contract_regions();
    fake.config_mut()
        .web_gateways
        .insert(RegionId("local".into()), CONTRACT_GATEWAY.into());
    let fake = SharedFake(std::rc::Rc::new(std::cell::RefCell::new(fake)));
    euc_online::contract::run_all(&mut FakeHarness(fake));
}

#[test]
fn debug_redacts_tokens() {
    use euc_online::wire;
    let canaries = [
        "canary-token",
        "canary-region",
        "canary-name",
        "canary-account",
        "canary-bytes",
    ];
    let link = wire::PlatformLink {
        platform: "dev".into(),
        platform_account: "canary-account".into(),
    };
    let profile = wire::PlayerProfile {
        account: vec![0; 16],
        name: "canary-name".into(),
        platforms: vec![link.clone()],
        ratings: Vec::new(),
        sanctions: Vec::new(),
    };
    let bytes = wire::ProfileBytes {
        data: b"canary-bytes".to_vec(),
        revision: 1,
        stamp_ms: 2,
    };
    let token = wire::ConnectToken {
        client_to_server_key: b"canary-token".to_vec(),
        server_to_client_key: b"canary-token".to_vec(),
        private_sealed: b"canary-token".to_vec(),
        nonce: b"canary-token".to_vec(),
        ..Default::default()
    };
    let telemetry = 0x0123_4567_89ab_cdef_u64;
    let printed = [
        format!(
            "{:?}",
            wire::LoginRequest {
                platform: "dev".into(),
                token: b"canary-token".to_vec()
            }
        ),
        format!(
            "{:?}",
            wire::LoginResponse {
                profile: Some(profile.clone()),
                auth_token: b"canary-token".to_vec(),
                telemetry_id: telemetry,
                residency_region: "canary-region".into(),
            }
        ),
        format!("{link:?}"),
        format!("{profile:?}"),
        format!("{bytes:?}"),
        format!(
            "{:?}",
            wire::PutProfileBytesRequest {
                data: b"canary-bytes".to_vec(),
                expected_revision: 1
            }
        ),
        format!(
            "{:?}",
            wire::AccountExport {
                profile: Some(profile.clone()),
                profile_bytes: Some(bytes.clone()),
                telemetry_id: telemetry,
                social: None,
                residency_region: "canary-region".into(),
                session: None,
            }
        ),
        format!("{token:?}"),
        format!(
            "{:?}",
            wire::ServerAllocation {
                token: Some(token.clone()),
                ..Default::default()
            }
        ),
        format!("{:?}", PlayerProfile::try_from(profile.clone()).unwrap()),
        format!(
            "{:?}",
            euc_online::ProfileBytes {
                data: b"canary-bytes".to_vec(),
                revision: 1,
                stamp_ms: 2
            }
        ),
        format!("{:?}", euc_online::TelemetryId(telemetry)),
    ];
    for text in &printed {
        for canary in canaries {
            let hex = canary
                .bytes()
                .map(|b| format!("{b}"))
                .collect::<Vec<_>>()
                .join(", ");
            assert!(!text.contains(canary), "{canary} in {text}");
            assert!(!text.contains(&hex), "{canary} bytes in {text}");
        }
        assert!(!text.contains(&telemetry.to_string()), "{text}");
        assert!(!text.contains("81985529216486895"), "{text}");
    }
    // The client prints neither its auth token nor its telemetry id.
    let mut client = OnlineClient::new(fake());
    let call = client.login(dev("canary-name")).unwrap();
    let mut call = call;
    let _ = client.poll(&mut call);
    let text = format!("{client:?}");
    assert!(text.contains("logged_in: true"), "{text}");
    assert!(!text.contains("TelemetryId"), "{text}");
}

/// No name, presence or blocked id prints in the `Debug` of the social messages, the SDK's
/// types or the export (ONLN-03).
#[test]
fn debug_redacts_names() {
    use euc_online::social::{BlockedAccount, SocialExport};
    use euc_online::{wire, Party, PartyInvite, PartyMember, Presence, PresenceState};
    let blocked_id = 0x0123_4567_89ab_cdef_0011_2233_4455_6677_u128;
    let id_hex = format!("{blocked_id:x}");
    let id_dec = blocked_id.to_string();
    let presence = Presence {
        state: PresenceState::InMatch,
        joinable: true,
        mode: Some(euc_online::ModeId(424_242)),
    };
    let member = PartyMember {
        account: AccountId(1),
        name: "canary-member".into(),
        joined_at_s: 5,
    };
    let party = Party {
        id: PartyId(2),
        leader: AccountId(1),
        members: vec![member.clone()],
        cap: 4,
        revision: 1,
    };
    let invite = PartyInvite {
        party: PartyId(2),
        inviter: AccountId(1),
        inviter_name: "canary-inviter".into(),
        expires_at_s: 9,
    };
    let export = SocialExport {
        blocked: vec![BlockedAccount {
            account: AccountId(blocked_id),
            since_s: 3,
        }],
        presence: Some(presence),
        ..Default::default()
    };
    let wire_export = wire::SocialExport::from(&export);
    let printed = [
        format!("{member:?}"),
        format!("{party:?}"),
        format!("{invite:?}"),
        format!("{presence:?}"),
        format!("{export:?}"),
        format!("{:?}", wire::Party::from(&party)),
        format!("{:?}", wire::PartyInvite::from(&invite)),
        format!("{:?}", wire::Presence::from(presence)),
        format!("{wire_export:?}"),
        format!(
            "{:?}",
            wire::ListBlockedResponse {
                blocked: wire_export.blocked.clone()
            }
        ),
        format!(
            "{:?}",
            wire::GetPresenceResponse {
                presences: vec![wire::AccountPresence {
                    account: vec![1; 16],
                    presence: Some(presence.into()),
                }]
            }
        ),
    ];
    for text in &printed {
        for canary in [
            "canary-member",
            "canary-inviter",
            "424242",
            "InMatch",
            "IN_MATCH",
        ] {
            assert!(!text.contains(canary), "{canary} in {text}");
        }
        assert!(!text.contains(&id_hex) && !text.contains(&id_dec), "{text}");
    }
}

/// A presence state the SDK does not know, `UNSPECIFIED` among them, reads as offline; the
/// strict reading the service uses refuses it.
#[test]
fn unknown_presence_state_reads_offline() {
    use euc_online::{wire, Presence};
    for state in [0, 99] {
        let w = wire::Presence {
            state,
            joinable: true,
            mode: 3,
        };
        assert_eq!(Presence::from_wire(&w), Presence::OFFLINE);
        assert!(Presence::from_wire_strict(&w).is_err());
    }
}

/// A transport whose calls wait until the test answers them.
#[derive(Default)]
struct Scripted {
    next: u64,
    replies: std::collections::BTreeMap<CallId, Result<Vec<u8>, OnlineError>>,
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
    fn poll(&mut self, call: CallId) -> CallPoll {
        match self.replies.remove(&call) {
            Some(reply) => CallPoll::Ready(reply),
            None => CallPoll::Pending,
        }
    }
    fn cancel(&mut self, call: CallId) {
        self.replies.remove(&call);
    }
}

fn scripted_login(client: &mut OnlineClient<Scripted>, auth: u8) {
    let reply = euc_online::wire::LoginResponse {
        profile: Some((&profile()).into()),
        auth_token: vec![auth],
        telemetry_id: 9,
        residency_region: String::new(),
    }
    .encode_to_vec();
    let call = client.login(dev("x")).unwrap();
    client.transport_mut().replies.insert(call.id(), Ok(reply));
    wait(client, call).unwrap();
}

fn unauthenticated() -> Result<Vec<u8>, OnlineError> {
    Err(OnlineError::Status {
        code: StatusCode::Unauthenticated,
        message: "not signed in".into(),
    })
}

/// A reply to a call started under an older session never logs out a newer one (#296 review,
/// N7): neither an `Unauthenticated` reply nor a successful deletion. The same replies under the
/// session they were started in do log out.
#[test]
fn a_stale_reply_never_clears_a_newer_session() {
    let mut client = OnlineClient::new(Scripted::default());
    scripted_login(&mut client, 1);
    let stale_get = client.get_profile().unwrap();
    let stale_delete = client.delete_account(profile().account).unwrap();
    scripted_login(&mut client, 2);

    client
        .transport_mut()
        .replies
        .insert(stale_get.id(), unauthenticated());
    assert!(wait(&mut client, stale_get).is_err());
    assert!(client.is_logged_in(), "a stale Unauthenticated logged out");

    let deleted = euc_online::wire::DeleteAccountResponse {}.encode_to_vec();
    client
        .transport_mut()
        .replies
        .insert(stale_delete.id(), Ok(deleted.clone()));
    wait(&mut client, stale_delete).unwrap();
    assert!(client.is_logged_in(), "a stale deletion logged out");
    assert_eq!(client.telemetry_id(), Some(TelemetryId(9)));

    let current = client.get_profile().unwrap();
    client
        .transport_mut()
        .replies
        .insert(current.id(), unauthenticated());
    assert!(wait(&mut client, current).is_err());
    assert!(!client.is_logged_in());

    scripted_login(&mut client, 3);
    let current = client.delete_account(profile().account).unwrap();
    client
        .transport_mut()
        .replies
        .insert(current.id(), Ok(deleted));
    wait(&mut client, current).unwrap();
    assert!(!client.is_logged_in());
    assert_eq!(client.telemetry_id(), None);
}

/// The SDK keeps the residency region exactly as the wire carried it, even one that is not a
/// region id: telemetry's own check pauses uploads on it (ONLN-13).
#[test]
fn an_invalid_region_from_the_wire_is_passed_on_unchanged() {
    let mut client = OnlineClient::new(Canned(
        euc_online::wire::LoginResponse {
            profile: Some((&profile()).into()),
            auth_token: vec![1],
            telemetry_id: 0,
            residency_region: "EU West".into(),
        }
        .encode_to_vec(),
    ));
    run!(client, client.login(dev("x")).unwrap()).unwrap();
    assert_eq!(client.residency_region(), Some("EU West"));
}

/// Queueing for a fleet region never changes the residency region. Fake only: this moves into
/// the contract when ONLN-08 serves `Queue`.
#[test]
fn queueing_never_changes_the_region() {
    let mut fake = fake();
    fake.config_mut().residency_region = "test-eu".into();
    let mut client = OnlineClient::new(fake);
    run!(client, client_login(&mut client, "queue-region")).unwrap();
    let party = run!(client, client.create_party().unwrap()).unwrap();
    let request = MatchRequest {
        party,
        mode: ModeId(3),
        regions: vec![RegionId("us-east".into())],
        crossplay: true,
        transport: PlayTransport::Udp,
    };
    run!(client, client.queue(&request).unwrap()).unwrap();
    run!(client, client_login(&mut client, "queue-region")).unwrap();
    assert_eq!(client.residency_region(), Some("test-eu"));
}
