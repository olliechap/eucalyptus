//! LGT-07: the probe bake as a cook step. Its bytes are the in-thread bake's, the same on any
//! worker count; a second bake reads them from the cache; the double-cook finds them the same;
//! the runtime reads them back; and bad inputs are refused without a panic.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_ddc::{CacheKey, DerivedDataCache, StepError, StepInputs, StepRunner};
use euc_lighting::ProbeVolume;
use euc_lighting_bake::{
    bake_probe_volume, BakeError, BakeMaterial, BakePoint, BakeScene, BakeSun, ProbeBakeSettings,
    ProbeBakeStep, ProbeBaker,
};
use euc_math::{DVec3, Vec3, WorldPos};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-lighting-bake-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn runner_at(dir: &Path, workers: usize, verify_pct: u32) -> StepRunner {
    StepRunner::new(Arc::new(DerivedDataCache::open(dir, 1 << 32).unwrap()))
        .with_workers(workers)
        .with_verify_pct(verify_pct)
}

/// A small yard far from the world origin: ground, a wall, a glowing panel, the sun, a lamp.
fn yard() -> (BakeScene, ProbeBakeSettings) {
    let origin = WorldPos(DVec3::new(120_000.5, 3.0, -48_000.25));
    let mut scene = BakeScene::new(origin).with_sky([0.2, 0.3, 0.5]);
    scene.sky_lower = [0.05, 0.04, 0.03];
    let ground = scene.material(BakeMaterial::diffuse([0.4; 3]));
    let wall = scene.material(BakeMaterial::diffuse([0.7, 0.6, 0.5]).solid());
    let panel = scene.material(BakeMaterial::emissive([4.0, 3.0, 1.0]));
    scene.quad(
        [
            [-8.0, 0.0, -8.0],
            [-8.0, 0.0, 8.0],
            [8.0, 0.0, 8.0],
            [8.0, 0.0, -8.0],
        ],
        ground,
    );
    scene.cuboid([-4.0, 0.0, -2.0], [4.0, 3.0, -1.5], wall);
    scene.quad(
        [
            [-1.0, 1.0, -1.49],
            [1.0, 1.0, -1.49],
            [1.0, 2.0, -1.49],
            [-1.0, 2.0, -1.49],
        ],
        panel,
    );
    scene.sun = Some(BakeSun {
        direction: [0.0, 0.8, 0.6],
        illuminance: [5.0; 3],
    });
    scene.points.push(BakePoint {
        position: [2.0, 2.5, 1.0],
        intensity: [8.0; 3],
    });
    let settings =
        ProbeBakeSettings::new(origin.offset(Vec3::new(-3.0, 0.5, -1.0)), 1.5, [5, 2, 3])
            .with_rays(256);
    (scene, settings)
}

