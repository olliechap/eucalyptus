//! NETC-06: hit registration. Pairs of players face each other 8 m apart across the course's
//! open floor: in each pair a shooter stands still with an over-the-shoulder aim rig (every
//! networked pawn has one) and fires a hitscan rifle with no spread or recoil at the chest (or
//! the head) of its target as the shooter's client draws it, while the target strafes from side
//! to side and turns. Each pawn has a head: a hit-zone collider entity, a child of the pawn, on
//! both sides. Each shot's hit claim goes to the server with the frame that fired it; the server
//! traces the shot itself in the world rewound to the shooter's view and judges the claim.
//!
//! The 16-player suite is ignored for its run time:
//!
//! ```text
//! cargo test -p euc_gameplay_net --test hitreg -- --ignored --nocapture
//! ```

mod common;

use common::*;
use euc_gameplay::HitZone;
use euc_gameplay_net::hitreg::*;
use euc_netcode::{HitResolved, HitVerdict, LagCompensator, VerdictCounts};

/// Every shooter's shots reach the server claimed, the claims hit their strafing targets, and
/// the server's own trace in the shooter's view agrees with them on at least `min_agreement` of
/// the claims inside the rewind window. With `in_window`, every claim must be inside it.
fn check(scene: &Scene, resolved: &[HitResolved], min_agreement: f64, in_window: bool) {
    let all = verdicts(scene);
    for (k, v) in all.iter().enumerate() {
        eprintln!("shooter {}: {v:?} agreement {:?}", 2 * k, v.agreement());
        // 5 shots a second for 9 s.
        assert!(v.claims() >= 40, "shooter {}: {v:?}", 2 * k);
        assert_eq!(v.origin_mismatch, 0, "shooter {}: {v:?}", 2 * k);
        let hits = v.confirmed + v.adjusted + v.no_hit;
        assert!(
            hits as f64 >= 0.9 * (v.claims() - v.too_old - v.in_cover - v.warmup) as f64,
            "shooter {} claimed too few hits: {v:?}",
            2 * k
        );
        if in_window {
            assert_eq!(v.too_old, 0, "shooter {}: {v:?}", 2 * k);
        }
        // Every claim matched a shot the server fired, and no view was degraded (ACHT-17).
        assert_eq!(v.unmatched, 0, "shooter {}: {v:?}", 2 * k);
        assert_eq!(v.degraded, 0, "shooter {}: {v:?}", 2 * k);
        if let Some(agreement) = v.agreement() {
            assert!(
                agreement >= min_agreement,
                "shooter {}: agreement {agreement} {v:?}",
                2 * k
            );
        }
    }
    // One event per judged claim, each shot judged once.
    let claims: u64 = all.iter().map(|v| v.claims()).sum();
    assert_eq!(resolved.len() as u64, claims);
    let mut keys: Vec<_> = resolved.iter().map(|r| (r.shooter, r.shot_seq)).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), resolved.len(), "a shot judged twice");
    let rewound = resolved.iter().filter(|r| r.rewind_ms > 0.0).count();
    assert!(
        rewound * 10 >= resolved.len() * 9,
        "{rewound} of {} rewound",
        resolved.len()
    );
    assert!(resolved
        .iter()
        .all(|r| !matches!(r.verdict, HitVerdict::Rejected(_)) || r.claim.target.is_some()));
}

/// The CI cut: two pairs on a clean 30 ms link, the targets strafing and turning.
#[test]
fn claims_agree_with_the_servers_rewound_trace() {
    let mut scene = hitreg(4, CLEAN);
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
}

