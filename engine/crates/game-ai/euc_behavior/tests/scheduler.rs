//! The brain scheduler (BEH-01): intervals and phases, wake-ups, the decide budget and its
//! 5,000-brain test, and determinism.

use euc_behavior::*;
use euc_ecs::{Entity, World, WorldDesc};

fn entities(n: usize) -> Vec<Entity> {
    let mut w = World::new(WorldDesc::default());
    (0..n).map(|_| w.spawn()).collect()
}

fn slots(es: &[Entity], lod: impl Fn(usize) -> AiLod) -> Vec<BrainSlot> {
    es.iter()
        .enumerate()
        .map(|(i, e)| BrainSlot {
            entity: *e,
            brain: Brain::new(BrainAssetId(0)).with_lod(lod(i)),
        })
        .collect()
}

#[test]
fn intervals_follow_the_lod_and_keep_their_phase() {
    let es = entities(3);
    let mut s = BrainScheduler::default();
    let mut b = slots(&es, |i| [AiLod::Full, AiLod::Reduced, AiLod::Minimal][i]);
    let mut thinks = vec![Vec::new(); 3];
    for tick in 0..60 {
        for (e, _) in s.select(tick, &mut b) {
            thinks[es.iter().position(|x| *x == e).unwrap()].push(tick);
        }
    }
    assert_eq!(thinks[0].len(), 60);
    assert_eq!(thinks[1].len(), 15);
    assert_eq!(thinks[2].len(), 4);
    let p1 = u64::from(BrainScheduler::phase(es[1], 4));
    assert!(thinks[1].iter().all(|t| t % 4 == p1), "{:?}", thinks[1]);
    let p2 = u64::from(BrainScheduler::phase(es[2], 15));
    assert!(thinks[2].iter().all(|t| t % 15 == p2), "{:?}", thinks[2]);
}

#[test]
fn phase_offsets_spread_thinks_evenly() {
    for interval in [4u32, 15] {
        let es = entities(6000);
        let mut counts = vec![0u32; interval as usize];
        for e in &es {
            counts[BrainScheduler::phase(*e, interval) as usize] += 1;
        }
        let mean = 6000.0 / interval as f32;
        for c in &counts {
            assert!(
                (*c as f32 - mean).abs() < mean * 0.1,
                "interval {interval}: {counts:?}"
            );
        }
    }
    // Neighbouring entities land in different slots.
    let es = entities(8);
    let phases: std::collections::BTreeSet<u32> =
        es.iter().map(|e| BrainScheduler::phase(*e, 15)).collect();
    assert!(phases.len() >= 5, "{phases:?}");
}

#[test]
fn a_wake_runs_the_brain_at_once() {
    let es = entities(1);
    let mut s = BrainScheduler::default();
    let mut b = slots(&es, |_| AiLod::Minimal);
    let first = (0..15).find(|t| !s.select(*t, &mut b).is_empty()).unwrap();
    let next = first + 1;
    assert!(s.select(next, &mut b).is_empty());
    s.wake(es[0], WakeReason::Damaged);
    s.wake(es[0], WakeReason::Blackboard);
    assert_eq!(
        s.select(next + 1, &mut b),
        vec![(es[0], ThinkReason::Woken(WakeReason::Damaged))],
        "the most urgent reason is kept"
    );
    // It goes back to its phase afterwards.
    let again = (next + 2..next + 40)
        .find(|t| !s.select(*t, &mut b).is_empty())
        .unwrap();
    assert_eq!(again % 15, first % 15);
}

#[test]
fn the_budget_defers_and_the_overdue_go_first() {
    let es = entities(25);
    let mut s = BrainScheduler::default();
    s.decide_budget_us = 20.0;
    let mut b = slots(&es, |_| AiLod::Full);
    let mut last = vec![None::<u64>; 25];
    let mut worst_gap = 0;
    for tick in 0..50 {
        let chosen = s.select(tick, &mut b);
        assert_eq!(chosen.len(), 10, "2 us each in 20 us");
        assert!(s.stats.spent_us <= 20.0);
        if tick > 0 {
            assert_eq!(s.stats.deferred, 15);
            // Last tick's leftovers come first.
            assert!(chosen.iter().all(|(_, r)| *r == ThinkReason::Overdue));
        }
        for (e, _) in chosen {
            let i = es.iter().position(|x| *x == e).unwrap();
            if let Some(l) = last[i] {
                worst_gap = worst_gap.max(tick - l);
            }
            last[i] = Some(tick);
        }
    }
    assert!(last.iter().all(Option::is_some), "nobody starves");
    assert!(worst_gap <= 3, "{worst_gap}");
}

