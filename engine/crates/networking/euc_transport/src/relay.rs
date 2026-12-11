//! Relay framing between a WebTransport gateway and a dedicated server (TRAN-35).
//!
//! Browsers cannot send UDP, so a gateway process terminates each browser's WebTransport
//! session and sends its datagrams to the server's game port over loopback UDP, one local port
//! per session. Seen from the server, every browser player would then come from the gateway's
//! address, and the per-address defences (bans, the handshake limiter, the used-token record)
//! would key on the gateway. So the gateway puts a short frame in front of each datagram it
//! relays, naming the player's address as it saw it:
//!
//! ```text
//! byte 0   RELAY_TAG (0x0D)    outside MNP, QUIC, STUN, DTLS and the region ping beacon
//! byte 1   RELAY_VERSION (1)
//! byte 2   4 or 6              the player's address family
//! then     4 or 16 bytes       the address
//! then     u16 big-endian      the port
//! then     the datagram        unchanged; the gateway never reads it
//! ```
//!
//! The frame is only on the gateway-to-server leg. The server's replies go back unframed to the
//! session's port, and the browser never writes or sees a frame, so a player cannot claim an
//! address. No endpoint ever sends `0x0D`; only a gateway does, and only on loopback.
//!
//! A server reads frames only from the addresses in
//! [`EndpointDesc::trusted_gateways`](crate::EndpointDesc::trusted_gateways), which must be
//! loopback addresses: off the host, a source address can be forged, and a forged frame would
//! get a full connection under a made-up address (reviews/tran35-relay-framing-ruling.md). From
//! a trusted source every datagram must be a frame; from anywhere else a frame is a foreign
//! datagram. An off-host gateway needs an authenticated frame and a ruling of its own.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::TransportError;

/// The first byte of a relay frame.
pub const RELAY_TAG: u8 = 0x0D;
/// The relay frame's version.
pub const RELAY_VERSION: u8 = 1;
/// Bytes of a frame for an IPv4 player.
pub const RELAY_FRAME_V4: usize = 3 + 4 + 2;
/// Bytes of a frame for an IPv6 player.
pub const RELAY_FRAME_V6: usize = 3 + 16 + 2;
/// The most bytes a frame takes.
pub const MAX_RELAY_FRAME: usize = RELAY_FRAME_V6;

/// `ip` in canonical form: an IPv4-mapped IPv6 address (`::ffff:a.b.c.d`) as the IPv4 address it
/// carries, so a dual-stack socket's report and a ban on the IPv4 address agree.
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

/// `addr` with its IP in canonical form ([`canonical_ip`]).
pub fn canonical_addr(addr: SocketAddr) -> SocketAddr {
    SocketAddr::new(canonical_ip(addr.ip()), addr.port())
}

/// Checks a trusted-gateway list and puts it in canonical form: every entry must be a loopback
/// address (`127.0.0.0/8` or `::1`, mapped forms included). Anything else is an error, never
/// silently dropped.
pub fn trusted_gateway_list(list: &[IpAddr]) -> Result<Vec<IpAddr>, TransportError> {
    let mut out = Vec::with_capacity(list.len());
    for ip in list {
        let ip = canonical_ip(*ip);
        if !ip.is_loopback() {
            return Err(TransportError::Config(format!(
                "net.trusted_gateways: {ip} is not a loopback address; a gateway must run beside \
                 the server (127.0.0.0/8 or ::1)"
            )));
        }
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    Ok(out)
}

/// The session setting that lists the gateways a server trusts (TRAN-41).
pub const TRUSTED_GATEWAYS_KEY: &str = "net.trusted_gateways";

/// Reads `net.trusted_gateways`' text: addresses separated by commas, spaces allowed. An empty
/// text is an empty list. An entry that does not parse, or is not loopback, is an error.
pub fn parse_trusted_gateways(text: &str) -> Result<Vec<IpAddr>, TransportError> {
    let mut list = Vec::new();
    for entry in text.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        list.push(entry.parse::<IpAddr>().map_err(|_| {
            TransportError::Config(format!(
                "net.trusted_gateways: {entry:?} is not an IP address"
            ))
        })?);
    }
    trusted_gateway_list(&list)
}