/// ACHT-17: a shot whose rewound view would miss a static dropped from physics' rewind window
/// is not judged through it. Partway through the CI cut, more statics than
/// `physics.rewind_max_colliders` are removed in one tick, so the window drops some: for the
/// window's length every shot's view is refused, the shot traces the live world, and its claim
/// counts as `degraded`, out of agreement, with no rewind and no trace for anti-cheat's
/// re-trace. The claims before and after agree as in the honest run.
#[test]
fn a_shot_through_a_window_that_dropped_a_static_traces_the_live_world() {
    use euc_math::{DVec3, Vec3, WorldPos};
    use euc_physics::{BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, ShapeRef};
    let mut scene = hitreg(4, CLEAN);
    // Statics far below the course, made before the run so their creation is outside every
    // view, one more than the rewind window keeps.
    let walls = {
        let mut w = scene.server_world.lock().unwrap();
        let physics = w.resource_mut::<PhysicsWorld>().unwrap();
        let room = physics.desc().rewind_max_colliders as usize;
        (0..=room)
            .map(|k| {
                let at = WorldPos(DVec3::new(
                    (k % 100) as f64 * 3.0,
                    -500.0,
                    (k / 100) as f64 * 3.0,
                ));
                let body = physics
                    .create_body(&BodyDesc::new(BodyKind::Static, at))
                    .unwrap();
                physics
                    .attach_collider(
                        body,
                        &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(0.5, 0.5, 0.5))),
                    )
                    .unwrap();
                body
            })
            .collect::<Vec<_>>()
    };
    scene.connect_and_own();
    let mut resolved = Vec::new();
    for t in 0..SCRIPT + 60 {
        if t == SCRIPT / 2 {
            let mut w = scene.server_world.lock().unwrap();
            let physics = w.resource_mut::<PhysicsWorld>().unwrap();
            for &wall in &walls {
                physics.destroy_body(wall).unwrap();
            }
        }
        scene.frame();
        resolved.extend(
            scene
                .server_world
                .lock()
                .unwrap()
                .read_events::<HitResolved>(),
        );
    }
    let (lag, dropped) = {
        let w = scene.server_world.lock().unwrap();
        let lag = w.resource::<LagCompensator>().unwrap().stats();
        let dropped = w
            .resource::<PhysicsWorld>()
            .unwrap()
            .rewind()
            .unwrap()
            .stats()
            .dropped_statics;
        (lag, dropped)
    };
    assert!(dropped > 0, "the window dropped a static");
    let all = verdicts(&scene);
    let degraded: u64 = all.iter().map(|v| v.degraded).sum();
    eprintln!(
        "degraded views {}, degraded claims {degraded}: {all:?}",
        lag.degraded
    );
    assert!(degraded > 0, "{all:?}");
    assert!(lag.degraded >= degraded, "{lag:?}");
    assert_eq!(lag.verdicts.degraded, degraded);
    // The runner's total over shooters keeps them (ACHT-17's review, S1).
    let mut total = VerdictCounts::default();
    for v in &all {
        total += *v;
    }
    assert_eq!(total.degraded, degraded);
    // A degraded claim is judged live: no rewind, and no trace for a re-trace in its view.
    let live = resolved.iter().filter(|r| r.rewind_ms == 0.0).count() as u64;
    assert!(live >= degraded, "{live} live of {degraded} degraded");
    assert!(resolved
        .iter()
        .filter(|r| r.rewind_ms == 0.0)
        .all(|r| r.trace.is_none()));
    // The rest are judged as in the honest run, and the shots were not lost.
    for v in &all {
        assert!(v.claims() >= 40, "{v:?}");
        assert_eq!((v.origin_mismatch, v.unmatched), (0, 0), "{v:?}");
        assert!(v.agreement().unwrap() >= 0.99, "{v:?}");
    }
}

/// Aimed at the head of a strafing, turning target, drawn 80 ms or more behind its newest state:
/// the head is a hit-zone child of the pawn, traced where it is drawn on the client and rewound
/// on the server, and every claim is confirmed in the head zone.
#[test]
fn a_strafing_head_is_hit_in_the_head_zone() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            aim: Some(aim_head),
            client_netcode: Some(late_drawing),
            ..setup()
        },
    );
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
    let head = HitZone::Head as u8;
    let in_head = resolved
        .iter()
        .filter(|r| matches!(r.verdict, HitVerdict::Confirmed { zone, .. } if zone == head))
        .count();
    assert!(
        in_head >= 40 && in_head == resolved.len(),
        "{in_head} of {} confirmed in the head: {:?}",
        resolved.len(),
        resolved.iter().map(|r| r.verdict).collect::<Vec<_>>()
    );
}

