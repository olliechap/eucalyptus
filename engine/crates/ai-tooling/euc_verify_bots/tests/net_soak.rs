//! VER-05: the deterministic net soak's short form, and the runs that must fail.
//!
//! - Sixteen clients at a 100 ms round trip and 1% loss pass every criterion, and a second run
//!   of the same seed gives the same report apart from its wall-time fields.
//!   The two runs go on two threads.
//! - Every judged row can fail: the short run's report, re-judged with one field or limit
//!   moved past a row, fails on exactly that row and names the seed (bandwidth average and
//!   peak, the verdict fence's p99 and max, verdicts heard plus unfired against shots, both
//!   unfired-shot rules, the snap share and the snap distance, anti-cheat findings, cases and
//!   a missing engine validator, stability and the players who did not play, detectors).
//! - Another seed gives another report.
//! - A client whose copy of another player is moved fails on `desync`; a client given a clean
//!   link instead of the configured one fails on `link`.
//! - VER-13: a client whose own weapon's `NetWeapon` is corrupted fails on `desync` by
//!   component while its players are in place; a fire press the server drops with no
//!   synthesised frame fails on `unfired_shots`, naming the client.
//! - The limits are the specs' budget rows.
//! - NETC-25 PR 2's engine-level scenario: single dropped messages cost no verdict. A dropped
//!   press and a dropped mid-run shot tick each get their verdict from the late claim; a
//!   dropped release is a phantom, listed as such (NETC-39's).

use euc_verify_bots::net_soak::{
    judge, project_root, run, DownDrop, Fault, HostStall, LateConfirm, ScriptedDrop, SoakBudgets,
    SoakConfig, SoakReport, Spike, ENGINE_VALIDATORS, SCENE,
};

/// Simulated seconds of the short form (reviews/mcp10-ver05-plan-review.md, C5: 30 s when one
/// run fits 60 s of wall time in a debug build, never under 10 s).
const SHORT_S: u64 = 10;

fn budgets() -> SoakBudgets {
    SoakBudgets::from_specs(&project_root()).expect("the specs' budget rows")
}

fn criteria(report: &SoakReport) -> Vec<&'static str> {
    report.failures.iter().map(|f| f.criterion).collect()
}

/// Re-judges `report` with one field or limit changed by `change`, and asserts that exactly one
/// failure comes back, on `criterion`, naming the seed. Returns its message.
fn fails_on(report: &SoakReport, criterion: &str, change: impl FnOnce(&mut SoakReport)) -> String {
    let mut changed = report.clone();
    change(&mut changed);
    judge(&mut changed);
    assert!(!changed.passed, "{criterion}: {}", changed.summary());
    assert_eq!(criteria(&changed), [criterion], "{}", changed.summary());
    let message = changed.failures[0].detail.clone();
    assert!(message.contains("seed 1"), "{message}");
    message
}

#[test]
fn the_limits_are_the_specs_budget_rows() {
    let b = budgets();
    // Replication: "P3: downstream per client, P3 mission | ≤ 24 KB/s avg | 48 KB/s peak".
    assert_eq!(b.down_avg_bytes_per_s, 24_000.0);
    assert_eq!(b.down_peak_bytes_per_s, 48_000.0);
    // Prediction: "Misprediction visible snaps (> 5 cm) | ≤ 1% of corrections".
    assert!((b.snap_m - 0.05).abs() < 1e-12);
    assert!((b.snap_share - 0.01).abs() < 1e-12);
    // Prediction: "Hit verdict latency | ≤ RTT + 1 tick for 99%".
    assert_eq!(b.verdict_extra_ticks, 1);
    assert!((b.verdict_share - 0.99).abs() < 1e-12);
    // `netcode.snap_distance_m`.
    assert_eq!(b.snap_distance_m, 2.0);
}

