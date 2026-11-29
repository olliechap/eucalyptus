//! Inputs the VER-07 fuzz targets found, each refused without a panic.

use euc_lighting_bake::ProbeBakeSettings;
use euc_math::WorldPos;

/// Probe bake settings whose probe count does not fit in 64 bits.
#[test]
fn a_probe_grid_past_u64_is_refused() {
    let settings = ProbeBakeSettings::new(WorldPos::ORIGIN, 1.0, [u32::MAX; 3]);
    assert_eq!(settings.count(), u64::MAX);
    assert!(settings.check().is_err());
    assert!(ProbeBakeSettings::decode(&settings.encode()).is_err());
}

/// A sun key whose length underflows: once made unit it is not, and each read would change it.
#[test]
fn a_sun_key_too_short_to_normalise_is_refused() {
    use euc_lighting_bake::SunKeys;
    assert!(SunKeys::new(&[[0.0, 1.666_362_7e-30, -2.457_709_7e-21]]).is_err());
    assert!(SunKeys::new(&[[0.0, 1.0e-3, 0.0], [0.6, 0.8, 0.0]]).is_ok());
}
