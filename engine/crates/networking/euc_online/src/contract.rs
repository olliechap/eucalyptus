//! The accounts, parties and social contract (ONLN-02, ONLN-03): one suite of SDK-level checks
//! that runs against [`crate::FakeOnline`] in this crate's tests and against the real services
//! in `euc_online_svc`'s, so "the fake behaves like the service" is a test, not a hope. It holds
//! no keys: the harness mints sign-in tokens. Not part of the SDK's API.

use std::task::Poll;
use std::time::Duration;
use web_time::Instant;

use crate::session::{MintConfig, NO_SUCH_SESSION, PRIVATE_SESSION_TICK_HZ};
use crate::social::{
    InviteRecord, PartyMembership, INVITE_BURST, INVITE_LIFE_S, INVITE_REFILL_S, MAX_PARTY_INVITES,
    MAX_PRESENCE_QUERY, PARTY_IDLE_S, PRESENCE_TTL_S,
};
use crate::{
    AccountId, Call, Method, ModeId, OnlineClient, OnlineError, OnlineTransport, PartyId,
    PlatformToken, Presence, PresenceState, RegionId, SessionId, StatusCode, PROFILE_BYTES_MAX,
};

/// What the suite needs from a set-up: fresh clients on one service, sign-in tokens, and a way
/// to move the bytes while a call is in flight.
pub trait Harness {
    type Transport: OnlineTransport;
    /// A new client on the same service, logged out.
    fn client(&mut self) -> OnlineClient<Self::Transport>;
    /// A token the service accepts for the dev identity `name`.
    fn token(&mut self, name: &str) -> PlatformToken;
    /// A well-formed dev token the service must refuse (another key), when the service checks
    /// keys; `None` for the keyless fake.
    fn foreign_token(&mut self, name: &str) -> Option<PlatformToken>;
    /// Moves bytes for `client`'s calls; a no-op for the fake.
    fn pump(&mut self, client: &mut OnlineClient<Self::Transport>);
    /// Moves the service's clock forward by `secs`, so invites, presence and idle members
    /// expire and the invite bucket refills.
    fn advance(&mut self, secs: u64);
    /// Sets the service's party cap (`online.party_cap`, clamped to its range).
    fn set_party_cap(&mut self, cap: u32);
    /// Sets the residency region accounts made from now on get (ONLN-13): a region id, or empty
    /// for none. Accounts already made keep theirs.
    fn set_residency_region(&mut self, region: &str);
    /// Sets the mint limits (ONLN-04), with fresh buckets.
    fn set_mint_limits(&mut self, limits: MintConfig);
    /// The dedicated server private sessions name, and its fleet region.
    fn session_server(&mut self) -> (std::net::SocketAddr, String);
    /// The fleet regions the service is configured with, in order: two or more (ONLN-15).
    /// The first is [`Harness::session_server`]'s region.
    fn regions(&mut self) -> Vec<crate::Region>;
    /// The WebTransport gateway URL the first region's servers have (ONLN-31); the other
    /// regions' servers have none.
    fn web_gateway(&mut self) -> String;
}

/// How long [`wait`] pumps before it gives up.
const WAIT: Duration = Duration::from_secs(20);

/// Pumps and polls `call` until it is ready.
pub fn wait<H: Harness, R>(
    h: &mut H,
    client: &mut OnlineClient<H::Transport>,
    mut call: Call<R>,
) -> Result<R, OnlineError> {
    // Tests keep real time to bound the wait, off the fixed tick.
    #[allow(clippy::disallowed_methods)]
    let give_up = Instant::now() + WAIT;
    loop {
        h.pump(client);
        if let Poll::Ready(result) = client.poll(&mut call) {
            return result;
        }
        #[allow(clippy::disallowed_methods)]
        let now = Instant::now();
        assert!(now < give_up, "{:?} never finished", call.method());
        std::thread::yield_now();
    }
}

fn code<T: std::fmt::Debug>(result: Result<T, OnlineError>) -> StatusCode {
    match result {
        Err(OnlineError::Status { code, .. }) => code,
        other => panic!("expected a status, got {other:?}"),
    }
}

/// Runs every check.
pub fn run_all<H: Harness>(h: &mut H) {
    login_is_stable(h);
    sign_in_refusals(h);
    profile_bytes_round_trip(h);
    export_and_delete_round_trip(h);
    put_after_delete_is_unauthenticated(h);
    every_sdk_method_is_served(h);
    invite_accept_and_leave(h);
    blocked_players_cannot_invite(h);
    invite_outcomes_look_the_same_to_the_inviter(h);
    decline_is_invisible_and_quiets_the_inviter(h);
    a_later_block_never_changes_the_counterparts_view(h);
    invite_rate_limit_counts_every_outcome(h);
    one_pending_invite_per_inviter(h);
    accept_rechecks_every_rule(h);
    party_cap_holds(h);
    lowering_the_cap_removes_no_one(h);
    only_the_leader_invites_and_kicks(h);
    get_party_returns_only_the_callers_party(h);
    idle_members_are_reaped_with_handover(h);
    calls_are_safe_to_retry(h);
    presence_is_visible_only_inside_the_party(h);
    a_block_inside_a_party_hides_nothing_until_someone_leaves(h);
    every_offline_reply_is_the_same(h);
    presence_is_only_what_the_client_set(h);
    presence_expires(h);
    deletion_cascades(h);
    deleting_an_invitee_changes_nothing_the_inviter_sees(h);
    export_holds_the_social_record(h);
    block_entries_naming_a_deleted_account_stay_unchanged(h);
    login_returns_the_residency_region(h);
    an_account_without_a_region_logs_in_with_an_empty_one(h);
    the_region_is_fixed_at_creation(h);
    export_includes_the_region_and_deletion_removes_it(h);
    h.set_residency_region("");
    a_leader_creates_one_private_session(h);
    only_party_members_join(h);
    joining_returns_a_token_for_the_named_server(h);
    ending_a_session_stops_joins(h);
    a_disbanded_party_ends_its_session(h);
    join_session_answers_one_not_found_for_every_case(h);
    a_mint_over_the_account_limit_is_refused(h);
    a_mint_over_the_server_limit_is_refused(h);
    export_and_deletion_cover_the_session(h);
    regions_are_listed_and_a_session_runs_in_the_one_it_names(h);
    a_web_client_is_told_its_gateway_and_refused_where_there_is_none(h);
}

/// A first login makes an account; the next login of the same identity finds it, with the same
/// telemetry id, which is never 0. Another identity is another account.
pub fn login_is_stable<H: Harness>(h: &mut H) {
    let mut a = h.client();
    let token = h.token("contract-stable");
    let first = a.login(token).unwrap();
    let first = wait(h, &mut a, first).unwrap();
    let id = a.telemetry_id().expect("a telemetry id");
    assert_ne!(id.0, 0);
    assert_eq!(a.account(), Some(first.account));
    assert_eq!(first.platforms.len(), 1);
    assert_eq!(first.platforms[0].platform, "dev");

    let mut b = h.client();
    let token = h.token("contract-stable");
    let again = b.login(token).unwrap();
    let again = wait(h, &mut b, again).unwrap();
    assert_eq!(again.account, first.account);
    assert_eq!(b.telemetry_id(), Some(id));

    let profile = a.get_profile().unwrap();
    assert_eq!(wait(h, &mut a, profile).unwrap(), first);

    let mut c = h.client();
    let token = h.token("contract-other");
    let other = c.login(token).unwrap();
    let other = wait(h, &mut c, other).unwrap();
    assert_ne!(other.account, first.account);
    assert_ne!(c.telemetry_id(), Some(id));
}

/// An unknown platform is `InvalidArgument`; a known platform that is off, and a token from
/// another key, are `Unauthenticated`. Nothing is logged in after any of them.
pub fn sign_in_refusals<H: Harness>(h: &mut H) {
    let mut client = h.client();
    let unknown = PlatformToken {
        platform: "nope".into(),
        token: b"x".to_vec(),
    };
    let call = client.login(unknown).unwrap();
    assert_eq!(
        code(wait(h, &mut client, call)),
        StatusCode::InvalidArgument
    );
    let steam = PlatformToken {
        platform: "steam".into(),
        token: b"ticket".to_vec(),
    };
    let call = client.login(steam).unwrap();
    assert_eq!(
        code(wait(h, &mut client, call)),
        StatusCode::Unauthenticated
    );
    if let Some(foreign) = h.foreign_token("contract-foreign") {
        let call = client.login(foreign).unwrap();
        assert_eq!(
            code(wait(h, &mut client, call)),
            StatusCode::Unauthenticated
        );
    }
    assert!(!client.is_logged_in());
    assert_eq!(client.get_profile().unwrap_err(), OnlineError::NotLoggedIn);
}

