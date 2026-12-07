//! The input budget rows' benchmarks (INPUT-17).

use euc_input::*;
use euc_math::Vec3;
use euc_verify_harness::bench::{exclusive, measure};

/// The spec's aim assist row: one player's tick through the whole pipeline with 16 visible
/// candidates around the crosshair, a held target to keep or switch from, and the player
/// moving on a stick so slowdown and rotation both run. One sample is one tick.
#[test]
#[ignore = "a benchmark"]
fn bench_aim_assist() {
    let _alone = exclusive();
    let settings = AimAssistSettings::from_settings(|_| None);
    let targets: Vec<AimTarget> = (0..MAX_AIM_TARGETS)
        .map(|i| {
            let a = i as f32 * 0.37;
            AimTarget {
                offset: Vec3::new(a.sin() * 1.5, a.cos() * 0.5, -12.0 - i as f32),
                velocity: Vec3::new(3.0 * a.cos(), 0.0, 1.0),
                net_id: i as u32 + 1,
                visible: true,
                priority: 1.0 + (i % 3) as f32 * 0.25,
            }
        })
        .collect();
    let mut state = AimAssistState::default();
    let mut tick = 0u32;
    measure("euc_input::bench_aim_assist", || {
        tick = tick.wrapping_add(1);
        let input = AssistInput {
            view: ViewAngles {
                yaw: (tick % 64) as f32 * 0.001,
                pitch: 0.0,
            },
            look: ViewAngles {
                yaw: 0.002,
                pitch: -0.001,
            },
            moving: true,
            source: LookSource::Stick,
            dt: 1.0 / 60.0,
        };
        aim_assist(&settings, &mut state, &input, &targets)
    });
}
