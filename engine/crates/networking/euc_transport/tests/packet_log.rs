//! The packet log, its dump and the dissector (TRAN-06), over a recorded loopback session.
//!
//! `EUC_BLESS=1 cargo test -p euc_transport --test packet_log` rewrites the dissector golden
//! after a deliberate format change; a person reviews the diff.

mod common;

use std::path::PathBuf;

use common::*;
use euc_transport::wire::PacketType;
use euc_transport::*;

const INPUT: ChannelId = ChannelId(0);
const SNAPSHOT: ChannelId = ChannelId(1);
const EVENTS: ChannelId = ChannelId(2);
const BLOBS: ChannelId = ChannelId(3);

/// One server and one client on a clean loopback link, with `net.packet_log` set on both.
struct Session {
    net: LoopbackNet,
    server: Endpoint,
    client: Endpoint,
    id: ConnectionId,
    token: ConnectToken,
    now: NetInstant,
}

impl Session {
    fn new(mode: PacketLogMode) -> Self {
        let net = LoopbackNet::new();
        let mut sdesc = EndpointDesc::server(PROTOCOL, layout(), server_key());
        sdesc.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        sdesc.server_info = 60;
        sdesc.config.packet_log = mode;
        let server = Endpoint::loopback(sdesc, &net, addr(40_000)).unwrap();
        let mut cdesc = EndpointDesc::client(PROTOCOL, layout());
        cdesc.config.packet_log = mode;
        let mut client = Endpoint::loopback(cdesc, &net, addr(41_000)).unwrap();
        let token = token_for(1, addr(40_000), START.as_secs(), 30);
        let id = client.connect(START, token.clone()).unwrap();
        Self {
            net,
            server,
            client,
            id,
            token,
            now: START,
        }
    }

    fn step(&mut self, ms: u64) {
        self.now = self.now.add_millis(ms);
        let now = self.now;
        let mut events = TransportEvents::default();
        self.client.flush(now).unwrap();
        self.server.poll(now, &mut events).unwrap();
        self.server.flush(now).unwrap();
        self.client.poll(now, &mut events).unwrap();
    }

    fn server_id(&self) -> ConnectionId {
        self.server.connections().next().unwrap().id()
    }

    /// Connects, then 120 ms of traffic on every channel at 60 Hz, then a disconnect.
    fn record(mut self) -> Self {
        for _ in 0..6 {
            self.step(10);
        }
        assert!(self.client.connection(self.id).unwrap().is_connected());
        for tick in 0u32..8 {
            let conn = self.client.connection_mut(self.id).unwrap();
            conn.send(INPUT, &[tick as u8; 12]).unwrap();
            if tick % 3 == 0 {
                conn.send(EVENTS, format!("event {tick}").as_bytes())
                    .unwrap();
            }
            let sid = self.server_id();
            let server = self.server.connection_mut(sid).unwrap();
            server.send(SNAPSHOT, &[0x50 | tick as u8; 90]).unwrap();
            if tick == 2 {
                server.send(BLOBS, &[0xb1; 3000]).unwrap();
            }
            self.step(16);
        }
        let _ = &self.net;
        let id = self.id;
        self.client.disconnect(id, DisconnectReason::Closed);
        for _ in 0..3 {
            self.step(10);
        }
        self
    }
}

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/packet_log.txt")
}

#[test]
fn the_dissector_matches_its_golden_for_a_recorded_session() {
    let s = Session::new(PacketLogMode::All).record();
    let server = s
        .server
        .closed_packet_logs()
        .next()
        .expect("server dump")
        .clone();
    let client = s
        .client
        .closed_packet_logs()
        .next()
        .expect("client dump")
        .clone();
    let text = format!(
        "# server\n{}\n# client\n{}",
        dissect(&server, &layout()),
        dissect(&client, &layout())
    );
    if std::env::var_os("EUC_BLESS").is_some() {
        std::fs::create_dir_all(golden_path().parent().unwrap()).unwrap();
        std::fs::write(golden_path(), &text).unwrap();
    }
    let golden = std::fs::read_to_string(golden_path()).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; bless it with EUC_BLESS=1",
            golden_path().display()
        )
    });
    assert_eq!(text, golden, "the dissector output changed");

    // The recording has what the golden is meant to show.
    for want in [
        "connected",
        "payload",
        "keepalive",
        "probe",
        "disconnect",
        "input",
        "snapshot",
        "events id 0",
        "frag 1/3",
        "kept)",
    ] {
        assert!(text.contains(want), "no `{want}` in the golden");
    }
    // The same session again gives the same dumps, byte for byte.
    let again = Session::new(PacketLogMode::All).record();
    assert_eq!(
        again.server.closed_packet_logs().next().unwrap().to_bytes(),
        server.to_bytes()
    );
}