/// Profile bytes: none stored is revision 0; each write adds 1; a stale revision is `Aborted`;
/// more than the cap is refused before it is sent.
pub fn profile_bytes_round_trip<H: Harness>(h: &mut H) {
    let mut client = h.client();
    let token = h.token("contract-bytes");
    let call = client.login(token).unwrap();
    wait(h, &mut client, call).unwrap();

    let call = client.profile_bytes().unwrap();
    let empty = wait(h, &mut client, call).unwrap();
    assert_eq!((empty.revision, empty.data.len()), (0, 0));

    let call = client
        .put_profile_bytes(b"(roaming: 1)".to_vec(), 0)
        .unwrap();
    let put = wait(h, &mut client, call).unwrap();
    assert_eq!(put.revision, 1);
    assert!(put.data.is_empty());
    assert!(put.stamp_ms > 0);

    let call = client.profile_bytes().unwrap();
    let got = wait(h, &mut client, call).unwrap();
    assert_eq!(
        (got.data.as_slice(), got.revision, got.stamp_ms),
        (b"(roaming: 1)".as_slice(), 1, put.stamp_ms)
    );

    // Someone else wrote first: the client reads, merges and writes again.
    let call = client.put_profile_bytes(b"stale".to_vec(), 0).unwrap();
    assert_eq!(code(wait(h, &mut client, call)), StatusCode::Aborted);
    let call = client.put_profile_bytes(Vec::new(), 1).unwrap();
    assert_eq!(wait(h, &mut client, call).unwrap().revision, 2);

    // The largest write goes; one byte more never leaves the client.
    let call = client
        .put_profile_bytes(vec![7; PROFILE_BYTES_MAX], 2)
        .unwrap();
    assert_eq!(wait(h, &mut client, call).unwrap().revision, 3);
    assert_eq!(
        code(client.put_profile_bytes(vec![7; PROFILE_BYTES_MAX + 1], 3)),
        StatusCode::ResourceExhausted
    );
}

/// Export holds the profile, the bytes and the telemetry id. Deletion needs the caller's own
/// account, logs the client out, stops every token of the account, and a later login of the
/// same identity makes a new account with a new telemetry id.
pub fn export_and_delete_round_trip<H: Harness>(h: &mut H) {
    let mut client = h.client();
    let token = h.token("contract-delete");
    let call = client.login(token).unwrap();
    let profile = wait(h, &mut client, call).unwrap();
    let telemetry = client.telemetry_id().unwrap();
    let call = client.put_profile_bytes(b"bytes".to_vec(), 0).unwrap();
    wait(h, &mut client, call).unwrap();

    let mut second = h.client();
    let token = h.token("contract-delete");
    let call = second.login(token).unwrap();
    wait(h, &mut second, call).unwrap();

    let call = client.export_account().unwrap();
    let export = wait(h, &mut client, call).unwrap();
    assert_eq!(export.profile, profile);
    assert_eq!(export.profile_bytes.data, b"bytes");
    assert_eq!(export.profile_bytes.revision, 1);
    assert_eq!(export.telemetry_id, Some(telemetry));

    let wrong = AccountId(profile.account.0 ^ 1);
    let call = client.delete_account(wrong).unwrap();
    assert_eq!(
        code(wait(h, &mut client, call)),
        StatusCode::InvalidArgument
    );
    assert!(client.is_logged_in());

    let call = client.delete_account(profile.account).unwrap();
    wait(h, &mut client, call).unwrap();
    assert!(!client.is_logged_in());
    assert_eq!(client.telemetry_id(), None);

    // The other session's token stopped working with the account.
    let call = second.get_profile().unwrap();
    assert_eq!(
        code(wait(h, &mut second, call)),
        StatusCode::Unauthenticated
    );
    assert!(!second.is_logged_in());

    let token = h.token("contract-delete");
    let call = client.login(token).unwrap();
    let fresh = wait(h, &mut client, call).unwrap();
    assert_ne!(fresh.account, profile.account);
    assert_ne!(client.telemetry_id(), Some(telemetry));
    let call = client.profile_bytes().unwrap();
    assert_eq!(wait(h, &mut client, call).unwrap().revision, 0);
}

/// A put from another session of a deleted account is `Unauthenticated` and brings nothing
/// back: a later login of the same identity finds a new account with no bytes.
pub fn put_after_delete_is_unauthenticated<H: Harness>(h: &mut H) {
    let mut client = h.client();
    let token = h.token("contract-put-after-delete");
    let call = client.login(token).unwrap();
    let profile = wait(h, &mut client, call).unwrap();
    let mut other = h.client();
    let token = h.token("contract-put-after-delete");
    let call = other.login(token).unwrap();
    wait(h, &mut other, call).unwrap();

    let call = client.delete_account(profile.account).unwrap();
    wait(h, &mut client, call).unwrap();
    let call = other.put_profile_bytes(b"back".to_vec(), 0).unwrap();
    assert_eq!(code(wait(h, &mut other, call)), StatusCode::Unauthenticated);
    assert!(!other.is_logged_in());

    let token = h.token("contract-put-after-delete");
    let call = client.login(token).unwrap();
    let fresh = wait(h, &mut client, call).unwrap();
    assert_ne!(fresh.account, profile.account);
    let call = client.profile_bytes().unwrap();
    let bytes = wait(h, &mut client, call).unwrap();
    assert_eq!((bytes.revision, bytes.data.len()), (0, 0));
}

/// The SDK's methods the service does not serve yet: the matchmaker's. The service's own
/// harness asserts each one is `Unimplemented` there, so a WP that serves one must take it out
/// of this list and check it in [`every_sdk_method_is_served`] in the same change (#296
/// review, N6).
pub const NOT_YET_SERVED: [Method; 2] = [Method::Queue, Method::Accept];

/// No call the SDK makes that the service serves is `Unimplemented`.
pub fn every_sdk_method_is_served<H: Harness>(h: &mut H) {
    let mut client = h.client();
    let token = h.token("contract-served");
    let call = client.login(token).unwrap();
    let profile = wait(h, &mut client, call).unwrap();
    let mut seen = Vec::new();
    for method in Method::ALL {
        let result = match method {
            Method::Login => {
                seen.push(method);
                continue;
            }
            Method::GetProfile => client
                .get_profile()
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::GetProfileBytes => client
                .profile_bytes()
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::PutProfileBytes => client
                .put_profile_bytes(Vec::new(), 0)
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::ExportAccount => client
                .export_account()
                .map(|c| wait(h, &mut client, c).map(drop)),
            // The wrong account is refused, so nothing is deleted.
            Method::DeleteAccount => client
                .delete_account(AccountId(profile.account.0 ^ 1))
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::CreateParty => client
                .create_party()
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::GetParty => client.party().map(|c| wait(h, &mut client, c).map(drop)),
            Method::InviteToParty => client
                .invite(AccountId(7))
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::ListInvites => client.invites().map(|c| wait(h, &mut client, c).map(drop)),
            Method::AcceptInvite => client
                .accept_invite(PartyId(7))
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::DeclineInvite => client
                .decline_invite(PartyId(7))
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::KickMember => client
                .kick(AccountId(7))
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::LeaveParty => client
                .leave_party()
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::SetPresence => client
                .set_presence(Presence::OFFLINE)
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::GetPresence => client
                .presence(&[AccountId(7)])
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::Block => client
                .block(AccountId(7))
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::Unblock => client
                .unblock(AccountId(7))
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::ListBlocked => client.blocked().map(|c| wait(h, &mut client, c).map(drop)),
            Method::CreatePrivateSession => client
                .create_private_session(ModeId(1))
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::JoinSession => client
                .join_session(SessionId(7))
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::GetSession => client
                .get_session()
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::EndSession => client
                .end_session()
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::ListRegions => client
                .list_regions()
                .map(|c| wait(h, &mut client, c).map(drop)),
            Method::Queue | Method::Accept => {
                assert!(NOT_YET_SERVED.contains(&method), "{method:?}");
                continue;
            }
        };
        let result = result.unwrap();
        assert!(
            !matches!(
                result,
                Err(OnlineError::Status {
                    code: StatusCode::Unimplemented,
                    ..
                })
            ),
            "{method:?}"
        );
        seen.push(method);
    }
    assert_eq!(seen.len() + NOT_YET_SERVED.len(), Method::ALL.len());
}

// ---- parties and the social graph (ONLN-03) ----------------------------------------------

/// A signed-in client for the dev identity `name`, and its account.
fn signed_in<H: Harness>(h: &mut H, name: &str) -> (OnlineClient<H::Transport>, AccountId) {
    let mut client = h.client();
    let token = h.token(name);
    let call = client.login(token).unwrap();
    let profile = wait(h, &mut client, call).unwrap();
    (client, profile.account)
}

/// Starts one SDK call on a client and waits for it.
macro_rules! call {
    ($h:expr, $client:expr, $start:ident ( $($arg:expr),* )) => {{
        let c = $client.$start($($arg),*).unwrap();
        wait($h, &mut $client, c)
    }};
}

fn online(mode: u32) -> Presence {
    Presence {
        state: PresenceState::Online,
        joinable: true,
        mode: Some(ModeId(mode)),
    }
}

/// Lets `secs` pass in steps under [`PARTY_IDLE_S`], with each client in `awake` polling its
/// invites after every step, as a signed-in client does, so none of them goes idle.
fn pass<H: Harness>(h: &mut H, secs: u64, awake: &mut [&mut OnlineClient<H::Transport>]) {
    let mut left = secs;
    while left > 0 {
        let step = left.min(PARTY_IDLE_S / 2);
        h.advance(step);
        left -= step;
        for client in awake.iter_mut() {
            call!(h, **client, invites()).unwrap();
        }
    }
}

/// A fresh account that is then deleted, and its id.
fn deleted<H: Harness>(h: &mut H, name: &str) -> AccountId {
    let (mut gone, id) = signed_in(h, name);
    call!(h, gone, delete_account(id)).unwrap();
    id
}

/// The invites `client` has out, as its export shows them.
fn sent<H: Harness>(h: &mut H, client: &mut OnlineClient<H::Transport>) -> Vec<InviteRecord> {
    let mut list = call!(h, *client, export_account())
        .unwrap()
        .social
        .invites_sent;
    list.sort_by_key(|i| i.account.0);
    list
}

