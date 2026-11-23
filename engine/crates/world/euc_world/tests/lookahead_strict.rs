//! WPART-29: an `Air` source's look-ahead spread goes through `det::sin`, so with strict mode
//! on a server plans the same cells on every platform. Strict mode is process-wide, so this
//! test has its own binary.

use euc_math::{det, DVec3, Vec3, WorldPos};
use euc_world::{lookahead_samples, MotionModel, PlannerConfig, PlannerSource, SourcePriority};

#[test]
fn an_air_sources_spread_is_the_det_sin_formula_to_the_bit() {
    det::set_strict(true);
    let config = PlannerConfig::default();
    let horizon = f64::from(config.air_lookahead_s);
    assert!(horizon > 0.0);
    // 100 m/s along +X with no acceleration, under its top speed: `along` is `100 t`. A turn
    // rate high enough that the later samples reach the quarter-turn cap.
    let source = PlannerSource {
        velocity_m_s: Vec3::new(100.0, 0.0, 0.0),
        motion: MotionModel::Air {
            max_speed_mps: 200.0,
            max_turn_rate_rad_s: 0.7,
        },
        ..PlannerSource::new(WorldPos(DVec3::new(0.0, 0.0, 0.0)), SourcePriority::Player)
    };
    let mut out = Vec::new();
    lookahead_samples(&source, &config, 128.0, &mut out);
    let count = out.len() - 1;
    assert!(count > 1, "{out:?}");
    for (i, sample) in out.iter().enumerate().skip(1) {
        let t = horizon * i as f64 / count as f64;
        let turn = (f64::from(0.7f32) * t).min(std::f64::consts::FRAC_PI_2) as f32;
        let expected = (100.0 * t * f64::from(det::soft::sin(turn)) * 0.5) as f32;
        assert_eq!(sample.spread_m.to_bits(), expected.to_bits(), "sample {i}");
    }
    // The last sample is past the quarter turn, so the cap was exercised.
    assert!(0.7 * horizon > std::f64::consts::FRAC_PI_2);
}