#[test]
fn sixteen_clients_pass_the_short_soak_and_a_second_run_is_the_same() {
    let config = SoakConfig::gate(16, SHORT_S, 1);
    // The two runs go on two threads: each takes about 80 s in a debug build, and nothing a
    // run judges reads wall time, so they cannot disturb each other's report.
    let (first, second) = std::thread::scope(|scope| {
        let second = scope.spawn(|| run(&config, &budgets()));
        let first = run(&config, &budgets());
        (first, second.join().expect("the second run"))
    });
    println!("{}", first.summary());
    assert!(first.passed, "{}", first.summary());
    assert_eq!(first.scene, SCENE);
    assert_eq!(first.clients.len(), 16);
    assert_eq!(first.ticks, SHORT_S * 60);
    assert_eq!(first.seconds.len() as u64, SHORT_S);
    // The run exercised what it judges: everyone moved, turned, met another pawn and fired, the
    // push path ran (R151's two claims; `pushed_players` is reported, not judged), the server
    // confirmed hits, prediction was corrected, and anti-cheat ran every engine validator.
    if let Err(e) = first.contact_claims() {
        panic!("{e}\n{}", first.summary());
    }
    assert!(first.end_state.min_travel_m > 2.0);
    assert!(first.end_state.confirmed_hits > 100);
    assert!(first.correction_distances.samples > 0);
    assert!(first
        .clients
        .iter()
        .all(|c| c.shots > 20 && c.rollbacks > 0));
    assert_eq!(
        first.anticheat.validator_names, ENGINE_VALIDATORS,
        "{:?}",
        first.anticheat
    );
    assert_eq!(first.anticheat.seats, 0);
    // Tick time is recorded and never judged.
    assert!(!first.server_tick_time.judged);
    assert_eq!(first.server_tick_time.samples as u64, SHORT_S * 60);

    assert_eq!(
        first.deterministic(),
        second.deterministic(),
        "two runs of seed 1 differ"
    );

    // Half the bandwidth the run used is a failure that names the metric.
    let worst = first
        .clients
        .iter()
        .map(|c| c.down_avg_bytes_per_s)
        .fold(0.0, f64::max);
    let mut halved = first.clone();
    halved.budgets.down_avg_bytes_per_s = worst / 2.0;
    judge(&mut halved);
    assert!(!halved.passed);
    assert!(criteria(&halved).iter().all(|c| *c == "bandwidth"));
    let message = &halved.failures[0].detail;
    assert!(
        message.contains("B/s down") && message.contains("seed 1"),
        "{message}"
    );
    // NETC-32's direct rows: every judged shot's confirm reached its client, none over the
    // hard limit, none overflowed, and 99% within the limit.
    let k = &first.confirm_ticks;
    assert!(k.samples > 0, "{}", first.summary());
    assert_eq!((k.missing, k.overflowed, k.over_hard), (0, 0, 0), "{k:?}");
    assert!(k.in_limit as f64 >= k.samples as f64 * 0.99, "{k:?}");
    // A confirm a tick over the hard limit fails, and so does a missing one.
    let message = fails_on(&first, "hit_confirms", |r| r.confirm_ticks.over_hard = 1);
    assert!(message.contains("over the hard limit"), "{message}");
    // NETC-51: a confirm whose leg, less its lost run, passes the bound fails too, and every
    // confirm of this run is within it.
    let k = &first.confirm_ticks;
    assert_eq!((k.residual_over, k.unjudged), (0, 0), "{k:?}");
    assert!(
        k.residual_max <= k.residual_bound && k.residual_bound == 5,
        "{k:?}"
    );
    let message = fails_on(&first, "hit_confirms", |r| {
        r.confirm_ticks.residual_over = 1
    });
    assert!(message.contains("less the snapshots lost"), "{message}");
    let message = fails_on(&first, "hit_confirms", |r| r.confirm_ticks.missing = 1);
    assert!(message.contains("never confirmed"), "{message}");
    let message = fails_on(&first, "hit_confirms", |r| r.confirm_ticks.overflowed = 1);
    assert!(message.contains("overflowed"), "{message}");
    // Every shot a client fired was judged by the server or counted unfired (NETC-50: counted
    // from the server's own verdict events, not the old heard-tick proxy; arrival at the client
    // is the confirm rows' job).
    let unfired = &first.unfired_shots;
    assert_eq!(
        first.clients.iter().map(|c| c.verdicts).sum::<u64>() + unfired.unfired,
        first.clients.iter().map(|c| c.shots).sum::<u64>()
    );
    // A press in an input frame that arrives late was a shot with no verdict (NETC-25); with
    // late claims (PR 2) its claim is judged late, and this run has none left. Both forms are
    // strict: a shot with no verdict fails unless it meets the late-claim bar (L14).
    assert_eq!(unfired.unexplained, 0, "{unfired:?}");
    assert!(unfired.strict_judged && unfired.explained_judged);
    assert!(first
        .clients
        .iter()
        .all(|c| c.shots_unfired <= c.server_inputs_synthesized));
    // The strict form passes this run; one shot with no verdict fails it.
    let mut strict = first.clone();
    strict.unfired_shots.strict_judged = true;
    judge(&mut strict);
    assert!(
        !criteria(&strict).contains(&"unfired_shots"),
        "{}",
        strict.summary()
    );
    let mut one = first.clone();
    one.unfired_shots.strict_judged = true;
    one.unfired_shots.unfired = one.unfired_shots.excused + 1;
    one.unfired_shots.explained = 1;
    judge(&mut one);
    assert!(
        criteria(&one).contains(&"unfired_shots"),
        "{}",
        one.summary()
    );
    fails_on(&first, "unfired_shots", |r| r.unfired_shots.unexplained = 1);

    // Every other judged row fails when one field or limit is moved past it (C10's "limits
    // off and budget halved", row by row).
    // Bandwidth: one second over the peak.
    let message = fails_on(&first, "bandwidth", |r| {
        r.clients[3].down_peak_bytes_per_s = r.budgets.down_peak_bytes_per_s as u64 + 1;
    });
    assert!(
        message.contains("client 3") && message.contains("in one second"),
        "{message}"
    );
    // Hit confirms: under 99% within the limit.
    let message = fails_on(&first, "hit_confirms", |r| {
        r.confirm_ticks.in_limit = r.confirm_ticks.samples as u64 * 98 / 100;
    });
    assert!(message.contains("within the limit"), "{message}");
    // Corrections: more than 1% of corrections seen to snap.
    let corrections: u64 = first.clients.iter().map(|c| c.corrections).sum();
    assert!(corrections > 0);
    let message = fails_on(&first, "corrections", |r| {
        r.clients[0].visible_snaps = corrections / 50 + 1;
    });
    assert!(message.contains("jumped more than 5 cm"), "{message}");
    // Corrections: one past the snap distance.
    let message = fails_on(&first, "corrections", |r| {
        r.clients[7].max_correction_m = r.budgets.snap_distance_m as f32 + 0.01;
    });
    assert!(
        message.contains("client 7") && message.contains("snap distance"),
        "{message}"
    );
    // Anti-cheat: one Review, one Restrict, one case, one engine validator missing.
    fails_on(&first, "anticheat", |r| r.anticheat.review = 1);
    fails_on(&first, "anticheat", |r| r.anticheat.restrict = 1);
    fails_on(&first, "anticheat", |r| r.anticheat.cases = 1);
    let message = fails_on(&first, "anticheat", |r| {
        r.anticheat
            .validator_names
            .retain(|name| *name != "anticheat.movement");
    });
    assert!(message.contains("anticheat.movement"), "{message}");
    // Stability: an unstable tick, a resync, a run that never started, and players who did
    // not play (no travel, no turn, no push).
    let message = fails_on(&first, "stability", |r| r.clients[2].unstable_ticks = 1);
    assert!(message.contains("client 2"), "{message}");
    fails_on(&first, "stability", |r| r.clients[2].resyncs = 1);
    fails_on(&first, "stability", |r| r.end_state.min_travel_m = 0.5);
    fails_on(&first, "stability", |r| r.end_state.min_turn_rad = 0.05);
    fails_on(&first, "stability", |r| r.end_state.met_players = 0);
    // R151's claims catch a player that met no one, too few push episodes, and no raw push.
    let mut broken = first.clone();
    broken.end_state.met_players = 15;
    assert!(broken.contact_claims().is_err());
    let mut broken = first.clone();
    broken.encounters.episodes_total = 15;
    assert!(broken.contact_claims().is_err());
    let mut broken = first.clone();
    broken.encounters.raw_push_ticks = 0;
    assert!(broken.contact_claims().is_err());
    // Prediction (NETC-28): every client compared inside its history, at least one state for
    // every two ticks after the warm-up, and never snapped after it; a snap after it, a client
    // stuck comparing nothing inside its history, one under the floor, one that never got past
    // the warm-up, and a skip a whole ring after the history began each fail the row.
    for c in &first.clients {
        let p = &c.prediction;
        assert!(p.in_history > 100, "client {}: {p:?}", c.client);
        assert!(p.predicted_ticks > p.warmup_ticks && p.warmup_ticks == 120);
        assert!(
            p.late_predicted_ticks > 0 && 2 * p.late_in_history >= p.late_predicted_ticks,
            "client {}: {p:?}",
            c.client
        );
        assert_eq!(
            (p.late_too_old, p.late_ahead),
            (0, 0),
            "client {}: {p:?}",
            c.client
        );
    }
    let message = fails_on(&first, "prediction", |r| {
        r.clients[3].prediction.late_too_old = 1;
        r.clients[3].prediction.first_bad_tick = Some(900);
    });
    assert!(
        message.contains("client 3") && message.contains("tick 900"),
        "{message}"
    );
    fails_on(&first, "prediction", |r| {
        r.clients[3].prediction.late_ahead = 1
    });
    fails_on(&first, "prediction", |r| {
        r.clients[3].prediction.in_history = 0
    });
    fails_on(&first, "prediction", |r| {
        let p = &mut r.clients[3].prediction;
        p.late_in_history = p.late_predicted_ticks / 2 - 1;
    });
    fails_on(&first, "prediction", |r| {
        let p = &mut r.clients[3].prediction;
        p.predicted_ticks = p.warmup_ticks;
    });
    fails_on(&first, "prediction", |r| {
        r.clients[3].prediction.late_stale_skips = 1;
    });
    // Detectors: one finding.
    let message = fails_on(&first, "detectors", |r| {
        r.detectors.push("stuck: client 4 at tick 300".into());
    });
    assert!(message.contains("client 4"), "{message}");
    // The bytes are broken down by component and by relevant entity.
    assert_eq!(first.bytes.relevant_entities, 32, "16 pawns and 16 rifles");
    assert!(first
        .bytes
        .by_component
        .iter()
        .any(|(name, bytes)| name.ends_with("::NetPawn") && *bytes > 0));
}

