//! TRAN-21: a late ack of a packet declared lost still counts, so the round-trip estimate
//! follows the link from the first packet and after a step up, and a round trip past what
//! transport supports ends the connection with `Timeout`.

mod common;

use common::*;
use euc_transport::*;

const INPUT: ChannelId = ChannelId(0);
const EVENTS: ChannelId = ChannelId(2);
/// `connection::HANDSHAKE_HOLD_US`: the probe gate's cap (TRAN-31).
const HOLD_US: u64 = 1_000_000;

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
    // `Connected` is resent before the client's first packet arrives, so TRAN-24's seed would
    // be in doubt. Since TRAN-31 neither end probes before its first data sample, so the
    // client's first ack names the server's first keep-alive and the server's first sample is
    // exact: no unit is resent and no packet declared lost in the first round trip (7 and 3
    // before TRAN-31, `with_tran31_off_the_long_route_resends_as_before`).
    ticks(&mut w, 400);
    let first = server_stats(&mut w);
    let client = w.client_conn(0).stats().clone();
    // The client's half (its seed is still a bound) is reported, not judged: its own WP
    // carries the row (TRAN-31, Q3 and R17).
    println!(
        "first round trip: {} resends, {} spurious losses; client {} resends, {} spurious",
        resends(&first),
        first.spurious_losses,
        resends(&client),
        client.spurious_losses
    );
    assert_eq!(resends(&first), 0, "{first:?}");
    assert_eq!(first.spurious_losses, 0, "{first:?}");
    // The server held loss verdicts while `Connected`'s round trip was open, and the client's
    // first packet closed it inside the 1 s cap: no hold ended on the cap (TRAN-32).
    assert!(first.handshake_loss_holds > 0, "{first:?}");
    assert_eq!(first.handshake_holds_expired, 0, "{first:?}");
    ticks(&mut w, 1_600);
    let s = server_stats(&mut w);
    let warm_spurious = s.spurious_losses;
    assert!(s.packets_acked > 0, "{s:?}");
    assert!(within(s.srtt_ms, 300.0, 0.1), "srtt {} ms", s.srtt_ms);
    let warm = resends(&s);
    let sent_before = s.per_channel[EVENTS.0 as usize].messages_sent;
    ticks(&mut w, 5_000);
    let s = server_stats(&mut w);
    // Every event is delivered once: a unit is never resent after its ack arrived, nor before:
    // the RTO allows for the peer's ack delay (TRAN-26).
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
    // After warm-up no packet is declared lost before its ack.
    assert_eq!(s.spurious_losses, warm_spurious, "{s:?}");
    assert!(s.loss_ratio < 0.01, "loss {}", s.loss_ratio);
    assert_eq!(
        resends(&s) - warm,
        0,
        "resent before their ack, of {sent} after warm-up"
    );
    assert!(w.all_connected());
    assert_eq!(s.handshake_holds_expired, 0, "{s:?}");
}

/// TRAN-24: a handshake answered once seeds both ends' round trip and min window exactly,
/// before any data is acked.
#[test]
fn the_handshake_seeds_the_round_trip_on_both_ends() {
    // 40 ms each way, no jitter: an 80 ms round trip, under the 100 ms response resend.
    let mut w = connect_on(link_with(40.0, 0.0, 0.0, 5), 40.0);
    // One flush refreshes the stats; nothing is sent by the app.
    w.run(4, 4);
    let c = w.client_conn(0).stats().clone();
    assert_eq!(c.packets_acked, 0, "{c:?}");
    assert!(within(c.srtt_ms, 80.0, 0.1), "client srtt {} ms", c.srtt_ms);
    assert!(
        within(c.min_rtt_ms, 80.0, 0.1),
        "client min {} ms",
        c.min_rtt_ms
    );
    // The server's sample closes with the client's first packet.
    w.run(100, 4);
    let s = server_stats(&mut w);
    assert!(
        s.srtt_ms >= 80.0 && s.srtt_ms <= 80.0 * 1.25,
        "server srtt {} ms",
        s.srtt_ms
    );
    assert!(s.min_rtt_ms >= 80.0 && s.min_rtt_ms <= 100.0, "{s:?}");
}

