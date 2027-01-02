//! A player finds a server in a local town, joins it and plays, over real endpoints.

use std::sync::atomic::{AtomicU16, Ordering};

use euc_direct_join::{
    identity, DeskDesc, DeskNews, DirectJoin, JoinDesk, JoinFailed, JoinStep, Left, Refusal,
};
use euc_platform::joining::{
    JoinNews, JoinTarget, ServerListing, ServerQuery, StoreId, StoreMessages, TicketChecks,
    TicketRefusal, TicketVerdict,
};
use euc_platform::{
    LocalServer, LocalStore, LocalTown, PlatformServices, ServiceError, ServiceEvent, StoreKind,
};
use euc_transport::{
    Channel, ChannelId, ChannelLayout, ConnectToken, ConnectionId, Endpoint, EndpointDesc,
    LoopbackNet, NetInstant, PlayerIdentity, TransportEvents,
};

const GAME: u64 = 7;
const START_S: u64 = 1_800_000_000;

fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("words", Channel::Reliable { ordered: true }, 5)
        .build()
        .unwrap()
}

fn target() -> JoinTarget {
    "euc1/1000/192.0.2.1:40000".parse().unwrap()
}

/// A town's server whose players may have been lent the game.
struct Lent {
    server: LocalServer,
    owner: Option<StoreId>,
}

impl StoreMessages for Lent {
    fn send_message(&mut self, to: StoreId, data: &[u8]) -> Result<(), ServiceError> {
        self.server.send_message(to, data)
    }
    fn take_messages(&mut self, out: &mut Vec<(StoreId, Vec<u8>)>) {
        self.server.take_messages(out);
    }
}

impl TicketChecks for Lent {
    fn can_check(&self) -> bool {
        self.server.can_check()
    }
    fn begin_ticket(&mut self, player: StoreId, ticket: &[u8]) -> Result<(), TicketRefusal> {
        self.server.begin_ticket(player, ticket)
    }
    fn end_ticket(&mut self, player: StoreId) {
        self.server.end_ticket(player);
    }
    fn take_verdicts(&mut self, out: &mut Vec<TicketVerdict>) {
        let first = out.len();
        self.server.take_verdicts(out);
        for verdict in &mut out[first..] {
            // A store that says no may name nobody.
            verdict.owner = match (self.owner, verdict.result) {
                (_, Err(_)) => StoreId(0),
                (Some(owner), Ok(())) => owner,
                (None, Ok(())) => verdict.owner,
            };
        }
    }
}

struct Server {
    store: Lent,
    desk: JoinDesk,
    endpoint: Endpoint,
    events: TransportEvents,
    news: Vec<DeskNews>,
    connected: Vec<ConnectionId>,
    gone: Vec<ConnectionId>,
    heard: Vec<Vec<u8>>,
}

struct World {
    town: LocalTown,
    net: LoopbackNet,
    server: Server,
    now: NetInstant,
}

struct Player {
    store: LocalStore,
    endpoint: Endpoint,
    join: Option<DirectJoin>,
    failed: Option<JoinFailed>,
    connection: Option<ConnectionId>,
    events: TransportEvents,
    /// A token kept instead of used.
    kept: Option<Box<ConnectToken>>,
    keep: bool,
}

fn desc() -> DeskDesc {
    DeskDesc {
        protocol_id: GAME,
        store: StoreKind::Local,
        max_players: 2,
        password: String::new(),
        token_s: 30,
        timeout_s: 10,
    }
}

fn world(desc: DeskDesc) -> World {
    let town = LocalTown::default();
    let net = LoopbackNet::new();
    let desk = JoinDesk::new(desc).unwrap();
    let mut endpoint = EndpointDesc::server(GAME, layout(), desk.endpoint_key());
    endpoint.public_addrs = vec![JoinDesk::public_address()];
    let endpoint = Endpoint::loopback(endpoint, &net, target().address.into()).unwrap();
    World {
        server: Server {
            store: Lent {
                server: town.open_server(target()),
                owner: None,
            },
            desk,
            endpoint,
            events: TransportEvents::default(),
            news: Vec::new(),
            connected: Vec::new(),
            gone: Vec::new(),
            heard: Vec::new(),
        },
        town,
        net,
        now: NetInstant::from_secs(START_S),
    }
}

impl World {
    fn player(&self, id: u64) -> Player {
        static PORT: AtomicU16 = AtomicU16::new(50_000);
        let port = PORT.fetch_add(1, Ordering::Relaxed);
        let address = format!("192.0.2.2:{port}").parse().unwrap();
        let desc = EndpointDesc::client(GAME, layout());
        Player {
            store: LocalStore::at("nothing is written here").in_town(&self.town, StoreId(id)),
            endpoint: Endpoint::loopback(desc, &self.net, address).unwrap(),
            join: None,
            failed: None,
            connection: None,
            events: TransportEvents::default(),
            kept: None,
            keep: false,
        }
    }