#[test]
fn another_seed_gives_another_report() {
    let b = budgets();
    let one = run(&SoakConfig::gate(4, 10, 1), &b);
    let two = run(&SoakConfig::gate(4, 10, 2), &b);
    assert!(one.passed, "{}", one.summary());
    assert!(two.passed, "{}", two.summary());
    assert_ne!(one.clients, two.clients);
}

#[test]
fn a_moved_copy_fails_as_a_desync() {
    let mut config = SoakConfig::gate(4, 10, 1);
    config.fault = Some(Fault::MovedCopy { client: 2 });
    let report = run(&config, &budgets());
    // The position row and the component row (VER-13) both see it, and name the client.
    assert_eq!(
        criteria(&report),
        ["desync", "desync"],
        "{}",
        report.summary()
    );
    assert!(report
        .failures
        .iter()
        .all(|f| f.detail.contains("client 2")));
    assert_eq!(report.end_state.mismatched.len(), 1);
    assert_eq!(report.end_state.components_mismatched.len(), 1);
}

/// VER-13 (N2): a client's copy of its own weapon's `NetWeapon` is corrupted while its pawn
/// stays where the server has it: the position row passes, and the component row fails naming
/// the client and the component.
#[test]
fn a_corrupted_weapon_fails_as_a_desync_by_component() {
    let mut config = SoakConfig::gate(4, 10, 1);
    config.fault = Some(Fault::CorruptedWeapon { client: 2 });
    let report = run(&config, &budgets());
    assert_eq!(criteria(&report), ["desync"], "{}", report.summary());
    let detail = &report.failures[0].detail;
    assert!(
        detail.contains("client 2") && detail.contains("NetWeapon"),
        "{detail}"
    );
    assert!(report.end_state.mismatched.is_empty());
    assert!(report.end_state.max_distance_m <= euc_verify_bots::net_soak::END_STATE_M);
    let m = &report.end_state.components_mismatched;
    assert_eq!(m.len(), 1, "{m:?}");
    assert_eq!(m[0].client, 2);
}

