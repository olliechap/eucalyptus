//! SET-04's rows: the frame cap, aim assist tiers and subtitles, and the competitive locks
//! that cover them.

use euc_input::{
    AimAssistSettings, AssistTier, DeviceFamily, AIM_ASSIST_MAX_TIER_KEY, AIM_ASSIST_TIER_KEY,
};
use euc_reflect::settings::{Cond, PlayerScope as Player, SettingValue};
use euc_reflect::LocKey;
use euc_settings::*;

const ROWS: [&str; 9] = [
    PACING_KEY,
    PACING_HZ_KEY,
    AIM_ASSIST_TIER_KEY,
    "ui.subtitles.size",
    "ui.subtitles.background",
    "ui.screen_reader",
    "ui.narration",
    "ui.narration_rate",
    "ui.narration_volume",
];

fn open() -> PlayerSettings {
    PlayerSettings::open(PlayerSettingsDesc::rows(&ROWS), None).0
}

fn text(v: &str) -> SettingValue {
    SettingValue::Text(v.into())
}

fn reason() -> LocKey {
    LocKey::from_id("mode.competitive.locked")
}

fn applied(s: &PlayerSettings) -> String {
    s.applied(&[], DeviceFamily::KeyboardMouse).frame_cap
}

#[test]
fn settings_applied_reports_frame_cap() {
    let mut s = open();
    assert_eq!(s.frame_cap(), FrameCap::Vsync);
    assert_eq!(applied(&s), "vsync");
    s.store.set(PACING_KEY, text("frame_cap")).unwrap();
    assert_eq!(applied(&s), "cap:display");
    assert_eq!(s.frame_cap().cap_hz(Some(144.0)), Some(144.0));
    s.store
        .set(PACING_HZ_KEY, SettingValue::Float(141.0))
        .unwrap();
    assert_eq!(s.frame_cap(), FrameCap::Cap { hz: 141.0 });
    assert_eq!(applied(&s), "cap:141");
    assert_eq!(s.frame_cap().cap_hz(Some(144.0)), Some(141.0));
    s.store.set(PACING_KEY, text("unlimited")).unwrap();
    assert_eq!(applied(&s), "unlimited");
    assert_eq!(s.frame_cap().cap_hz(None), None);
}

#[test]
fn the_new_rows_show_on_their_pages_with_their_scope() {
    let s = open();
    for (key, page, player) in [
        (PACING_KEY, Page::Display, Player::Machine),
        (PACING_HZ_KEY, Page::Display, Player::Machine),
        (AIM_ASSIST_TIER_KEY, Page::Controls, Player::Profile),
        ("ui.subtitles.size", Page::Accessibility, Player::Profile),
        (
            "ui.subtitles.background",
            Page::Accessibility,
            Player::Profile,
        ),
        ("ui.screen_reader", Page::Accessibility, Player::Machine),
        ("ui.narration", Page::Accessibility, Player::Profile),
        ("ui.narration_rate", Page::Accessibility, Player::Profile),
        ("ui.narration_volume", Page::Accessibility, Player::Profile),
    ] {
        assert_eq!(Page::of(key), page, "{key}");
        let rows = s.view(Some(page), &[]).rows;
        assert!(
            rows.iter().any(|r| r.key == key),
            "{key} is not on {page:?}"
        );
        let setting = s.store.catalogue().setting(key).unwrap();
        assert_eq!(setting.player, Some(player), "{key}");
    }
}

#[test]
fn competitive_rules_lock_the_frame_cap_and_not_subtitles() {
    let mut s = open();
    s.store.set(PACING_KEY, text("unlimited")).unwrap();
    s.store
        .set("ui.subtitles.size", SettingValue::Int(150))
        .unwrap();
    let competitive = Cond::On("gameplay.competitive".into());
    let locks = SessionLocks::from_rules(s.store.catalogue(), |c| *c == competitive, reason());
    assert!(locks.get("ui.subtitles.size").is_none());
    assert!(locks.get("ui.subtitles.background").is_none());
    s.set_locks(locks);
    // Pinned to low latency, greyed with the reason, the player's choice kept underneath.
    let row = s
        .view(Some(Page::Display), &[])
        .rows
        .into_iter()
        .find(|r| r.key == PACING_KEY)
        .unwrap();
    assert!(row.locked);
    assert_eq!(row.note, Some(euc_ui::TextSource::from(reason())));
    assert_eq!(s.frame_cap(), FrameCap::LowLatency);
    assert_eq!(applied(&s), "low_latency");
    assert!(s.store.set(PACING_KEY, text("vsync")).is_err());
    assert_eq!(
        s.store.get("ui.subtitles.size"),
        Some(SettingValue::Int(150))
    );
    s.store.clear_locks();
    assert_eq!(applied(&s), "unlimited");
}

#[test]
fn a_mode_limit_caps_the_aim_assist_tier() {
    let mut s = open();
    s.store.set(AIM_ASSIST_TIER_KEY, text("high")).unwrap();
    // The mode's limit is the mode's own value, not a player row.
    let assist = |s: &PlayerSettings, max: &str| {
        AimAssistSettings::from_settings(|k| {
            if k == AIM_ASSIST_MAX_TIER_KEY {
                Some(text(max))
            } else {
                s.value(k)
            }
        })
    };
    assert_eq!(assist(&s, "high").effective_tier(), AssistTier::High);
    // The mode allows Low: the menu leaves out the higher tiers and input never runs above Low.
    let low = Cond::Is(AIM_ASSIST_MAX_TIER_KEY.into(), text("low"));
    s.set_locks(SessionLocks::from_rules(
        s.store.catalogue(),
        |c| *c == low,
        reason(),
    ));
    assert_eq!(assist(&s, "low").effective_tier(), AssistTier::Low);
    let row = s
        .view(Some(Page::Controls), &[])
        .rows
        .into_iter()
        .find(|r| r.key == AIM_ASSIST_TIER_KEY)
        .unwrap();
    match row.control {
        RowControl::Choice { options, .. } => assert_eq!(options.len(), 2, "off and low"),
        other => panic!("{other:?}"),
    }
    assert!(s.store.set(AIM_ASSIST_TIER_KEY, text("high")).is_err());
}
