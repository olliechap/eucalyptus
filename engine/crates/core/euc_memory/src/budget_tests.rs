//! Tests of budgets, pressure and its delivery (`budget.rs`).

use super::*;
use std::sync::Arc;
use test_budgets as budgets;

#[test]
fn budgets_report_soft_and_hard_pressure() {
    let _budgets = budgets();
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::Editor,
        soft_bytes: 10,
        hard_bytes: 20,
    }]);
    assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
    MemorySystem::try_reserve(MemTag::Editor, 12).unwrap();
    assert_eq!(MemorySystem::pressure(), PressureLevel::Soft);
    assert!(MemorySystem::try_reserve(MemTag::Editor, 20).is_err());
    let report = MemorySystem::report();
    assert_eq!(report.tags[0].reserved_bytes, 12);
    assert!(report.tags[0].over_hard, "a refusal is a hard breach");
    assert_eq!(report.level, PressureLevel::Hard);
    MemorySystem::release(MemTag::Editor, 12);
    assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
    assert!(!MemorySystem::report().tags[0].over_hard);
    MemorySystem::init(Vec::new());
}

#[test]
fn reaching_the_hard_budget_is_hard() {
    let _budgets = budgets();
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::Editor,
        soft_bytes: 10,
        hard_bytes: 20,
    }]);
    MemorySystem::try_reserve(MemTag::Editor, 20).unwrap();
    assert_eq!(MemorySystem::pressure(), PressureLevel::Hard);
    let report = MemorySystem::report();
    assert!(report.tags[0].over_hard, "report and level use one rule");
    MemorySystem::release(MemTag::Editor, 20);
    assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
    MemorySystem::init(Vec::new());
}

#[test]
fn a_refusal_reaches_subscribers() {
    let _budgets = budgets();
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::Editor,
        soft_bytes: 10,
        hard_bytes: 20,
    }]);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    let id = MemorySystem::on_pressure(Box::new(move |level| sink.lock().unwrap().push(level)));
    MemorySystem::try_reserve(MemTag::Editor, 5).unwrap();
    assert!(MemorySystem::try_reserve(MemTag::Editor, 16).is_err());
    MemorySystem::release(MemTag::Editor, 5);
    MemorySystem::unsubscribe(id);
    assert_eq!(
        *heard.lock().unwrap(),
        vec![PressureLevel::Hard, PressureLevel::Ok],
        "the refusal is heard without another reservation"
    );
    MemorySystem::init(Vec::new());
}

#[test]
fn init_keeps_live_reservations() {
    let _budgets = budgets();
    MemorySystem::init(Vec::new());
    let tag = MemTag(222);
    MemorySystem::try_reserve(tag, 30).unwrap();
    MemorySystem::init(vec![MemoryBudget {
        tag,
        soft_bytes: 10,
        hard_bytes: 20,
    }]);
    let report = MemorySystem::report();
    let row = report.tags.iter().find(|t| t.tag == tag).unwrap();
    assert_eq!(
        row.reserved_bytes, 30,
        "the new budget counts what is reserved"
    );
    assert!(row.over_hard);
    assert_eq!(report.level, PressureLevel::Hard);
    assert!(MemorySystem::try_reserve(tag, 1).is_err());
    MemorySystem::release(tag, 30);
    MemorySystem::init(Vec::new());
}

#[test]
fn a_coalesced_change_still_drops_an_older_one_in_flight() {
    let _budgets = budgets();
    MemorySystem::init(Vec::new());
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    let id = MemorySystem::on_pressure(Box::new(move |level| sink.lock().unwrap().push(level)));
    // Two changes made (a: to Soft, b: back to Ok) whose deliveries arrive newest first,
    // as when the thread that made `a` is descheduled before it reaches `deliver`.
    let (a, b) = {
        let mut state = MemorySystem::state();
        state.seq += 2;
        (state.seq - 1, state.seq)
    };
    MemorySystem::deliver(b, PressureLevel::Ok);
    MemorySystem::deliver(a, PressureLevel::Soft);
    MemorySystem::unsubscribe(id);
    assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
    assert_eq!(
        *heard.lock().unwrap(),
        Vec::<PressureLevel>::new(),
        "the stale Soft is not heard after the newer Ok"
    );
}