/// VER-13 (N4): the server drops one client's fire press, with no synthesised frame beside
/// it: the run fails on `unfired_shots` as unexplained and names the client.
#[test]
fn a_dropped_fire_press_fails_on_unfired_shots() {
    let mut config = SoakConfig::gate(4, 10, 1);
    config.fault = Some(Fault::DroppedFire { client: 1 });
    let report = run(&config, &budgets());
    let unfired: Vec<_> = report
        .failures
        .iter()
        .filter(|f| f.criterion == "unfired_shots")
        .collect();
    assert_eq!(unfired.len(), 1, "{}", report.summary());
    let detail = &unfired[0].detail;
    assert!(detail.contains("no late input beside them"), "{detail}");
    assert!(detail.contains("client 1:"), "{detail}");
    assert!(
        !detail.contains("client 0:") && !detail.contains("client 2:"),
        "{detail}"
    );
    assert!(report.clients[1].shots_unfired_unexplained > 0);
}

#[test]
fn a_client_on_another_link_fails() {
    let mut config = SoakConfig::gate(4, 10, 1);
    config.fault = Some(Fault::CleanLinkFor { client: 1 });
    let report = run(&config, &budgets());
    let link: Vec<_> = report
        .failures
        .iter()
        .filter(|f| f.criterion == "link")
        .collect();
    assert_eq!(link.len(), 1, "{}", report.summary());
    assert!(link[0].detail.contains("client 1 measured"));
}