/// Invite, accept and leave: the invitee sees the invite with the inviter's name, joins, and
/// the party reads the same for both; when the leader leaves, the earliest joiner leads; when
/// the last member leaves, the party is gone.
pub fn invite_accept_and_leave<H: Harness>(h: &mut H) {
    let (mut a, aid) = signed_in(h, "party-a");
    let (mut b, bid) = signed_in(h, "party-b");
    let (mut c, cid) = signed_in(h, "party-c");
    let party = call!(h, a, create_party()).unwrap();
    assert_eq!(
        code(call!(h, a, create_party())),
        StatusCode::FailedPrecondition
    );
    let created = call!(h, a, party()).unwrap();
    assert_eq!(
        (created.id, created.leader, created.revision),
        (party, aid, 1)
    );
    call!(h, a, invite(bid)).unwrap();
    call!(h, a, invite(cid)).unwrap();
    let invites = call!(h, b, invites()).unwrap();
    assert_eq!(invites.len(), 1);
    assert_eq!((invites[0].party, invites[0].inviter), (party, aid));
    // Names are each account's profile name.
    let a_name = call!(h, a, get_profile()).unwrap().name;
    let b_name = call!(h, b, get_profile()).unwrap().name;
    assert_eq!(invites[0].inviter_name, a_name);
    let joined = call!(h, b, accept_invite(party)).unwrap();
    assert_eq!((joined.leader, joined.revision), (aid, 2));
    assert_eq!(
        joined.members.iter().map(|m| m.account).collect::<Vec<_>>(),
        [aid, bid]
    );
    assert_eq!(joined.members[1].name, b_name);
    assert!(call!(h, b, invites()).unwrap().is_empty());
    assert_eq!(call!(h, a, party()).unwrap(), joined);
    call!(h, c, accept_invite(party)).unwrap();
    // The leader leaves: b joined first after a, so b leads.
    call!(h, a, leave_party()).unwrap();
    assert_eq!(code(call!(h, a, party())), StatusCode::NotFound);
    let now = call!(h, b, party()).unwrap();
    assert_eq!((now.leader, now.members.len(), now.revision), (bid, 2, 4));
    call!(h, b, leave_party()).unwrap();
    call!(h, c, leave_party()).unwrap();
    assert_eq!(code(call!(h, c, party())), StatusCode::NotFound);
    // The party is gone: an old invite to it cannot be used.
    assert_eq!(
        code(call!(h, a, accept_invite(party))),
        StatusCode::FailedPrecondition
    );
}

/// Blocked players cannot invite (the build spec's review line), in either direction and
/// whichever member the block is with. An invite a block stops is `Ok` and never delivered,
/// exactly like one to an account that does not exist. The caller's own block is the one
/// refusal.
pub fn blocked_players_cannot_invite<H: Harness>(h: &mut H) {
    let (mut lead, lid) = signed_in(h, "block-lead");
    let (mut member, mid) = signed_in(h, "block-member");
    let (mut x, xid) = signed_in(h, "block-x");
    let (mut y, yid) = signed_in(h, "block-y");
    let (mut z, zid) = signed_in(h, "block-z");
    let party = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(mid)).unwrap();
    call!(h, member, accept_invite(party)).unwrap();

    // x blocked the leader; y blocked a non-leader member; the member blocked z.
    call!(h, x, block(lid)).unwrap();
    call!(h, y, block(mid)).unwrap();
    call!(h, member, block(zid)).unwrap();
    for (invitee, client) in [(xid, &mut x), (yid, &mut y), (zid, &mut z)] {
        call!(h, lead, invite(invitee)).unwrap();
        assert!(call!(h, *client, invites()).unwrap().is_empty());
    }
    // The same answer for an account that does not exist.
    call!(h, lead, invite(AccountId(0x0bad_0bad))).unwrap();
    // The leader's own block is refused, with its fixed message.
    call!(h, lead, block(zid)).unwrap();
    match call!(h, lead, invite(zid)) {
        Err(OnlineError::Status { code, message }) => {
            assert_eq!(code, StatusCode::FailedPrecondition);
            assert_eq!(message, "unblock them first");
        }
        other => panic!("{other:?}"),
    }
    // With every block gone an invite goes through.
    call!(h, x, unblock(lid)).unwrap();
    call!(h, lead, invite(xid)).unwrap();
    assert_eq!(call!(h, x, invites()).unwrap().len(), 1);
    // And no blocked player can join.
    assert_eq!(
        code(call!(h, y, accept_invite(party))),
        StatusCode::FailedPrecondition
    );
    for c in [&mut lead, &mut member] {
        call!(h, *c, leave_party()).unwrap();
    }
}

/// The inviter cannot tell a delivered invite from one a block stops (whoever blocked whom),
/// one to an unknown id or one to a deleted account: the reply, the party's invite slots, the
/// invitee's presence, the inviter's export and the rate-limit charge are all the same.
pub fn invite_outcomes_look_the_same_to_the_inviter<H: Harness>(h: &mut H) {
    let (mut lead, lid) = signed_in(h, "same-lead");
    let (mut member, mid) = signed_in(h, "same-member");
    let party = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(mid)).unwrap();
    call!(h, member, accept_invite(party)).unwrap();
    let (mut plain, plain_id) = signed_in(h, "same-plain");
    let (mut blocks_lead, blocks_lead_id) = signed_in(h, "same-blocks-lead");
    let (mut blocks_member, blocks_member_id) = signed_in(h, "same-blocks-member");
    let (mut blocked, blocked_id) = signed_in(h, "same-blocked");
    call!(h, blocks_lead, block(lid)).unwrap();
    call!(h, blocks_member, block(mid)).unwrap();
    call!(h, member, block(blocked_id)).unwrap();
    for c in [
        &mut plain,
        &mut blocks_lead,
        &mut blocks_member,
        &mut blocked,
    ] {
        call!(h, *c, set_presence(online(3))).unwrap();
    }
    let unknown = AccountId(0x5a3e_0000_0bad);
    let gone = deleted(h, "same-deleted");
    let targets = [
        plain_id,
        blocks_lead_id,
        blocks_member_id,
        blocked_id,
        unknown,
        gone,
    ];
    // One already went (the member's); a fresh burst for the rest.
    pass(h, INVITE_REFILL_S * 2, &mut [&mut lead, &mut member]);
    for t in targets {
        call!(h, lead, invite(t)).unwrap();
    }
    // The presence of each reads the same.
    assert_eq!(
        call!(h, lead, presence(&targets)).unwrap(),
        [Presence::OFFLINE; 6]
    );
    // The export lists all six the same way.
    let list = sent(h, &mut lead);
    assert_eq!(list.len(), 6);
    assert!(list
        .iter()
        .all(|i| i.party == party && i.expires_at_s == list[0].expires_at_s));
    // Each was charged one: the burst has room for exactly the rest.
    let fill = INVITE_BURST as u128 - 6;
    for i in 0..fill {
        call!(h, lead, invite(AccountId(0x5a3e_0001_0000 + i))).unwrap();
    }
    assert_eq!(
        code(call!(h, lead, invite(AccountId(0x5a3e_0002_0000)))),
        StatusCode::ResourceExhausted
    );
    // Each holds a party slot: with a full bucket, the slots run out at exactly 16.
    pass(
        h,
        INVITE_REFILL_S * INVITE_BURST as u64,
        &mut [&mut lead, &mut member],
    );
    let held = 6 + fill as usize;
    for i in 0..(MAX_PARTY_INVITES - held) as u128 {
        call!(h, lead, invite(AccountId(0x5a3e_0003_0000 + i))).unwrap();
    }
    assert_eq!(
        code(call!(h, lead, invite(AccountId(0x5a3e_0004_0000)))),
        StatusCode::ResourceExhausted
    );
    // A refresh needs no slot, whatever the outcome was.
    call!(h, lead, invite(gone)).unwrap();
    call!(h, lead, invite(plain_id)).unwrap();
    // Only the plain invitee sees anything.
    assert_eq!(call!(h, plain, invites()).unwrap().len(), 1);
    for c in [&mut blocks_lead, &mut blocks_member, &mut blocked] {
        assert!(call!(h, *c, invites()).unwrap().is_empty());
    }
    for c in [&mut member, &mut lead] {
        call!(h, *c, leave_party()).unwrap();
    }
}

/// A decline leaves the invitee's list at once and changes nothing the inviter sees. Until the
/// declined invite's own expiry, further invites from that inviter are stopped silently.
pub fn decline_is_invisible_and_quiets_the_inviter<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "decline-lead");
    let (mut t, tid) = signed_in(h, "decline-t");
    let (mut u, uid) = signed_in(h, "decline-u");
    let party = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(tid)).unwrap();
    call!(h, lead, invite(uid)).unwrap();
    let before = sent(h, &mut lead);
    call!(h, t, decline_invite(party)).unwrap();
    assert!(call!(h, t, invites()).unwrap().is_empty());
    assert_eq!(sent(h, &mut lead), before);
    assert_eq!(
        code(call!(h, t, accept_invite(party))),
        StatusCode::FailedPrecondition
    );
    call!(h, lead, leave_party()).unwrap();
    // A repeat invite answers Ok and refreshes the inviter's record, but the decliner sees
    // nothing. A second inviter reads its export here: an account gets EXPORT_BURST exports
    // an hour (ONLN-17), fewer than this test's reads, and an hour outlives the invite.
    let (mut lead, _) = signed_in(h, "decline-lead2");
    let (mut t, tid) = signed_in(h, "decline-t2");
    let party = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(tid)).unwrap();
    let before = sent(h, &mut lead);
    call!(h, t, decline_invite(party)).unwrap();
    pass(h, INVITE_REFILL_S, &mut [&mut lead, &mut t, &mut u]);
    call!(h, lead, invite(tid)).unwrap();
    let after = sent(h, &mut lead);
    let rec = |l: &[InviteRecord], who| *l.iter().find(|i| i.account == who).unwrap();
    assert!(rec(&after, tid).expires_at_s > rec(&before, tid).expires_at_s);
    assert!(call!(h, t, invites()).unwrap().is_empty());
    // Once the declined invite would have expired, a new one is delivered.
    pass(h, INVITE_LIFE_S, &mut [&mut lead, &mut t, &mut u]);
    call!(h, lead, invite(tid)).unwrap();
    assert_eq!(call!(h, t, invites()).unwrap().len(), 1);
    call!(h, lead, leave_party()).unwrap();
}

