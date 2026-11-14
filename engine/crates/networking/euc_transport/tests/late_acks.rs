//! TRAN-21: a late ack of a packet declared lost still counts, so the round-trip estimate
//! follows the link from the first packet and after a step up, and a round trip past what
//! transport supports ends the connection with `Timeout`.

mod common;

use common::*;
use euc_transport::*;

const INPUT: ChannelId = ChannelId(0);
const EVENTS: ChannelId = ChannelId(2);

fn link(one_way_ms: f32, loss: f32, seed: u64) -> NetConditioner {
    link_with(one_way_ms, 4.0, loss, seed)
}

fn link_with(one_way_ms: f32, sigma_ms: f32, loss: f32, seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: one_way_ms,
            jitter: if sigma_ms > 0.0 {
                JitterModel::Normal { sigma_ms }
            } else {
                JitterModel::None
            },
            loss: LossModel::Random { p: loss },
            ..LinkModel::default()
        },
        seed,
    )
}

/// One 60 Hz tick of traffic both ways (an input up, a reliable event down), polled every 4 ms.
fn tick(w: &mut World) {
    if w.all_connected() {
        w.client_conn(0).send(INPUT, b"input").unwrap();
        w.server_conn_of(1).send(EVENTS, b"event").unwrap();
    }
    w.run(16, 4);
}

fn ticks(w: &mut World, ms: u64) {
    for _ in 0..ms / 16 {
        tick(w);
    }
}

fn connect(one_way_ms: f32, loss: f32, seed: u64) -> World {
    connect_on(link(one_way_ms, loss, seed), one_way_ms)
}

fn connect_on(link: NetConditioner, one_way_ms: f32) -> World {
    let mut w = World::new(1, Some(link));
    for _ in 0..1_000 {
        if w.all_connected() {
            return w;
        }
        w.run(16, 4);
    }
    panic!("no connection at {one_way_ms} ms each way");
}

fn server_stats(w: &mut World) -> TransportStats {
    w.server_conn_of(1).stats().clone()
}

fn resends(s: &TransportStats) -> u64 {
    s.per_channel.iter().map(|c| c.resends).sum()
}

fn within(value: f32, target: f32, share: f32) -> bool {
    (value - target).abs() <= target * share
}

fn timed_out(w: &World) -> bool {
    w.server_events.iter().any(|e| {
        e.disconnected
            .iter()
            .any(|(_, r)| *r == DisconnectReason::Timeout)
    })
}

#[test]
fn a_long_route_from_the_start_is_acked() {
    // 150 ms each way: a 300 ms round trip, past the 266 ms loss limit a connection has before
    // its first sample.
    let mut w = connect(150.0, 0.0, 1);
    ticks(&mut w, 2_000);
    let s = server_stats(&mut w);
    assert!(s.packets_acked > 0, "{s:?}");
    assert!(within(s.srtt_ms, 300.0, 0.1), "srtt {} ms", s.srtt_ms);
    let warm = resends(&s);
    let sent_before = s.per_channel[EVENTS.0 as usize].messages_sent;
    ticks(&mut w, 5_000);
    let s = server_stats(&mut w);
    // Every event is delivered once: a unit is never resent after its ack arrived. A few are
    // resent before it arrives, as on main at any round trip: the RTO (srtt + 4 × rttvar) has
    // no allowance for the peer's ack delay, up to one 16 ms tick.
    w.run(1_000, 4);
    let total = w.server_conn_of(1).stats().per_channel[EVENTS.0 as usize].messages_sent;
    assert_eq!(
        w.client_messages(0, EVENTS).len() as u64,
        total,
        "each event once"
    );
    let sent = total - sent_before;
    println!(
        "300 ms from the start: srtt {} ms, {} packets acked, {} declared lost, {} spurious, \
         loss {:.4}, resends {} then {}",
        s.srtt_ms,
        s.packets_acked,
        s.packets_lost,
        s.spurious_losses,
        s.loss_ratio,
        warm,
        resends(&s)
    );
    assert!(
        s.spurious_losses > 0,
        "the first packets' verdicts were taken back"
    );
    assert!(s.loss_ratio < 0.01, "loss {}", s.loss_ratio);
    assert!(
        (resends(&s) - warm) * 10 <= sent,
        "resent before their ack: {} of {sent}",
        resends(&s) - warm
    );
    assert!(w.all_connected());
}

#[test]
fn before_tran_21_a_long_route_is_never_acked() {
    // The switch restores the old verdict: a packet declared lost is ended, so nothing on this
    // link is ever acked. It is what the pin proofs turn on.
    faults::set_late_ack_off(true);
    let mut w = connect(150.0, 0.0, 1);
    ticks(&mut w, 2_000);
    faults::set_late_ack_off(false);
    let s = server_stats(&mut w);
    assert_eq!(s.packets_acked, 0, "{s:?}");
    assert_eq!(s.spurious_losses, 0);
}