#[test]
fn a_request_past_the_whole_budget_is_not_pressure() {
    let _budgets = budgets();
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::Editor,
        soft_bytes: 10,
        hard_bytes: 20,
    }]);
    assert!(MemorySystem::try_reserve(MemTag::Editor, 21).is_err());
    let report = MemorySystem::report();
    assert!(!report.tags[0].over_hard);
    assert_eq!(report.level, PressureLevel::Ok);
    MemorySystem::init(Vec::new());
}

#[test]
fn a_quiet_refusal_changes_nothing() {
    let _budgets = budgets();
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::Editor,
        soft_bytes: 0,
        hard_bytes: 20,
    }]);
    MemorySystem::try_reserve(MemTag::Editor, 5).unwrap();
    assert!(MemorySystem::try_reserve_quiet(MemTag::Editor, 16).is_err());
    assert_eq!(MemorySystem::report().level, PressureLevel::Ok);
    MemorySystem::try_reserve_quiet(MemTag::Editor, 10).unwrap();
    assert_eq!(MemorySystem::reserved_bytes(MemTag::Editor), 15);
    MemorySystem::release(MemTag::Editor, 15);
    MemorySystem::init(Vec::new());
}

#[test]
fn a_panicking_subscriber_is_skipped() {
    let _budgets = budgets();
    MemorySystem::init(Vec::new());
    let tag = MemTag(223);
    let bad = MemorySystem::on_pressure(Box::new(|_| panic!("subscriber failed")));
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    let good = MemorySystem::on_pressure(Box::new(move |level| sink.lock().unwrap().push(level)));
    MemorySystem::configure_pressure(PressureConfig {
        platform_limit_bytes: 10_000,
        ..PressureConfig::default()
    });
    MemorySystem::try_reserve(tag, 8_600).unwrap();
    // The panic stayed in the callback: release, called from drops, still works.
    MemorySystem::release(tag, 8_600);
    MemorySystem::unsubscribe(bad);
    MemorySystem::unsubscribe(good);
    MemorySystem::configure_pressure(PressureConfig::default());
    assert_eq!(
        *heard.lock().unwrap(),
        vec![PressureLevel::Soft, PressureLevel::Ok]
    );
}