/// A block never changes the other side's view: after the inviter blocks the invitee, the
/// invite stays in the invitee's list and accepting it fails; after the invitee blocks the
/// inviter, only the invitee's own list hides it, and the inviter's record is unchanged.
pub fn a_later_block_never_changes_the_counterparts_view<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "later-lead");
    let (mut t, tid) = signed_in(h, "later-t");
    let party = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(tid)).unwrap();
    call!(h, lead, block(tid)).unwrap();
    assert_eq!(call!(h, t, invites()).unwrap().len(), 1);
    assert_eq!(
        code(call!(h, t, accept_invite(party))),
        StatusCode::FailedPrecondition
    );
    call!(h, lead, unblock(tid)).unwrap();

    let (mut lead2, lead2_id) = signed_in(h, "later-lead2");
    let (mut v, vid) = signed_in(h, "later-v");
    call!(h, lead2, create_party()).unwrap();
    call!(h, lead2, invite(vid)).unwrap();
    let before = sent(h, &mut lead2);
    call!(h, v, block(lead2_id)).unwrap();
    assert!(call!(h, v, invites()).unwrap().is_empty());
    assert_eq!(sent(h, &mut lead2), before);
    for c in [&mut lead, &mut lead2] {
        call!(h, *c, leave_party()).unwrap();
    }
}

/// Every invite is charged to one bucket per account, whatever happens to it: delivered,
/// stopped, refreshed, quieted or to an unknown id. Leaving and starting over does not reset
/// it, and it refills one every [`INVITE_REFILL_S`].
pub fn invite_rate_limit_counts_every_outcome<H: Harness>(h: &mut H) {
    let (mut lead, lid) = signed_in(h, "rate-lead");
    let (_t, tid) = signed_in(h, "rate-t");
    let (mut b, bid) = signed_in(h, "rate-b");
    let (mut d, did) = signed_in(h, "rate-d");
    call!(h, b, block(lid)).unwrap();
    let party = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(did)).unwrap();
    call!(h, d, decline_invite(party)).unwrap();
    // 1 delivered (d, then declined), 1 delivered, 1 refreshed, 1 stopped, 1 quieted, and
    // unknown ids for the rest.
    call!(h, lead, invite(tid)).unwrap();
    call!(h, lead, invite(tid)).unwrap();
    call!(h, lead, invite(bid)).unwrap();
    call!(h, lead, invite(did)).unwrap();
    for i in 0..(INVITE_BURST as u128 - 5) {
        call!(h, lead, invite(AccountId(0x7a7e_0000 + i))).unwrap();
    }
    assert_eq!(
        code(call!(h, lead, invite(tid))),
        StatusCode::ResourceExhausted
    );
    call!(h, lead, leave_party()).unwrap();
    call!(h, lead, create_party()).unwrap();
    assert_eq!(
        code(call!(h, lead, invite(tid))),
        StatusCode::ResourceExhausted
    );
    pass(h, INVITE_REFILL_S, &mut [&mut lead]);
    call!(h, lead, invite(tid)).unwrap();
    assert_eq!(
        code(call!(h, lead, invite(tid))),
        StatusCode::ResourceExhausted
    );
    call!(h, lead, leave_party()).unwrap();
}

/// One pending invite per inviter and invitee: a repeat refreshes it, and an invite from the
/// same inviter's next party replaces it. Another inviter's is separate.
pub fn one_pending_invite_per_inviter<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "pair-lead");
    let (mut m, mid) = signed_in(h, "pair-m");
    let (mut other, _) = signed_in(h, "pair-other");
    let (mut t, tid) = signed_in(h, "pair-t");
    let first = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(mid)).unwrap();
    call!(h, m, accept_invite(first)).unwrap();
    call!(h, lead, invite(tid)).unwrap();
    call!(h, lead, invite(tid)).unwrap();
    assert_eq!(call!(h, t, invites()).unwrap().len(), 1);
    // The leader leaves (m now leads the first party) and invites t from a new one.
    call!(h, lead, leave_party()).unwrap();
    let second = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(tid)).unwrap();
    let list = call!(h, t, invites()).unwrap();
    assert_eq!(list.iter().map(|i| i.party).collect::<Vec<_>>(), [second]);
    call!(h, other, create_party()).unwrap();
    call!(h, other, invite(tid)).unwrap();
    assert_eq!(call!(h, t, invites()).unwrap().len(), 2);
    for c in [&mut lead, &mut m, &mut other] {
        call!(h, *c, leave_party()).unwrap();
    }
}

/// Accept checks every rule again, and each failure is the same `FailedPrecondition` with the
/// same message: never invited, expired, already in a party, a block made after the invite,
/// and a party that ended.
pub fn accept_rechecks_every_rule<H: Harness>(h: &mut H) {
    let (mut lead, lid) = signed_in(h, "recheck-lead");
    let (mut p, pid) = signed_in(h, "recheck-p");
    let (mut q, qid) = signed_in(h, "recheck-q");
    let party = call!(h, lead, create_party()).unwrap();
    let mut messages = Vec::new();
    let mut refused = |r: Result<crate::Party, OnlineError>| match r {
        Err(OnlineError::Status { code, message }) => {
            assert_eq!(code, StatusCode::FailedPrecondition);
            messages.push(message);
        }
        other => panic!("expected a refusal, got {other:?}"),
    };
    // Never invited.
    refused(call!(h, p, accept_invite(party)));
    // Expired.
    call!(h, lead, invite(pid)).unwrap();
    pass(h, INVITE_LIFE_S, &mut [&mut lead, &mut p]);
    refused(call!(h, p, accept_invite(party)));
    // Already in a party.
    call!(h, lead, invite(pid)).unwrap();
    call!(h, p, create_party()).unwrap();
    refused(call!(h, p, accept_invite(party)));
    call!(h, p, leave_party()).unwrap();
    // A block made after the invite, by the invitee against the leader, then lifted.
    call!(h, lead, invite(qid)).unwrap();
    call!(h, q, block(lid)).unwrap();
    refused(call!(h, q, accept_invite(party)));
    call!(h, q, unblock(lid)).unwrap();
    // With every rule met it joins.
    call!(h, p, accept_invite(party)).unwrap();
    // The party ends: q's invite to it goes.
    call!(h, p, leave_party()).unwrap();
    call!(h, lead, leave_party()).unwrap();
    refused(call!(h, q, accept_invite(party)));
    assert_eq!(messages.len(), 5);
    assert!(
        messages.iter().all(|m| m == "invite is no longer valid"),
        "{messages:?}"
    );
}

/// A party never holds more than its cap: an invite accepted once it is full is refused.
pub fn party_cap_holds<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "cap-lead");
    let party = call!(h, lead, create_party()).unwrap();
    let cap = call!(h, lead, party()).unwrap().cap as usize;
    let mut others = Vec::new();
    for i in 0..cap {
        let (client, id) = signed_in(h, &format!("cap-{i}"));
        call!(h, lead, invite(id)).unwrap();
        others.push(client);
    }
    let mut late = others.pop().unwrap();
    for client in &mut others {
        call!(h, *client, accept_invite(party)).unwrap();
    }
    assert_eq!(
        code(call!(h, late, accept_invite(party))),
        StatusCode::FailedPrecondition
    );
    assert_eq!(call!(h, lead, party()).unwrap().members.len(), cap);
    for client in &mut others {
        call!(h, *client, leave_party()).unwrap();
    }
    call!(h, lead, leave_party()).unwrap();
}

/// Lowering the cap removes no one; it stops joins until the party is under it.
pub fn lowering_the_cap_removes_no_one<H: Harness>(h: &mut H) {
    h.set_party_cap(3);
    let (mut lead, _) = signed_in(h, "lower-lead");
    let party = call!(h, lead, create_party()).unwrap();
    let mut members = Vec::new();
    for i in 0..2 {
        let (mut client, id) = signed_in(h, &format!("lower-{i}"));
        call!(h, lead, invite(id)).unwrap();
        call!(h, client, accept_invite(party)).unwrap();
        members.push(client);
    }
    let (mut late, late_id) = signed_in(h, "lower-late");
    call!(h, lead, invite(late_id)).unwrap();
    h.set_party_cap(2);
    let now = call!(h, lead, party()).unwrap();
    assert_eq!((now.members.len(), now.cap), (3, 2));
    assert_eq!(
        code(call!(h, late, accept_invite(party))),
        StatusCode::FailedPrecondition
    );
    for client in &mut members {
        call!(h, *client, leave_party()).unwrap();
    }
    call!(h, late, accept_invite(party)).unwrap();
    h.set_party_cap(crate::social::DEFAULT_PARTY_CAP);
    for c in [&mut late, &mut lead] {
        call!(h, *c, leave_party()).unwrap();
    }
}

