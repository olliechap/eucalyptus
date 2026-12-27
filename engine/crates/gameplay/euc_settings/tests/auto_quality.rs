//! Automatic quality's steps on the engine's own settings (SET-21).

use euc_reflect::settings::SettingValue;
use euc_reflect::LocKey;
use euc_settings::*;

fn open(rows: &[&str], tier: Tier) -> PlayerSettings {
    let mut s = PlayerSettings::open(PlayerSettingsDesc::rows(rows), None).0;
    s.store.apply_preset(tier).unwrap();
    s
}

fn slow(q: &mut AutoQuality, seconds: usize) {
    for _ in 0..seconds * 30 {
        q.frame(FrameTime {
            interval_s: 1.0 / 30.0,
            target_s: 1.0 / 60.0,
            resolution_at_floor: false,
        });
    }
}

#[test]
fn the_standard_steps_name_live_settings_and_only_ever_lower_them() {
    let ladder = QualityLadder::standard();
    let s = open(&[], Tier::High);
    assert_eq!(ladder.problems(s.store.catalogue()), Vec::<String>::new());
    // The settings where a larger number is cheaper.
    let cheaper_up = ["geo.error_threshold_px"];
    for tier in Tier::ALL {
        let s = open(&[], tier);
        let values = s.values();
        let mut q = AutoQuality::default();
        q.refresh(&values);
        let mut last = 0;
        while q.level() < ladder.steps.len() {
            slow(&mut q, 1);
            if q.level() < last {
                break;
            }
            last = q.level();
            for (key, _) in q.taken().iter().flat_map(|step| &step.changes) {
                let (from, to) = (values.in_force(key), q.value(&values, key));
                if let (Some(a), Some(b)) = (
                    from.and_then(|v| v.as_f64()),
                    to.as_ref().and_then(|v| v.as_f64()),
                ) {
                    let lowered = if cheaper_up.contains(&key.as_str()) {
                        b >= a
                    } else {
                        b <= a
                    };
                    assert!(lowered, "{key} from {a} to {b} at {tier:?}");
                }
            }
        }
        assert!(last >= 5, "{tier:?} stopped at {last}");
    }
}

#[test]
fn a_phone_passes_over_steps_it_has_already_taken() {
    let s = open(&[], Tier::Phone);
    let values = s.values();
    let mut q = AutoQuality::default();
    q.refresh(&values);
    slow(&mut q, 3);
    // What the first four lower is off or as low on Phone already.
    assert!(q.is_on("shadow distance"));
    assert_eq!(q.level(), 5);
    assert_eq!(
        q.value(&values, "r.shadow.distance_m"),
        Some(SettingValue::Int(24))
    );
    assert_eq!(
        q.value(&values, "r.shadow.cascades"),
        values.get("r.shadow.cascades")
    );
}

#[test]
fn the_first_three_steps_leave_a_view_to_the_short_lighting_program() {
    for tier in Tier::ALL {
        let s = open(&[], tier);
        let values = s.values();
        let mut q = AutoQuality::default();
        q.refresh(&values);
        while q.level() < 3 {
            slow(&mut q, 1);
        }
        let text = |key| match q.value(&values, key).or_else(|| values.in_force(key)) {
            Some(SettingValue::Text(t)) => t,
            other => panic!("{key}: {other:?}"),
        };
        assert_eq!(text("r.gi.method"), "baked", "{tier:?}");
        assert_eq!(text("r.gi.reflections"), "probes", "{tier:?}");
        assert_eq!(text("r.gi.ao"), "off", "{tier:?}");
    }
}

#[test]
fn a_step_the_engine_would_make_nothing_of_is_passed_over() {
    let s = open(&[], Tier::High);
    let values = s.values();
    let ladder = QualityLadder::new([
        QualityStep::new("resolution").times("r.post.drs_min_scale", 0.85),
        QualityStep::new("glow").off("r.post.bloom"),
    ]);
    let mut q = AutoQuality::new(ladder);
    // An upscaler that takes no less than half, which is where the setting is.
    q.refresh_with(&values, &|key, value| match value.as_f64() {
        Some(v) if key == "r.post.drs_min_scale" => SettingValue::Float(v.max(0.5)),
        _ => value,
    });
    slow(&mut q, 3);
    assert_eq!(q.level(), 2, "straight to the glow");
}

#[test]
fn it_is_on_for_phones_and_follows_the_frame_cap_and_the_game() {
    let on = |s: &PlayerSettings| AutoQuality::wanted(&s.values());
    assert!(on(&open(&[], Tier::Phone)));
    assert!(!on(&open(&[], Tier::High)));
    // The player's choice wins where the game shows the row.
    let mut s = open(&[AUTO_QUALITY_KEY], Tier::Phone);
    s.store
        .set(AUTO_QUALITY_KEY, SettingValue::Bool(false))
        .unwrap();
    assert!(!on(&s));

    let s = open(&[], Tier::Phone);
    let target = |hz| AutoQuality::target_s(&s.values(), hz);
    for hz in [None, Some(144.0), Some(50.0)] {
        assert_eq!(target(hz), 1.0 / 45.0);
    }
    assert_eq!(target(Some(30.0)), 1.0 / 30.0);
    let s = open(&[], Tier::High);
    assert_eq!(AutoQuality::target_s(&s.values(), None), 1.0 / 60.0);
}

#[test]
fn a_games_steps_are_checked() {
    let s = open(&[], Tier::Phone);
    let ladder = QualityLadder::new([
        QualityStep::new("crowd"),
        QualityStep::new("crowd").times("r.gi.ao", 0.5),
        QualityStep::new("").off("r.nothing"),
        QualityStep::new("heap").at_most("vfx.heap_mb", 64.0),
        QualityStep::new("wrong").set("r.gi.ao", SettingValue::Text("lots".into())),
        QualityStep::new("itself").off(AUTO_QUALITY_KEY),
    ]);
    let problems = ladder.problems(s.store.catalogue());
    for part in [
        "crowd: two steps",
        "crowd: r.gi.ao is not a number",
        "step 3 has no name",
        "r.nothing is not a setting",
        "vfx.heap_mb needs a restart",
        "wrong: r.gi.ao cannot be set",
        "itself: settings.auto_quality is what",
    ] {
        assert!(
            problems.iter().any(|p| p.contains(part)),
            "{part}: {problems:?}"
        );
    }
}

#[test]
fn steps_take_a_locked_setting_no_lower_than_its_lock() {
    const SCALE: &str = "r.post.scale";
    let mut s = open(&[], Tier::High);
    let mut locks = SessionLocks::new();
    let reason = LocKey::from_id("settings.locked");
    locks.add(
        SCALE,
        LockRule::Range {
            min: 0.67,
            max: 1.0,
        },
        reason,
    );
    s.store.set_locks(locks);
    let values = s.values();
    let ladder = [
        QualityStep::new("resolution").times(SCALE, 0.5),
        QualityStep::new("glow").off("r.post.bloom"),
    ];
    let mut q = AutoQuality::new(QualityLadder::new(ladder));
    q.refresh(&values);
    slow(&mut q, 4);
    // Already at the lock's lowest, the first step changes nothing and is passed over.
    assert_eq!(q.level(), 2);
    assert_eq!(q.value(&values, SCALE), values.in_force(SCALE));
    assert_eq!(
        q.value(&values, "r.post.bloom"),
        Some(SettingValue::Bool(false))
    );
}