/// NETC-28's scenario: client 0's link stalls at 400 ms for 2 ticks, 10 s in. Since NETC-45 the
/// burst of states older than the ring is skipped, not snapped to, and the client compares
/// inside its history again. Clock sync's resync after the spike still snaps the states ahead
/// of the client's newest tick, which the skip does not cover. The whole run passes: the
/// spiked client's skips, those snaps, one resync and the shots it predicted before it compared
/// inside its history again are excused only inside the window, and everything else is judged.
/// Before NETC-28 the client snapped on every state after it; before NETC-45 it also snapped to
/// the states older than the ring.
#[test]
fn a_latency_spike_skips_the_old_states_and_the_client_recovers() {
    let mut config = SoakConfig::gate(4, 20, 1);
    let spike = Spike::netc28();
    config.spike = Some(spike);
    let report = run(&config, &budgets());
    assert!(report.passed, "{}", report.summary());
    let c = &report.clients[0];
    let p = &c.prediction;
    assert_eq!(p.too_old, 0, "{p:?}");
    assert!(p.excused_too_old_skipped > 0, "{p:?}");
    // The resync's snaps ahead, as on main (54 with the skip disabled; NETC-45's ruling,
    // Addendum 1, A2; NETC-30).
    assert_eq!(p.ahead, 54, "{p:?}");
    assert!(p.excused_resyncs <= 1, "{p:?}");
    assert_eq!(
        (p.late_too_old, p.late_ahead, p.late_stale_skips),
        (0, 0, 0),
        "{p:?}"
    );
    // It recovered inside the window, and every excused shot lies between the spike and the
    // recovery.
    let (from, to) = (p.excused_from_tick.unwrap(), p.recovered_tick.unwrap());
    assert!(to < from + spike.excused_ticks(60, p.ring_ticks), "{p:?}");
    assert_eq!(
        c.shots_unfired_excused as usize,
        c.shots_unfired_excused_at.len()
    );
    for &[_, tick] in &c.shots_unfired_excused_at {
        assert!((from..=to).contains(&tick), "{tick}: {p:?}");
    }
    // In the strict (nightly) form the excused shots are not judged either; one more is.
    let strict = |extra: u64| {
        let mut r = report.clone();
        r.unfired_shots.strict_judged = true;
        r.unfired_shots.unfired = r.unfired_shots.excused + extra;
        r.unfired_shots.explained = extra;
        judge(&mut r);
        criteria(&r).contains(&"unfired_shots")
    };
    assert!(!strict(0) && strict(1));
    for c in &report.clients[1..] {
        let p = &c.prediction;
        assert_eq!(
            (p.excused_snaps, p.excused_resyncs),
            (0, 0),
            "client {}",
            c.client
        );
        assert_eq!(c.shots_unfired_excused, 0, "client {}", c.client);
    }
}