/// Only the leader invites and kicks; a kicked member is out; kicking yourself is refused.
pub fn only_the_leader_invites_and_kicks<H: Harness>(h: &mut H) {
    let (mut lead, lid) = signed_in(h, "kick-lead");
    let (mut m, mid) = signed_in(h, "kick-m");
    let (_, oid) = signed_in(h, "kick-other");
    let party = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(mid)).unwrap();
    call!(h, m, accept_invite(party)).unwrap();
    assert_eq!(code(call!(h, m, invite(oid))), StatusCode::PermissionDenied);
    assert_eq!(code(call!(h, m, kick(lid))), StatusCode::PermissionDenied);
    assert_eq!(code(call!(h, lead, kick(lid))), StatusCode::InvalidArgument);
    call!(h, lead, kick(mid)).unwrap();
    assert_eq!(code(call!(h, m, party())), StatusCode::NotFound);
    let revision = call!(h, lead, party()).unwrap().revision;
    assert_eq!(revision, 3);
    // Out of a party, there is nothing to invite to or kick from.
    assert_eq!(
        code(call!(h, m, invite(oid))),
        StatusCode::FailedPrecondition
    );
    assert_eq!(code(call!(h, m, kick(oid))), StatusCode::FailedPrecondition);
    call!(h, lead, leave_party()).unwrap();
}

/// `GetParty` names no party: it reads the caller's own, or `NotFound` "not in a party".
pub fn get_party_returns_only_the_callers_party<H: Harness>(h: &mut H) {
    let (mut a, aid) = signed_in(h, "own-a");
    let (mut b, bid) = signed_in(h, "own-b");
    let party = call!(h, a, create_party()).unwrap();
    match call!(h, b, party()) {
        Err(OnlineError::Status { code, message }) => {
            assert_eq!(
                (code, message.as_str()),
                (StatusCode::NotFound, "not in a party")
            );
        }
        other => panic!("{other:?}"),
    }
    let own = call!(h, b, create_party()).unwrap();
    let got = call!(h, b, party()).unwrap();
    assert_eq!((got.id, got.leader), (own, bid));
    assert_ne!(own, party);
    assert_eq!(call!(h, a, party()).unwrap().leader, aid);
    for c in [&mut a, &mut b] {
        call!(h, *c, leave_party()).unwrap();
    }
}

/// A member with no call for [`PARTY_IDLE_S`] is removed; a leader removed so hands over to
/// the earliest remaining member by join order.
pub fn idle_members_are_reaped_with_handover<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "idle-lead");
    let (mut m, mid) = signed_in(h, "idle-m");
    let (mut n, nid) = signed_in(h, "idle-n");
    let party = call!(h, lead, create_party()).unwrap();
    for (client, id) in [(&mut m, mid), (&mut n, nid)] {
        call!(h, lead, invite(id)).unwrap();
        call!(h, *client, accept_invite(party)).unwrap();
    }
    pass(h, PARTY_IDLE_S, &mut [&mut m, &mut n]);
    let now = call!(h, n, party()).unwrap();
    assert_eq!(now.leader, mid);
    assert_eq!(
        now.members.iter().map(|x| x.account).collect::<Vec<_>>(),
        [mid, nid]
    );
    // The gone leader, back, is in no party.
    assert_eq!(code(call!(h, lead, party())), StatusCode::NotFound);
    for c in [&mut m, &mut n] {
        call!(h, *c, leave_party()).unwrap();
    }
}

/// Accept, leave, decline, block, unblock and a kick of a non-member are safe to retry.
pub fn calls_are_safe_to_retry<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "retry-lead");
    let (mut t, tid) = signed_in(h, "retry-t");
    let (_, xid) = signed_in(h, "retry-x");
    let party = call!(h, lead, create_party()).unwrap();
    call!(h, lead, invite(tid)).unwrap();
    let first = call!(h, t, accept_invite(party)).unwrap();
    assert_eq!(call!(h, t, accept_invite(party)).unwrap(), first);
    for _ in 0..2 {
        call!(h, lead, kick(xid)).unwrap();
        call!(h, t, decline_invite(PartyId(0x0dec))).unwrap();
        call!(h, t, block(xid)).unwrap();
    }
    assert_eq!(call!(h, t, blocked()).unwrap().len(), 1);
    for _ in 0..2 {
        call!(h, t, unblock(xid)).unwrap();
        call!(h, t, leave_party()).unwrap();
    }
    assert!(call!(h, t, blocked()).unwrap().is_empty());
    assert_eq!(call!(h, lead, party()).unwrap().members.len(), 1);
    call!(h, lead, leave_party()).unwrap();
}

/// Presence is visible only to members of the same party: an invite grants none, either way.
pub fn presence_is_visible_only_inside_the_party<H: Harness>(h: &mut H) {
    let (mut a, aid) = signed_in(h, "presence-a");
    let (mut b, bid) = signed_in(h, "presence-b");
    let (mut c, cid) = signed_in(h, "presence-c");
    for (client, mode) in [(&mut a, 1), (&mut b, 2), (&mut c, 3)] {
        call!(h, *client, set_presence(online(mode))).unwrap();
    }
    let off = Presence::OFFLINE;
    assert_eq!(
        call!(h, a, presence(&[aid, bid, cid])).unwrap(),
        [online(1), off, off]
    );
    let party = call!(h, a, create_party()).unwrap();
    call!(h, a, invite(bid)).unwrap();
    assert_eq!(call!(h, a, presence(&[bid])).unwrap(), [off]);
    assert_eq!(call!(h, b, presence(&[aid])).unwrap(), [off]);
    call!(h, b, accept_invite(party)).unwrap();
    assert_eq!(
        call!(h, b, presence(&[aid, cid])).unwrap(),
        [online(1), off]
    );
    assert_eq!(call!(h, a, presence(&[bid])).unwrap(), [online(2)]);
    assert_eq!(call!(h, c, presence(&[aid, bid])).unwrap(), [off, off]);
    assert_eq!(
        code(call!(h, a, presence(&[bid; MAX_PRESENCE_QUERY + 1]))),
        StatusCode::InvalidArgument
    );
    call!(h, b, leave_party()).unwrap();
    assert_eq!(call!(h, a, presence(&[bid])).unwrap(), [off]);
    call!(h, a, leave_party()).unwrap();
}

/// Inside a party a block hides nothing: both still see each other's presence and the party
/// lists both. The moment either leaves, presence and invites between them stop.
pub fn a_block_inside_a_party_hides_nothing_until_someone_leaves<H: Harness>(h: &mut H) {
    let (mut a, aid) = signed_in(h, "inside-a");
    let (mut b, bid) = signed_in(h, "inside-b");
    let party = call!(h, a, create_party()).unwrap();
    call!(h, a, invite(bid)).unwrap();
    call!(h, b, accept_invite(party)).unwrap();
    call!(h, a, set_presence(online(1))).unwrap();
    call!(h, b, set_presence(online(2))).unwrap();
    call!(h, b, block(aid)).unwrap();
    assert_eq!(call!(h, a, presence(&[bid])).unwrap(), [online(2)]);
    assert_eq!(call!(h, b, presence(&[aid])).unwrap(), [online(1)]);
    assert_eq!(call!(h, a, party()).unwrap().members.len(), 2);
    call!(h, b, leave_party()).unwrap();
    assert_eq!(call!(h, a, presence(&[bid])).unwrap(), [Presence::OFFLINE]);
    assert_eq!(call!(h, b, presence(&[aid])).unwrap(), [Presence::OFFLINE]);
    call!(h, a, invite(bid)).unwrap();
    assert!(call!(h, b, invites()).unwrap().is_empty());
    call!(h, a, leave_party()).unwrap();
}

/// Every offline reply is the same: appearing offline with a mode, not shown, blocked,
/// unknown, deleted and expired all read as [`Presence::OFFLINE`].
pub fn every_offline_reply_is_the_same<H: Harness>(h: &mut H) {
    let (mut v, vid) = signed_in(h, "offline-v");
    let (mut hiding, hiding_id) = signed_in(h, "offline-hiding");
    let (mut expiring, expiring_id) = signed_in(h, "offline-expiring");
    let (mut outside, outside_id) = signed_in(h, "offline-outside");
    let (mut blocker, blocker_id) = signed_in(h, "offline-blocker");
    let party = call!(h, v, create_party()).unwrap();
    for (client, id) in [(&mut hiding, hiding_id), (&mut expiring, expiring_id)] {
        call!(h, v, invite(id)).unwrap();
        call!(h, *client, accept_invite(party)).unwrap();
    }
    let appear_offline = Presence {
        state: PresenceState::Offline,
        joinable: true,
        mode: Some(ModeId(9)),
    };
    call!(h, hiding, set_presence(appear_offline)).unwrap();
    call!(h, expiring, set_presence(online(4))).unwrap();
    call!(h, outside, set_presence(online(5))).unwrap();
    call!(h, blocker, set_presence(online(6))).unwrap();
    call!(h, blocker, block(vid)).unwrap();
    let gone = deleted(h, "offline-deleted");
    pass(h, PRESENCE_TTL_S, &mut [&mut v, &mut hiding, &mut expiring]);
    call!(h, hiding, set_presence(appear_offline)).unwrap();
    call!(h, outside, set_presence(online(5))).unwrap();
    call!(h, blocker, set_presence(online(6))).unwrap();
    let asked = [
        hiding_id,
        expiring_id,
        outside_id,
        blocker_id,
        AccountId(0x000f_f11e),
        gone,
    ];
    assert_eq!(
        call!(h, v, presence(&asked)).unwrap(),
        [Presence::OFFLINE; 6]
    );
    // The one who appears offline sees their own reply the same way.
    assert_eq!(
        call!(h, hiding, presence(&[hiding_id])).unwrap(),
        [Presence::OFFLINE]
    );
    for c in [&mut hiding, &mut expiring, &mut v] {
        call!(h, *c, leave_party()).unwrap();
    }
}