    fn run(&mut self, ms: u64, players: &mut [&mut Player]) {
        for _ in 0..ms / 10 {
            self.now = self.now.add_millis(10);
            let now = self.now;
            for p in players.iter_mut() {
                p.step(now);
            }
            let s = &mut self.server;
            s.desk.pump(&mut s.store, &mut s.endpoint, now, &mut s.news);
            s.endpoint.poll(now, &mut s.events).unwrap();
            s.desk.admit_events(&mut s.endpoint, &mut s.events);
            s.connected.append(&mut s.events.connected);
            s.gone.extend(s.events.disconnected.drain(..).map(|d| d.0));
            s.heard
                .extend(s.events.messages.drain(..).map(|m| m.payload.to_vec()));
            s.events.clear();
            s.endpoint.flush(now).unwrap();
        }
    }
}

impl Player {
    fn ask(&mut self, now: NetInstant, password: &str) {
        self.failed = None;
        let store = &mut self.store;
        self.join = Some(DirectJoin::start(store, target(), GAME, password, now).unwrap());
    }

    fn step(&mut self, now: NetInstant) {
        let mut said = Vec::new();
        self.store.pump(&mut said);
        if let Some(join) = &mut self.join {
            for event in &said {
                if let ServiceEvent::Join(news) = event {
                    join.news(&mut self.store, news);
                }
            }
            match join.poll(&mut self.store, now) {
                JoinStep::Waiting => {}
                JoinStep::ComeIn(token) if self.keep => self.kept = Some(token),
                JoinStep::ComeIn(token) => self.connect(now, *token),
                JoinStep::Failed(why) => self.failed = Some(why),
            }
        }
        self.events.clear();
        self.endpoint.poll(now, &mut self.events).unwrap();
        self.endpoint.flush(now).unwrap();
    }

    fn connect(&mut self, now: NetInstant, token: ConnectToken) {
        self.connection = Some(self.endpoint.connect(now, token).unwrap());
    }

    fn is_in(&self) -> bool {
        self.connection
            .and_then(|id| self.endpoint.connection(id))
            .is_some_and(|c| c.is_connected())
    }
}

#[test]
fn a_player_finds_a_server_joins_it_and_leaves() {
    let mut w = world(desc());
    let listing = ServerListing {
        name: "North".into(),
        map: "harbour".into(),
        max_players: 2,
        tags: vec!["duel".into()],
        ..ServerListing::default()
    };
    w.server.store.server.set_listing(Some(&listing)).unwrap();
    let mut ash = w.player(5);
    let query = ServerQuery {
        tags: vec!["duel".into()],
        ..ServerQuery::default()
    };
    ash.store.find_servers(&query).unwrap();
    let mut said = Vec::new();
    ash.store.pump(&mut said);
    let ServiceEvent::Join(JoinNews::Servers { found, .. }) = &said[0] else {
        panic!("{said:?}");
    };
    assert_eq!(found[0].server, target());

    ash.ask(w.now, "");
    w.run(1_000, &mut [&mut ash]);
    assert!(ash.is_in(), "{:?}", ash.failed);
    assert_eq!(w.server.news, [DeskNews::LetIn]);
    let [connection] = w.server.connected[..] else {
        panic!("not one connection");
    };
    let player = PlayerIdentity::Local(5);
    assert_eq!(w.server.desk.player(connection), Some(player));
    // The id anyone may see in a tool is not the player's.
    let client = w.server.endpoint.connection(connection).unwrap();
    assert_ne!(client.client_id().0, 5);

    let id = ash.connection.unwrap();
    let conn = ash.endpoint.connection_mut(id).unwrap();
    conn.send(ChannelId(0), b"hello").unwrap();
    w.run(200, &mut [&mut ash]);
    assert_eq!(w.server.heard, [b"hello"]);

    // Taking the ticket back is enough for the server to let go.
    ash.join.as_mut().unwrap().leave(&mut ash.store);
    w.run(200, &mut [&mut ash]);
    assert_eq!(w.server.gone, [connection]);
    assert_eq!(w.server.desk.taken(), 0);
    let left = DeskNews::SentAway(Left::Store(TicketRefusal::TakenBack));
    assert_eq!(w.server.news.last(), Some(&left));
}

