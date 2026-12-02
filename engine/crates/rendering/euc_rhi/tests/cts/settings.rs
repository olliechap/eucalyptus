//! The `rhi.*` settings (`euc_rhi::settings`): key names, defaults from `rhi.settings.ron`,
//! values read through a lookup, malformed values ignored, the staging desc, live application
//! to a device, present-mode names and the window-free parts of the swapchain description.

use euc_reflect::settings::{Resolved, SettingValue};
use euc_rhi::settings::*;
use euc_rhi::*;

use crate::util::*;

fn lookup<'a>(
    pairs: &'a [(&'static str, SettingValue)],
) -> impl Fn(&str) -> Option<SettingValue> + 'a {
    move |key: &str| {
        pairs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    }
}

#[test]
fn keys_are_the_documented_names() {
    assert_eq!(PRESENT_MODE, "rhi.present_mode");
    assert_eq!(MAX_FRAMES_IN_FLIGHT, "rhi.max_frames_in_flight");
    assert_eq!(VALIDATE, "rhi.validate");
    assert_eq!(API_VALIDATION, "rhi.api_validation");
    assert_eq!(PSO_CACHE_PATH, "rhi.pso_cache_path");
    assert_eq!(STAGING_RING_MB, "rhi.staging_ring_mb");
    assert_eq!(PSO_CACHE_FILE, "pipelines.mpso");
}

#[test]
fn missing_values_take_the_ron_defaults() {
    let settings = RhiSettings::from_lookup(&|_| None);
    assert_eq!(settings.present_mode, PresentMode::Vrr);
    assert_eq!(settings.max_frames_in_flight, 2);
    assert!(!settings.api_validation);
    assert_eq!(settings.staging_ring_mb, 256);
}

#[test]
fn an_empty_resolution_matches_the_defaults() {
    let resolved = RhiSettings::from_resolved(&Resolved::default());
    assert_eq!(resolved, RhiSettings::from_lookup(&|_| None));
}

#[test]
fn every_present_mode_choice_is_read() {
    for (name, mode) in [
        ("fifo", PresentMode::Fifo),
        ("mailbox", PresentMode::Mailbox),
        ("immediate", PresentMode::Immediate),
        ("vrr", PresentMode::Vrr),
        ("low_latency", PresentMode::LowLatency),
    ] {
        let pairs = [(PRESENT_MODE, SettingValue::Text(name.into()))];
        assert_eq!(
            RhiSettings::from_lookup(&lookup(&pairs)).present_mode,
            mode,
            "{name}"
        );
    }
}

#[test]
fn integer_and_toggle_values_are_read() {
    let pairs = [
        (MAX_FRAMES_IN_FLIGHT, SettingValue::Int(3)),
        (VALIDATE, SettingValue::Bool(false)),
        (API_VALIDATION, SettingValue::Bool(true)),
        (STAGING_RING_MB, SettingValue::Int(64)),
    ];
    let settings = RhiSettings::from_lookup(&lookup(&pairs));
    assert_eq!(settings.max_frames_in_flight, 3);
    assert!(!settings.validate);
    assert!(settings.api_validation);
    assert_eq!(settings.staging_ring_mb, 64);
    let on = [(VALIDATE, SettingValue::Bool(true))];
    assert!(RhiSettings::from_lookup(&lookup(&on)).validate);
}

#[test]
fn malformed_values_keep_the_default() {
    let defaults = RhiSettings::from_lookup(&|_| None);
    let pairs = [
        (PRESENT_MODE, SettingValue::Text("sometimes".into())),
        (MAX_FRAMES_IN_FLIGHT, SettingValue::Text("two".into())),
        (VALIDATE, SettingValue::Int(1)),
        (API_VALIDATION, SettingValue::Text("yes".into())),
        (STAGING_RING_MB, SettingValue::Bool(true)),
    ];
    assert_eq!(RhiSettings::from_lookup(&lookup(&pairs)), defaults);
    let wrong_type = [(PRESENT_MODE, SettingValue::Int(2))];
    assert_eq!(
        RhiSettings::from_lookup(&lookup(&wrong_type)).present_mode,
        defaults.present_mode
    );
}

#[test]
fn the_staging_desc_takes_the_cap_in_mib() {
    for mb in [16u32, 256, 2048] {
        let pairs = [(STAGING_RING_MB, SettingValue::Int(i64::from(mb)))];
        let desc = RhiSettings::from_lookup(&lookup(&pairs)).staging_desc();
        assert_eq!(desc.cap_bytes, u64::from(mb) << 20);
        assert_eq!(desc.backing, StagingBacking::Auto);
    }
    assert_eq!(
        RhiSettings::from_lookup(&|_| None).staging_desc(),
        StagingDesc::default()
    );
}

#[test]
fn applying_settings_sets_frames_in_flight_live() {
    let Some(device) = device() else { return };
    for frames in [1i64, 3, 2] {
        let pairs = [(MAX_FRAMES_IN_FLIGHT, SettingValue::Int(frames))];
        RhiSettings::from_lookup(&lookup(&pairs)).apply(&device);
        assert_eq!(i64::from(device.max_frames_in_flight()), frames);
    }
}

#[test]
fn a_device_made_from_the_settings_gets_their_staging_cap() {
    let pairs = [(STAGING_RING_MB, SettingValue::Int(32))];
    let settings = RhiSettings::from_lookup(&lookup(&pairs));
    let Some(device) = device_with(&DeviceDesc {
        staging: settings.staging_desc(),
        ..DeviceDesc::for_test()
    }) else {
        return;
    };
    assert_eq!(device.staging().stats().cap_bytes, 32 << 20);
}

#[test]
fn present_mode_names_parse() {
    assert_eq!(PresentMode::parse("fifo"), Some(PresentMode::Fifo));
    assert_eq!(PresentMode::parse("mailbox"), Some(PresentMode::Mailbox));
    assert_eq!(
        PresentMode::parse("immediate"),
        Some(PresentMode::Immediate)
    );
    assert_eq!(PresentMode::parse("vrr"), Some(PresentMode::Vrr));
    assert_eq!(
        PresentMode::parse("low_latency"),
        Some(PresentMode::LowLatency)
    );
    assert_eq!(PresentMode::parse("vsync"), None);
    assert_eq!(PresentMode::parse(""), None);
    assert_eq!(PresentMode::default(), PresentMode::Vrr);
}

#[test]
fn swapchain_descs_start_with_their_extent() {
    let desc = SwapchainDesc::new([1280, 720]);
    assert_eq!(desc.extent, [1280, 720]);
    assert!((1..=3).contains(&desc.max_frame_latency), "{desc:?}");
}

#[test]
fn clear_colours_list_rgba() {
    let color = ClearColor {
        r: 0.1,
        g: 0.2,
        b: 0.3,
        a: 0.4,
    };
    assert_eq!(color.to_array(), [0.1, 0.2, 0.3, 0.4]);
    let night = ClearColor::STUDIO_NIGHT.to_array();
    assert!(night.iter().all(|c| (0.0..=1.0).contains(c)));
}
