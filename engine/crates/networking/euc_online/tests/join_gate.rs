//! `JoinGate` on a real loopback transport server (ONLN-04): a connection is admitted only with
//! a join token for the gate's session, a refused connection's messages never reach the game,
//! and an account keeps only its newest connection. Rules: reviews/onln04-expansion-review.md.

use std::net::SocketAddr;

use euc_online::join::{JoinError, JoinKey, JoinToken, SessionJoinKey, JOIN_KEY_ID};
use euc_online::{AccountId, JoinGate, SessionId};
use euc_transport::{
    Channel, ChannelId, ChannelLayout, ClientId, ConnectToken, ConnectionId, Endpoint,
    EndpointDesc, Key, LoopbackNet, NetInstant, TokenMinter, TokenParams, TransportEvents,
    USER_DATA_BYTES,
};

const PROTOCOL: u64 = 0x4a4f_494e;
const NOW: u64 = 1_700_000_000;
const SESSION: SessionId = SessionId(0x5e55_1011);

fn token_key() -> Key {
    Key::derive("euc online join gate test", b"server")
}

fn master() -> JoinKey {
    JoinKey::from_bytes(JOIN_KEY_ID, [0x37; 32])
}

fn session_key() -> SessionJoinKey {
    master().session_key(SESSION)
}

fn server_addr() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 42_000))
}

fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("events", Channel::Reliable { ordered: true }, 6)
        .build()
        .unwrap()
}

/// A connect token for `client` carrying `user_data`, living 30 s from [`NOW`].
fn connect_token(client: u64, user_data: [u8; USER_DATA_BYTES]) -> ConnectToken {
    TokenMinter::new(PROTOCOL, token_key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![server_addr()],
            created: NOW,
            expires: NOW + 30,
            timeout_s: 10,
            user_data,
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce: [client as u8; 24],
        })
        .unwrap()
}

/// A good join token for `account` on connection `client`.
fn good(account: u128, client: u64) -> ConnectToken {
    connect_token(
        client,
        JoinToken::seal(
            &session_key(),
            AccountId(account),
            ClientId(client),
            NOW + 30,
        ),
    )
}

/// A dedicated server with the gate in front of the game, and players.
struct World {
    net: LoopbackNet,
    server: Endpoint,
    gate: JoinGate,
    players: Vec<(Endpoint, ConnectionId)>,
    now: NetInstant,
    /// Everything the game saw, after the gate.
    seen_connected: Vec<ConnectionId>,
    seen_disconnected: Vec<ConnectionId>,
    seen_messages: Vec<(ConnectionId, Vec<u8>)>,
    refused: Vec<u32>,
    replaced: u32,
}

impl World {
    fn new() -> Self {
        let net = LoopbackNet::new();
        let server = Endpoint::loopback(
            EndpointDesc::server(PROTOCOL, layout(), token_key()),
            &net,
            server_addr(),
        )
        .unwrap();
        Self {
            net,
            server,
            gate: JoinGate::new(SESSION, session_key()),
            players: Vec::new(),
            now: NetInstant::from_secs(NOW),
            seen_connected: Vec::new(),
            seen_disconnected: Vec::new(),
            seen_messages: Vec::new(),
            refused: vec![0; JoinError::ALL.len()],
            replaced: 0,
        }
    }

    /// A player connecting with `token`; returns its index.
    fn connect(&mut self, token: ConnectToken) -> usize {
        let port = 43_000 + self.players.len() as u16;
        let mut player = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, layout()),
            &self.net,
            SocketAddr::from(([127, 0, 0, 1], port)),
        )
        .unwrap();
        let id = player.connect(self.now, token).unwrap();
        self.players.push((player, id));
        self.players.len() - 1
    }

    /// Runs `steps` ticks of 10 ms. Every connected player sends `payload` on every tick, from
    /// the first moment it can.
    fn run(&mut self, steps: u32, payload: &[u8]) {
        let mut events = TransportEvents::default();
        for _ in 0..steps {
            self.now = self.now.add_millis(10);
            for (player, id) in &mut self.players {
                if let Some(c) = player.connection_mut(*id)
                    && c.is_connected()
                {
                    let _ = c.send(ChannelId(0), payload);
                }
                player.flush(self.now).unwrap();
            }
            self.server.poll(self.now, &mut events).unwrap();
            let report = self
                .gate
                .admit_events(&mut self.server, &mut events, self.now.as_secs());
            for (i, r) in report.refused.iter().enumerate() {
                self.refused[i] += r;
            }
            self.replaced += report.replaced;
            self.seen_connected.extend(&events.connected);
            self.seen_disconnected
                .extend(events.disconnected.iter().map(|(c, _)| *c));
            self.seen_messages.extend(
                events
                    .messages
                    .iter()
                    .map(|m| (m.connection, m.payload.clone())),
            );
            self.server.flush(self.now).unwrap();
            for (player, _) in &mut self.players {
                player.poll(self.now, &mut events).unwrap();
            }
        }
    }

    fn player_connected(&self, i: usize) -> bool {
        let (player, id) = &self.players[i];
        player.connection(*id).is_some_and(|c| c.is_connected())
    }

    fn refusals(&self, reason: JoinError) -> u32 {
        self.refused[JoinError::ALL.iter().position(|r| *r == reason).unwrap()]
    }
}