#[test]
fn dumps_read_back_and_both_ends_agree_on_the_packets() {
    let s = Session::new(PacketLogMode::All).record();
    let server = s.server.closed_packet_logs().next().unwrap();
    let client = s.client.closed_packet_logs().next().unwrap();
    assert_eq!(
        PacketLogDump::from_bytes(&server.to_bytes()).unwrap(),
        *server
    );
    assert_eq!(
        PacketLogDump::from_bytes(&client.to_bytes()).unwrap(),
        *client
    );
    assert_eq!(server.layout_hash, layout().layout_hash());
    // On a clean link every packet one end sent, the other received, with the same
    // sequence, size, type and message counts. The goodbye goes out three times and the server
    // closes on the first.
    let key = |e: &PacketLogEntry| (e.seq, e.size, e.kind, e.channels, e.bytes().to_vec());
    let sent: Vec<_> = client
        .entries
        .iter()
        .filter(|e| e.dir == PacketDir::Sent)
        .map(key)
        .take_while(|k| k.2 != PacketType::Disconnect)
        .collect();
    let received: Vec<_> = server
        .entries
        .iter()
        .filter(|e| e.dir == PacketDir::Received)
        .map(key)
        .collect();
    assert!(!sent.is_empty());
    assert_eq!(received.len(), sent.len() + 1);
    assert_eq!(received.last().unwrap().2, PacketType::Disconnect);
    assert_eq!(sent, received[..sent.len()]);
}

#[test]
fn the_setting_picks_which_ends_keep_a_log() {
    let s = Session::new(PacketLogMode::Server).record();
    assert_eq!(s.server.closed_packet_logs().count(), 1);
    assert_eq!(s.client.closed_packet_logs().count(), 0);
    let s = Session::new(PacketLogMode::Off).record();
    assert_eq!(s.server.closed_packet_logs().count(), 0);
    assert_eq!(s.client.closed_packet_logs().count(), 0);
    assert_eq!(TransportConfig::default().packet_log, PacketLogMode::Server);
}

#[test]
fn a_live_connection_reads_its_last_seconds() {
    let mut s = Session::new(PacketLogMode::Server);
    for _ in 0..400 {
        s.step(10);
    }
    let sid = s.server_id();
    let all = s.server.packet_log(sid, PACKET_LOG_WINDOW_US).unwrap();
    let first = all.entries.first().unwrap().t_us;
    let last = all.entries.last().unwrap().t_us;
    assert!(last - first <= PACKET_LOG_WINDOW_US, "the ring keeps 2 s");
    assert!(
        last - first >= PACKET_LOG_WINDOW_US - 300_000,
        "{first} {last}"
    );
    let half = s.server.packet_log(sid, 500_000).unwrap();
    assert!(half.entries.len() < all.entries.len());
    assert!(half.entries.iter().all(|e| e.t_us + 500_000 >= last));
    assert!(s.client.packet_log(s.id, PACKET_LOG_WINDOW_US).is_none());
    assert!(s.server.packet_log(ConnectionId(0x7f_ffff), 1).is_none());
}

#[test]
fn logs_never_contain_keys_or_token_contents() {
    let s = Session::new(PacketLogMode::All).record();
    let token = &s.token;
    let mut secrets: Vec<Vec<u8>> = vec![
        token.public.client_to_server_key.0.to_vec(),
        token.public.server_to_client_key.0.to_vec(),
        server_key().0.to_vec(),
        Key::derive("cookie", b"fixed").0.to_vec(),
    ];
    // Every 16-byte window of the sealed private token.
    secrets.extend(token.private_sealed.windows(16).map(<[u8]>::to_vec));
    let dumps: Vec<Vec<u8>> = s
        .server
        .closed_packet_logs()
        .chain(s.client.closed_packet_logs())
        .map(PacketLogDump::to_bytes)
        .collect();
    assert_eq!(dumps.len(), 2);
    for dump in &dumps {
        for secret in &secrets {
            let n = secret.len().min(16);
            assert!(
                !dump.windows(n).any(|w| secret.windows(n).any(|s| s == w)),
                "a dump holds secret bytes"
            );
        }
    }
    // Only connection packets are logged: no handshake packet type appears.
    for dump in s
        .server
        .closed_packet_logs()
        .chain(s.client.closed_packet_logs())
    {
        for e in &dump.entries {
            assert!(matches!(
                e.kind,
                PacketType::Connected
                    | PacketType::Payload
                    | PacketType::KeepAlive
                    | PacketType::Disconnect
            ));
            if e.kind != PacketType::Payload {
                assert!(e.bytes().is_empty());
            }
        }
    }
}