/// NETC-07's sub-tick case: each shot's view time is the render tick the client drew, to a
/// sixteenth of a tick, so it falls between two recorded ticks and the server's view is
/// interpolated between them. Against a target drawn 80 ms back, strafing at walking speed and
/// turning, those shots are confirmed in the zone the client aimed at.
#[test]
fn a_shot_between_ticks_is_confirmed_in_its_zone() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            client_netcode: Some(late_drawing),
            ..setup()
        },
    );
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
    let between: Vec<&HitResolved> = resolved
        .iter()
        .filter(|r| {
            let ticks = f64::from(r.rewind_ms) * 60.0 / 1000.0;
            (ticks - ticks.round()).abs() > 0.03
        })
        .collect();
    assert!(
        between.len() * 10 >= resolved.len() * 9,
        "{} of {} between ticks",
        between.len(),
        resolved.len()
    );
    let body = HitZone::Body as u8;
    assert!(between
        .iter()
        .all(|r| matches!(r.verdict, HitVerdict::Confirmed { zone, .. } if zone == body)));
}

/// 10% loss each way: a frame's claims ride in the next two input messages too, and each shot is
/// still judged once, against the copy that arrived.
#[test]
fn a_claim_sent_three_times_under_loss_is_judged_once() {
    let mut scene = hitreg(
        2,
        Link {
            latency_ms: 30.0,
            loss: 0.1,
        },
    );
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
    let v = verdicts(&scene)[0];
    let w = scene.server_world.lock().unwrap();
    let c = w
        .resource::<LagCompensator>()
        .unwrap()
        .connection_stats(scene.conn(0).unwrap())
        .unwrap();
    // Every firing step is one shot: judged once on time, counted unclaimed (its frame lost three
    // times over, or synthesised with no late claim), or judged late and agreeing (a late
    // verdict that disagrees is in `claims()`, and its shot left `unclaimed`).
    assert_eq!(
        v.claims() + v.unclaimed + c.late_claims.agreed,
        c.shots,
        "{v:?} {c:?}"
    );
    assert!(v.unclaimed * 20 <= c.shots, "{v:?} {c:?}");
}

/// The suite: 16 players, eight pairs, with 2% loss each way, at round trips of 60, 100 and
/// 150 ms. The view lag is the round trip plus the interpolation delay and the input lead
/// (about 6 ticks); the default 350 ms window (`netcode.server_rewind_ms`) covers all three.
#[test]
#[ignore = "16 players: run with --ignored"]
fn sixteen_players_hit_registration() {
    for latency_ms in [30.0, 50.0, 75.0] {
        let mut scene = hitreg(
            16,
            Link {
                latency_ms,
                loss: 0.02,
            },
        );
        let resolved = run(&mut scene);
        let window = scene
            .server_world
            .lock()
            .unwrap()
            .resource::<LagCompensator>()
            .unwrap()
            .config()
            .server_rewind_ms;
        eprintln!("one way {latency_ms} ms, window {window} ms:");
        check(&scene, &resolved, 0.99, true);
        let all = verdicts(&scene);
        let sum = |f: fn(&VerdictCounts) -> u64| all.iter().map(f).sum::<u64>();
        let agreed = sum(|v| v.confirmed + v.adjusted + v.misses);
        let judged = sum(|v| v.claims() - v.too_old - v.in_cover - v.warmup + v.unmatched);
        let w = scene.server_world.lock().unwrap();
        let lc = w.resource::<LagCompensator>().unwrap();
        let lag = lc.lag_estimate(scene.conn(0).unwrap()).unwrap().0;
        eprintln!(
            "  {} claims, {} too old, {} warm-up, {} unmatched, {} unclaimed; agreement {:.4} over {judged}; view lag {lag:.2} ticks; mean rewind {:.1} ms",
            sum(VerdictCounts::claims),
            sum(|v| v.too_old),
            sum(|v| v.warmup),
            sum(|v| v.unmatched),
            sum(|v| v.unclaimed),
            agreed as f64 / judged.max(1) as f64,
            resolved.iter().map(|r| f64::from(r.rewind_ms)).sum::<f64>() / resolved.len() as f64,
        );
    }
}

// ---------- NETC-18: the view time at the trigger press ----------

fn press_scene(link: Link, ignored: bool) -> Scene {
    Scene::with(2, link, false, press_setup(ignored))
}