/// Steps from 20 ms to `to_ms` each way with `loss` after a settled start; the ticks until the
/// estimate is within 10% of the new round trip, and the stats 5 s later.
fn step(to_ms: f32, loss: f32) -> (u64, TransportStats) {
    let mut w = connect(20.0, 0.0, 3);
    ticks(&mut w, 3_000);
    assert!(w.clients[0].set_conditioner(&link(to_ms, loss, 4)));
    let target = 2.0 * to_ms;
    let mut reached = None;
    for t in 0..(8_000 / 16) {
        tick(&mut w);
        let s = server_stats(&mut w);
        if t % 60 == 0 {
            println!(
                "{:>4} ms after the step: srtt {:.1} ms, loss {:.3}, {} congestion cuts, {} B/s \
                 available",
                t * 16,
                s.srtt_ms,
                s.loss_ratio,
                s.congestion_cuts,
                s.available_bandwidth_bytes_per_sec
            );
        }
        if reached.is_none() && within(s.srtt_ms, target, 0.1) {
            reached = Some(t * 16);
        }
    }
    let ms = reached.unwrap_or_else(|| panic!("the estimate never reached {target} ms"));
    (ms, server_stats(&mut w))
}

#[test]
fn the_round_trip_follows_a_step_up() {
    let (ms, s) = step(150.0, 0.05);
    println!("step to 300 ms at 5% loss: within 10% after {ms} ms; {s:?}");
    assert!(ms <= 3_000, "{ms} ms");
    // One full loss window (5 s) after the step: the link's own loss, not 0 and not 100%.
    assert!(
        (0.03..=0.07).contains(&s.loss_ratio),
        "loss {}",
        s.loss_ratio
    );
}

#[test]
fn the_round_trip_follows_a_step_down() {
    let mut w = connect(150.0, 0.0, 5);
    ticks(&mut w, 3_000);
    assert!(w.clients[0].set_conditioner(&link(20.0, 0.0, 6)));
    let mut reached = None;
    for t in 0..(5_000 / 16) {
        tick(&mut w);
        if reached.is_none() && within(server_stats(&mut w).srtt_ms, 40.0, 0.1) {
            reached = Some(t * 16);
        }
    }
    let ms = reached.expect("the estimate came down to the link");
    println!("step down to 40 ms: within 10% after {ms} ms");
}

#[test]
fn total_loss_still_times_out() {
    let mut w = connect(20.0, 0.0, 7);
    ticks(&mut w, 1_000);
    assert!(w.clients[0].set_conditioner(&link(20.0, 1.0, 8)));
    let mut at = None;
    for t in 0..(12_000 / 16) {
        tick(&mut w);
        if timed_out(&w) {
            at = Some(t * 16);
            break;
        }
    }
    let ms = at.expect("a dead link ends the connection");
    assert!((10_000..=10_500).contains(&ms), "after {ms} ms");
}

#[test]
fn past_the_supported_round_trip_the_connection_times_out() {
    // 600 ms each way: 1.2 s round trip, over `MAX_SUPPORTED_RTT_US` (800 ms).
    let mut w = connect(600.0, 0.0, 9);
    let mut at = None;
    for t in 0..(20_000 / 16) {
        tick(&mut w);
        if timed_out(&w) {
            at = Some(t * 16);
            break;
        }
    }
    let ms = at.expect("Timeout above the supported round trip");
    // `net.timeout_s` (10 s) after the estimate first passes 800 ms, which takes a few round
    // trips from the connection.
    println!("1.2 s round trip: Timeout {ms} ms after the connection");
    assert!((10_000..=15_000).contains(&ms), "after {ms} ms");
}

#[test]
fn within_the_supported_round_trip_the_connection_holds() {
    // 390 ms each way with no jitter: a 780 ms round trip, inside `MAX_SUPPORTED_RTT_US` (800 ms)
    // with the 4 ms polls and the peer's tick on top (F2: not on the bound itself).
    let mut w = connect_on(link_with(390.0, 0.0, 0.0, 10), 390.0);
    ticks(&mut w, 3_000);
    let warm = server_stats(&mut w);
    ticks(&mut w, 17_000);
    let s = server_stats(&mut w);
    println!("780 ms round trip: {s:?}");
    assert!(w.all_connected());
    assert!(!timed_out(&w));
    assert_eq!(
        s.spurious_losses, warm.spurious_losses,
        "none after warm-up"
    );
    assert!(within(s.srtt_ms, 780.0, 0.1), "srtt {} ms", s.srtt_ms);
    assert!(s.min_rtt_ms <= 800.0, "min rtt {} ms", s.min_rtt_ms);
}

#[test]
fn just_past_the_supported_round_trip_the_connection_times_out() {
    // 420 ms each way with no jitter: 840 ms, past the bound by a margin.
    let mut w = connect_on(link_with(420.0, 0.0, 0.0, 11), 420.0);
    let mut at = None;
    for t in 0..(25_000 / 16) {
        tick(&mut w);
        if timed_out(&w) {
            at = Some(t * 16);
            break;
        }
    }
    let ms = at.expect("Timeout past the supported round trip");
    println!("840 ms round trip: Timeout {ms} ms after the connection");
    assert!((10_000..=15_000).contains(&ms), "after {ms} ms");
}
