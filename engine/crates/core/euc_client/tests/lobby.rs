//! UI-09: the session browser fed from online services. The game client asks the in-process
//! fake, passes the answers to the UI's model and carries out the model's commands; the UI
//! crate makes no call of its own.

#![cfg(feature = "online")]

use std::cell::RefCell;
use std::net::SocketAddr;
use std::rc::Rc;
use std::task::Poll;

use euc_client::{lobby_members, session_id, session_key, session_row};
use euc_online::{
    Call, CallId, CallPoll, FakeConfig, FakeOnline, Method, ModeId, OnlineClient, OnlineError,
    OnlineTransport, PlatformToken, Presence, PresenceState,
};
use euc_transport::Key;
use euc_ui::{BrowserCommand, BrowserStatus, MemberPresence, SessionBrowser};

/// One fake service for both players of a test.
#[derive(Clone)]
struct Shared(Rc<RefCell<FakeOnline>>);

impl OnlineTransport for Shared {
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

fn wait<R>(online: &mut OnlineClient<Shared>, mut call: Call<R>) -> Result<R, OnlineError> {
    for _ in 0..100 {
        if let Poll::Ready(r) = online.poll(&mut call) {
            return r;
        }
    }
    panic!("no reply");
}

fn player(service: &Shared, token: &str) -> OnlineClient<Shared> {
    let mut online = OnlineClient::new(service.clone());
    let login = online
        .login(PlatformToken {
            platform: "dev".into(),
            token: token.as_bytes().to_vec(),
        })
        .unwrap();
    wait(&mut online, login).unwrap();
    online
}

/// What a game client does on Refresh: the party, its members' presence and its session.
fn refresh(online: &mut OnlineClient<Shared>, browser: &mut SessionBrowser, ready: &[u128]) {
    let call = online.party().unwrap();
    let party = wait(online, call).ok();
    let call = online.get_session().unwrap();
    let session = wait(online, call).ok().flatten();
    let me = online.account().unwrap();
    match &party {
        Some(party) => {
            let accounts: Vec<_> = party.members.iter().map(|m| m.account).collect();
            let call = online.presence(&accounts).unwrap();
            let presence = wait(online, call).unwrap();
            let members = lobby_members(
                party,
                me,
                |a| ready.contains(&a.0),
                |a| {
                    accounts
                        .iter()
                        .position(|x| *x == a)
                        .and_then(|i| presence.get(i).copied())
                },
            );
            browser.set_party(members);
        }
        None => browser.set_party(Vec::new()),
    }
    let rows = session
        .iter()
        .map(|s| session_row(s, "Party session", "Mode 3", Some(24), party.as_ref()))
        .collect();
    browser.set_sessions(rows);
}

#[test]
fn the_browser_lists_and_joins_the_partys_session_through_the_client() {
    let addr = SocketAddr::from(([127, 0, 0, 1], 40_000));
    let config = FakeConfig::new(0x4555_435f_4c4f_4242, Key::derive("lobby", b"k"), addr);
    let service = Shared(Rc::new(RefCell::new(FakeOnline::new(config))));
    let mut host = player(&service, "host");
    let mut guest = player(&service, "guest");
    let (host_id, guest_id) = (host.account().unwrap(), guest.account().unwrap());

    // Alone and with no session, the browser is empty and offers nothing to join.
    let mut browser = SessionBrowser::new();
    refresh(&mut guest, &mut browser, &[]);
    assert!(browser.party().is_empty() && browser.visible().is_empty());
    assert_eq!(browser.join_selected(), None);

    // The host makes a party, invites the guest, shows as online and starts a session.
    let call = host.create_party().unwrap();
    let party = wait(&mut host, call).unwrap();
    let call = host.invite(guest_id).unwrap();
    wait(&mut host, call).unwrap();
    let call = guest.accept_invite(party).unwrap();
    wait(&mut guest, call).unwrap();
    let online = Presence {
        state: PresenceState::Online,
        joinable: true,
        mode: None,
    };
    let call = host.set_presence(online).unwrap();
    wait(&mut host, call).unwrap();
    let call = host.create_private_session(ModeId(3)).unwrap();
    let session = wait(&mut host, call).unwrap();

    // The guest's refresh lists the party, leader first, and the party's session.
    refresh(&mut guest, &mut browser, &[host_id.0]);
    let members = browser.party();
    assert_eq!(members.len(), 2);
    assert!(members[0].leader && members[0].ready && !members[0].local);
    assert_eq!(members[0].presence, MemberPresence::Online);
    assert!(members[1].local && !members[1].ready);
    assert_eq!(members[1].presence, MemberPresence::Offline, "never set");
    let rows = browser.visible();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, session_key(session.id));
    assert_eq!(rows[0].region, session.region.0);
    assert_eq!(rows[0].player_cap, session.player_cap);
    assert_eq!(
        usize::from(rows[0].party_members),
        session.players.len(),
        "everyone in a private session is in the party"
    );

    // Join: the model hands back the key, and the client makes the call with its session id.
    let Some(BrowserCommand::Join(key)) = browser.join_selected() else {
        panic!("the session has room");
    };
    assert_eq!(session_id(key), session.id);
    let call = guest.join_session(session_id(key)).unwrap();
    let allocation = wait(&mut guest, call).unwrap();
    assert_eq!(allocation.endpoint, addr);
    browser.set_status(BrowserStatus::Idle);

    // A join the service refuses comes back as a status the screen can show.
    let mut stranger = player(&service, "stranger");
    let call = stranger.join_session(session.id).unwrap();
    assert!(wait(&mut stranger, call).is_err());
}
