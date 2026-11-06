//! The send and receive hot path allocates nothing after warm-up (TRAN-12; the module spec's
//! "Allocations on send/receive hot path: 0" row), on the server and on clients. Exactly one
//! test in its own binary with `harness = false`: the counting allocator counts every thread, and
//! libtest's own main thread could allocate inside the counted window (`common::alone`).
//!
//! `Endpoint`s are driven directly over `MemNet`, whose sockets copy into preallocated slots;
//! no plugin, job system or tracing subscriber. Each endpoint keeps its own `TransportEvents`
//! across ticks, as `TransportPlugin` does, and reads messages by reference. Nothing prints
//! inside the counted region.

mod common;

use common::mem::MemWorld;
use euc_memory::CountingAllocator;
use euc_transport::{ChannelId, TransportEvents};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const CLIENTS: usize = 16;
const UNRELIABLE: ChannelId = ChannelId(0);
const SEQUENCED: ChannelId = ChannelId(1);
const RELIABLE: ChannelId = ChannelId(2);
/// Longer than the packet log's 2 s window and the path MTU search.
const WARM_UP: usize = 240;
const COUNTED: usize = 600;

/// One `load_16x60`-shaped tick: each client sends two 800-byte unreliable messages, a
/// 120-byte sequenced one and a 200-byte ordered reliable one, the server two 1,000-byte
/// unreliable messages and a 400-byte reliable one to each client, so the sent ring's lists and
/// bodies returned on ack are counted too; every endpoint flushes and polls once. Returns the
/// messages the server and the clients received.
fn tick(
    w: &mut MemWorld,
    server_ev: &mut TransportEvents,
    client_ev: &mut [TransportEvents],
) -> (usize, usize) {
    let up = [7u8; 800];
    let down = [9u8; 1000];
    w.now = w.now.add_micros(16_667);
    let now = w.now;
    for (c, id) in w.clients.iter_mut().zip(&w.ids) {
        let conn = c.connection_mut(*id).unwrap();
        conn.send(UNRELIABLE, &up).unwrap();
        conn.send(UNRELIABLE, &up).unwrap();
        conn.send(SEQUENCED, &up[..120]).unwrap();
        conn.send(RELIABLE, &up[..200]).unwrap();
        c.flush(now).unwrap();
    }
    w.server.poll(now, server_ev).unwrap();
    for id in &w.peers {
        let conn = w.server.connection_mut(*id).unwrap();
        conn.send(UNRELIABLE, &down).unwrap();
        conn.send(UNRELIABLE, &down).unwrap();
        conn.send(RELIABLE, &down[..400]).unwrap();
    }
    w.server.flush(now).unwrap();
    let mut got = 0;
    for (c, ev) in w.clients.iter_mut().zip(client_ev.iter_mut()) {
        c.poll(now, ev).unwrap();
        got += ev.messages.len();
    }
    (server_ev.messages.len(), got)
}

fn main() {
    common::alone::run(
        "steady_tick_allocates_nothing",
        steady_tick_allocates_nothing,
    );
}

fn steady_tick_allocates_nothing() {
    // Warm anything lazy in std and the crate once, then measure a fresh world.
    drop(MemWorld::new(1));
    let live_before = GLOBAL.report().live_bytes;

    let mut w = MemWorld::new(CLIENTS);
    let mut server_ev = TransportEvents::default();
    let mut client_ev: Vec<TransportEvents> =
        (0..CLIENTS).map(|_| TransportEvents::default()).collect();
    for _ in 0..WARM_UP {
        tick(&mut w, &mut server_ev, &mut client_ev);
    }
    common::alone::wait_for_threads(1, "before counting");
    let before = GLOBAL.report().allocations;
    let mut delivered = (0, 0);
    for _ in 0..COUNTED {
        let (s, c) = tick(&mut w, &mut server_ev, &mut client_ev);
        delivered.0 += s;
        delivered.1 += c;
    }
    let allocations = GLOBAL.report().allocations - before;
    common::alone::assert_threads(1, "after counting");
    assert_eq!(allocations, 0, "allocations in {COUNTED} steady ticks");
    assert!(
        delivered.0 >= 2 * CLIENTS * COUNTED,
        "server got {}",
        delivered.0
    );
    assert!(
        delivered.1 >= 2 * CLIENTS * COUNTED,
        "clients got {}",
        delivered.1
    );
    for c in w.server.connections() {
        let stats = c.stats();
        assert_eq!((stats.malformed_packets, stats.replays_rejected), (0, 0));
    }

    // Buffers are returned: dropping both sides frees every pooled buffer.
    drop((w, server_ev, client_ev));
    let live_after = GLOBAL.report().live_bytes;
    assert_eq!(
        live_after, live_before,
        "live bytes after dropping the endpoints"
    );
}