#[test]
fn a_full_server_keeps_its_places_for_those_on_their_way() {
    let mut w = world(desc());
    let (mut a, mut b, mut c) = (w.player(1), w.player(2), w.player(3));
    a.keep = true;
    a.ask(w.now, "");
    b.ask(w.now, "");
    w.run(500, &mut [&mut a, &mut b]);
    assert!(a.kept.is_some() && b.is_in());
    c.ask(w.now, "");
    w.run(500, &mut [&mut b, &mut c]);
    assert_eq!(c.failed, Some(JoinFailed::Refused(Refusal::Full)));
    // The first never comes: its place is free once its token has run out.
    w.run(36_000, &mut [&mut b]);
    assert_eq!(w.server.desk.taken(), 1);
    c.ask(w.now, "");
    w.run(500, &mut [&mut b, &mut c]);
    assert!(c.is_in());
}

#[test]
fn a_password_is_asked_for_and_guesses_run_out() {
    let mut w = world(DeskDesc {
        password: "open sesame".into(),
        ..desc()
    });
    let mut p = w.player(1);
    let wrong = Some(JoinFailed::Refused(Refusal::WrongPassword));
    for _ in 0..5 {
        p.ask(w.now, "open sesamf");
        w.run(6_000, &mut [&mut p]);
        assert_eq!(p.failed, wrong);
    }
    p.ask(w.now, "open sesame");
    w.run(6_000, &mut [&mut p]);
    assert_eq!(p.failed, wrong, "no more guesses for now");
    w.run(60_000, &mut [&mut p]);
    p.ask(w.now, "open sesame");
    w.run(1_000, &mut [&mut p]);
    assert!(p.is_in());
    // Another player's guesses are their own.
    let mut q = w.player(2);
    q.ask(w.now, "open sesame");
    w.run(1_000, &mut [&mut p, &mut q]);
    assert!(q.is_in());
}

#[test]
fn a_banned_player_stays_out_and_one_who_is_in_goes() {
    let mut w = world(desc());
    let (mut a, mut b) = (w.player(1), w.player(2));
    w.server.desk.ban(identity(StoreKind::Local, StoreId(1)));
    a.ask(w.now, "");
    b.ask(w.now, "");
    w.run(1_000, &mut [&mut a, &mut b]);
    assert_eq!(a.failed, Some(JoinFailed::Refused(Refusal::Banned)));
    assert!(b.is_in());
    w.server.desk.ban("local:2".parse().unwrap());
    w.run(500, &mut [&mut b]);
    assert!(!b.is_in());
    assert_eq!(w.server.gone.len(), 1);
    assert_eq!(w.server.desk.taken(), 0);
    w.server.desk.unban("local:1".parse().unwrap());
    a.ask(w.now, "");
    w.run(1_000, &mut [&mut a]);
    assert!(a.is_in());

    // A kick is for once.
    let (_, who) = w.server.desk.players().next().unwrap();
    w.server.desk.kick(who);
    w.run(500, &mut [&mut a]);
    assert!(!a.is_in());
    assert_eq!(w.server.desk.players().count(), 0);
    let kicked = DeskNews::SentAway(Left::Kicked);
    assert_eq!(w.server.news.last(), Some(&kicked));
    a.ask(w.now, "");
    w.run(1_000, &mut [&mut a]);
    assert!(a.is_in());
}

#[test]
fn a_ban_finds_the_owner_of_a_lent_game() {
    let mut w = world(desc());
    w.server.store.owner = Some(StoreId(77));
    let mut a = w.player(1);
    a.ask(w.now, "");
    w.run(1_000, &mut [&mut a]);
    assert!(a.is_in());
    // The store loses sight of them for a while, and says so without an owner.
    w.town.refuse(StoreId(1), TicketRefusal::Unreachable);
    w.run(200, &mut [&mut a]);
    assert!(a.is_in());
    w.server.desk.ban(PlayerIdentity::Local(77));
    w.run(500, &mut [&mut a]);
    assert!(!a.is_in());
}

#[test]
fn a_clock_that_is_set_back_locks_nobody_out() {
    let mut w = world(desc());
    let (mut a, mut b) = (w.player(1), w.player(2));
    a.keep = true;
    for _ in 0..5 {
        a.ask(w.now, "");
        w.run(50, &mut [&mut a]);
    }
    assert_eq!(w.server.desk.taken(), 1);
    w.now = NetInstant::from_secs(START_S - 3_600);
    w.run(20, &mut []);
    assert_eq!(w.server.desk.taken(), 0, "a place for a token from later");
    // Games that start after the clock was put right.
    let mut again = w.player(1);
    again.ask(w.now, "");
    b.ask(w.now, "");
    w.run(1_000, &mut [&mut again, &mut b]);
    assert!(again.is_in() && b.is_in());
}

