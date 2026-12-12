//! A dedicated server binds its endpoint through `bind_server_endpoint`, so the session's
//! `net.trusted_gateways` reaches it (TRAN-41).

use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

use euc_reflect::settings::{Catalogue, ModuleSettings, SessionValues, SettingValue, Values};
use euc_server::bind_server_endpoint;
use euc_transport::relay::{write_relay_frame, MAX_RELAY_FRAME};
use euc_transport::{
    Channel, ChannelLayout, EndpointDesc, Key, NetInstant, TransportEvents, TRANSPORT_SETTINGS,
};

fn session(values: &[(&str, SettingValue)]) -> SessionValues {
    let catalogue = Catalogue::new(vec![ModuleSettings::from_ron(TRANSPORT_SETTINGS).unwrap()]);
    let mut v = Values::new();
    for (key, value) in values {
        v.set((*key).to_string(), value.clone());
    }
    let mut session = SessionValues::from_values(&catalogue, &v).unwrap();
    session.open();
    session
}

fn desc() -> EndpointDesc {
    let layout = ChannelLayout::builder()
        .channel("events", Channel::Reliable { ordered: true }, 6)
        .build()
        .unwrap();
    EndpointDesc::server(
        0x4555_435f_5356_5254,
        layout,
        Key::derive("euc server tests", b"gw"),
    )
}

/// A relay frame naming a browser player around a datagram that starts like MNP but is no packet,
/// sent from `from`.
fn send_frame(from: &str, to: SocketAddr) {
    let socket = UdpSocket::bind(from).unwrap();
    let mut framed = vec![0u8; MAX_RELAY_FRAME + 4];
    let player: SocketAddr = "203.0.113.7:50007".parse().unwrap();
    let n = write_relay_frame(player, &mut framed).unwrap();
    framed.truncate(n + 4);
    framed[n] = 0b1000_0000;
    socket.send_to(&framed, to).unwrap();
}

#[test]
fn a_listed_gateway_is_trusted_and_another_loopback_address_is_not() {
    let values = [(
        "net.trusted_gateways",
        SettingValue::Text("127.0.0.13".into()),
    )];
    let mut server =
        bind_server_endpoint(desc(), "127.0.0.1:0".parse().unwrap(), &session(&values)).unwrap();
    let to = server.local_addr();
    send_frame("127.0.0.13:0", to);
    send_frame("127.0.0.14:0", to);
    let mut events = TransportEvents::default();
    let mut counters = server.counters();
    for _ in 0..200 {
        server.poll(NetInstant::now(), &mut events).unwrap();
        counters = server.counters();
        if counters.relay_frames + counters.relay_malformed >= 1 && counters.relay_untrusted >= 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // The listed gateway's frame is read as a relayed player's; the other address's is foreign.
    assert_eq!(counters.relay_frames, 1, "{counters:?}");
    assert_eq!(counters.relay_untrusted, 1, "{counters:?}");
}

#[test]
fn a_bad_list_refuses_to_start_and_names_the_setting() {
    for bad in ["gateway", "10.0.0.2"] {
        let values = [("net.trusted_gateways", SettingValue::Text(bad.into()))];
        let err = bind_server_endpoint(desc(), "127.0.0.1:0".parse().unwrap(), &session(&values))
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("net.trusted_gateways"), "{bad}: {err}");
    }
}