/// Whether a frame may name `peer`: not unspecified, multicast or broadcast, and not port 0.
fn usable_peer(peer: SocketAddr) -> bool {
    let ip = peer.ip();
    let broadcast = matches!(ip, IpAddr::V4(v4) if v4.is_broadcast());
    peer.port() != 0 && !ip.is_unspecified() && !ip.is_multicast() && !broadcast
}

/// Why a frame was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayFrameError {
    /// The first byte is not [`RELAY_TAG`].
    NotAFrame,
    /// Another version, an unknown family, too few bytes, or a peer no player can have
    /// (unspecified, multicast, broadcast, port 0).
    Malformed,
}

/// The frame's length for a player at `peer`.
pub fn relay_frame_len(peer: SocketAddr) -> usize {
    match peer {
        SocketAddr::V4(_) => RELAY_FRAME_V4,
        SocketAddr::V6(_) => RELAY_FRAME_V6,
    }
}

/// Writes the frame for `peer` at the start of `out` and returns its length, or `None` if `out`
/// is too short. An IPv4-mapped IPv6 address is written as the IPv4 address it carries, so the
/// server keys it as the limiter does (TRAN-14).
pub fn write_relay_frame(peer: SocketAddr, out: &mut [u8]) -> Option<usize> {
    let peer = canonical_addr(peer);
    let len = relay_frame_len(peer);
    let out = out.get_mut(..len)?;
    out[0] = RELAY_TAG;
    out[1] = RELAY_VERSION;
    let at = match peer.ip() {
        IpAddr::V4(v4) => {
            out[2] = 4;
            out[3..7].copy_from_slice(&v4.octets());
            7
        }
        IpAddr::V6(v6) => {
            out[2] = 6;
            out[3..19].copy_from_slice(&v6.octets());
            19
        }
    };
    out[at..at + 2].copy_from_slice(&peer.port().to_be_bytes());
    Some(len)
}

