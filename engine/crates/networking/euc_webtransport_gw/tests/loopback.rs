//! A browser-style WebTransport session through the gateway to a dedicated server's endpoint,
//! all on loopback (TRAN-35; reviews/tran35-crate-ruling.md C6, reviews/tran35-relay-framing-
//! ruling.md C9). The "browser" is a wtransport client whose TLS comes from euc_tls with the
//! gateway's development certificate as its root, carrying an MNP client endpoint's datagrams.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_transport::*;
use euc_webtransport_gw::{Gateway, GatewayConfig, StatsSnapshot};
use wtransport::endpoint::ConnectOptions;
use wtransport::{ClientConfig, Connection};

const PROTOCOL: u64 = 0x4555_435f_5754_4757;
const ORIGIN: &str = "https://play.example";
const EVENTS: ChannelId = ChannelId(0);
const RELAY_SOURCE: [u8; 4] = [127, 0, 0, 13];

fn layout() -> ChannelLayout {
    ChannelLayout::builder()
        .channel("events", Channel::Reliable { ordered: true }, 6)
        .build()
        .unwrap()
}

fn server_key() -> Key {
    Key::derive("euc webtransport gateway tests", b"server")
}

fn token(client: u64, server: SocketAddr) -> ConnectToken {
    let now = NetInstant::now().as_secs();
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&client.to_le_bytes());
    TokenMinter::new(PROTOCOL, server_key())
        .mint(TokenParams {
            client_id: ClientId(client),
            server_addrs: vec![server],
            created: now,
            expires: now + 30,
            timeout_s: 0,
            user_data: [0; USER_DATA_BYTES],
            client_to_server_key: Key::derive("c2s", &client.to_le_bytes()),
            server_to_client_key: Key::derive("s2c", &client.to_le_bytes()),
            nonce,
        })
        .unwrap()
}

/// What the server saw: each connection's client id, peer and remote address, and the messages.
#[derive(Default)]
struct Seen {
    conns: Vec<(u64, SocketAddr, SocketAddr)>,
    messages: Vec<Vec<u8>>,
    counters: EndpointCounters,
}