/// NETC-45's fixture: run 4's whole-host stall. The server runs no frame for 13 frames, so all
/// 16 clients hear nothing, then catches up 8 ticks a frame; client 0's frames pause for 165 ms
/// inside that, then it runs one long frame. The first states back are older than every
/// client's ring. Each client skips
/// them, compares inside its history again, and the `prediction` row passes with nothing
/// excused. Before NETC-45 the clients snapped after the warm-up and the row failed.
#[test]
fn a_whole_host_stall_skips_the_old_states_and_the_prediction_row_passes() {
    let mut config = SoakConfig::gate(16, 15, 1);
    let stall = HostStall::netc45();
    config.stall = Some(stall);
    let report = run(&config, &budgets());
    let summary = report.summary();
    // The prediction row passes. The stall still fails one other row, not NETC-45's and
    // reported, not fixed, here: unfired shots (verification's open items). The loopback soak
    // is deterministic, so any other row failing is a new regression. Until TRAN-53 one hit
    // confirm was over its hard limit too. Clients now join sooner, so the losses fall on other
    // packets (reviews/crowd-ruling.md, F).
    let mut failed = criteria(&report);
    failed.sort_unstable();
    failed.dedup();
    assert_eq!(
        failed,
        ["unfired_shots"],
        "{:?}\n{summary}",
        report.failures
    );
    // The known fault may not grow: 14 shots with no verdict, 4 of them with no late input
    // beside them. Never raise these without a ruling.
    let u = &report.unfired_shots;
    assert!(u.unfired <= 14 && u.unexplained <= 4, "{u:?}\n{summary}");
    let mut skipped = 0;
    for c in &report.clients {
        let p = &c.prediction;
        assert_eq!(
            (p.late_too_old, p.late_ahead, p.late_skips_past_deadline),
            (0, 0, 0),
            "client {}: {p:?}",
            c.client
        );
        assert_eq!(
            p.skip_windows, p.skip_windows_recovered,
            "client {}: {p:?}",
            c.client
        );
        assert!(
            p.longest_skip_window_ticks <= p.ring_ticks,
            "client {}: {p:?}",
            c.client
        );
        skipped += usize::from(p.too_old_skipped > 0);
    }
    // The stall reached most clients past their ring. Client 0's own pause dropped ticks of its
    // prediction, so its states came back inside its ring.
    assert!(skipped >= report.clients.len() / 2, "{skipped}: {summary}");
    println!("{summary}");
}