/// No call but `SetPresence` makes an account show online.
pub fn presence_is_only_what_the_client_set<H: Harness>(h: &mut H) {
    let (mut a, _) = signed_in(h, "only-set-a");
    let (mut b, bid) = signed_in(h, "only-set-b");
    let party = call!(h, a, create_party()).unwrap();
    call!(h, a, invite(bid)).unwrap();
    call!(h, b, accept_invite(party)).unwrap();
    call!(h, b, party()).unwrap();
    call!(h, b, invites()).unwrap();
    call!(h, b, blocked()).unwrap();
    call!(h, b, get_profile()).unwrap();
    assert_eq!(call!(h, a, presence(&[bid])).unwrap(), [Presence::OFFLINE]);
    call!(h, b, set_presence(online(8))).unwrap();
    assert_eq!(call!(h, a, presence(&[bid])).unwrap(), [online(8)]);
    for c in [&mut b, &mut a] {
        call!(h, *c, leave_party()).unwrap();
    }
}

/// Presence lasts [`PRESENCE_TTL_S`] unless it is set again.
pub fn presence_expires<H: Harness>(h: &mut H) {
    let (mut a, aid) = signed_in(h, "expire-a");
    let expires = call!(h, a, set_presence(online(5))).unwrap();
    h.advance(PRESENCE_TTL_S / 2);
    assert_eq!(call!(h, a, presence(&[aid])).unwrap(), [online(5)]);
    let later = call!(h, a, set_presence(online(6))).unwrap();
    assert_eq!(later, expires + PRESENCE_TTL_S / 2);
    h.advance(PRESENCE_TTL_S / 2 + 1);
    assert_eq!(call!(h, a, presence(&[aid])).unwrap(), [online(6)]);
    h.advance(PRESENCE_TTL_S);
    assert_eq!(call!(h, a, presence(&[aid])).unwrap(), [Presence::OFFLINE]);
}

/// Deleting an account takes it out of its party (the earliest joiner then leads), drops its
/// invites both ways and its presence.
pub fn deletion_cascades<H: Harness>(h: &mut H) {
    let (mut a, aid) = signed_in(h, "cascade-a");
    let (mut b, bid) = signed_in(h, "cascade-b");
    let (mut c, cid) = signed_in(h, "cascade-c");
    let party = call!(h, a, create_party()).unwrap();
    call!(h, a, invite(bid)).unwrap();
    call!(h, b, accept_invite(party)).unwrap();
    call!(h, a, invite(cid)).unwrap();
    call!(h, a, set_presence(online(1))).unwrap();
    assert_eq!(call!(h, b, presence(&[aid])).unwrap(), [online(1)]);
    call!(h, a, delete_account(aid)).unwrap();
    let left = call!(h, b, party()).unwrap();
    assert_eq!((left.leader, left.members.len()), (bid, 1));
    assert!(call!(h, c, invites()).unwrap().is_empty());
    assert_eq!(call!(h, b, presence(&[aid])).unwrap(), [Presence::OFFLINE]);
    call!(h, b, leave_party()).unwrap();
}

/// When an invitee deletes their account, nothing the inviter sees changes, whether the
/// invite was delivered, stopped by the invitee's block or quieted by a decline: the records in
/// the inviter's export and the party's slots stay until each invite's own expiry (#303
/// review, B1).
pub fn deleting_an_invitee_changes_nothing_the_inviter_sees<H: Harness>(h: &mut H) {
    let (mut lead, lid) = signed_in(h, "gone-lead");
    let (mut plain, plain_id) = signed_in(h, "gone-plain");
    let (mut blocker, blocker_id) = signed_in(h, "gone-blocker");
    let (mut decliner, decliner_id) = signed_in(h, "gone-decliner");
    call!(h, blocker, block(lid)).unwrap();
    let party = call!(h, lead, create_party()).unwrap();
    for id in [plain_id, blocker_id, decliner_id] {
        call!(h, lead, invite(id)).unwrap();
    }
    call!(h, decliner, decline_invite(party)).unwrap();
    let before = sent(h, &mut lead);
    assert_eq!(before.len(), 3);
    assert!(before
        .iter()
        .all(|i| i.expires_at_s == before[0].expires_at_s));
    for (client, id) in [
        (&mut plain, plain_id),
        (&mut blocker, blocker_id),
        (&mut decliner, decliner_id),
    ] {
        call!(h, *client, delete_account(id)).unwrap();
    }
    assert_eq!(sent(h, &mut lead), before);
    // The three still hold their slots: thirteen more fill the party's sixteen.
    pass(h, INVITE_REFILL_S * INVITE_BURST as u64, &mut [&mut lead]);
    for i in 0..INVITE_BURST as u128 {
        call!(h, lead, invite(AccountId(0x60e_0000 + i))).unwrap();
    }
    pass(h, INVITE_REFILL_S * INVITE_BURST as u64, &mut [&mut lead]);
    for i in 0..(MAX_PARTY_INVITES - 3) as u128 - INVITE_BURST as u128 {
        call!(h, lead, invite(AccountId(0x60e_1000 + i))).unwrap();
    }
    assert_eq!(
        code(call!(h, lead, invite(AccountId(0x60e_2000)))),
        StatusCode::ResourceExhausted
    );
    // Each leaves at its own expiry: the party takes all MAX_PARTY_INVITES new invites, which
    // it can only if every old slot, the three deleted invitees' included, is free. This reads
    // the slots, not the export record: the account has used its EXPORT_BURST exports, one
    // comes back each EXPORT_REFILL_S (ONLN-17), and a sign-in does not last that long, so
    // the export record's expiry is not read here.
    pass(h, INVITE_LIFE_S, &mut [&mut lead]);
    for i in 0..INVITE_BURST as u128 {
        call!(h, lead, invite(AccountId(0x60e_3000 + i))).unwrap();
    }
    let rest = MAX_PARTY_INVITES as u128 - INVITE_BURST as u128;
    pass(h, INVITE_REFILL_S * rest as u64, &mut [&mut lead]);
    for i in 0..rest {
        call!(h, lead, invite(AccountId(0x60e_4000 + i))).unwrap();
    }
    call!(h, lead, leave_party()).unwrap();
}

/// The export holds the caller's social record: blocks with times, party membership, live
/// presence, and live invites sent and received. Never who blocked the caller, and never a
/// stopped invite on the invitee's side.
pub fn export_holds_the_social_record<H: Harness>(h: &mut H) {
    let (mut a, aid) = signed_in(h, "record-a");
    let (_b, bid) = signed_in(h, "record-b");
    let (mut c, cid) = signed_in(h, "record-c");
    let (mut d, did) = signed_in(h, "record-d");
    let (mut e, eid) = signed_in(h, "record-e");
    let (mut f, _) = signed_in(h, "record-f");
    // a blocks 30, then e; f blocks a, which a's export never shows.
    call!(h, a, block(AccountId(30))).unwrap();
    pass(h, 5, &mut []);
    call!(h, a, block(eid)).unwrap();
    call!(h, f, block(aid)).unwrap();
    call!(h, c, block(aid)).unwrap();
    // d invites a (shown); e, whom a blocked, invites a (not shown).
    let d_party = call!(h, d, create_party()).unwrap();
    call!(h, d, invite(aid)).unwrap();
    call!(h, e, create_party()).unwrap();
    call!(h, e, invite(aid)).unwrap();
    // a leads a party, invites b (delivered) and c (stopped: c blocked a), and sets presence.
    let party = call!(h, a, create_party()).unwrap();
    call!(h, a, invite(bid)).unwrap();
    call!(h, a, invite(cid)).unwrap();
    call!(h, a, set_presence(online(2))).unwrap();

    let export = call!(h, a, export_account()).unwrap().social;
    let blocked = &export.blocked;
    assert_eq!(
        blocked.iter().map(|b| b.account).collect::<Vec<_>>(),
        [AccountId(30), eid]
    );
    assert!(blocked[1].since_s >= blocked[0].since_s + 5);
    let joined = call!(h, a, party()).unwrap().members[0].joined_at_s;
    assert_eq!(
        export.party,
        Some(PartyMembership {
            party,
            joined_at_s: joined,
            leader: true,
        })
    );
    assert_eq!(export.presence, Some(online(2)));
    let mut sent = export
        .invites_sent
        .iter()
        .map(|i| (i.party, i.account))
        .collect::<Vec<_>>();
    sent.sort_by_key(|(_, a)| a.0);
    let mut want = vec![(party, bid), (party, cid)];
    want.sort_by_key(|(_, a)| a.0);
    assert_eq!(sent, want);
    assert_eq!(
        export
            .invites_received
            .iter()
            .map(|i| (i.party, i.account))
            .collect::<Vec<_>>(),
        [(d_party, did)]
    );
    // c's export holds no trace of a's stopped invite.
    assert!(call!(h, c, export_account())
        .unwrap()
        .social
        .invites_received
        .is_empty());
    for x in [&mut a, &mut d, &mut e] {
        call!(h, *x, leave_party()).unwrap();
    }
}

/// A block entry naming an account that is then deleted stays exactly as it was: `ListBlocked`
/// shows ids and times only, the same for live, deleted and unknown accounts.
pub fn block_entries_naming_a_deleted_account_stay_unchanged<H: Harness>(h: &mut H) {
    let (mut a, _) = signed_in(h, "stays-a");
    let (mut b, bid) = signed_in(h, "stays-b");
    call!(h, a, block(bid)).unwrap();
    call!(h, a, block(AccountId(0x00c0_ffee))).unwrap();
    let before = call!(h, a, blocked()).unwrap();
    call!(h, b, delete_account(bid)).unwrap();
    assert_eq!(call!(h, a, blocked()).unwrap(), before);
    assert_eq!(before.len(), 2);
}

