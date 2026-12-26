//! Haptic assets (INPUT-07): per-motor tracks as data, the fallback from four motors to two,
//! adaptive triggers, and the vibration scale stopping everything at 0.

use std::sync::Arc;

use euc_input::*;
use euc_platform::{
    DeviceDesc, DeviceId, DeviceKind, HapticsCommand, PadTriggerEffect, RawInput, Side,
};

const MS: u64 = 1_000_000;
const P0: PlayerSlot = PlayerSlot(0);

const SHOT: &str = r#"(
    name: "rifle shot",
    duration_ms: 100,
    low: Some((strength: 0.6)),
    high: Some((strength: 0.2, envelope: (attack_ms: 0, release_ms: 50))),
    left_trigger: None,
    right_trigger: Some((strength: 0.9)),
    right_effect: Weapon(start: 0.3, end: 0.6, strength: 0.8),
)"#;

/// A headless platform with `n` pads, all on player 0.
fn pads(n: usize) -> (RawInput, DeviceManager, Vec<DeviceId>) {
    let mut raw = RawInput::headless();
    let ids = (0..n)
        .map(|i| {
            raw.connect(DeviceDesc {
                name: format!("Pad {i}"),
                kind: DeviceKind::Gamepad,
                serial: format!("pad-{i}"),
                virtual_device: false,
                rumble: true,
                motion: false,
                handheld: false,
                make: euc_platform::PadMake::default(),
            })
        })
        .collect();
    let mut devices = DeviceManager::new();
    let mut events = Vec::new();
    raw.drain_device_events(&mut events);
    for e in &events {
        devices.handle(e);
    }
    (raw, devices, ids)
}

fn sent(raw: &mut RawInput, pad: DeviceId) -> Vec<HapticsCommand> {
    raw.sent_haptics()
        .iter()
        .filter(|(d, _)| *d == pad)
        .map(|(_, c)| *c)
        .collect()
}

fn rumble(cmds: &[HapticsCommand]) -> Option<(f32, f32)> {
    cmds.iter().rev().find_map(|c| match c {
        HapticsCommand::Rumble { low, high, .. } => Some((*low, *high)),
        _ => None,
    })
}

#[test]
fn haptic_asset_round_trips() {
    let asset = HapticAsset::from_ron(SHOT).unwrap();
    assert_eq!(asset.right_trigger, Some(MotorTrack::new(0.9)));
    assert_eq!(asset.left_effect, TriggerEffect::Off);
    let again = HapticAsset::from_ron(&asset.to_ron().unwrap()).unwrap();
    assert_eq!(again, asset);
    // The envelope is per motor: the high motor fades over its last 50 ms, the low one holds.
    let [low, high, _, right] = asset.motors_at(75.0);
    assert!((low - 0.6).abs() < 1e-6 && (high - 0.1).abs() < 1e-6 && right == 0.9);
    // A plain effect is a two-motor asset.
    let plain = HapticAsset::from(HapticEffect::new(0.5, 0.25, 40).with_envelope(10, 0));
    assert_eq!(plain.motors_at(5.0), [0.25, 0.125, 0.0, 0.0]);
    for bad in [
        SHOT.replace("duration_ms: 100", "duration_ms: 0"),
        SHOT.replace("strength: 0.6", "strength: 1.6"),
        SHOT.replace("right_effect", "right_efect"),
    ] {
        assert!(HapticAsset::from_ron(&bad).is_err(), "{bad}");
    }
}