#[test]
fn changes_arrive_in_order_and_end_on_the_newest() {
    let _budgets = budgets();
    MemorySystem::init(Vec::new());
    let tag = MemTag(224);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    let id = MemorySystem::on_pressure(Box::new(move |level| {
        sink.lock().unwrap().push(level);
        // A slow subscriber, so other threads' changes queue behind this one.
        std::thread::yield_now();
    }));
    MemorySystem::configure_pressure(PressureConfig {
        platform_limit_bytes: 10_000,
        ..PressureConfig::default()
    });
    let threads: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(move || {
                // One thread's 9,000 is Soft, two together Critical.
                for _ in 0..200 {
                    MemorySystem::try_reserve(tag, 9_000).unwrap();
                    MemorySystem::release(tag, 9_000);
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    MemorySystem::unsubscribe(id);
    MemorySystem::configure_pressure(PressureConfig::default());
    let heard = heard.lock().unwrap();
    assert_eq!(
        heard.last(),
        Some(&MemorySystem::pressure()),
        "ends on the newest"
    );
    assert!(!heard.is_empty());
    assert!(
        heard.windows(2).all(|w| w[0] != w[1]),
        "each call is a change: {heard:?}"
    );
}

#[test]
fn pressure_rises_and_falls_with_hysteresis() {
    let _budgets = budgets();
    MemorySystem::init(Vec::new());
    let tag = MemTag(220);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    let id = MemorySystem::on_pressure(Box::new(move |level| {
        // No memory lock is held: reading a report from the callback does not deadlock.
        let _ = MemorySystem::report();
        sink.lock().unwrap().push(level);
    }));
    MemorySystem::configure_pressure(PressureConfig {
        platform_limit_bytes: 10_000,
        ..PressureConfig::default()
    });
    // Thresholds: soft 8,500, hard 9,200, critical 9,700; each falls back 5% below.
    MemorySystem::try_reserve(tag, 8_600).unwrap();
    assert_eq!(MemorySystem::pressure(), PressureLevel::Soft);
    MemorySystem::release(tag, 200); // 8,400: under soft, inside the margin.
    assert_eq!(MemorySystem::pressure(), PressureLevel::Soft);
    MemorySystem::try_reserve(tag, 1_400).unwrap(); // 9,800
    assert_eq!(MemorySystem::pressure(), PressureLevel::Critical);
    MemorySystem::release(tag, 300); // 9,500: hard, inside critical's margin.
    assert_eq!(MemorySystem::pressure(), PressureLevel::Critical);
    MemorySystem::release(tag, 500); // 9,000: past critical's margin, inside hard's.
    assert_eq!(MemorySystem::pressure(), PressureLevel::Hard);
    MemorySystem::release(tag, 9_000);
    assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
    assert_eq!(
        *heard.lock().unwrap(),
        vec![
            PressureLevel::Soft,
            PressureLevel::Critical,
            PressureLevel::Hard,
            PressureLevel::Ok
        ],
        "one call per change"
    );
    MemorySystem::unsubscribe(id);
    MemorySystem::configure_pressure(PressureConfig::default());
}

#[test]
fn report_lists_every_tag() {
    let _budgets = budgets();
    MemorySystem::init(vec![MemoryBudget {
        tag: MemTag::Kernel,
        soft_bytes: 10,
        hard_bytes: 20,
    }]);
    MemorySystem::try_reserve(MemTag(221), 64).unwrap();
    MemorySystem::try_reserve(MemTag::Kernel, 15).unwrap();
    let report = MemorySystem::report();
    let ids: Vec<MemTag> = report.tags.iter().map(|t| t.tag).collect();
    assert!(ids.contains(&MemTag::Kernel) && ids.contains(&MemTag(221)));
    assert!(ids.windows(2).all(|w| w[0].0 < w[1].0), "sorted by id");
    let kernel = report
        .tags
        .iter()
        .find(|t| t.tag == MemTag::Kernel)
        .unwrap();
    assert_eq!((kernel.soft_bytes, kernel.hard_bytes), (10, 20));
    let unbudgeted = report.tags.iter().find(|t| t.tag == MemTag(221)).unwrap();
    assert_eq!((unbudgeted.reserved_bytes, unbudgeted.hard_bytes), (64, 0));
    assert!(!unbudgeted.over_hard);
    assert!(report.total_reserved_bytes >= 79);
    assert_eq!(report.level, PressureLevel::Soft);
    MemorySystem::release(MemTag(221), 64);
    MemorySystem::release(MemTag::Kernel, 15);
    MemorySystem::init(Vec::new());
}

/// Ends a frame so that frame subscribers have heard every scope as it stands.
fn heard_so_far() {
    MemorySystem::end_frame();
}

fn one_budget(tag: MemTag, soft_bytes: u64, hard_bytes: u64) {
    MemorySystem::init(vec![MemoryBudget {
        tag,
        soft_bytes,
        hard_bytes,
    }]);
}

#[test]
fn a_refusal_decays_after_the_hold() {
    let _budgets = budgets();
    let tag = MemTag(240);
    one_budget(tag, 0, 100);
    MemorySystem::set_refusal_hold_frames(3);
    MemorySystem::try_reserve(tag, 60).unwrap();
    let frame = MemorySystem::frame();
    assert!(MemorySystem::try_reserve(tag, 50).is_err());
    // Hard for three frame evaluations with no reserve or release, then over.
    for _ in 0..3 {
        assert_eq!(MemorySystem::end_frame(), PressureLevel::Hard);
        assert!(MemorySystem::report().tags.iter().any(|t| t.over_hard));
    }
    assert_eq!(MemorySystem::end_frame(), PressureLevel::Ok);
    assert_eq!(MemorySystem::frame(), frame + 4);
    assert!(!MemorySystem::report().tags.iter().any(|t| t.over_hard));
    assert_eq!(MemorySystem::reserved_bytes(tag), 60, "decay frees nothing");
    // A hold of 0 is a hold of one frame, so the refusal is still heard at a frame boundary.
    MemorySystem::set_refusal_hold_frames(0);
    assert!(MemorySystem::try_reserve(tag, 50).is_err());
    assert_eq!(MemorySystem::end_frame(), PressureLevel::Hard);
    assert_eq!(MemorySystem::end_frame(), PressureLevel::Ok);
    // A newer refusal starts the hold again.
    MemorySystem::set_refusal_hold_frames(2);
    assert!(MemorySystem::try_reserve(tag, 50).is_err());
    assert_eq!(MemorySystem::end_frame(), PressureLevel::Hard);
    assert!(MemorySystem::try_reserve(tag, 50).is_err());
    assert_eq!(MemorySystem::end_frame(), PressureLevel::Hard);
    assert_eq!(MemorySystem::end_frame(), PressureLevel::Hard);
    assert_eq!(MemorySystem::end_frame(), PressureLevel::Ok);
    MemorySystem::release(tag, 60);
    MemorySystem::set_refusal_hold_frames(REFUSAL_HOLD_FRAMES);
    MemorySystem::init(Vec::new());
    heard_so_far();
}

#[test]
fn a_refusal_is_scoped_to_its_tag() {
    let _budgets = budgets();
    let (refused, other) = (MemTag(241), MemTag(242));
    MemorySystem::init(vec![
        MemoryBudget {
            tag: refused,
            soft_bytes: 10,
            hard_bytes: 20,
        },
        MemoryBudget {
            tag: other,
            soft_bytes: 10,
            hard_bytes: 20,
        },
        // A tag listed twice keeps its first budget.
        MemoryBudget {
            tag: other,
            soft_bytes: 1,
            hard_bytes: 2,
        },
    ]);
    MemorySystem::configure_pressure(PressureConfig {
        platform_limit_bytes: 10_000,
        ..PressureConfig::default()
    });
    MemorySystem::try_reserve(refused, 5).unwrap();
    MemorySystem::try_reserve(other, 5).unwrap();
    assert!(MemorySystem::try_reserve(refused, 18).is_err());
    let level = |scope| MemorySystem::scope_pressure(scope).level;
    assert_eq!(level(PressureScope::Tag(refused)), PressureLevel::Hard);
    assert_eq!(level(PressureScope::Tag(other)), PressureLevel::Ok);
    assert_eq!(level(PressureScope::Global), PressureLevel::Ok);
    assert_eq!(level(PressureScope::Tag(MemTag(243))), PressureLevel::Ok);
    assert_eq!(
        MemorySystem::pressure(),
        PressureLevel::Hard,
        "the worst of any scope"
    );
    MemorySystem::release(refused, 5);
    MemorySystem::release(other, 5);
    MemorySystem::configure_pressure(PressureConfig::default());
    MemorySystem::init(Vec::new());
    heard_so_far();
}

#[test]
fn frame_subscribers_hear_their_scope_at_the_frame_boundary() {
    let _budgets = budgets();
    let (tag, quiet) = (MemTag(244), MemTag(245));
    one_budget(tag, 10, 20);
    heard_so_far();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    let id = MemorySystem::on_frame_pressure(
        PressureScope::Tag(tag),
        Box::new(move |pressure| sink.lock().unwrap().push(pressure)),
    );
    let others = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&others);
    let quiet_id = MemorySystem::on_frame_pressure(
        PressureScope::Tag(quiet),
        Box::new(move |pressure| sink.lock().unwrap().push(pressure)),
    );
    let sink = Arc::clone(&others);
    let global_id = MemorySystem::on_frame_pressure(
        PressureScope::Global,
        Box::new(move |pressure| sink.lock().unwrap().push(pressure)),
    );
    let event = |level, over_by_bytes| MemoryPressure {
        level,
        scope: PressureScope::Tag(tag),
        over_by_bytes,
    };

    MemorySystem::try_reserve(tag, 12).unwrap();
    assert!(
        heard.lock().unwrap().is_empty(),
        "nothing until the frame ends"
    );
    MemorySystem::end_frame();
    assert_eq!(*heard.lock().unwrap(), vec![event(PressureLevel::Soft, 2)]);
    // No change, no call.
    MemorySystem::end_frame();
    assert_eq!(heard.lock().unwrap().len(), 1);
    // Up and back within one frame is not heard.
    MemorySystem::try_reserve(tag, 8).unwrap();
    MemorySystem::release(tag, 8);
    MemorySystem::end_frame();
    assert_eq!(heard.lock().unwrap().len(), 1);
    // A refusal is: it is held for the frame.
    assert!(MemorySystem::try_reserve(tag, 15).is_err());
    MemorySystem::end_frame();
    assert_eq!(heard.lock().unwrap()[1], event(PressureLevel::Hard, 7));
    MemorySystem::release(tag, 12);
    MemorySystem::end_frame();
    assert_eq!(heard.lock().unwrap()[2], event(PressureLevel::Ok, 0));
    assert_eq!(heard.lock().unwrap().len(), 3);

    MemorySystem::unsubscribe(id);
    MemorySystem::try_reserve(tag, 12).unwrap();
    MemorySystem::end_frame();
    assert_eq!(heard.lock().unwrap().len(), 3, "unsubscribed");
    MemorySystem::release(tag, 12);
    MemorySystem::unsubscribe(quiet_id);
    MemorySystem::unsubscribe(global_id);
    assert!(
        others.lock().unwrap().is_empty(),
        "other scopes heard nothing"
    );
    MemorySystem::init(Vec::new());
    heard_so_far();
}

#[test]
fn a_frame_subscriber_may_end_the_frame_and_reserve() {
    let _budgets = budgets();
    let tag = MemTag(246);
    one_budget(tag, 10, 20);
    heard_so_far();
    let calls = Arc::new(Mutex::new(0u32));
    let count = Arc::clone(&calls);
    let panics = MemorySystem::on_frame_pressure(
        PressureScope::Tag(tag),
        Box::new(|_| panic!("subscriber failed")),
    );
    let id = MemorySystem::on_frame_pressure(
        PressureScope::Tag(tag),
        Box::new(move |pressure| {
            *count.lock().unwrap() += 1;
            let frame = MemorySystem::frame();
            // Ending the frame from inside it returns the level and counts no frame.
            assert_eq!(MemorySystem::end_frame(), MemorySystem::pressure());
            assert_eq!(MemorySystem::frame(), frame);
            // No memory lock is held: it may shed, reserve and read.
            if pressure.level == PressureLevel::Soft {
                MemorySystem::release(tag, 12);
            }
            let _ = MemorySystem::report();
        }),
    );
    MemorySystem::try_reserve(tag, 12).unwrap();
    assert_eq!(MemorySystem::end_frame(), PressureLevel::Soft);
    assert_eq!(MemorySystem::pressure(), PressureLevel::Ok, "it shed");
    MemorySystem::end_frame();
    assert_eq!(*calls.lock().unwrap(), 2, "Soft, then Ok a frame later");
    // The flag is cleared: the next frame is counted.
    let frame = MemorySystem::frame();
    MemorySystem::end_frame();
    assert_eq!(MemorySystem::frame(), frame + 1);
    MemorySystem::unsubscribe(panics);
    MemorySystem::unsubscribe(id);
    MemorySystem::init(Vec::new());
    heard_so_far();
}

#[test]
fn each_tag_has_its_own_hysteresis() {
    let _budgets = budgets();
    let (a, b) = (MemTag(247), MemTag(248));
    MemorySystem::init(vec![
        MemoryBudget {
            tag: a,
            soft_bytes: 1_000,
            hard_bytes: 2_000,
        },
        MemoryBudget {
            tag: b,
            soft_bytes: 1_000,
            hard_bytes: 2_000,
        },
    ]);
    let level = |tag| MemorySystem::scope_pressure(PressureScope::Tag(tag)).level;
    MemorySystem::try_reserve(a, 1_100).unwrap();
    // Inside the soft margin (950 to 1,000) without ever having been over it.
    MemorySystem::try_reserve(b, 980).unwrap();
    assert_eq!(
        (level(a), level(b)),
        (PressureLevel::Soft, PressureLevel::Ok)
    );
    // `a` falls into its margin and stays Soft; `b` does not borrow that.
    MemorySystem::release(a, 120);
    assert_eq!(
        (level(a), level(b)),
        (PressureLevel::Soft, PressureLevel::Ok)
    );
    MemorySystem::release(a, 100);
    assert_eq!(level(a), PressureLevel::Ok);
    assert_eq!(
        MemorySystem::pressure(),
        PressureLevel::Ok,
        "a tag in another's margin does not hold the level"
    );
    MemorySystem::release(a, 880);
    MemorySystem::release(b, 980);
    MemorySystem::init(Vec::new());
    heard_so_far();
}

#[test]
fn over_by_bytes_names_what_to_shed() {
    let _budgets = budgets();
    let (tag, hard_only) = (MemTag(249), MemTag(250));
    MemorySystem::init(vec![
        MemoryBudget {
            tag,
            soft_bytes: 100,
            hard_bytes: 200,
        },
        MemoryBudget {
            tag: hard_only,
            soft_bytes: 0,
            hard_bytes: 50,
        },
    ]);
    MemorySystem::configure_pressure(PressureConfig {
        platform_limit_bytes: 1_000,
        soft_pct: 10,
        ..PressureConfig::default()
    });
    let over = |scope| MemorySystem::scope_pressure(scope).over_by_bytes;
    MemorySystem::try_reserve(tag, 90).unwrap();
    assert_eq!(over(PressureScope::Tag(tag)), 0, "Ok");
    MemorySystem::try_reserve(tag, 60).unwrap();
    assert_eq!(over(PressureScope::Tag(tag)), 50, "over the soft budget");
    assert_eq!(over(PressureScope::Global), 50, "150 against a soft 100");
    // A refusal that would have gone 30 past the hard budget, from 50 over the soft one.
    assert!(MemorySystem::try_reserve(tag, 80).is_err());
    assert_eq!(over(PressureScope::Tag(tag)), 50);
    MemorySystem::release(tag, 60);
    // No soft budget: measured against the hard one, or the refusal's shortfall.
    MemorySystem::try_reserve(hard_only, 50).unwrap();
    assert_eq!(over(PressureScope::Tag(hard_only)), 0, "at, not over");
    assert!(MemorySystem::try_reserve(hard_only, 40).is_err());
    assert_eq!(over(PressureScope::Tag(hard_only)), 40);
    MemorySystem::release(hard_only, 50);
    MemorySystem::release(tag, 90);
    MemorySystem::configure_pressure(PressureConfig::default());
    MemorySystem::init(Vec::new());
    heard_so_far();
}

#[test]
fn the_report_gives_each_tag_its_level() {
    let _budgets = budgets();
    let (soft, free) = (MemTag(251), MemTag(252));
    one_budget(soft, 10, 20);
    MemorySystem::try_reserve(soft, 12).unwrap();
    MemorySystem::try_reserve(free, 1_000).unwrap();
    let report = MemorySystem::report();
    let row = |tag| report.tags.iter().find(|t| t.tag == tag).unwrap().level;
    assert_eq!(row(soft), PressureLevel::Soft);
    assert_eq!(row(free), PressureLevel::Ok, "no budget, no scope");
    // A tag that loses its budget loses its level with it.
    MemorySystem::init(Vec::new());
    let report = MemorySystem::report();
    assert_eq!(
        report.tags.iter().find(|t| t.tag == soft).unwrap().level,
        PressureLevel::Ok
    );
    assert_eq!(report.level, PressureLevel::Ok);
    MemorySystem::release(soft, 12);
    MemorySystem::release(free, 1_000);
    heard_so_far();
}

fn budget(tag: MemTag, soft_bytes: u64, hard_bytes: u64) -> MemoryBudget {
    MemoryBudget {
        tag,
        soft_bytes,
        hard_bytes,
    }
}

#[test]
fn a_parent_budget_covers_its_children() {
    let _budgets = budgets();
    let (parent, textures, geometry) = (
        MemTag::Renderer,
        MemTag::RendererTextures,
        MemTag::RendererGeometry,
    );
    MemorySystem::init(vec![
        budget(parent, 80, 100),
        budget(textures, 0, 70),
        budget(geometry, 0, 70),
    ]);
    MemorySystem::try_reserve(textures, 60).unwrap();
    // Within geometry's own budget, but the renderer's would reach 110.
    let refused = MemorySystem::try_reserve(geometry, 50).unwrap_err();
    assert_eq!(
        refused,
        MemoryError::OutOfMemory {
            tag: "Renderer",
            needed: 110,
            available: 100
        },
        "the error names the tag whose budget refused"
    );
    let level = |tag| MemorySystem::scope_pressure(PressureScope::Tag(tag)).level;
    assert_eq!(level(parent), PressureLevel::Hard);
    assert_eq!(
        level(geometry),
        PressureLevel::Ok,
        "geometry is within its own"
    );
    assert_eq!(
        MemorySystem::scope_pressure(PressureScope::Tag(parent)).over_by_bytes,
        10
    );
    // The child's own budget refuses first when it is the smaller.
    assert!(matches!(
        MemorySystem::try_reserve(textures, 20),
        Err(MemoryError::OutOfMemory {
            tag: "Renderer.Textures",
            ..
        })
    ));
    // Reserving on the parent itself counts against it too; the platform total counts once.
    MemorySystem::try_reserve(geometry, 30).unwrap();
    assert!(MemorySystem::try_reserve(parent, 20).is_err());
    MemorySystem::try_reserve(parent, 10).unwrap();
    let report = MemorySystem::report();
    assert_eq!(report.total_reserved_bytes, 100);
    MemorySystem::release(parent, 10);
    MemorySystem::release(geometry, 30);
    MemorySystem::release(textures, 60);
    MemorySystem::init(Vec::new());
    heard_so_far();
}

#[test]
fn releasing_a_child_clears_the_parents_refusal() {
    let _budgets = budgets();
    let (parent, child) = (MemTag::Renderer, MemTag::RendererTextures);
    MemorySystem::init(vec![budget(parent, 0, 100)]);
    MemorySystem::try_reserve(child, 90).unwrap();
    assert!(MemorySystem::try_reserve(child, 20).is_err());
    assert!(MemorySystem::report()
        .tags
        .iter()
        .any(|t| t.tag == parent && t.over_hard));
    MemorySystem::release(child, 40);
    let level = |tag| MemorySystem::scope_pressure(PressureScope::Tag(tag)).level;
    assert_eq!(level(parent), PressureLevel::Ok);
    // Releasing more than a tag holds never takes from its siblings' share of the parent.
    MemorySystem::try_reserve(MemTag::RendererGeometry, 30).unwrap();
    MemorySystem::release(child, 1_000);
    assert_eq!(MemorySystem::reserved_bytes(child), 0);
    let report = MemorySystem::report();
    let row = report.tags.iter().find(|t| t.tag == parent).unwrap();
    assert_eq!(row.subtree_bytes, 30);
    MemorySystem::release(MemTag::RendererGeometry, 30);
    MemorySystem::init(Vec::new());
    heard_so_far();
}

#[test]
fn the_report_gives_parents_and_subtrees() {
    let _budgets = budgets();
    MemorySystem::init(vec![budget(MemTag::Renderer, 0, 1_000)]);
    MemorySystem::try_reserve(MemTag::RendererTextures, 300).unwrap();
    MemorySystem::try_reserve(MemTag::RendererGeometry, 200).unwrap();
    let report = MemorySystem::report();
    let row = |tag| report.tags.iter().find(|t| t.tag == tag).unwrap().clone();
    let renderer = row(MemTag::Renderer);
    assert_eq!(renderer.parent, None);
    assert_eq!(renderer.reserved_bytes, 0);
    assert_eq!(renderer.subtree_bytes, 500);
    assert_eq!(renderer.hard_bytes, 1_000);
    let textures = row(MemTag::RendererTextures);
    assert_eq!(textures.parent, Some(MemTag::Renderer));
    assert_eq!(textures.reserved_bytes, 300);
    assert_eq!(textures.subtree_bytes, 300);
    assert_eq!(textures.hard_bytes, 0, "no budget of its own");
    MemorySystem::release(MemTag::RendererTextures, 300);
    MemorySystem::release(MemTag::RendererGeometry, 200);
    MemorySystem::init(Vec::new());
    heard_so_far();
}
