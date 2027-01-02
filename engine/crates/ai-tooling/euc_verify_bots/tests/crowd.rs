//! The crowd (VER-81): a small one before every merge, held to the counts that grow when a
//! crowd does, and a hundred players every night, held to the module spec's times and bytes.

use euc_verify_bots::crowd::{run, CrowdConfig, CrowdReport};
use euc_verify_harness::bench;

/// What a crowd of any size must do.
fn holds(report: &CrowdReport) {
    assert_eq!(report.connected, report.clients, "{report:?}");
    assert!(
        report.swings > 0 && report.throws > 0 && report.hits > 0,
        "{report:?}"
    );
    // A client's world has one tree of the bodies that move, built once a tick and once more
    // where a tick also fires into it, however many players stand near (NETC-62).
    assert!(report.body_trees_per_tick <= 2.0, "{report:?}");
    // What a swing is shown hitting, it hits (GAME-86). Not every time in a crush: where players
    // push each other, a client's own pawn is a hand or two from where the server has it
    // (NETC-63).
    let (shown, agreed) = (report.swing_hits_shown, report.swing_hits_agreed);
    assert!(shown > 0, "{report:?}");
    assert!(agreed * 100 >= shown * 80, "{report:?}");
    // And what it hits, it showed, so a client that shows less does not pass more easily.
    let unseen = report.swing_hits_unseen;
    assert!(unseen * 10 <= agreed + unseen, "{report:?}");
}

#[test]
fn a_crowd_costs_each_client_one_body_tree_a_tick_and_hits_what_it_shows() {
    let report = run(&CrowdConfig::of(12)).expect("the crowd runs");
    println!("{report:?}");
    holds(&report);
}

/// The same crowd on a server of 30 ticks a second (NETC-64).
#[test]
fn a_crowd_at_30_hz_hits_what_it_shows() {
    let report = run(&CrowdConfig {
        tick_hz: 30,
        ..CrowdConfig::of(12)
    });
    let report = report.expect("the crowd runs");
    println!("{report:?}");
    holds(&report);
}

/// A hundred players in one place: the server's frame, each client's, and the bytes to each.
#[test]
#[ignore = "a benchmark: a hundred clients"]
fn bench_crowd_100() {
    let _alone = bench::exclusive();
    let report = run(&CrowdConfig::of(100).with_server_workers()).expect("the crowd runs");
    println!("{report:?}");
    holds(&report);
    bench::record(
        "euc_verify::bench_crowd_100_server",
        "ms",
        &report.server_frames,
    );
    bench::record(
        "euc_verify::bench_crowd_100_client",
        "ms",
        &report.client_frames,
    );
    bench::record(
        "euc_verify::bench_crowd_100_down",
        "B/s",
        &[report.down_bps],
    );
}

/// The crowd at any size and on any link, to look at:
/// `EUC_CROWD=64 EUC_CROWD_MS=80 EUC_CROWD_LOSS=0 EUC_CROWD_WORKERS=2 EUC_CROWD_HZ=30`.
#[test]
#[ignore = "by hand"]
fn crowd_by_hand() {
    fn var<T: std::str::FromStr>(name: &str, or: T) -> T {
        let set = std::env::var(name).ok().and_then(|v| v.parse().ok());
        set.unwrap_or(or)
    }
    let of = CrowdConfig::of(var("EUC_CROWD", 100));
    let report = run(&CrowdConfig {
        latency_ms: var("EUC_CROWD_MS", of.latency_ms),
        loss: var("EUC_CROWD_LOSS", of.loss),
        tick_hz: var("EUC_CROWD_HZ", of.tick_hz),
        server_workers: var("EUC_CROWD_WORKERS", of.server_workers),
        ..of
    });
    println!("{:?}", report.expect("the crowd runs"));
}