/// Reads a frame at the start of `data`: the player's address, in canonical form, and the
/// frame's length, after which the relayed datagram starts. Every length is checked before it
/// is read; nothing panics or allocates.
pub fn read_relay_frame(data: &[u8]) -> Result<(SocketAddr, usize), RelayFrameError> {
    if data.first() != Some(&RELAY_TAG) {
        return Err(RelayFrameError::NotAFrame);
    }
    if data.get(1) != Some(&RELAY_VERSION) {
        return Err(RelayFrameError::Malformed);
    }
    let (ip, at) = match data.get(2) {
        Some(4) => {
            let b: [u8; 4] = data
                .get(3..7)
                .and_then(|s| s.try_into().ok())
                .ok_or(RelayFrameError::Malformed)?;
            (IpAddr::V4(Ipv4Addr::from(b)), 7)
        }
        Some(6) => {
            let b: [u8; 16] = data
                .get(3..19)
                .and_then(|s| s.try_into().ok())
                .ok_or(RelayFrameError::Malformed)?;
            (IpAddr::V6(Ipv6Addr::from(b)), 19)
        }
        _ => return Err(RelayFrameError::Malformed),
    };
    let port: [u8; 2] = data
        .get(at..at + 2)
        .and_then(|s| s.try_into().ok())
        .ok_or(RelayFrameError::Malformed)?;
    let peer = canonical_addr(SocketAddr::new(ip, u16::from_be_bytes(port)));
    if !usable_peer(peer) {
        return Err(RelayFrameError::Malformed);
    }
    Ok((peer, at + 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(peer: SocketAddr) -> SocketAddr {
        let mut buf = [0u8; MAX_RELAY_FRAME + 4];
        let n = write_relay_frame(peer, &mut buf).expect("fits");
        assert_eq!(n, relay_frame_len(read_relay_frame(&buf).expect("reads").0));
        let (got, len) = read_relay_frame(&buf).expect("reads");
        assert_eq!(len, n);
        got
    }

    #[test]
    fn frames_round_trip_for_both_families() {
        let v4: SocketAddr = "203.0.113.7:51000".parse().unwrap();
        let v6: SocketAddr = "[2001:db8::42]:443".parse().unwrap();
        assert_eq!(round_trip(v4), v4);
        assert_eq!(round_trip(v6), v6);
        let mut buf = [0u8; MAX_RELAY_FRAME];
        assert_eq!(write_relay_frame(v4, &mut buf), Some(RELAY_FRAME_V4));
        assert_eq!(
            &buf[..RELAY_FRAME_V4],
            &[0x0D, 1, 4, 203, 0, 113, 7, 0xC7, 0x38]
        );
        assert_eq!(write_relay_frame(v6, &mut buf), Some(RELAY_FRAME_V6));
        // The golden bytes (ruling C8): a change here is a new RELAY_VERSION.
        assert_eq!(
            &buf[..RELAY_FRAME_V6],
            &[
                0x0D, 1, 6, 0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x42, 0x01,
                0xBB
            ]
        );
    }

    #[test]
    fn a_frame_naming_no_player_is_refused() {
        for peer in [
            "203.0.113.7:0",
            "0.0.0.0:5000",
            "[::]:5000",
            "224.0.0.1:5000",
            "[ff02::1]:5000",
            "255.255.255.255:5000",
            "[::ffff:0.0.0.0]:5000",
        ] {
            let peer: SocketAddr = peer.parse().unwrap();
            let mut buf = [0u8; MAX_RELAY_FRAME];
            let n = write_relay_frame(peer, &mut buf).unwrap();
            assert_eq!(
                read_relay_frame(&buf[..n]),
                Err(RelayFrameError::Malformed),
                "{peer}"
            );
        }
    }

    #[test]
    fn trusted_gateways_are_loopback_only_and_canonical() {
        let list = parse_trusted_gateways("127.0.0.13, ::1,::ffff:127.0.0.1").unwrap();
        assert_eq!(
            list,
            vec![
                "127.0.0.13".parse::<IpAddr>().unwrap(),
                "::1".parse().unwrap(),
                "127.0.0.1".parse().unwrap()
            ]
        );
        assert_eq!(parse_trusted_gateways("").unwrap(), Vec::<IpAddr>::new());
        assert_eq!(parse_trusted_gateways(" , ").unwrap(), Vec::<IpAddr>::new());
        for bad in [
            "10.0.0.5",
            "0.0.0.0",
            "::",
            "203.0.113.7",
            "localhost",
            "127.0.0.1:80",
            "fe80::1",
        ] {
            assert!(parse_trusted_gateways(bad).is_err(), "{bad}");
        }
        assert!(trusted_gateway_list(&["192.168.1.2".parse().unwrap()]).is_err());
    }

    #[test]
    fn a_mapped_address_is_framed_as_ipv4() {
        let mapped: SocketAddr = "[::ffff:198.51.100.9]:7000".parse().unwrap();
        assert_eq!(round_trip(mapped), "198.51.100.9:7000".parse().unwrap());
    }

    #[test]
    fn a_short_buffer_writes_nothing() {
        let v6: SocketAddr = "[2001:db8::42]:443".parse().unwrap();
        let mut buf = [0u8; RELAY_FRAME_V6 - 1];
        assert_eq!(write_relay_frame(v6, &mut buf), None);
    }

    #[test]
    fn every_truncated_or_altered_frame_is_refused() {
        for peer in ["203.0.113.7:51000", "[2001:db8::42]:443"] {
            let peer: SocketAddr = peer.parse().unwrap();
            let mut buf = [0u8; MAX_RELAY_FRAME];
            let n = write_relay_frame(peer, &mut buf).unwrap();
            for cut in 0..n {
                let want = if cut == 0 {
                    RelayFrameError::NotAFrame
                } else {
                    RelayFrameError::Malformed
                };
                assert_eq!(read_relay_frame(&buf[..cut]), Err(want), "cut at {cut}");
            }
            let mut bad = buf;
            bad[1] = 2;
            assert_eq!(read_relay_frame(&bad), Err(RelayFrameError::Malformed));
            for family in [0u8, 5, 7, 255] {
                let mut bad = buf;
                bad[2] = family;
                assert_eq!(read_relay_frame(&bad), Err(RelayFrameError::Malformed));
            }
        }
        assert_eq!(
            read_relay_frame(&[0x80, 1, 4]),
            Err(RelayFrameError::NotAFrame)
        );
    }

    #[test]
    fn the_tag_is_clear_of_mnp_and_the_beacon() {
        assert!(!crate::wire::is_mnp_first_byte(RELAY_TAG));
        // QUIC sets the fixed bit (0x40); STUN is 0 to 3; DTLS is 20 to 63; the beacon is 0x0E.
        const { assert!(RELAY_TAG & 0x40 == 0) };
        const { assert!(RELAY_TAG > 3 && RELAY_TAG < 20 && RELAY_TAG != 0x0E) };
    }
}
