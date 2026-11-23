//! GAME-47: the blocking depth goes through `euc_math::det::ln`, so strict mode gives the same
//! bits on every platform. Its own binary, as strict mode is process-wide.

use euc_gameplay::SightBlocking;

#[test]
fn the_blocking_depth_goes_through_det_ln() {
    euc_math::det::set_strict(true);
    // The setting's whole range, finely enough that the platform's `ln` differs somewhere.
    for step in 0..=9_490u32 {
        let opacity = 0.05 + step as f32 * 1e-4;
        let depth = SightBlocking { opacity }.blocking_depth();
        assert_eq!(
            depth.to_bits(),
            (-euc_math::det::ln(1.0 - opacity)).to_bits(),
            "{opacity}"
        );
    }
    euc_math::det::set_strict(false);
}