#[test]
fn the_cooked_volume_is_the_bake_on_any_worker_count() {
    let (a, b) = (scratch("a"), scratch("b"));
    let (scene, settings) = yard();

    // Four workers, every step double-cooked: a miss, baked again on one worker and the same.
    let four = runner_at(&a, 4, 100);
    let first = ProbeBaker { runner: &four }
        .bake(&scene, &settings)
        .unwrap();
    assert!(!first.cache_hit);
    assert_eq!(first.verified, Some(true));
    assert_eq!(four.stats().mismatches, 0);

    // Three workers into another cache: the same bytes under the same key.
    let three = runner_at(&b, 3, 0);
    let second = ProbeBaker { runner: &three }
        .bake(&scene, &settings)
        .unwrap();
    assert!(!second.cache_hit);
    assert_eq!(second.bytes, first.bytes);
    assert_eq!(second.key, first.key);
    assert_eq!(
        ProbeBaker { runner: &three }.key(&scene, &settings),
        first.key
    );

    // One worker on the first cache: a hit.
    let one = runner_at(&a, 1, 0);
    let third = ProbeBaker { runner: &one }.bake(&scene, &settings).unwrap();
    assert!(third.cache_hit);
    assert_eq!(third.bytes, first.bytes);

    // The bytes are the in-thread bake's, in the runtime's format, and read back as it.
    let direct = bake_probe_volume(&scene, &settings).unwrap();
    assert_eq!(first.bytes, direct.to_bytes());
    let loaded = ProbeVolume::from_bytes(&first.bytes).unwrap();
    assert_eq!(loaded, first.volume);
    assert_eq!(loaded.dims, [5, 2, 3]);
    assert_eq!(loaded.origin, settings.origin);
    // The grid stands in front of the wall, in the open: every probe is valid and lit.
    assert!(loaded.valid.iter().all(|v| *v));
    assert!(loaded.probes.iter().all(|p| p.coeffs[0][0] > 0.0));

    // A change to any input is another key.
    let mut brighter = scene.clone();
    brighter.points[0].intensity = [9.0; 3];
    assert_ne!(
        ProbeBaker { runner: &one }.key(&brighter, &settings),
        first.key
    );
    let mut reseeded = settings;
    reseeded.seed = 1;
    assert_ne!(
        ProbeBaker { runner: &one }.key(&scene, &reseeded),
        first.key
    );
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

/// The bake's bytes for a fixed scene, pinned. It uses only correctly rounded arithmetic, so
/// every machine bakes these bytes; if this test fails after a change to the tracer, the change
/// alters every bake: bump `PROBE_BAKE_STEP_VERSION` and repin.
#[test]
fn the_bake_bytes_are_pinned() {
    let (scene, mut settings) = yard();
    settings.dims = [2, 1, 2];
    settings.rays_per_probe = 64;
    let volume = bake_probe_volume(&scene, &settings).unwrap();
    // LGT-23: the yard has a sun and a point light, so the volume carries two shadow channels
    // and is written as MPRB version 2 (step version 2).
    assert!(volume.shadow_sun);
    assert_eq!(volume.shadow_points, 1);
    let bytes = volume.to_bytes();
    let hash = CacheKey::builder("pin", 1).input("volume", &bytes).finish();
    assert_eq!(
        hash.to_hex(),
        "2667be44690b70c9240451069a29834831776852dde6e134005807057633f632",
        "the probe bake's bytes changed: bump PROBE_BAKE_STEP_VERSION and repin"
    );
}

#[test]
fn scenes_and_settings_round_trip_and_damage_never_panics() {
    let (scene, settings) = yard();
    let bytes = scene.encode();
    assert_eq!(BakeScene::decode(&bytes).unwrap(), scene);
    let encoded = settings.encode();
    assert_eq!(ProbeBakeSettings::decode(&encoded).unwrap(), settings);
    for cut in 0..bytes.len() {
        assert!(BakeScene::decode(&bytes[..cut]).is_err());
    }
    for cut in 0..encoded.len() {
        assert!(ProbeBakeSettings::decode(&encoded[..cut]).is_err());
    }
    // Every single-byte damage decodes or is refused; none panics.
    for at in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0xA5;
        let _ = BakeScene::decode(&damaged);
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(BakeScene::decode(&trailing).is_err());
}

#[test]
fn bad_scenes_and_settings_are_refused_with_a_reason() {
    let (scene, settings) = yard();
    let mut bad = scene.clone();
    bad.triangle_material[0] = 99;
    assert!(matches!(bad.check(), Err(BakeError::BadScene(why)) if why.contains("material 99")));
    let mut bad = scene.clone();
    bad.materials[0].albedo = [1.5; 3];
    assert!(bad.check().is_err());
    let mut bad = scene.clone();
    bad.sun.as_mut().unwrap().direction = [0.0, 2.0, 0.0];
    assert!(bad.check().is_err());
    let mut bad = scene.clone();
    bad.triangles[0][1][2] = f32::NAN;
    assert!(bad.check().is_err());
    for broken in [
        ProbeBakeSettings {
            dims: [0, 1, 1],
            ..settings
        },
        ProbeBakeSettings {
            dims: [2048, 1024, 1],
            ..settings
        },
        ProbeBakeSettings {
            spacing_m: 0.0,
            ..settings
        },
        ProbeBakeSettings {
            rays_per_probe: 0,
            ..settings
        },
        ProbeBakeSettings {
            buried_fraction: 1.5,
            ..settings
        },
    ] {
        assert!(
            matches!(broken.check(), Err(BakeError::BadSettings(_))),
            "{broken:?}"
        );
        assert!(bake_probe_volume(&scene, &broken).is_err());
    }

    // Through the step: a content error with the reason, not a panic, and nothing is cached.
    let dir = scratch("bad");
    let runner = runner_at(&dir, 2, 0);
    let garbage = b"not a scene".to_vec();
    let encoded = settings.encode();
    let inputs = StepInputs::new()
        .with("scene", &garbage)
        .with("probes", &encoded);
    match runner.run(&ProbeBakeStep, &inputs) {
        Err(StepError::Failed { reason, .. }) => assert!(reason.contains("bake scene"), "{reason}"),
        other => panic!("expected a content error, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}