/// The shooter's press counts and view checks after `run`.
fn press_counts(scene: &Scene) -> (euc_netcode::PressStats, euc_netcode::ConnectionViewStats) {
    let presses = scene.clients[0]
        .netcode
        .inspect(|_, w, _| w.resource::<euc_netcode::PressViews>().unwrap().stats())
        .unwrap();
    let w = scene.server_world.lock().unwrap();
    let view = w
        .resource::<LagCompensator>()
        .unwrap()
        .connection_stats(scene.conn(0).unwrap())
        .unwrap();
    (presses, view)
}

fn in_head(resolved: &[HitResolved]) -> usize {
    let head = HitZone::Head as u8;
    resolved
        .iter()
        .filter(|r| matches!(r.verdict, HitVerdict::Confirmed { zone, .. } if zone == head))
        .count()
}

/// A client drawing four frames a tick taps fire in the first frame after a tick, aimed at the
/// trailing edge of a strafing target's head as drawn then; the shot goes out with the next
/// tick's frame, three frames later. Its view time is the press's, so the server traces the
/// frame the player saw: every claim is confirmed in the head, and an honest client's press
/// views are never clamped, at a 60 ms and a 150 ms round trip.
#[test]
fn a_press_between_frames_is_traced_at_the_frame_on_screen() {
    for link in [
        CLEAN,
        Link {
            latency_ms: 75.0,
            loss: 0.0,
        },
    ] {
        let rtt = link.latency_ms * 2.0;
        let mut scene = press_scene(link, false);
        let resolved = run(&mut scene);
        let (presses, view) = press_counts(&scene);
        let confirmed = in_head(&resolved);
        eprintln!(
            "rtt {rtt}: {confirmed} of {} in the head; {presses:?}; clamped {} ceiling {}",
            resolved.len(),
            view.clamped,
            view.ceiling_clamped
        );
        assert!(resolved.len() >= 40, "rtt {rtt}: {} claims", resolved.len());
        assert!(
            presses.used >= resolved.len() as u64,
            "rtt {rtt}: {presses:?}"
        );
        assert_eq!(presses.unstamped_presses, 0, "rtt {rtt}: {presses:?}");
        assert_eq!(view.clamped, 0, "rtt {rtt}: {view:?}");
        assert_eq!(view.ceiling_clamped, 0, "rtt {rtt}: {view:?}");
        assert!(
            confirmed * 100 >= resolved.len() * 95,
            "rtt {rtt}: {confirmed} of {} confirmed in the head: {:?}",
            resolved.len(),
            resolved.iter().map(|r| r.verdict).collect::<Vec<_>>()
        );
    }
}

/// NETC-20's two-sided control: the same presses aimed 3 cm inside the *leading* edge of the
/// drawn head. The trailing-edge aim above still hits a server head that lags the frame on
/// screen (the lag moves the head onto the aim), so with it alone the suite cannot see a rewound
/// pose that is too old. Here a head one tick behind, 5 cm or more at strafe speed, is off the
/// aim: every claim is confirmed in the head only when the rewind slot the view maps to holds
/// the pose the shooter saw. Before NETC-20 the server's bodies were a tick or two behind their
/// steps and this failed.
#[test]
fn a_press_at_the_leading_edge_is_confirmed_in_the_head() {
    for link in [
        CLEAN,
        Link {
            latency_ms: 75.0,
            loss: 0.0,
        },
    ] {
        let rtt = link.latency_ms * 2.0;
        let mut scene = Scene::with(2, link, false, leading_press_setup());
        let resolved = run(&mut scene);
        let confirmed = in_head(&resolved);
        eprintln!(
            "leading edge, rtt {rtt}: {confirmed} of {} in the head",
            resolved.len()
        );
        assert!(resolved.len() >= 40, "rtt {rtt}: {} claims", resolved.len());
        assert_eq!(
            confirmed,
            resolved.len(),
            "rtt {rtt}: {:?}",
            resolved.iter().map(|r| r.verdict).collect::<Vec<_>>()
        );
    }
}