/// Login returns the residency region the account was made with, the same at every login, and
/// the SDK keeps it until logout (ONLN-13).
pub fn login_returns_the_residency_region<H: Harness>(h: &mut H) {
    h.set_residency_region("contract-eu");
    let mut client = h.client();
    assert_eq!(client.residency_region(), None, "no session yet");
    let call = client.login(h.token("region-login")).unwrap();
    wait(h, &mut client, call).unwrap();
    assert_eq!(client.residency_region(), Some("contract-eu"));
    let mut again = h.client();
    let call = again.login(h.token("region-login")).unwrap();
    wait(h, &mut again, call).unwrap();
    assert_eq!(again.residency_region(), Some("contract-eu"));
}

/// An account made while the service had no region logs in with an empty one, `Some("")`.
pub fn an_account_without_a_region_logs_in_with_an_empty_one<H: Harness>(h: &mut H) {
    h.set_residency_region("");
    let (client, _) = signed_in(h, "region-none");
    assert_eq!(client.residency_region(), Some(""));
}

/// The region is fixed when the account is made: no served call that names anything changes it,
/// and neither does the service's default changing later.
pub fn the_region_is_fixed_at_creation<H: Harness>(h: &mut H) {
    h.set_residency_region("contract-a");
    let (mut a, _) = signed_in(h, "region-fixed-a");
    let (_, bid) = signed_in(h, "region-fixed-b");
    call!(h, a, create_party()).unwrap();
    call!(h, a, set_presence(online(3))).unwrap();
    call!(h, a, block(bid)).unwrap();
    call!(h, a, put_profile_bytes(b"region".to_vec(), 0)).unwrap();
    call!(h, a, leave_party()).unwrap();
    h.set_residency_region("contract-b");
    let (again, _) = signed_in(h, "region-fixed-a");
    assert_eq!(again.residency_region(), Some("contract-a"));
    let (other, _) = signed_in(h, "region-fixed-c");
    assert_eq!(other.residency_region(), Some("contract-b"));
}

/// Export holds the region as login returns it. Deletion removes it: a later login of the same
/// identity makes a new account with the service's default, not the old value.
pub fn export_includes_the_region_and_deletion_removes_it<H: Harness>(h: &mut H) {
    h.set_residency_region("contract-old");
    let (mut client, account) = signed_in(h, "region-delete");
    let export = call!(h, client, export_account()).unwrap();
    assert_eq!(export.residency_region, "contract-old");
    h.set_residency_region("contract-new");
    call!(h, client, delete_account(account)).unwrap();
    assert_eq!(client.residency_region(), None, "deletion logs out");
    let (mut fresh, _) = signed_in(h, "region-delete");
    assert_eq!(fresh.residency_region(), Some("contract-new"));
    let export = call!(h, fresh, export_account()).unwrap();
    assert_eq!(export.residency_region, "contract-new");
}

// ---- private sessions (ONLN-04) -----------------------------------------------------------

/// The status code and message of a refusal.
fn refusal<T: std::fmt::Debug>(result: Result<T, OnlineError>) -> (StatusCode, String) {
    match result {
        Err(OnlineError::Status { code, message }) => (code, message),
        other => panic!("expected a status, got {other:?}"),
    }
}

/// A party led by `lead` with `members` joined, and its id.
fn party_of<H: Harness>(
    h: &mut H,
    lead: &mut OnlineClient<H::Transport>,
    members: &mut [(&mut OnlineClient<H::Transport>, AccountId)],
) -> PartyId {
    let party = call!(h, *lead, create_party()).unwrap();
    for (client, id) in members.iter_mut() {
        call!(h, *lead, invite(*id)).unwrap();
        call!(h, **client, accept_invite(party)).unwrap();
    }
    party
}

/// Only the leader creates the party's session; a second call returns the same one. It holds
/// the party cap, the configured region and no players yet.
pub fn a_leader_creates_one_private_session<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "session-lead");
    let (mut member, mid) = signed_in(h, "session-member");
    let (mut alone, _) = signed_in(h, "session-alone");
    assert_eq!(
        refusal(call!(h, alone, create_private_session(ModeId(2)))),
        (StatusCode::FailedPrecondition, "not in a party".into())
    );
    party_of(h, &mut lead, &mut [(&mut member, mid)]);
    assert!(call!(h, lead, get_session()).unwrap().is_none());
    let session = call!(h, lead, create_private_session(ModeId(2))).unwrap();
    let (_, region) = h.session_server();
    assert_eq!(session.mode, ModeId(2));
    assert_eq!(session.region.0, region);
    assert_eq!(session.tick_hz, PRIVATE_SESSION_TICK_HZ);
    assert_eq!(
        u32::from(session.player_cap),
        crate::social::DEFAULT_PARTY_CAP
    );
    assert!(session.players.is_empty());
    assert_eq!(
        call!(h, lead, create_private_session(ModeId(3))).unwrap(),
        session
    );
    assert_eq!(
        refusal(call!(h, member, create_private_session(ModeId(2)))),
        (
            StatusCode::PermissionDenied,
            "only the leader can do that".into()
        )
    );
    assert_eq!(call!(h, member, get_session()).unwrap(), Some(session));
    assert!(call!(h, alone, get_session()).unwrap().is_none());
    call!(h, member, leave_party()).unwrap();
    call!(h, lead, leave_party()).unwrap();
}

/// Anyone outside the session's party gets `NotFound`, and no other answer.
pub fn only_party_members_join<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "members-lead");
    let (mut outsider, _) = signed_in(h, "members-outsider");
    let (mut other_lead, _) = signed_in(h, "members-other-lead");
    party_of(h, &mut lead, &mut []);
    let session = call!(h, lead, create_private_session(ModeId(1))).unwrap();
    call!(h, other_lead, create_party()).unwrap();
    for client in [&mut outsider, &mut other_lead] {
        assert_eq!(
            refusal(call!(h, *client, join_session(session.id))),
            (StatusCode::NotFound, NO_SUCH_SESSION.into())
        );
    }
    call!(h, lead, join_session(session.id)).unwrap();
    call!(h, lead, leave_party()).unwrap();
    call!(h, other_lead, leave_party()).unwrap();
}

/// A member's join returns a connect token for the server the session names, which expires
/// after the connect-token lifetime; `players` lists each member given one, once.
pub fn joining_returns_a_token_for_the_named_server<H: Harness>(h: &mut H) {
    let (mut lead, lid) = signed_in(h, "named-lead");
    let (mut member, mid) = signed_in(h, "named-member");
    party_of(h, &mut lead, &mut [(&mut member, mid)]);
    let session = call!(h, lead, create_private_session(ModeId(1))).unwrap();
    let (server, region) = h.session_server();
    let allocation = call!(h, member, join_session(session.id)).unwrap();
    assert_eq!(allocation.endpoint, server);
    assert_eq!(allocation.region.0, region);
    assert_eq!(allocation.token.public.server_addrs, [server]);
    let life = allocation.token.public.expires - allocation.token.public.created;
    assert!((1..=300).contains(&life), "{life}");
    call!(h, member, join_session(session.id)).unwrap();
    call!(h, lead, join_session(session.id)).unwrap();
    let players = call!(h, lead, get_session()).unwrap().unwrap().players;
    assert_eq!(players, [mid, lid]);
    // Each join is a new token, with a new connection id.
    let again = call!(h, member, join_session(session.id)).unwrap();
    assert_ne!(again.token.public.nonce, allocation.token.public.nonce);
    call!(h, member, leave_party()).unwrap();
    call!(h, lead, leave_party()).unwrap();
}

/// After `EndSession` a join is `NotFound` and the party has no session; a join made before it
/// was listed in `players` until then. Only the leader ends it.
pub fn ending_a_session_stops_joins<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "end-lead");
    let (mut member, mid) = signed_in(h, "end-member");
    party_of(h, &mut lead, &mut [(&mut member, mid)]);
    let session = call!(h, lead, create_private_session(ModeId(1))).unwrap();
    call!(h, member, join_session(session.id)).unwrap();
    assert_eq!(
        call!(h, lead, get_session()).unwrap().unwrap().players,
        [mid]
    );
    assert_eq!(
        code(call!(h, member, end_session())),
        StatusCode::PermissionDenied
    );
    call!(h, lead, end_session()).unwrap();
    call!(h, lead, end_session()).unwrap();
    assert!(call!(h, member, get_session()).unwrap().is_none());
    assert_eq!(
        refusal(call!(h, member, join_session(session.id))),
        (StatusCode::NotFound, NO_SUCH_SESSION.into())
    );
    // A new session is another id.
    let next = call!(h, lead, create_private_session(ModeId(1))).unwrap();
    assert_ne!(next.id, session.id);
    call!(h, member, leave_party()).unwrap();
    call!(h, lead, leave_party()).unwrap();
}

/// A member who leaves can no longer join, and the session ends with its party.
pub fn a_disbanded_party_ends_its_session<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "disband-lead");
    let (mut member, mid) = signed_in(h, "disband-member");
    party_of(h, &mut lead, &mut [(&mut member, mid)]);
    let session = call!(h, lead, create_private_session(ModeId(1))).unwrap();
    call!(h, member, leave_party()).unwrap();
    assert_eq!(
        code(call!(h, member, join_session(session.id))),
        StatusCode::NotFound
    );
    call!(h, lead, join_session(session.id)).unwrap();
    call!(h, lead, leave_party()).unwrap();
    // The party is gone, and its session with it: a new party of the same leader has none.
    party_of(h, &mut lead, &mut []);
    assert!(call!(h, lead, get_session()).unwrap().is_none());
    assert_eq!(
        code(call!(h, lead, join_session(session.id))),
        StatusCode::NotFound
    );
    call!(h, lead, leave_party()).unwrap();
}