#[test]
fn combat_and_woken_brains_are_never_skipped() {
    let es = entities(30);
    let mut s = BrainScheduler::default();
    s.decide_budget_us = 4.0;
    let mut b = slots(&es, |_| AiLod::Full);
    for slot in b.iter_mut().take(10) {
        slot.brain.flags.set(BrainFlags::COMBAT, true);
    }
    s.wake(es[20], WakeReason::NewHostile);
    let chosen = s.select(0, &mut b);
    assert_eq!(
        chosen.len(),
        11,
        "ten in combat and the woken one, over budget"
    );
    assert_eq!(
        chosen[0],
        (es[20], ThinkReason::Woken(WakeReason::NewHostile))
    );
    assert!(chosen[1..].iter().all(|(_, r)| *r == ThinkReason::Combat));
}

#[test]
fn paused_and_virtual_brains_never_think() {
    let es = entities(2);
    let mut s = BrainScheduler::default();
    let mut b = slots(&es, |i| if i == 0 { AiLod::Virtual } else { AiLod::Full });
    b[1].brain.flags.set(BrainFlags::PAUSED, true);
    s.wake(es[1], WakeReason::Damaged);
    for t in 0..20 {
        assert!(s.select(t, &mut b).is_empty());
    }
}

#[test]
fn five_thousand_brains_stay_in_budget() {
    // 200 near brains every tick, 1,800 reduced every 4th, 3,000 minimal every 15th: 850 decides a
    // tick on average at 1 us each, inside the 1 ms budget, so every brain thinks on its slot.
    let es = entities(5000);
    let mut s = BrainScheduler::default();
    s.default_think_cost_us = 1.0;
    let lod = |i: usize| match i {
        0..200 => AiLod::Full,
        200..2000 => AiLod::Reduced,
        _ => AiLod::Minimal,
    };
    let mut b = slots(&es, lod);
    let mut count = vec![0u32; 5000];
    let mut peak = 0u32;
    for tick in 0..60 {
        let chosen = s.select(tick, &mut b);
        assert!(
            s.stats.spent_us <= s.decide_budget_us,
            "tick {tick}: {:?}",
            s.stats
        );
        assert_eq!(s.stats.deferred, 0, "tick {tick}");
        peak = peak.max(chosen.len() as u32);
        for (e, r) in chosen {
            assert_eq!(r, ThinkReason::Due);
            count[e.index() as usize - es[0].index() as usize] += 1;
        }
    }
    for (i, c) in count.iter().enumerate() {
        let expected = match lod(i) {
            AiLod::Full => 60,
            AiLod::Reduced => 15,
            _ => 4,
        };
        assert_eq!(*c, expected, "brain {i}");
    }
    assert!(peak <= 1000 && peak > 700, "{peak}");
}

#[test]
fn the_same_brains_give_the_same_order() {
    let es = entities(300);
    let run = |reverse: bool| {
        let mut s = BrainScheduler::default();
        s.decide_budget_us = 100.0;
        let mut b = slots(&es, |i| {
            [AiLod::Full, AiLod::Reduced, AiLod::Minimal][i % 3]
        });
        if reverse {
            b.reverse();
        }
        let mut log = Vec::new();
        for t in 0..40 {
            if t == 7 {
                s.wake(es[123], WakeReason::SquadOrder);
            }
            log.extend(
                s.select(t, &mut b)
                    .into_iter()
                    .map(|(e, r)| (t, e.to_bits(), r)),
            );
        }
        log
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn settings_file_and_cvars_configure_the_scheduler() {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/game-ai/behavior.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    let d = BrainScheduler::from_settings(&catalogue.resolve(&Values::new(), None));
    assert_eq!(
        (d.decide_budget_us, d.reduced_interval, d.minimal_interval),
        (1000.0, 4, 15)
    );
    let mut saved = Values::new();
    saved.set("ai.decide_budget_ms", SettingValue::Float(0.5));
    saved.set("ai.reduced_interval", SettingValue::Int(6));
    let t = BrainScheduler::from_settings(&catalogue.resolve(&saved, None));
    assert_eq!((t.decide_budget_us, t.reduced_interval), (500.0, 6));
    let mut cvars = euc_reflect::CVarRegistry::new();
    cvars.set("ai.minimal_interval", "i64", &30i64).unwrap();
    let mut c = BrainScheduler::default();
    c.apply_cvars(&cvars);
    assert_eq!(c.minimal_interval, 30);
    for key in SETTING_KEYS {
        assert!(catalogue.setting(key).is_some(), "{key} is not declared");
    }
}