#[test]
fn a_player_who_comes_back_replaces_themselves() {
    let mut w = world(DeskDesc {
        max_players: 1,
        ..desc()
    });
    let mut first = w.player(1);
    first.ask(w.now, "");
    w.run(1_000, &mut [&mut first]);
    let old = w.server.connected[0];
    // The game crashed and started again. The server is full, of them.
    let mut again = w.player(1);
    again.ask(w.now, "");
    w.run(1_000, &mut [&mut again]);
    assert!(again.is_in());
    assert_eq!(w.server.gone, [old]);
    assert_eq!(w.server.desk.taken(), 1);
}

#[test]
fn the_stores_trouble_keeps_new_players_out_and_nobody_else() {
    let mut w = world(desc());
    let (mut a, mut b) = (w.player(1), w.player(2));
    a.ask(w.now, "");
    w.run(1_000, &mut [&mut a]);
    w.town.set_reachable(false);
    w.town.refuse(StoreId(1), TicketRefusal::Unreachable);
    b.ask(w.now, "");
    w.run(1_000, &mut [&mut a, &mut b]);
    assert!(a.is_in());
    assert_eq!(b.failed, Some(JoinFailed::Refused(Refusal::StoreAway)));
    w.town.refuse(StoreId(1), TicketRefusal::Banned);
    w.run(500, &mut [&mut a]);
    assert!(!a.is_in());
}

#[test]
fn another_players_ticket_and_an_old_token_let_nobody_in() {
    let mut w = world(desc());
    let (mut a, mut thief) = (w.player(1), w.player(2));
    a.keep = true;
    a.ask(w.now, "");
    w.run(500, &mut [&mut a]);
    let old = a.kept.take().unwrap();
    // The first token is no good once the player asked for another.
    a.ask(w.now, "");
    w.run(500, &mut [&mut a]);
    let new = a.kept.take().unwrap();
    let now = w.now;
    thief.connect(now, *old);
    w.run(1_000, &mut [&mut thief]);
    assert!(w.server.connected.is_empty());
    a.connect(w.now, *new);
    w.run(1_000, &mut [&mut a]);
    assert!(a.is_in());

    // A ticket made out to one player, sent by another.
    let stolen = b"\x02\0\0\0\0\0\0\0";
    let mut ask = vec![1, 1];
    ask.extend(9u64.to_le_bytes());
    ask.extend(GAME.to_le_bytes());
    ask.push(0);
    ask.extend(8u16.to_le_bytes());
    ask.extend(stolen);
    let messages = thief.store.messages().unwrap();
    messages.send_message(target().server, &ask).unwrap();
    w.server.news.clear();
    w.run(200, &mut []);
    let no = DeskNews::Refused(Refusal::NotVouchedFor);
    assert_eq!(w.server.news, [no]);
}

#[test]
fn a_flood_is_not_answered_and_hurts_only_its_sender() {
    let mut w = world(desc());
    let (mut a, mut flood) = (w.player(1), w.player(2));
    for i in 0..900u64 {
        let messages = flood.store.messages().unwrap();
        let mut bytes = vec![9, 1];
        bytes.extend(i.to_le_bytes());
        messages.send_message(target().server, &bytes).unwrap();
    }
    a.ask(w.now, "");
    w.run(1_000, &mut [&mut a]);
    assert!(a.is_in());
    let other = DeskNews::Refused(Refusal::OtherVersion);
    let answers = w.server.news.iter().filter(|n| **n == other).count();
    assert_eq!(answers, 5);
}

#[test]
fn a_game_of_another_build_and_a_wrong_clock_are_told() {
    let mut w = world(desc());
    let mut p = w.player(1);
    let start = DirectJoin::start(&mut p.store, target(), GAME + 1, "", w.now);
    p.join = Some(start.unwrap());
    w.run(500, &mut [&mut p]);
    assert_eq!(p.failed, Some(JoinFailed::Refused(Refusal::OtherBuild)));

    let ahead = w.now.add_millis(40_000);
    p.ask(ahead, "");
    for _ in 0..3 {
        p.step(ahead);
        w.run(20, &mut []);
    }
    p.step(ahead);
    assert!(
        matches!(p.failed, Some(JoinFailed::ClockAhead(39..=40))),
        "{:?}",
        p.failed
    );
}

#[test]
fn a_server_that_says_nothing_is_given_up() {
    let mut w = world(desc());
    let mut p = w.player(1);
    p.ask(w.now, "");
    for s in 0..31 {
        p.step(w.now.add_millis(s * 1_000));
    }
    assert_eq!(p.failed, Some(JoinFailed::NoAnswer));
    // What it left behind is no longer good.
    w.run(200, &mut []);
    assert!(w
        .server
        .news
        .contains(&DeskNews::Refused(Refusal::NotVouchedFor)));
    assert_eq!(w.server.desk.taken(), 0);
}