/// The dedicated server's endpoint on a thread of its own, trusting the gateway's address, which
/// echoes every message back.
fn spawn_server(stop: Arc<AtomicBool>, seen: Arc<Mutex<Seen>>) -> SocketAddr {
    let mut desc = EndpointDesc::server(PROTOCOL, layout(), server_key());
    desc.trusted_gateways = vec![IpAddr::from(RELAY_SOURCE)];
    let mut server = Endpoint::bind_udp(desc, SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    let addr = server.local_addr();
    std::thread::spawn(move || {
        let mut ev = TransportEvents::default();
        while !stop.load(Ordering::Relaxed) {
            let now = NetInstant::now();
            server.poll(now, &mut ev).unwrap();
            let mut seen = seen.lock().unwrap();
            seen.conns = server
                .connections()
                .filter(|c| c.is_connected())
                .map(|c| (c.client_id().0, c.peer_addr(), c.remote_addr()))
                .collect();
            seen.counters = server.counters();
            for m in &ev.messages {
                seen.messages.push(m.payload.clone());
                if let Some(c) = server.connection_mut(m.connection) {
                    let _ = c.send(EVENTS, &m.payload);
                }
            }
            drop(seen);
            server.flush(now).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    addr
}

/// A WebTransport session as an MNP client's datagram IO: datagrams cross to the session's
/// tokio tasks over channels.
struct SessionIo {
    up: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    down: mpsc::Receiver<Vec<u8>>,
    server: SocketAddr,
    local: SocketAddr,
}

impl DatagramIo for SessionIo {
    fn send(
        &mut self,
        _now: NetInstant,
        _to: SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        let _ = self.up.send(data.to_vec());
        Ok(())
    }

    fn recv(
        &mut self,
        _now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        match self.down.try_recv() {
            Ok(d) => {
                let n = d.len().min(buf.len());
                buf[..n].copy_from_slice(&d[..n]);
                Ok(Some((n, self.server)))
            }
            Err(_) => Ok(None),
        }
    }

    fn local_addr(&self) -> SocketAddr {
        self.local
    }
}

async fn open_session(
    gateway: SocketAddr,
    roots: &[u8],
    path: &str,
    origin: Option<&str>,
) -> Result<(Connection, SocketAddr), String> {
    let tls = euc_tls::QuicClientTls::from_pem_roots(roots, &[b"h3"]).unwrap();
    let config = ClientConfig::builder()
        .with_bind_address(SocketAddr::from(([127, 0, 0, 1], 0)))
        .with_custom_tls(tls.rustls_client_config())
        .build();
    let endpoint = wtransport::Endpoint::client(config).map_err(|e| e.to_string())?;
    let local = endpoint.local_addr().map_err(|e| e.to_string())?;
    let mut options =
        ConnectOptions::builder(format!("https://localhost:{}{path}", gateway.port()));
    if let Some(o) = origin {
        options = options.add_header("origin", o);
    }
    let connection = endpoint
        .connect(options.build())
        .await
        .map_err(|e| e.to_string())?;
    Ok((connection, local))
}

/// Bridges `connection` to channels for an MNP client on the test's thread.
fn bridge(connection: Connection, server: SocketAddr, local: SocketAddr) -> SessionIo {
    let (up_tx, mut up_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let (down_tx, down_rx) = mpsc::channel();
    let sender = connection.clone();
    tokio::spawn(async move {
        while let Some(d) = up_rx.recv().await {
            let _ = sender.send_datagram(d);
        }
        sender.close(wtransport::VarInt::from_u32(0), b"");
    });
    tokio::spawn(async move {
        while let Ok(d) = connection.receive_datagram().await {
            if down_tx.send(d.payload().to_vec()).is_err() {
                return;
            }
        }
    });
    SessionIo {
        up: up_tx,
        down: down_rx,
        server,
        local,
    }
}

/// Steps `client` (on a blocking thread) until it is connected and has its message echoed.
async fn play(mut client: Endpoint, id: ConnectionId, message: &'static [u8]) -> Endpoint {
    tokio::task::spawn_blocking(move || {
        let mut sent = false;
        let mut ev = TransportEvents::default();
        for _ in 0..5_000 {
            let now = NetInstant::now();
            client.poll(now, &mut ev).unwrap();
            if ev.messages.iter().any(|m| m.payload == message) {
                return client;
            }
            if !sent && client.connection(id).is_some_and(|c| c.is_connected()) {
                client
                    .connection_mut(id)
                    .unwrap()
                    .send(EVENTS, message)
                    .unwrap();
                sent = true;
            }
            client.flush(now).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("no echo of {message:?} (connected: {sent})");
    })
    .await
    .unwrap()
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..2_500 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("never happened: {what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_browser_session_reaches_the_server_with_its_real_address() {
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = spawn_server(stop.clone(), seen.clone());

    let dev = euc_tls::webtransport_dev_certificate(&["localhost"]).unwrap();
    let tls =
        euc_tls::QuicServerTls::from_pem(dev.cert_pem.as_bytes(), dev.key_pem.as_bytes(), &[b"h3"])
            .unwrap();
    let config = GatewayConfig {
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        server,
        relay_source: IpAddr::from(RELAY_SOURCE),
        origins: vec![ORIGIN.into()],
        port_quarantine: Duration::from_secs(30),
        ..GatewayConfig::default()
    };
    let gateway = Gateway::bind(config, &tls).unwrap();
    let gw_addr = gateway.local_addr().unwrap();
    let stats = gateway.stats();
    tokio::spawn(gateway.run());
    let roots = dev.cert_pem.as_bytes();

    // Another origin, no origin, another path: refused, and no session reaches the server.
    assert!(
        open_session(gw_addr, roots, "/play", Some("https://evil.example"))
            .await
            .is_err()
    );
    assert!(open_session(gw_addr, roots, "/play", None).await.is_err());
    assert!(open_session(gw_addr, roots, "/other", Some(ORIGIN))
        .await
        .is_err());
    let s: StatsSnapshot = stats.snapshot();
    assert_eq!(
        (s.forbidden_origin, s.not_found, s.sessions_opened),
        (2, 1, 0)
    );

    // A browser session: connects through the gateway, and the server sees the player's address.
    let (connection, local) = open_session(gw_addr, roots, "/play", Some(ORIGIN))
        .await
        .unwrap();
    let io = bridge(connection, server, local);
    let mut client = Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), Box::new(io)).unwrap();
    let id = client.connect(NetInstant::now(), token(1, server)).unwrap();
    let client = play(client, id, b"hello through the gateway").await;
    let first = {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.conns.len(), 1);
        let (cid, peer, remote) = seen.conns[0];
        assert_eq!(cid, 1);
        assert_eq!(
            peer, local,
            "the server keys the player on their own address"
        );
        assert_eq!(remote.ip(), IpAddr::from(RELAY_SOURCE));
        assert_ne!(remote.port(), local.port());
        assert!(seen.counters.relay_frames > 0);
        assert_eq!(
            (
                seen.counters.relay_malformed,
                seen.counters.relay_peer_changed
            ),
            (0, 0)
        );
        remote
    };
    let s = stats.snapshot();
    assert!(s.datagrams_up > 0 && s.datagrams_down > 0, "{s:?}");
    assert_eq!(s.sessions_opened, 1);

    // The session ends: its port is held in quarantine, and a new session gets another one.
    drop(client);
    until("the first session closes", || {
        stats.snapshot().sessions_closed == 1
    })
    .await;
    let s = stats.snapshot();
    assert_eq!(
        (s.ports_quarantined, s.ports_held),
        (1, 1),
        "the quarantined port stays charged (PR #1013 review, R1)"
    );
    let (connection, local) = open_session(gw_addr, roots, "/play", Some(ORIGIN))
        .await
        .unwrap();
    let io = bridge(connection, server, local);
    let mut client = Endpoint::new(EndpointDesc::client(PROTOCOL, layout()), Box::new(io)).unwrap();
    let id = client.connect(NetInstant::now(), token(2, server)).unwrap();
    let _client = play(client, id, b"second session").await;
    {
        let seen = seen.lock().unwrap();
        let (_, peer, remote) = *seen.conns.iter().find(|c| c.0 == 2).unwrap();
        assert_eq!(peer, local);
        assert_ne!(remote, first, "a quarantined port was handed out again");
    }
    let s = stats.snapshot();
    assert_eq!((s.ports_quarantined, s.ports_held), (1, 2), "{s:?}");
    stop.store(true, Ordering::Relaxed);
}
