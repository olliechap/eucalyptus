//! Portable non-blocking UDP sockets over `std::net`.
//!
//! This is the portable backend of the platform's `NetSubmit`: one datagram per call, no
//! batching. Transport builds its connections on top and never calls OS socket APIs itself.
//! Batched backends (`recvmmsg`/`sendmmsg`, GSO/GRO, `io_uring`, Windows RIO) and socket options
//! that `std` cannot set (buffer sizes, DSCP, `SO_REUSEPORT`) are still to do.

use std::io;
use std::net::{SocketAddr, UdpSocket};

/// Options for [`open_udp`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UdpOptions {
    /// Time to live for outgoing datagrams; `None` keeps the OS default.
    pub ttl: Option<u32>,
}

/// A bound, non-blocking UDP socket.
#[derive(Debug)]
pub struct PlatformUdp {
    socket: UdpSocket,
}

/// Binds a non-blocking UDP socket. Port 0 picks a free port.
pub fn open_udp(bind: SocketAddr, options: UdpOptions) -> io::Result<PlatformUdp> {
    let socket = UdpSocket::bind(bind)?;
    socket.set_nonblocking(true)?;
    if let Some(ttl) = options.ttl {
        socket.set_ttl(ttl)?;
    }
    Ok(PlatformUdp { socket })
}

impl PlatformUdp {
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Sends one datagram. `Ok(false)` means the OS buffer was full and nothing was sent.
    pub fn send_to(&self, data: &[u8], to: SocketAddr) -> io::Result<bool> {
        match self.socket.send_to(data, to) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Receives one datagram if one is waiting. Datagrams longer than `buf` are truncated by
    /// the OS. Errors that only report an earlier send's ICMP reply (Windows'
    /// `ConnectionReset`) are skipped, so one unreachable peer cannot stall the socket.
    pub fn recv_from(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        loop {
            match self.socket.recv_from(buf) {
                Ok((n, from)) => return Ok(Some((n, from))),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datagrams_cross_localhost_without_blocking() {
        let any = SocketAddr::from(([127, 0, 0, 1], 0));
        let a = open_udp(any, UdpOptions::default()).unwrap();
        let b = open_udp(any, UdpOptions { ttl: Some(16) }).unwrap();
        let mut buf = [0u8; 64];
        assert_eq!(a.recv_from(&mut buf).unwrap(), None);
        assert!(a.send_to(b"ping", b.local_addr().unwrap()).unwrap());
        let start = std::time::Instant::now();
        let got = loop {
            if let Some(got) = b.recv_from(&mut buf).unwrap() {
                break got;
            }
            assert!(start.elapsed().as_secs() < 5, "datagram never arrived");
            std::thread::yield_now();
        };
        assert_eq!(&buf[..got.0], b"ping");
        assert_eq!(got.1, a.local_addr().unwrap());
    }
}