/// NETC-54: the same stall with the server's 14 ticks run in one long frame, as `App::run_server`
/// does: it runs the kernel's catch-up of 8 and drops 6. Before NETC-54 every state then arrived
/// 6 ticks older until clock sync's dilation took the lead down, longer than a skip window, and
/// the clients snapped; now the timing report carries the dropped ticks and each client holds
/// them out of its lead at once.
#[test]
fn a_host_stall_that_drops_server_ticks_does_not_snap() {
    let mut config = SoakConfig::gate(16, 15, 1);
    config.stall = Some(HostStall {
        server_catch_up: false,
        ..HostStall::netc45()
    });
    let report = run(&config, &budgets());
    assert!(
        !criteria(&report).contains(&"prediction"),
        "{:?}\n{}",
        report.failures,
        report.summary()
    );
}

#[test]
fn a_single_dropped_message_costs_no_verdict_with_late_claims() {
    // 0% loss and no jitter, so only the scripted drops lose anything. On loopback the arrival
    // margin is whole ticks, and each drop is placed where client 0's margin is 0, so its frame
    // comes one interval late (found from the base run, which is deterministic):
    // - 2305, a held tick with no shot: late, with no claim;
    // - 3540, the press of the 540..575 run: the server fires a tick late, on the first real
    //   tick after the synthesised one, and the late claim gets its verdict there;
    // - 4110, the release of the 450..510 run on a ready tick: a phantom, which the client
    //   never fired (NETC-39's);
    // - 4752, a shot in the 540..575 run: fired on a synthesised frame, and the late claim gets
    //   its verdict.
    let mut config = SoakConfig::gate(2, 85, 1);
    config.loss_pct = 0.0;
    config.jitter_ms = 0.0;
    config.drops = [2305, 3540, 4110, 4752]
        .map(|script_tick| ScriptedDrop {
            client: 0,
            script_tick,
        })
        .to_vec();
    let report = run(&config, &budgets());
    let paths = &report.clients[0].shot_paths;
    let summary = paths.summary();
    println!("{summary}");
    // The four drops happened, and each frame came one interval late.
    assert_eq!(paths.dropped_messages, 4, "{summary}");
    assert_eq!(paths.late.one_interval_late, 4, "{summary}");
    // Two late claims got their verdicts, each a tick or two after its frame's tick; no shot
    // the client fired is left without one; the release is a phantom.
    let l = &paths.late_claims;
    assert_eq!(l.late_verdict_count(), 2, "{summary}");
    assert!(l.late_verdict_max_ticks <= l.h, "{summary}");
    assert_eq!(
        (
            l.unheard_claim_within_h,
            l.claim_never_received,
            l.claim_past_three,
            l.claim_expired_by_delay
        ),
        (0, 0, 0, 0),
        "{summary}"
    );
    assert_eq!(paths.phantoms, 1, "{summary}");
    // The other client lost nothing and needed no late claim.
    let other = &report.clients[1].shot_paths;
    assert_eq!(
        other.late_claims.late_verdict_count(),
        0,
        "{}",
        other.summary()
    );
    assert_eq!(other.shots, other.heard, "{}", other.summary());
}

/// The confirm for shot `sequence` in client `client`'s log.
fn logged(report: &SoakReport, client: usize, sequence: u32) -> LateConfirm {
    report.clients[client]
        .confirm_log
        .iter()
        .find(|c| c.sequence == sequence)
        .cloned()
        .unwrap_or_else(|| panic!("shot {sequence} of client {client} is not in the log"))
}