#[test]
fn four_motors_fall_back_to_two() {
    let (mut raw, devices, ids) = pads(3);
    let (four, two, adaptive) = (ids[0], ids[1], ids[2]);
    let mut player = HapticsPlayer::new();
    player.set_caps(
        four,
        HapticCaps {
            trigger_motors: true,
            adaptive_triggers: false,
        },
    );
    player.set_caps(
        adaptive,
        HapticCaps {
            trigger_motors: false,
            adaptive_triggers: true,
        },
    );
    let shot = Arc::new(HapticAsset::from_ron(SHOT).unwrap());
    player.play_asset(P0, Arc::clone(&shot), 1.0, 1, 0);
    player.update(10 * MS, &devices, &mut raw);

    // Four motors: body and triggers apart; the resistance has nowhere to go.
    let cmds = sent(&mut raw, four);
    assert_eq!(rumble(&cmds), Some((0.6, 0.2)));
    assert!(cmds.contains(&HapticsCommand::TriggerRumble {
        left: 0.0,
        right: 0.9,
        duration_ms: 90
    }));
    assert!(!cmds
        .iter()
        .any(|c| matches!(c, HapticsCommand::TriggerEffect { .. })));
    // Two motors: the trigger motor folds into the high motor.
    let cmds = sent(&mut raw, two);
    assert_eq!(cmds.len(), 1);
    assert_eq!(rumble(&cmds), Some((0.6, 0.9)));
    // Adaptive triggers but no trigger motors: folded body, and the trigger's resistance.
    let cmds = sent(&mut raw, adaptive);
    assert_eq!(rumble(&cmds), Some((0.6, 0.9)));
    assert!(cmds.contains(&HapticsCommand::TriggerEffect {
        side: Side::Right,
        effect: PadTriggerEffect::Weapon {
            start: 0.3,
            end: 0.6,
            strength: 0.8
        },
    }));

    // An authored fallback wins over folding on two-motor pads.
    let tuned = HapticAsset {
        fallback: Some(TwoMotorFallback {
            low: Some(MotorTrack::new(0.3)),
            high: Some(MotorTrack::new(0.5)),
        }),
        ..(*shot).clone()
    };
    raw.clear_sent_haptics();
    let mut player2 = HapticsPlayer::new();
    player2.play_asset(P0, Arc::new(tuned), 1.0, 1, 0);
    player2.update(10 * MS, &devices, &mut raw);
    assert_eq!(rumble(&sent(&mut raw, two)), Some((0.3, 0.5)));

    // A trigger vibration on a two-motor pad becomes high-motor rumble.
    let buzz = HapticAsset::from_ron(
        r#"(name: "buzz", duration_ms: 50, left_effect: Vibration(frequency_hz: 30.0, amplitude: 0.4))"#,
    )
    .unwrap();
    raw.clear_sent_haptics();
    let mut player3 = HapticsPlayer::new();
    player3.play_asset(P0, Arc::new(buzz), 1.0, 1, 0);
    player3.update(MS, &devices, &mut raw);
    assert_eq!(rumble(&sent(&mut raw, two)), Some((0.0, 0.4)));
}

#[test]
fn vibration_scale_reaches_triggers_and_stops_everything_at_zero() {
    let (mut raw, devices, ids) = pads(1);
    let pad = ids[0];
    let mut player = HapticsPlayer::new();
    player.set_caps(
        pad,
        HapticCaps {
            trigger_motors: true,
            adaptive_triggers: true,
        },
    );
    let shot = Arc::new(HapticAsset::from_ron(SHOT).unwrap());
    player.set_vibration(P0, 0.5);
    player.play_asset(P0, Arc::clone(&shot), 1.0, 1, 0);
    player.update(10 * MS, &devices, &mut raw);
    let cmds = sent(&mut raw, pad);
    assert_eq!(rumble(&cmds), Some((0.3, 0.1)));
    assert!(cmds.contains(&HapticsCommand::TriggerEffect {
        side: Side::Right,
        effect: PadTriggerEffect::Weapon {
            start: 0.3,
            end: 0.6,
            strength: 0.4
        },
    }));
    // Nothing changes: nothing is sent.
    raw.clear_sent_haptics();
    player.update(20 * MS, &devices, &mut raw);
    assert!(sent(&mut raw, pad).is_empty());

    // Vibration off: one Stop releases the motors and the triggers, then silence.
    player.set_vibration(P0, 0.0);
    player.update(30 * MS, &devices, &mut raw);
    assert_eq!(sent(&mut raw, pad), vec![HapticsCommand::Stop]);
    raw.clear_sent_haptics();
    player.play_asset(P0, shot, 1.0, 2, 30 * MS);
    player.update(40 * MS, &devices, &mut raw);
    assert!(sent(&mut raw, pad).is_empty());
    assert_eq!(player.motors(P0, 40 * MS), [0.0; 4]);
}
