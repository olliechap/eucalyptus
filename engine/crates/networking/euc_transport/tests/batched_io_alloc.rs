//! The batched server IO's hot path allocates nothing after bind (TRAN-02): sends, the pump and
//! receives, and publishing the confirmed set and its copy on the IO thread (TRAN-18), under a
//! counting allocator, which counts the IO thread too. One test in its own
//! binary with `harness = false`, so nothing else allocates while it counts (`common::alone`).

mod common;

use std::net::SocketAddr;

use euc_memory::CountingAllocator;
use euc_platform::{open_udp, UdpOptions};
use euc_transport::{DatagramIo, NetInstant, ServerUdpIo, TransportConfig};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn local() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

/// Waits in a bounded loop of yields until `io` holds `want` received datagrams.
fn wait_queued(io: &ServerUdpIo, want: usize) {
    for _ in 0..5_000_000 {
        if io.queued_datagrams() >= want {
            return;
        }
        std::thread::yield_now();
    }
    panic!("only {} of {want} datagrams arrived", io.queued_datagrams());
}

/// One round: the peer sends 64, the server sends 64 back, pumps and reads 64.
fn round(io: &mut ServerUdpIo, peer: &euc_platform::PlatformUdp, payload: &[u8], buf: &mut [u8]) {
    let now = NetInstant::ZERO;
    let to = io.local_addr();
    let back = peer.local_addr().unwrap();
    let out: [(SocketAddr, &[u8]); 64] = [(to, payload); 64];
    assert_eq!(peer.submit_datagrams(&out).unwrap(), 64);
    wait_queued(io, 64);
    for _ in 0..64 {
        io.send(now, back, payload).unwrap();
    }
    io.pump(now).unwrap();
    let mut got = 0;
    while io.recv_stamped(now, buf).unwrap().is_some() {
        got += 1;
    }
    assert_eq!(got, 64);
    // Empty the peer's socket, so the next round starts clean.
    let mut drained = 0;
    while drained < 64 {
        if peer.recv_from(buf).unwrap().is_some() {
            drained += 1;
        } else {
            std::thread::yield_now();
        }
    }
}

fn main() {
    common::alone::run(
        "batched_io_hot_path_does_not_allocate",
        batched_io_hot_path_does_not_allocate,
    );
}

fn batched_io_hot_path_does_not_allocate() {
    let config = TransportConfig {
        io_threads: 1,
        // Rounds of 64 back to back from one peer: the per-source budget refills between them
        // at twice this rate (its burst stays capped at an eighth of the inbox). The shed path's
        // allocations are covered by `hot_path_alloc`.
        recv_datagrams_per_s: 100_000,
        recv_burst: 25_000,
        ..TransportConfig::default()
    };
    let mut io = ServerUdpIo::bind(local(), &config).unwrap();
    let peer = open_udp(local(), UdpOptions::default()).unwrap();
    let payload = [7u8; 1000];
    let mut buf = vec![0u8; 1500];
    // The peer is a confirmed connection's address, so the unconfirmed budgets do not apply.
    let others: Vec<SocketAddr> = (1..100u16)
        .map(|p| SocketAddr::from(([10, 0, 0, 1], p)))
        .collect();
    let mut confirmed: Vec<SocketAddr> = vec![peer.local_addr().unwrap()];
    io.set_confirmed(&mut confirmed.iter().copied());
    // Warm up: the first round settles anything lazy in std and the OS.
    round(&mut io, &peer, &payload, &mut buf);
    confirmed.extend_from_slice(&others);
    // The test's thread and the one IO thread.
    common::alone::wait_for_threads(2, "before counting");
    let before = GLOBAL.report().allocations;
    // A publish of 100 addresses, which the IO thread copies before the round's first batch.
    io.set_confirmed(&mut confirmed.iter().copied());
    round(&mut io, &peer, &payload, &mut buf);
    let after = GLOBAL.report().allocations;
    common::alone::assert_threads(2, "after counting");
    assert_eq!(after - before, 0, "allocations on the batched IO hot path");
    let info = io.socket_info().unwrap();
    assert_eq!(info.send_dropped, 0);
    assert_eq!(
        (info.io_unconfirmed_drops, info.io_unconfirmed_cap_drops),
        (0, 0),
        "the peer is confirmed"
    );
}