#[test]
fn the_gate_admits_a_good_join_token_and_names_the_account() {
    let mut w = World::new();
    let p = w.connect(good(0xa11ce, 1));
    w.run(60, b"hello");
    assert!(w.player_connected(p));
    assert_eq!(w.seen_connected.len(), 1);
    let id = w.seen_connected[0];
    assert_eq!(w.gate.account(id), Some(AccountId(0xa11ce)));
    assert!(w
        .seen_messages
        .iter()
        .any(|(c, m)| *c == id && m == b"hello"));
    assert_eq!(w.refused.iter().sum::<u32>(), 0);
}

#[test]
fn the_gate_drops_a_refused_connections_messages() {
    let mut w = World::new();
    let good_player = w.connect(good(1, 1));
    // Bad tokens whose clients send payloads at once: another session's, another master
    // key's, another connection's, and none at all.
    let other_session = master().session_key(SessionId(0x0dd));
    let other_master = JoinKey::from_bytes(JOIN_KEY_ID, [0x38; 32]).session_key(SESSION);
    let bad = [
        connect_token(
            2,
            JoinToken::seal(&other_session, AccountId(2), ClientId(2), NOW + 30),
        ),
        connect_token(
            3,
            JoinToken::seal(&other_master, AccountId(3), ClientId(3), NOW + 30),
        ),
        // A join token copied from another connect token: it names client 99.
        connect_token(
            4,
            JoinToken::seal(&session_key(), AccountId(4), ClientId(99), NOW + 30),
        ),
        connect_token(5, [0; USER_DATA_BYTES]),
    ];
    for token in bad {
        w.connect(token);
    }
    w.run(80, b"payload");
    assert!(w.player_connected(good_player));
    assert_eq!(w.seen_connected.len(), 1, "only the good one");
    let good_id = w.seen_connected[0];
    assert!(!w.seen_messages.is_empty());
    assert!(
        w.seen_messages.iter().all(|(c, _)| *c == good_id),
        "no refused connection's message reached the game"
    );
    assert!(w.seen_disconnected.is_empty(), "the game never saw them");
    assert_eq!(w.refusals(JoinError::Tag), 3);
    assert_eq!(w.refusals(JoinError::Version), 1);
    for i in 1..5 {
        assert!(!w.player_connected(i), "bad player {i} is disconnected");
    }
    assert_eq!(w.server.connected_count(), 1);
}

#[test]
fn the_gate_keeps_the_newest_connection_per_account() {
    let mut w = World::new();
    let first = w.connect(good(7, 1));
    w.run(40, b"one");
    assert_eq!(w.seen_connected.len(), 1);
    let old = w.seen_connected[0];
    // The same account joins again (a second JoinSession, a new connection id).
    let second = w.connect(good(7, 2));
    w.run(60, b"two");
    assert_eq!(w.seen_connected.len(), 2);
    let new = w.seen_connected[1];
    assert_eq!(w.replaced, 1);
    assert_eq!(w.gate.account(new), Some(AccountId(7)));
    assert_eq!(w.gate.account(old), None);
    assert_eq!(w.gate.admitted(), 1);
    assert!(
        w.seen_disconnected.contains(&old),
        "the game saw the old one go"
    );
    assert!(!w.player_connected(first));
    assert!(w.player_connected(second));
    let after: Vec<_> = w
        .seen_messages
        .iter()
        .skip_while(|(c, _)| *c == old)
        .collect();
    assert!(after.iter().all(|(c, _)| *c == new));
}

/// ONLN-23: two good tokens for one account in one poll. The game sees one connect, the
/// newest, and no disconnect for the connection it never saw.
#[test]
fn a_connection_replaced_in_its_own_poll_never_reaches_the_game() {
    let mut w = World::new();
    let first = w.connect(good(7, 1));
    let second = w.connect(good(7, 2));
    w.run(60, b"both");
    assert_eq!(w.replaced, 1);
    assert_eq!(w.seen_connected.len(), 1, "{:?}", w.seen_connected);
    let kept = w.seen_connected[0];
    assert_eq!(w.gate.account(kept), Some(AccountId(7)));
    assert!(
        w.seen_disconnected.is_empty(),
        "the game saw a disconnect for a connection it never saw: {:?}",
        w.seen_disconnected
    );
    assert!(w.player_connected(first) != w.player_connected(second));
}

#[test]
fn the_gate_refuses_at_the_expiry_second() {
    // The connect token is good for 30 s; the join token inside it says NOW: refused at NOW.
    let mut w = World::new();
    let late = w.connect(connect_token(
        1,
        JoinToken::seal(&session_key(), AccountId(1), ClientId(1), NOW),
    ));
    w.run(40, b"x");
    assert!(w.seen_connected.is_empty());
    assert_eq!(w.refusals(JoinError::Expired), 1);
    assert!(!w.player_connected(late));
    // One second before its expiry it is admitted.
    let mut w = World::new();
    w.connect(connect_token(
        1,
        JoinToken::seal(&session_key(), AccountId(1), ClientId(1), NOW + 1),
    ));
    w.run(40, b"x");
    assert_eq!(w.seen_connected.len(), 1);
}
