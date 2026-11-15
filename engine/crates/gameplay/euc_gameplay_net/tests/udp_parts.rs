//! MCP-23: the harness's UDP parts. A server part and a client part built on `Net::Udp` bind
//! 127.0.0.1 port 0 themselves (no API takes an address), and the client connects to the
//! server over a real socket with a token from the session's key. A UDP client part without the
//! server's port is refused.
#![allow(clippy::disallowed_methods)]

use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use euc_gameplay_net::harness::{ClientPart, Net, PartError, ServerPart, Setup, DT};
use euc_transport::Key;

#[test]
fn udp_parts_bind_loopback_and_connect() {
    let key = Key::random().unwrap();
    let mut server = ServerPart::build(
        1,
        Setup::pawn(),
        Net::Udp {
            server_port: None,
            key,
        },
    )
    .expect("a failure to bind is a failure");
    let at = server.endpoint.lock().unwrap().local_addr();
    assert_eq!(at.ip(), Ipv4Addr::LOCALHOST, "{at}");
    assert_ne!(at.port(), 0);
    let net = Net::Udp {
        server_port: Some(server.port()),
        key,
    };
    let mut client = ClientPart::build(0, Setup::pawn(), net, None, false).unwrap();
    let local = client._endpoint.lock().unwrap().local_addr();
    assert_eq!(local.ip(), Ipv4Addr::LOCALHOST, "{local}");

    // Stepped on the wall clock until the server has the client (the 30 s budget only).
    let by = Instant::now() + Duration::from_secs(30);
    let connected = |server: &ServerPart| {
        server
            .endpoint
            .lock()
            .unwrap()
            .connections()
            .any(|c| c.is_connected() && c.client_id().0 == 1)
    };
    while !connected(&server) {
        assert!(Instant::now() < by, "the client did not connect over UDP");
        server.app.step_frames(1, DT);
        client.app.step_frames(1, DT);
        std::thread::sleep(Duration::from_millis(5));
    }
    let peer = server
        .endpoint
        .lock()
        .unwrap()
        .connections()
        .find(|c| c.is_connected())
        .map(|c| c.remote_addr())
        .unwrap();
    assert_eq!(peer, local);
}

#[test]
fn a_udp_client_part_needs_the_server_port() {
    let net = Net::Udp {
        server_port: None,
        key: Key::random().unwrap(),
    };
    let err = ClientPart::build(0, Setup::pawn(), net, None, false).err();
    assert!(matches!(err, Some(PartError::NoServerPort)), "{err:?}");
}
