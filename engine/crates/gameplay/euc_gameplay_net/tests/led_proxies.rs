//! NETC-42: a client's prediction meets remote pawns where they are at the predicted tick.
//!
//! Each client predicts its own pawn against the other pawns' kinematic proxies. Before NETC-42
//! a proxy sat at its newest server pose, half a round trip and more behind the predicted tick.
//! Led (ruling (a) of `reviews/p4-architect-questions-2026-12-15-ruling.md`), it is posed at the
//! predicted tick: run on from its newest state by at most 200 ms, swept against static
//! geometry, and stopped where it meets the client's own pawn.

mod common;

use std::collections::BTreeMap;

use common::*;
use euc_netcode::{faults, ProxyLeadMode, ProxyLeadStats};

/// A 100 ms round trip, no loss.
const LINK: Link = Link {
    latency_ms: 50.0,
    loss: 0.0,
};

/// Pawn 0 from the west facing east, pawn 1 from the east facing west, on one line.
fn head_on(i: usize) -> (euc_math::WorldPos, f32) {
    let wp = |x, z| euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z));
    let east = euc_gameplay::harness::FACE_PLUS_X;
    match i {
        0 => (wp(-14.0, 10.0), east),
        _ => (wp(-6.0, 10.0), east + std::f32::consts::PI),
    }
}

/// The same, on lanes 2 m apart, so they pass each other.
fn passing(i: usize) -> (euc_math::WorldPos, f32) {
    let (p, yaw) = head_on(i);
    let z = if i == 0 { 9.0 } else { 11.0 };
    (euc_math::WorldPos(euc_math::DVec3::new(p.0.x, 0.0, z)), yaw)
}

/// Both walk forward for 3 s, then stand.
fn walk(_: usize, t: u64) -> &'static [&'static str] {
    if t < 180 {
        &["move_forward"]
    } else {
        &[]
    }
}

struct Run {
    /// Each client's largest correction, metres.
    largest: [f32; 2],
    /// Each client's corrections.
    corrections: [u64; 2],
    stats: ProxyLeadStats,
    /// Client 0's led poses of pawn 1's x by tick, from each predicted tick's first run.
    led_x: BTreeMap<u64, f64>,
    /// The server's pawn 1 x by tick.
    server_x: BTreeMap<u64, f64>,
}

fn run(mode: ProxyLeadMode, place: fn(usize) -> (euc_math::WorldPos, f32)) -> Run {
    faults::set_proxy_lead(mode);
    let mut scene = Scene::with(
        2,
        LINK,
        false,
        Setup {
            place: Some(place),
            script_for: Some(walk),
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let corrected = |scene: &Scene, i: usize| {
        scene.clients[i]
            .netcode
            .inspect(|p, _, _| {
                let s = p.stats();
                (
                    s.rollbacks + s.too_old + s.ahead,
                    p.last_report().max_position_error_m,
                )
            })
            .unwrap()
    };
    let start = [corrected(&scene, 0).0, corrected(&scene, 1).0];
    let mut seen = start;
    let mut largest = [0.0f32; 2];
    let mut led_x = BTreeMap::new();
    for _ in 0..240 {
        scene.frame();
        for i in 0..2 {
            let (n, m) = corrected(&scene, i);
            if n > seen[i] {
                largest[i] = largest[i].max(m);
                seen[i] = n;
            }
        }
        let leads = scene.clients[0]
            .netcode
            .inspect(|p, _, _| p.last_leads().to_vec())
            .unwrap();
        for (_, tick, pose) in leads {
            led_x.entry(tick).or_insert(pose.0 .0.x);
        }
    }
    let server_x = scene
        .server_record
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(t, rows)| Some((*t, rows.get(1)?.0.feet().0.x)))
        .collect();
    let stats = scene.clients[0]
        .netcode
        .inspect(|p, _, _| p.proxy_lead_stats())
        .unwrap();
    faults::set_proxy_lead(ProxyLeadMode::Led);
    Run {
        largest,
        corrections: [seen[0] - start[0], seen[1] - start[1]],
        stats,
        led_x,
        server_x,
    }
}

/// The parity bar of ruling (a): while the other pawn walks steadily, the client collides with
/// it within 1 cm of where the server has it at the predicted tick. Its newest pose is most of
/// a metre behind.
#[test]
fn a_led_proxy_is_within_a_centimetre_of_the_servers_pawn() {
    let r = run(ProxyLeadMode::Led, passing);
    // Steady walking: from 1 s after the server's pawn 1 starts moving until 15 ticks before it
    // stops.
    let walking: Vec<u64> = r
        .server_x
        .iter()
        .zip(r.server_x.iter().skip(1))
        .filter(|((_, a), (_, b))| (*b - *a).abs() > 0.06)
        .map(|((t, _), _)| *t)
        .collect();
    let (first, last) = (walking[0] + 60, *walking.last().unwrap() - 15);
    let mut worst = 0.0f64;
    let mut compared = 0;
    for (t, x) in r.led_x.range(first..=last) {
        if let Some(s) = r.server_x.get(t) {
            worst = worst.max((x - s).abs());
            compared += 1;
        }
    }
    println!(
        "led vs server over ticks {first}..={last}: {compared} compared, worst {worst:.4} m; {:?}",
        r.stats
    );
    assert!(compared > 60, "{compared}");
    assert!(worst < 0.01, "worst {worst} m");
}

/// Head-on, the led proxy stops at the client's own pawn: its largest correction is at most
/// half the newest pose's. Swept against statics only, the run-on walks into the client's pawn
/// and pushes it back by most of a 200 ms run-on.
#[test]
fn head_on_the_led_proxy_halves_the_correction() {
    let led = run(ProxyLeadMode::Led, head_on);
    let statics = run(ProxyLeadMode::LedStaticsOnly, head_on);
    let newest = run(ProxyLeadMode::Newest, head_on);
    let out = run(ProxyLeadMode::Out, head_on);
    for (name, r) in [
        ("led", &led),
        ("statics only", &statics),
        ("newest", &newest),
        ("out", &out),
    ] {
        println!(
            "{name}: largest {:?} m over {:?} corrections; {:?}",
            r.largest, r.corrections, r.stats
        );
    }
    assert!(led.stats.met > 0, "{:?}", led.stats);
    assert_eq!(newest.stats.posed, 0);
    for i in 0..2 {
        assert!(
            led.largest[i] <= newest.largest[i] / 2.0,
            "{:?} {:?}",
            led.largest,
            newest.largest
        );
        assert!(statics.largest[i] > newest.largest[i]);
    }
}
