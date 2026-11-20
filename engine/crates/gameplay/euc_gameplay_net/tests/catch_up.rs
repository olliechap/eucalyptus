//! NETC-43 (plan ruling I11 to I13): a client frame that runs several ticks, as the kernel's
//! frame loop does after a hitch, sends one input message with every one of those ticks' frames
//! and their claims. On main it sent only the newest `redundancy` frames, so the older ones were
//! lost and their ticks ran synthesised on the server.
//!
//! Deterministic: the loopback harness, conditioner seeds, simulated time.

mod common;

use common::*;
use euc_gameplay_net::hitreg::setup as hitreg_setup;
use euc_netcode::{InputBufferStats, SentInput, ServerInputs};
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};

/// One-way latency of the clean link, in ms.
const BASE_MS: f32 = 30.0;
/// The frame the host hitches on: well into the shooter's firing.
const HITCH_FRAME: u64 = 260;

fn clean(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: BASE_MS,
            jitter: JitterModel::None,
            loss: LossModel::Random { p: 0.0 },
            ..LinkModel::default()
        },
        seed,
    )
}

/// The whole host stalls for `k` ticks: then each client runs them as one frame, as the kernel
/// loop catches up, and the server runs its `k` ticks.
fn hitch(scene: &mut Scene, k: u64) {
    for c in &mut scene.clients {
        c.app.step_frames(1, DT * k as f64);
    }
    for _ in 0..k {
        scene.server.step_frames(1, DT);
    }
    scene.frames_run += k;
}

fn server_stats(scene: &Scene) -> InputBufferStats {
    let conn = scene.conn(0).unwrap();
    let w = scene.server_world.lock().unwrap();
    w.resource::<ServerInputs>()
        .and_then(|i| i.stats.get(&conn).copied())
        .unwrap_or_default()
}

struct Hitched {
    /// The message client 0 sent from its catch-up frame, and the one before it.
    before: SentInput,
    batch: SentInput,
    /// Client 0's claims made on the ticks the batch ran: (tick, shot bytes).
    claimed: Vec<(u64, Vec<u8>)>,
    /// Client 0's input counters on the server just before the hitch and 120 frames after.
    stats: (InputBufferStats, InputBufferStats),
}

fn run(k: u64) -> Hitched {
    let mut scene = Scene::with_conditioners(2, |i| clean(11 + i as u64), false, hitreg_setup());
    scene.connect_and_own();
    scene.clients[0].netcode.set_send_record(true);
    scene.frames(HITCH_FRAME);
    let mut sent = Vec::new();
    scene.clients[0].netcode.drain_send_record(&mut sent);
    let before = sent.pop().unwrap();
    let start = server_stats(&scene);
    hitch(&mut scene, k);
    sent.clear();
    scene.clients[0].netcode.drain_send_record(&mut sent);
    assert_eq!(sent.len(), 1, "one message from the catch-up frame");
    let batch = sent.pop().unwrap();
    let claimed = scene.clients[0]
        .netcode
        .inspect(|_, _, history| {
            (before.newest + 1..=batch.newest)
                .filter_map(|t| {
                    let c = history.claims(t);
                    (!c.is_empty()).then(|| (t, c.as_slice().iter().map(|c| c.shot).collect()))
                })
                .collect()
        })
        .unwrap();
    scene.frames(120);
    Hitched {
        before,
        batch,
        claimed,
        stats: (start, server_stats(&scene)),
    }
}

/// I13: for every k from 4 to 8 (the kernel's `MAX_TICKS_PER_ADVANCE`), past the input's
/// redundancy, the catch-up frame's one
/// message carries all k frames and every claim made on them; the server floods nothing, and
/// runs synthesised only the ticks whose frames came after them (late), never a lost one.
#[test]
fn a_multi_tick_frame_sends_every_tick() {
    for k in [4u64, 5, 6, 7, 8] {
        let h = run(k);
        // Clock sync's time dilation can move the frame's tick count by one.
        let ran = h.batch.newest - h.before.newest;
        assert!(ran + 1 >= k && ran > 3, "k {k}: the frame ran {ran} ticks");
        assert!(
            u64::from(h.batch.frames) >= ran,
            "k {k}: {} frames sent for {ran} ticks",
            h.batch.frames
        );
        assert_eq!(h.batch.claims_dropped, 0, "k {k}");
        let sent: Vec<(u64, Vec<u8>)> = h
            .batch
            .claims
            .iter()
            .filter(|(t, _)| *t > h.before.newest)
            .map(|(t, c)| (*t, c.as_slice().iter().map(|c| c.shot).collect()))
            .collect();
        assert_eq!(sent, h.claimed, "k {k}: claims of the batch");
        let (a, b) = h.stats;
        assert_eq!(b.flooded - a.flooded, 0, "k {k}");
        // A batch frame for a tick the server ran before the message arrived is late, as with
        // any late frame; none is lost, so every synthesised tick is a late one.
        assert_eq!(
            b.synthesized - a.synthesized,
            b.late - a.late,
            "k {k}: {a:?} {b:?}"
        );
    }
    // At least one batch carried a claim, so the claim check is not empty.
    assert!(
        [6u64, 7, 8].iter().any(|&k| !run(k).claimed.is_empty()),
        "no batch fired"
    );
}
