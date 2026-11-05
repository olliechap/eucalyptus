//! The accounts contract (ONLN-02): one suite of SDK-level checks that runs against
//! [`crate::FakeOnline`] in this crate's tests and against the real accounts service in
//! `euc_online_svc`'s, so "the fake behaves like the service" is a test, not a hope. It holds
//! no keys: the harness mints sign-in tokens. Not part of the SDK's API.

use std::task::Poll;
use std::time::{Duration, Instant};

use crate::{
    AccountId, Call, Method, OnlineClient, OnlineError, OnlineTransport, PlatformToken, StatusCode,
    PROFILE_BYTES_MAX,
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
    every_accounts_method_is_served(h);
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

/// The SDK's methods the service does not serve yet: parties (ONLN-03) and the matchmaker
/// (ONLN-04). The service's own harness asserts each one is `Unimplemented` there, so a WP that
/// serves one must take it out of this list and check it in
/// [`every_accounts_method_is_served`] in the same change (#296 review, N6).
pub const NOT_YET_SERVED: [Method; 3] = [Method::CreateParty, Method::Queue, Method::Accept];

/// No accounts call the SDK makes is `Unimplemented`.
pub fn every_accounts_method_is_served<H: Harness>(h: &mut H) {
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
            // Last: it ends the session. The wrong account is refused, so nothing is deleted.
            Method::DeleteAccount => client
                .delete_account(AccountId(profile.account.0 ^ 1))
                .map(|c| wait(h, &mut client, c).map(drop)),
            // Parties and the matchmaker are ONLN-03 on.
            Method::CreateParty | Method::Queue | Method::Accept => {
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
    assert_eq!(seen.len(), 6);
    assert_eq!(seen.len() + NOT_YET_SERVED.len(), Method::ALL.len());
}