/// TRAN-24: on a round trip over the 100 ms response resend the client sends more than one
/// response, so `Connected` may answer any of them: timed from the first, the sample is an upper
/// bound. The estimator takes it and the min window does not (Karn). With TRAN-33 the server's
/// first packet names the response instead (the test below); this is the bound it falls back
/// to, with TRAN-33's switch on.
#[test]
fn a_resent_handshake_seeds_an_upper_bound_and_not_the_min_window() {
    faults::set_response_ack_off(true);
    // 80 ms each way: the client's response is resent before `Connected` arrives.
    let mut w = connect_on(link_with(80.0, 0.0, 0.0, 6), 80.0);
    w.run(4, 4);
    let c = w.client_conn(0).stats().clone();
    assert_eq!(c.packets_acked, 0, "{c:?}");
    assert!(c.srtt_ms >= 160.0, "an upper bound: {} ms", c.srtt_ms);
    assert_eq!(c.min_rtt_ms, 0.0, "the min window is not seeded: {c:?}");
    assert!(!c.handshake_seed_exact, "{c:?}");
    faults::set_response_ack_off(false);
}

/// TRAN-33: the same resent response, now named by the server's first packet: the client's
/// seed is that response's round trip, exact, and seeds the min window too.
#[test]
fn a_resent_response_seeds_exactly_from_the_one_the_server_names() {
    let mut w = connect_on(link_with(80.0, 0.0, 0.0, 6), 80.0);
    w.run(4, 4);
    let c = w.client_conn(0).stats().clone();
    assert_eq!(c.packets_acked, 0, "{c:?}");
    assert!(c.handshake_seed_exact, "{c:?}");
    assert!(within(c.srtt_ms, 160.0, 0.01), "exact: {} ms", c.srtt_ms);
    assert!(within(c.min_rtt_ms, 160.0, 0.01), "{c:?}");
}

/// TRAN-24: with the seed off a connection has no sample until data is acked, as before.
#[test]
fn with_the_seed_off_the_handshake_gives_no_sample() {
    faults::set_handshake_seed_off(true);
    let mut w = connect_on(link_with(40.0, 0.0, 0.0, 5), 40.0);
    w.run(4, 4);
    faults::set_handshake_seed_off(false);
    let c = w.client_conn(0).stats().clone();
    assert_eq!(c.srtt_ms, 0.0, "{c:?}");
}

#[test]
fn before_tran_21_a_long_route_is_never_acked() {
    // The switches restore the old verdict: a packet declared lost is ended, and with no
    // handshake seed (TRAN-24), ack-delay allowance (TRAN-26) or route rule (TRAN-25) every
    // packet is declared lost before its ack, so nothing on this link is ever acked. It is
    // what the pin proofs turn on.
    faults::set_late_ack_off(true);
    faults::set_handshake_seed_off(true);
    faults::set_ack_delay_allowance_off(true);
    faults::set_route_rule_off(true);
    let mut w = connect(150.0, 0.0, 1);
    ticks(&mut w, 2_000);
    faults::set_late_ack_off(false);
    faults::set_handshake_seed_off(false);
    faults::set_ack_delay_allowance_off(false);
    faults::set_route_rule_off(false);
    let s = server_stats(&mut w);
    assert_eq!(s.packets_acked, 0, "{s:?}");
    assert_eq!(s.spurious_losses, 0);
}

/// A step from 20 to 150 ms each way at 0% loss, after a settled start with a 100 kB/s budget:
/// the congestion cuts it costs, the ceiling before it and 3 s after, and the stats then.
fn route_step() -> (u64, u32, u32, TransportStats) {
    let mut w = connect(20.0, 0.0, 9);
    w.server_conn_of(1).set_send_budget(100_000);
    ticks(&mut w, 3_000);
    let before = server_stats(&mut w);
    assert!(w.clients[0].set_conditioner(&link(150.0, 0.0, 10)));
    ticks(&mut w, 3_000);
    let after = server_stats(&mut w);
    (
        after.congestion_cuts - before.congestion_cuts,
        before.available_bandwidth_bytes_per_sec,
        after.available_bandwidth_bytes_per_sec,
        after,
    )
}