/// Never existed, ended, not a member and in no party all read the same.
pub fn join_session_answers_one_not_found_for_every_case<H: Harness>(h: &mut H) {
    let (mut lead, _) = signed_in(h, "nf-lead");
    let (mut outsider, _) = signed_in(h, "nf-outsider");
    let (mut alone, _) = signed_in(h, "nf-alone");
    party_of(h, &mut lead, &mut []);
    let live = call!(h, lead, create_private_session(ModeId(1))).unwrap();
    call!(h, lead, end_session()).unwrap();
    let ended = live.id;
    let live = call!(h, lead, create_private_session(ModeId(1))).unwrap();
    call!(h, outsider, create_party()).unwrap();
    let answers = [
        refusal(call!(h, lead, join_session(SessionId(0x1234_5678)))),
        refusal(call!(h, lead, join_session(ended))),
        refusal(call!(h, outsider, join_session(live.id))),
        refusal(call!(h, alone, join_session(live.id))),
    ];
    for a in &answers {
        assert_eq!(*a, (StatusCode::NotFound, NO_SUCH_SESSION.to_string()));
    }
    call!(h, lead, leave_party()).unwrap();
    call!(h, outsider, leave_party()).unwrap();
}

/// Over the per-account limit a join is `ResourceExhausted`, names the account bucket, mints
/// nothing and changes no session; the bucket refills with the clock.
pub fn a_mint_over_the_account_limit_is_refused<H: Harness>(h: &mut H) {
    h.set_mint_limits(MintConfig {
        per_account_min: 2,
        per_server_s: 1000,
    });
    let (mut lead, lid) = signed_in(h, "limit-lead");
    party_of(h, &mut lead, &mut []);
    let session = call!(h, lead, create_private_session(ModeId(1))).unwrap();
    call!(h, lead, join_session(session.id)).unwrap();
    call!(h, lead, join_session(session.id)).unwrap();
    let (code, message) = refusal(call!(h, lead, join_session(session.id)));
    assert_eq!(code, StatusCode::ResourceExhausted);
    assert!(message.contains("account"), "{message}");
    assert_eq!(
        call!(h, lead, get_session()).unwrap().unwrap().players,
        [lid]
    );
    // Two a minute: one token every 30 s.
    h.advance(30);
    call!(h, lead, join_session(session.id)).unwrap();
    call!(h, lead, leave_party()).unwrap();
    h.set_mint_limits(MintConfig::default());
}

/// Over the per-server limit a join is `ResourceExhausted` and names the server bucket, for any
/// account; it refills with the clock.
pub fn a_mint_over_the_server_limit_is_refused<H: Harness>(h: &mut H) {
    h.set_mint_limits(MintConfig {
        per_account_min: 60,
        per_server_s: 1,
    });
    let (mut lead, _) = signed_in(h, "server-limit-lead");
    let (mut b, bid) = signed_in(h, "server-limit-b");
    let (mut c, cid) = signed_in(h, "server-limit-c");
    party_of(h, &mut lead, &mut [(&mut b, bid), (&mut c, cid)]);
    let session = call!(h, lead, create_private_session(ModeId(1))).unwrap();
    // A burst of two.
    call!(h, lead, join_session(session.id)).unwrap();
    call!(h, b, join_session(session.id)).unwrap();
    let (code, message) = refusal(call!(h, c, join_session(session.id)));
    assert_eq!(code, StatusCode::ResourceExhausted);
    assert!(message.contains("server"), "{message}");
    assert!(!call!(h, c, get_session())
        .unwrap()
        .unwrap()
        .players
        .contains(&cid));
    h.advance(1);
    call!(h, c, join_session(session.id)).unwrap();
    for client in [&mut c, &mut b, &mut lead] {
        call!(h, *client, leave_party()).unwrap();
    }
    h.set_mint_limits(MintConfig::default());
}

/// An export holds the caller's live session, players as ids; deleting an account removes it
/// from `players`.
pub fn export_and_deletion_cover_the_session<H: Harness>(h: &mut H) {
    let (mut lead, lid) = signed_in(h, "export-session-lead");
    let (mut member, mid) = signed_in(h, "export-session-member");
    assert!(call!(h, member, export_account())
        .unwrap()
        .session
        .is_none());
    party_of(h, &mut lead, &mut [(&mut member, mid)]);
    let session = call!(h, lead, create_private_session(ModeId(5))).unwrap();
    call!(h, member, join_session(session.id)).unwrap();
    call!(h, lead, join_session(session.id)).unwrap();
    let export = call!(h, member, export_account()).unwrap().session.unwrap();
    assert_eq!(
        (
            export.id,
            export.mode,
            export.region.clone(),
            export.players.clone()
        ),
        (
            session.id,
            ModeId(5),
            session.region.clone(),
            vec![mid, lid]
        )
    );
    call!(h, member, delete_account(mid)).unwrap();
    assert_eq!(
        call!(h, lead, get_session()).unwrap().unwrap().players,
        [lid]
    );
    call!(h, lead, leave_party()).unwrap();
}

/// `ListRegions` returns the configured regions in order to a signed-in caller. A session is
/// made in the region its leader names, or in the first when it names none; any other id is
/// one fixed `InvalidArgument`, before any party rule; and a join's allocation names the
/// session's region (ONLN-15).
pub fn regions_are_listed_and_a_session_runs_in_the_one_it_names<H: Harness>(h: &mut H) {
    let regions = h.regions();
    assert!(regions.len() >= 2, "the contract needs two regions");
    let (first, second) = (regions[0].id.clone(), regions[1].id.clone());
    let (mut lead, _) = signed_in(h, "region-lead");
    let (mut alone, _) = signed_in(h, "region-alone");
    assert_eq!(call!(h, lead, list_regions()).unwrap(), regions);
    let unknown = (
        StatusCode::InvalidArgument,
        crate::UNKNOWN_REGION.to_string(),
    );
    // The same answer whether or not the caller could make a session at all.
    for id in ["nowhere", "LOCAL", " ", "a=b", "x".repeat(300).as_str()] {
        let id = RegionId(id.to_string());
        for client in [&mut lead, &mut alone] {
            assert_eq!(
                refusal(call!(h, *client, create_private_session_in(ModeId(2), &id))),
                unknown,
                "{id:?}"
            );
        }
    }
    call!(h, lead, create_party()).unwrap();
    assert!(call!(h, lead, get_session()).unwrap().is_none());
    let session = call!(h, lead, create_private_session_in(ModeId(2), &second)).unwrap();
    assert_eq!(session.region, second);
    // The party's session keeps the region it was made with.
    let again = call!(h, lead, create_private_session_in(ModeId(2), &first)).unwrap();
    assert_eq!(
        (again.id, again.region.clone()),
        (session.id, second.clone())
    );
    assert_eq!(
        call!(h, lead, create_private_session(ModeId(2))).unwrap(),
        again
    );
    assert_eq!(
        call!(h, lead, join_session(session.id)).unwrap().region,
        second
    );
    // With no region named, the first.
    call!(h, lead, end_session()).unwrap();
    let default = call!(h, lead, create_private_session(ModeId(2))).unwrap();
    assert_eq!(default.region, first);
    assert_eq!(h.session_server().1, first.0);
    call!(h, lead, leave_party()).unwrap();
}

/// ONLN-31: a UDP join gets no gateway, a WebTransport join gets the server's, and a
/// WebTransport join in a region whose servers have none is `FailedPrecondition`, with nothing
/// minted. No allocation carries a certificate hash: the gateway is a plain https URL.
pub fn a_web_client_is_told_its_gateway_and_refused_where_there_is_none<H: Harness>(h: &mut H) {
    let regions = h.regions();
    let (first, second) = (regions[0].id.clone(), regions[1].id.clone());
    let gateway = h.web_gateway();
    assert!(crate::valid_web_gateway(&gateway), "{gateway}");
    let (mut lead, _) = signed_in(h, "web-lead");
    call!(h, lead, create_party()).unwrap();
    let session = call!(h, lead, create_private_session_in(ModeId(2), &first)).unwrap();
    let udp = call!(h, lead, join_session(session.id)).unwrap();
    assert_eq!(udp.web_gateway, None);
    let web = call!(
        h,
        lead,
        join_session_over(session.id, crate::PlayTransport::WebTransport)
    )
    .unwrap();
    assert_eq!(web.web_gateway.as_deref(), Some(gateway.as_str()));
    assert_eq!(web.region, first);
    // The same server either way: only the way in differs.
    assert_eq!(web.endpoint, udp.endpoint);
    call!(h, lead, leave_party()).unwrap();

    // Room for exactly two tokens on the server, so a refusal that minted would leave none for
    // the UDP join after it.
    h.set_mint_limits(MintConfig {
        per_account_min: 60,
        per_server_s: 1,
    });
    let (mut far, far_id) = signed_in(h, "web-far");
    let (mut b, bid) = signed_in(h, "web-far-b");
    party_of(h, &mut far, &mut [(&mut b, bid)]);
    let session = call!(h, far, create_private_session_in(ModeId(2), &second)).unwrap();
    call!(h, far, join_session(session.id)).unwrap();
    assert_eq!(
        refusal(call!(
            h,
            b,
            join_session_over(session.id, crate::PlayTransport::WebTransport)
        )),
        (
            StatusCode::FailedPrecondition,
            crate::session::NO_WEB_GATEWAY.to_string()
        )
    );
    assert_eq!(
        call!(h, far, get_session()).unwrap().unwrap().players,
        [far_id]
    );
    // A UDP client still plays there, on the token the refusal did not spend.
    assert_eq!(
        call!(h, b, join_session(session.id)).unwrap().web_gateway,
        None
    );
    h.set_mint_limits(MintConfig::default());
    call!(h, b, leave_party()).unwrap();
    call!(h, far, leave_party()).unwrap();
}