/// NETC-51 (M4): scripted downstream drops at 0% loss and no jitter. Losing the snapshot of the
/// judging frame and the next delays the confirm two frames, counted as a run of 2; losing one
/// after a carrier got through delays nothing and counts nothing.
#[test]
fn lost_snapshots_delay_a_confirm_only_from_the_judging_frame() {
    let mut config = SoakConfig::gate(2, 20, 1);
    config.loss_pct = 0.0;
    config.jitter_ms = 0.0;
    let base = run(&config, &budgets());
    // A confirm well into the run, after the warm-up.
    let shot = base.clients[0].confirm_log[20].clone();
    let judged = shot.judged.expect("the judging was seen");
    assert_eq!((shot.lost_run, shot.late_fire), (0, 0), "{shot:?}");
    let leg = shot.arrived - judged;
    assert!(leg <= 5, "{shot:?}");

    config.down_drops = vec![
        DownDrop {
            client: 0,
            frame: judged,
        },
        DownDrop {
            client: 0,
            frame: judged + 1,
        },
    ];
    let two = run(&config, &budgets());
    let late = logged(&two, 0, shot.sequence);
    assert_eq!(late.judged, Some(judged), "{late:?}");
    assert_eq!(late.lost_run, 2, "{late:?}");
    assert_eq!(late.arrived - judged, leg + 2, "{late:?}");
    let k = &two.confirm_ticks;
    assert_eq!((k.over_hard, k.residual_over), (0, 0), "{k:?}");
    assert_eq!(k.after_drops, 1, "{k:?}");
    if late.arrived - late.fired > late.limit + 1 {
        assert_eq!(k.over_hard_explained, 1, "{k:?}");
    }
    assert!(two.passed, "{}", two.summary());

    // A snapshot after the judging frame's got through: no delay, no run.
    config.down_drops = vec![DownDrop {
        client: 0,
        frame: judged + 1,
    }];
    let after = run(&config, &budgets());
    let on_time = logged(&after, 0, shot.sequence);
    assert_eq!(
        (on_time.lost_run, on_time.arrived),
        (0, shot.arrived),
        "{on_time:?}"
    );
    assert_eq!(after.confirm_ticks.after_drops, 0);
}

/// NETC-51 (M2, M4): a shot whose input frame is lost upstream where the margin is 0 is fired a
/// tick late (NETC-25's scripted drops, as in `a_single_dropped_message_costs_no_verdict_with_late_claims`:
/// 3540 is that shot), and that tick counts as loss: with its judging snapshot lost too, it is
/// a tick later still and explained.
#[test]
fn a_late_fire_counts_as_loss() {
    let mut config = SoakConfig::gate(2, 85, 1);
    config.loss_pct = 0.0;
    config.jitter_ms = 0.0;
    config.drops = [2305, 3540, 4110, 4752]
        .map(|script_tick| ScriptedDrop {
            client: 0,
            script_tick,
        })
        .to_vec();
    let base = run(&config, &budgets());
    let fired_late: Vec<&LateConfirm> = base.clients[0]
        .confirm_log
        .iter()
        .filter(|c| c.late_fire > 0)
        .collect();
    assert_eq!(fired_late.len(), 1, "{fired_late:?}");
    let shot = fired_late[0].clone();
    assert_eq!((shot.late_fire, shot.lost_run), (1, 0), "{shot:?}");
    assert_eq!(base.clients[1].confirms_fired_late, 0);

    let judged = shot.judged.expect("the judging was seen");
    config.down_drops = vec![DownDrop {
        client: 0,
        frame: judged,
    }];
    let both = run(&config, &budgets());
    let late = logged(&both, 0, shot.sequence);
    assert_eq!((late.late_fire, late.lost_run), (1, 1), "{late:?}");
    assert_eq!(late.arrived, shot.arrived + 1, "{late:?}");
    let k = &both.confirm_ticks;
    assert_eq!((k.over_hard, k.residual_over), (0, 0), "{k:?}");
    if late.arrived - late.fired > late.limit + 1 {
        assert_eq!(k.over_hard_explained, 1, "{k:?}");
    }
}