/// TRAN-25: a step in the route's round trip is a new base, not queuing: at most one cut, and
/// the ceiling is back within 10% of its value before the step within 3 s. Path MTU discovery
/// takes back the losses the step's late acks prove spurious, so no black-hole fallback fires.
#[test]
fn a_route_step_is_not_read_as_queuing() {
    let (cuts, before, after, s) = route_step();
    println!("route step: {cuts} cuts, ceiling {before} -> {after} B/s; {s:?}");
    assert!(cuts <= 1, "{cuts} cuts");
    assert!(
        within(after as f32, before as f32, 0.1),
        "{before} -> {after}"
    );
    assert!(s.route_changes >= 1, "{s:?}");
    assert_eq!(s.pmtu_fallbacks, 0, "{s:?}");
    assert!(s.min_rtt_ms >= 280.0, "the base moved up: {s:?}");
    // With the rule off the same step cuts the ceiling over and over, as before TRAN-25.
    faults::set_route_rule_off(true);
    let (cuts_off, _, after_off, _) = route_step();
    faults::set_route_rule_off(false);
    println!("rule off: {cuts_off} cuts, ceiling {after_off} B/s");
    assert!(
        cuts_off > 1 && after_off < after,
        "{cuts_off} cuts, {after_off} B/s"
    );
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

/// The server's first-round-trip row on the 300 ms route: resends and spurious losses.
fn long_route_row(connected_ack_off: bool, probe_gate_off: bool) -> (u64, u64) {
    faults::set_connected_ack_off(connected_ack_off);
    faults::set_probe_gate_off(probe_gate_off);
    let mut w = connect(150.0, 0.0, 1);
    ticks(&mut w, 400);
    faults::set_connected_ack_off(false);
    faults::set_probe_gate_off(false);
    let s = server_stats(&mut w);
    (resends(&s), s.spurious_losses)
}

/// TRAN-31 (R8, R15): each switch shows its own effect on the long route's first round trip.
/// The probe gate alone moves the row; naming `Connected` alone does not, because on a clean
/// link the client's first ack names the server's first keep-alive, which samples exactly.
#[test]
fn with_tran31_off_the_long_route_resends_as_before() {
    let rows = [(false, false), (true, true), (true, false), (false, true)]
        .map(|(a, g)| ((a, g), long_route_row(a, g)));
    for ((a, g), (r, l)) in rows {
        println!("connected ack off {a}, probe gate off {g}: {r} resends, {l} spurious losses");
    }
    // Both off: main before TRAN-31.
    assert_eq!(rows[1].1, (7, 3));
    // `Connected` unnamed, gate on: the reported 0 and 0.
    assert_eq!(rows[2].1, (0, 0));
    // Named, gate off: the first flush's probe is the newest packet the client acks.
    assert_eq!(rows[3].1, (7, 3));
    assert_eq!(rows[0].1, (0, 0));
}

/// Of `seeds` connections on `link(seed)`, how many servers took an exact handshake seed, and
/// the first such seed with its `srtt_ms`.
fn exact_seeds(
    connected_ack_off: bool,
    seeds: std::ops::Range<u64>,
    link: impl Fn(u64) -> (NetConditioner, f32),
) -> (u32, Option<(u64, f32)>) {
    let mut exact = 0;
    let mut first = None;
    for seed in seeds {
        faults::set_connected_ack_off(connected_ack_off);
        let (l, one_way) = link(seed);
        let mut w = connect_on(l, one_way);
        ticks(&mut w, 2_000);
        faults::set_connected_ack_off(false);
        let s = server_stats(&mut w);
        if s.handshake_seed_exact {
            exact += 1;
            first.get_or_insert((seed, s.srtt_ms));
        }
    }
    (exact, first)
}

/// TRAN-31 (S2): under loss the server's first keep-alive can be lost, so the client's first
/// newest ack names a `Connected` copy. The ring names it and the seed is exact; with the
/// switch, a resent `Connected` seeds only a bound.
#[test]
fn a_lossy_handshake_seeds_exactly_from_the_copy_named() {
    let link = |seed| (link(150.0, 0.2, 100 + seed), 150.0);
    let (on, _) = exact_seeds(false, 0..20, link);
    let (off, _) = exact_seeds(true, 0..20, link);
    println!("300 ms at 20% loss: {on} of 20 exact, {off} with the switch");
    // Seeded, so fixed: 12 and 1 (a `Connected` sent once is exact either way).
    assert_eq!((on, off), (12, 1));
}

/// TRAN-31 (T5): at the supported edge, 780 ms, a named `Connected` copy still seeds exactly:
/// the ring holds the copy the client answers. On a clean link the first ack names the first
/// keep-alive instead, which samples exactly as data.
#[test]
fn the_seed_is_exact_at_the_supported_round_trip() {
    let link = |seed| (link_with(390.0, 0.0, 0.2, 200 + seed), 390.0);
    let (on, first) = exact_seeds(false, 0..20, link);
    let (off, _) = exact_seeds(true, 0..20, link);
    println!("780 ms at 20% loss: {on} of 20 exact, {off} with the switch; first {first:?}");
    assert_eq!((on, off), (4, 0));
    let (_, srtt) = first.unwrap();
    assert!(within(srtt, 780.0, 0.01), "srtt {srtt} ms");
    let mut w = connect_on(link_with(390.0, 0.0, 0.0, 10), 390.0);
    ticks(&mut w, 1_000);
    let s = server_stats(&mut w);
    assert!(within(s.srtt_ms, 780.0, 0.01), "{s:?}");
    assert!(!s.rtt_handshake_only, "{s:?}");
    assert_eq!((resends(&s), s.spurious_losses), (0, 0), "{s:?}");
}

/// Checks one end's packet log against TRAN-31's probe gate: no probe goes out before this
/// end's first data sample (a received newest ack naming a packet it sent that is neither a
/// probe nor `Connected`) or the 1 s cap (`HANDSHAKE_HOLD_US`) after it became connected. Returns the
/// probes sent.
fn probes_after_the_gate(log: &PacketLogDump) -> u32 {
    use euc_transport::wire::{PacketType, FLAG_ACK_VALID, FLAG_PROBE};
    let mut connected = None;
    let mut sampled = false;
    let mut sent = std::collections::BTreeMap::new();
    let mut probes = 0;
    for e in &log.entries {
        if e.kind == PacketType::Connected {
            connected.get_or_insert(e.t_us);
        }
        match e.dir {
            PacketDir::Sent => {
                sent.insert(
                    e.seq as u16,
                    e.flags & FLAG_PROBE != 0
                        || e.kind != PacketType::Payload && e.kind != PacketType::KeepAlive,
                );
                if e.flags & FLAG_PROBE != 0 {
                    let since = e.t_us - connected.expect("a probe after `Connected`");
                    assert!(
                        sampled || since >= HOLD_US,
                        "a probe {since} us after `Connected`, before the first data sample"
                    );
                    probes += 1;
                }
            }
            PacketDir::Received => {
                if e.flags & FLAG_ACK_VALID != 0
                    && let Some((ack, _)) = e.acks
                    && sent.get(&ack) == Some(&false)
                {
                    sampled = true;
                }
            }
        }
    }
    probes
}

/// TRAN-31 (T11): under 30% loss each way neither end probes before its first data sample or
/// the 1 s cap, on every seed.
#[test]
fn neither_end_probes_before_its_first_data_sample() {
    let mut probes = [0; 2];
    for seed in 0..8u64 {
        let mut w = World::with_clients(
            1,
            |_| Some(link(40.0, 0.3, 300 + seed)),
            |d| d.config.packet_log = PacketLogMode::All,
            |d| d.config.packet_log = PacketLogMode::All,
        );
        for _ in 0..1_000 {
            if w.all_connected() {
                break;
            }
            w.run(16, 4);
        }
        assert!(w.all_connected(), "seed {seed}");
        ticks(&mut w, 1_500);
        let server = w
            .server_conn_of(1)
            .packet_log_dump(PACKET_LOG_WINDOW_US)
            .unwrap();
        let client = w
            .client_conn(0)
            .packet_log_dump(PACKET_LOG_WINDOW_US)
            .unwrap();
        probes[0] += probes_after_the_gate(&server);
        probes[1] += probes_after_the_gate(&client);
    }
    println!("probes sent, server and client: {probes:?}");
    // The search still runs on both ends.
    assert!(probes[0] > 0 && probes[1] > 0, "{probes:?}");
}

/// The datagrams the client sends in its first round trip on the 150 ms route (300 ms from its
/// `Connected`), with TRAN-31's S1 on or off.
fn first_round_trip_datagrams(connected_ack_off: bool) -> u64 {
    faults::set_connected_ack_off(connected_ack_off);
    let mut w = World::new(1, Some(link(150.0, 0.0, 1)));
    for _ in 0..1_000 {
        if w.clients[0].connected_count() == 1 {
            break;
        }
        w.run(4, 4);
    }
    assert_eq!(w.clients[0].connected_count(), 1);
    let before = w.clients[0].counters().datagrams_sent;
    w.run(300, 4);
    faults::set_connected_ack_off(false);
    w.clients[0].counters().datagrams_sent - before
}

/// TRAN-31 (T6): acking `Connected` costs the client no datagram: its first packet carries
/// the ack it would have sent anyway.
#[test]
fn acking_connected_adds_no_datagram() {
    let (on, off) = (
        first_round_trip_datagrams(false),
        first_round_trip_datagrams(true),
    );
    println!("client datagrams in its first round trip: {on} with S1, {off} without");
    assert!(on > 0);
    assert_eq!(on, off);
}

/// Both ends' first-round-trip rows on the 300 ms route (resends, spurious losses), with
/// TRAN-33's switch and TRAN-31's two set as given.
fn long_route_rows(response_off: bool, connected_off: bool, gate_off: bool) -> [(u64, u64); 2] {
    faults::set_response_ack_off(response_off);
    faults::set_connected_ack_off(connected_off);
    faults::set_probe_gate_off(gate_off);
    let mut w = connect(150.0, 0.0, 1);
    ticks(&mut w, 400);
    faults::set_response_ack_off(false);
    faults::set_connected_ack_off(false);
    faults::set_probe_gate_off(false);
    let s = server_stats(&mut w);
    let c = w.client_conn(0).stats().clone();
    [
        (resends(&s), s.spurious_losses),
        (resends(&c), c.spurious_losses),
    ]
}

/// TRAN-33 (ruling evidence 2): the long route's rows for every combination of TRAN-33's
/// switch and TRAN-31's two. With everything on the client's row is 0 and 0; with TRAN-33 off
/// it is main's 0 resends and 3 spurious losses, its seed a bound again; the server's row is
/// TRAN-31's in both.
#[test]
fn with_tran33_off_the_clients_long_route_is_as_before() {
    let mut rows = Vec::new();
    for mask in 0..8u32 {
        let (r, a, g) = (mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
        let row = long_route_rows(r, a, g);
        println!(
            "response ack off {r}, connected ack off {a}, probe gate off {g}: server {:?}, client {:?}",
            row[0], row[1]
        );
        rows.push(row);
    }
    assert_eq!(rows[0], [(0, 0), (0, 0)], "everything on");
    assert_eq!(rows[1], [(0, 0), (0, 3)], "TRAN-33 off: main's rows");
    // TRAN-33 moves no server row.
    for mask in (0..8).step_by(2) {
        assert_eq!(rows[mask][0], rows[mask + 1][0], "server row, mask {mask}");
    }
}

/// Of `seeds` connections on `link(seed)`, how many clients took an exact handshake seed.
fn exact_client_seeds(
    response_off: bool,
    seeds: std::ops::Range<u64>,
    link: impl Fn(u64) -> (NetConditioner, f32),
) -> u32 {
    let mut exact = 0;
    for seed in seeds {
        faults::set_response_ack_off(response_off);
        let (l, one_way) = link(seed);
        let mut w = connect_on(l, one_way);
        ticks(&mut w, 2_000);
        faults::set_response_ack_off(false);
        if w.client_conn(0).stats().handshake_seed_exact {
            exact += 1;
        }
    }
    exact
}

/// TRAN-33 (T7): at the supported edge, 780 ms, under 20% loss, more clients seed exactly
/// with TRAN-33 than without: the server names the response the client resent. On a clean
/// link the client's first sample is exact, within 1%.
#[test]
fn the_clients_seed_is_exact_at_the_supported_round_trip() {
    let link = |seed| (link_with(390.0, 0.0, 0.2, 200 + seed), 390.0);
    let on = exact_client_seeds(false, 0..20, link);
    let off = exact_client_seeds(true, 0..20, link);
    println!("780 ms at 20% loss: {on} of 20 clients exact, {off} with the switch");
    // Seeded, so fixed.
    assert_eq!((on, off), (20, 0));
    let mut w = connect_on(link_with(390.0, 0.0, 0.0, 10), 390.0);
    w.run(4, 4);
    let c = w.client_conn(0).stats().clone();
    assert_eq!(c.packets_acked, 0, "{c:?}");
    assert!(c.handshake_seed_exact, "{c:?}");
    assert!(within(c.srtt_ms, 780.0, 0.01), "{c:?}");
}

/// The datagrams the server sends in its first round trip on the 150 ms route (300 ms from
/// its first `Connected`), with TRAN-33's switch on or off.
fn server_first_round_trip_datagrams(response_off: bool) -> u64 {
    faults::set_response_ack_off(response_off);
    let mut w = World::new(1, Some(link(150.0, 0.0, 1)));
    for _ in 0..1_000 {
        if w.server.connected_count() == 1 {
            break;
        }
        w.run(4, 4);
    }
    assert_eq!(w.server.connected_count(), 1);
    let before = w.server.counters().datagrams_sent;
    w.run(300, 4);
    faults::set_response_ack_off(false);
    w.server.counters().datagrams_sent - before
}

/// TRAN-33 (T8, the mirror of `acking_connected_adds_no_datagram`): acking the response costs
/// the server no datagram: its first keep-alive carries the ack it would have sent anyway.
#[test]
fn acking_the_response_adds_no_datagram() {
    let (on, off) = (
        server_first_round_trip_datagrams(false),
        server_first_round_trip_datagrams(true),
    );
    println!("server datagrams in its first round trip: {on} with TRAN-33, {off} without");
    assert!(on > 0);
    assert_eq!(on, off);
}