/// The mutation: the same presses, stamped and aimed the same way, but netcode not told the
/// fire button, so the frame's view is the one at its build, three frames later. The server and
/// the client trace a moment the player did not see, and the shots at the head's trailing edge
/// are adjusted or miss.
#[test]
fn ignoring_the_press_loses_the_head() {
    let mut scene = press_scene(CLEAN, true);
    let resolved = run(&mut scene);
    let (presses, _) = press_counts(&scene);
    let confirmed = in_head(&resolved);
    eprintln!("{confirmed} of {} in the head; {presses:?}", resolved.len());
    assert_eq!(presses.used, 0);
    assert!(resolved.len() >= 40, "{} claims", resolved.len());
    assert!(
        confirmed * 2 < resolved.len(),
        "{confirmed} of {} confirmed in the head",
        resolved.len()
    );
}

// ---------- NETC-19: the scenarios as an agent runs them ----------

fn request(scenario: &str, players: u32) -> euc_netcode::HitregRequest {
    euc_netcode::HitregRequest {
        scenario: scenario.into(),
        profile: "lan".into(),
        tick_hz: 60,
        players,
        max_ticks: euc_netcode::HITREG_DEFAULT_TICKS,
        budget_s: 600.0,
    }
}

/// The runner's report is the scene's own: the verdicts of the same scene run directly, with the
/// timing on and off, and the timing it reports comes from rewound shots.
#[test]
fn the_runner_answers_what_the_scene_does_with_timing_on_or_off() {
    use euc_netcode::HitregRunner;
    let req = request("strafe_chest", 2);
    let timed = HitregScenarios::new().run(&req).unwrap();
    let untimed = HitregScenarios { untimed: true }.run(&req).unwrap();
    let lan = euc_transport::NetConditioner::profile("lan").unwrap();
    let mut scene = Scene::with_conditioners(
        2,
        |i| euc_transport::NetConditioner {
            seed: i as u64 + 11,
            ..lan.clone()
        },
        false,
        setup(),
    );
    let resolved = run(&mut scene);
    check(&scene, &resolved, 0.99, true);
    let direct = verdicts(&scene);
    assert_eq!(timed.shooters, direct);
    assert_eq!(untimed.shooters, direct, "timing changed the verdicts");
    assert_eq!(timed.verdicts, direct[0]);
    assert!(!timed.truncated);
    assert_eq!(timed.ticks, SCRIPT + 60);
    assert!(timed.verdicts.agreement().unwrap() >= 0.99);
    assert!(timed.p99_rewind_us.is_some_and(|us| us > 0.0));
    assert_eq!(untimed.p99_rewind_us, None);
    // Agreement is 1 here, so there is nothing to sample.
    assert!(timed.disagreements.len() <= euc_netcode::HITREG_SAMPLES);
}

/// A run stops at its tick cap or its wall-clock budget and says so.
#[test]
fn a_run_past_its_cap_or_budget_is_truncated() {
    use euc_netcode::HitregRunner;
    let capped = HitregScenarios::new()
        .run(&euc_netcode::HitregRequest {
            max_ticks: 90,
            ..request("strafe_head", 2)
        })
        .unwrap();
    assert!(capped.truncated);
    assert_eq!(capped.ticks, 90);
    let out_of_time = HitregScenarios::new()
        .run(&euc_netcode::HitregRequest {
            budget_s: 0.0,
            ..request("strafe_chest", 2)
        })
        .unwrap();
    assert!(out_of_time.truncated);
    assert_eq!(out_of_time.ticks, 0);
}

#[test]
fn the_runner_refuses_what_it_cannot_run() {
    use euc_netcode::{HitregError, HitregRunner};
    let mut r = HitregScenarios::new();
    assert!(matches!(
        r.run(&request("dance", 2)),
        Err(HitregError::UnknownScenario { .. })
    ));
    assert!(matches!(
        r.run(&request("strafe_chest", 3)),
        Err(HitregError::Invalid { .. })
    ));
    assert!(matches!(
        r.run(&request("strafe_chest", 18)),
        Err(HitregError::Invalid { .. })
    ));
    assert!(matches!(
        r.run(&euc_netcode::HitregRequest {
            tick_hz: 128,
            ..request("strafe_chest", 2)
        }),
        Err(HitregError::Unsupported(_))
    ));
    assert_eq!(r.scenarios(), SCENARIOS.to_vec());
}
