//! LGT-17: reflection captures baked by the CPU tracer as a cook step. The bytes are the
//! in-thread bake's on any worker count and double-cook the same (BC6H, the default since
//! LGT-25, and halves); what the bake sees is the scene's radiance (the sky's hemispheres and an
//! emitter, exactly where a texel sees only one); BC6H holds the halves' bake within the
//! encoder's error; the cooked bytes load at run time; bad settings are refused without a panic.
//! LGT-31: a relightable bake keeps the plain bake's mips bit for bit, and its light terms
//! rebuild the bake under another light.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepRunner};
use euc_lighting::captures::{cube_face_uv, CaptureBox, CaptureDesc};
use euc_lighting::{CaptureEncoding, CaptureLight, ReflectionCapture};
use euc_lighting_bake::{
    bake_reflection_capture, BakeError, BakeMaterial, BakeScene, BakeSun, CaptureBakeSettings,
    CaptureBaker, SunKeys,
};
use euc_math::{DVec3, Vec3, WorldPos};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-capture-bake-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn runner_at(dir: &Path, workers: usize, verify_pct: u32) -> StepRunner {
    StepRunner::new(Arc::new(DerivedDataCache::open(dir, 1 << 32).unwrap()))
        .with_workers(workers)
        .with_verify_pct(verify_pct)
}

const UPPER: [f32; 3] = [0.2, 0.3, 0.5];
const LOWER: [f32; 3] = [0.05, 0.04, 0.03];
const PANEL: [f32; 3] = [4.0, 3.0, 1.0];

/// A room far from the world origin: a lit floor, a wall with a glowing panel on it, the sky,
/// the sun. The capture sits 1.5 m above the floor, 3 m in front of the wall.
fn room(face: u32) -> (BakeScene, CaptureBakeSettings) {
    let origin = WorldPos(DVec3::new(120_000.5, 3.0, -48_000.25));
    let mut scene = BakeScene::new(origin).with_sky(UPPER);
    scene.sky_lower = LOWER;
    let ground = scene.material(BakeMaterial::diffuse([0.4; 3]));
    let wall = scene.material(BakeMaterial::diffuse([0.7, 0.6, 0.5]).solid());
    let panel = scene.material(BakeMaterial::emissive(PANEL));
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
            [-1.0, 0.5, -1.49],
            [1.0, 0.5, -1.49],
            [1.0, 2.5, -1.49],
            [-1.0, 2.5, -1.49],
        ],
        panel,
    );
    scene.sun = Some(BakeSun {
        direction: [0.0, 0.8, 0.6],
        illuminance: [5.0; 3],
    });
    let at = origin.offset(Vec3::new(0.0, 1.5, 1.5));
    let desc = CaptureDesc::new(
        at,
        CaptureBox::axis_aligned(
            origin.offset(Vec3::new(0.0, 2.0, 1.0)),
            Vec3::new(4.0, 2.0, 2.5),
        ),
    )
    .with_face_size(face)
    .with_blend(0.5);
    (scene, CaptureBakeSettings::new(desc).with_samples(8))
}

#[test]
fn capture_bake_is_deterministic() {
    let (scene, settings) = room(16);
    assert_eq!(settings.encoding, CaptureEncoding::Bc6h);
    let a = bake_reflection_capture(&scene, &settings).unwrap();
    let b = bake_reflection_capture(&scene, &settings).unwrap();
    assert_eq!(a.encoding(), CaptureEncoding::Bc6h);
    assert_eq!(a.to_bytes(), b.to_bytes());

    // The cook step on four workers, double-cooked, and on one: the in-thread bytes.
    let (dir_a, dir_b) = (scratch("a"), scratch("b"));
    let four = runner_at(&dir_a, 4, 100);
    let first = CaptureBaker { runner: &four }
        .bake(&scene, &settings)
        .unwrap();
    assert!(!first.cache_hit);
    assert_eq!(first.verified, Some(true));
    assert_eq!(first.bytes, a.to_bytes());
    let again = CaptureBaker { runner: &four }
        .bake(&scene, &settings)
        .unwrap();
    assert!(again.cache_hit);
    assert_eq!(again.bytes, first.bytes);
    let one = runner_at(&dir_b, 1, 0);
    let single = CaptureBaker { runner: &one }
        .bake(&scene, &settings)
        .unwrap();
    assert_eq!(single.bytes, first.bytes);
    assert_eq!(single.key, first.key);
    // The run time reads the cooked bytes back.
    assert_eq!(ReflectionCapture::from_bytes(&single.bytes).unwrap(), a);
    // Another seed is another bake.
    let reseeded = CaptureBakeSettings {
        seed: 1,
        ..settings
    };
    assert_ne!(
        CaptureBaker { runner: &one }.key(&scene, &reseeded),
        first.key
    );
    // Halves are another bake, as deterministic.
    let halves = settings.with_encoding(CaptureEncoding::Half);
    let h = CaptureBaker { runner: &four }
        .bake(&scene, &halves)
        .unwrap();
    assert_ne!(h.key, first.key);
    assert_eq!(h.verified, Some(true));
    assert_eq!(
        h.bytes,
        bake_reflection_capture(&scene, &halves).unwrap().to_bytes()
    );
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[test]
fn capture_bake_matches_the_tracer() {
    let (scene, settings) = room(32);
    // Halves, so the radiance is what is stored, exactly.
    let c =
        bake_reflection_capture(&scene, &settings.with_encoding(CaptureEncoding::Half)).unwrap();
    assert_eq!(c.mips(), 4);
    let half = |v: [f32; 3]| v.map(|x| euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(x)));
    let texel = |d: Vec3| {
        let (face, u, v) = cube_face_uv(d);
        let s = 32;
        let (i, j) = ((u * s as f32) as u32, (v * s as f32) as u32);
        c.texel(0, (face as u32 * s * s + j * s + i) as usize)
    };
    // Straight up the capture sees the open sky; toward the panel, the panel alone: exactly
    // their radiance, as stored.
    assert_eq!(texel(Vec3::new(0.0, 1.0, 0.0)), half(UPPER));
    assert_eq!(texel(Vec3::new(0.0, 0.0, -1.0)), half(PANEL));
    // Down, the floor: lit by the sun and the sky, and so brighter than the lower sky.
    let floor = texel(Vec3::new(0.0, -1.0, 0.0));
    assert!(floor[0] > LOWER[0] && floor[0] < 5.0, "{floor:?}");
    // The rough mips blend the panel with the wall around it: dimmer than the panel, brighter
    // than the wall alone would be.
    let rough = c.sample(Vec3::new(0.0, 0.0, -1.0), 3.0);
    assert!(rough[0] < PANEL[0] && rough[0] > 0.2, "{rough:?}");
}

/// Measured 0.00462 and 0.15209 (the worst in the last mips, one block a face); with mode 11
/// alone (LGT-25) they were 0.00533 and 0.16365, before the encoder's two-region modes
/// (LGT-33). The bounds are × 1.3.
const MEAN_BOUND: f64 = 0.006;
const WORST_BOUND: f32 = 0.2;

/// LGT-25: the same bake as BC6H and as halves, every mip: BC6H within the texture cook's
/// encoder's error of the halves.
#[test]
fn half_and_bc6h_bakes_agree() {
    let (scene, settings) = room(32);
    let blocks = bake_reflection_capture(&scene, &settings).unwrap();
    let halves =
        bake_reflection_capture(&scene, &settings.with_encoding(CaptureEncoding::Half)).unwrap();
    assert_eq!(blocks.desc, halves.desc);
    assert!(blocks.to_bytes().len() * 5 < halves.to_bytes().len());
    let (mut sum, mut worst, mut n) = (0.0f64, 0.0f32, 0usize);
    for mip in 0..halves.mips() {
        for (a, b) in halves.level(mip).iter().zip(blocks.level(mip)) {
            for c in 0..3 {
                let e = (a[c] - b[c]).abs() / a[c].max(0.05);
                sum += f64::from(e);
                worst = worst.max(e);
                n += 1;
            }
        }
    }
    let mean = sum / n as f64;
    eprintln!("BC6H bake against halves: mean {mean:.5}, worst {worst:.5} over {n} values");
    assert!(mean < MEAN_BOUND, "{mean}");
    assert!(worst < WORST_BOUND, "{worst}");
}

#[test]
fn bad_capture_settings_are_refused() {
    let (scene, settings) = room(16);
    let bytes = settings.encode();
    assert_eq!(CaptureBakeSettings::decode(&bytes).unwrap(), settings);
    assert!(matches!(
        CaptureBakeSettings::decode(&bytes[..bytes.len() - 1]),
        Err(BakeError::BadSettings(_))
    ));
    let mut encoding = bytes.clone();
    *encoding.last_mut().unwrap() = 2;
    assert!(CaptureBakeSettings::decode(&encoding).is_err());
    let mut odd = settings;
    odd.desc.face_size = 12;
    assert!(bake_reflection_capture(&scene, &odd).is_err());
    let mut none = settings;
    none.samples_per_texel = 0;
    assert!(CaptureBakeSettings::decode(&none.encode()).is_err());
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / l)
}

/// The room's sun keys: its own sun's direction among them, and two others.
fn keys() -> SunKeys {
    SunKeys::new(&[[0.6, 0.6, 0.2], [0.0, 0.8, 0.6], [-0.5, 0.5, 0.7]]).unwrap()
}

/// LGT-31: the capture's own mips are the plain bake's, bit for bit (the path draws the same
/// random numbers), through the cook step on one and four workers, double-cooked; the terms
/// are the room's four sources and the keys; the settings round-trip; and a capture without
/// terms keeps its settings' bytes.
#[test]
fn relightable_bake_keeps_the_plain_bake() {
    let (scene, settings) = room(16);
    let relit = settings.with_relight(keys());
    let plain = bake_reflection_capture(&scene, &settings).unwrap();
    let c = bake_reflection_capture(&scene, &relit).unwrap();
    for mip in 0..plain.mips() {
        assert_eq!(c.bc6h(mip), plain.bc6h(mip), "mip {mip}");
    }
    let terms = c.terms().unwrap();
    assert_eq!(terms.terms.len(), 3 + 3);
    assert_eq!(terms.sun_keys.len(), 3);
    assert_eq!(
        terms.bake_light,
        CaptureLight {
            sun_direction: Some(Vec3::new(0.0, -0.8, -0.6)),
            sun: [5.0; 3],
            sky: UPPER,
            sky_lower: LOWER,
        }
    );
    // The settings' bytes: v3 with keys, v2 (as before) without.
    assert_eq!(CaptureBakeSettings::decode(&relit.encode()).unwrap(), relit);
    assert_eq!(&relit.encode()[4..6], &3u16.to_le_bytes());
    assert_eq!(&settings.encode()[4..6], &2u16.to_le_bytes());

    let dir = scratch("relit");
    let four = runner_at(&dir, 4, 100);
    let cooked = CaptureBaker { runner: &four }.bake(&scene, &relit).unwrap();
    assert_eq!(cooked.verified, Some(true));
    assert_eq!(cooked.bytes, c.to_bytes());
    assert_eq!(cooked.capture, c);
    let one = runner_at(&scratch("relit-one"), 1, 0);
    let single = CaptureBaker { runner: &one }.bake(&scene, &relit).unwrap();
    assert_eq!(single.bytes, cooked.bytes);
    assert_ne!(
        single.key,
        CaptureBaker { runner: &one }.key(&scene, &settings)
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(scratch("relit-one"));
}

/// The largest relative error of `a` against `b` over every texel of every mip (per channel,
/// against `max(b, floor)`), and the mean.
fn compare(a: &ReflectionCapture, b: &ReflectionCapture, floor: f32) -> (f32, f64) {
    let (mut worst, mut sum, mut n) = (0.0f32, 0.0f64, 0usize);
    for mip in 0..b.mips() {
        for (x, y) in a.level(mip).iter().zip(b.level(mip)) {
            for c in 0..3 {
                let e = (x[c] - y[c]).abs() / y[c].max(floor);
                worst = worst.max(e);
                sum += f64::from(e);
                n += 1;
            }
        }
    }
    (worst, sum / n as f64)
}

/// The room baked with terms under its own light, relit to another (the sun on one of the
/// keys, of another colour and strength, another sky above and below), against the room baked
/// directly under that light with the same paths: the same within half rounding, every mip.
#[test]
fn terms_rebuild_the_bake_under_another_light() {
    let (scene, settings) = room(16);
    let halves = settings.with_encoding(CaptureEncoding::Half);
    let c = bake_reflection_capture(&scene, &halves.with_relight(keys())).unwrap();
    let mut other = scene.clone();
    let to_sun = unit([-0.5, 0.5, 0.7]);
    other.sun = Some(BakeSun {
        direction: to_sun,
        illuminance: [9.0, 6.0, 3.0],
    });
    other.sky_upper = [0.9, 0.5, 0.2];
    other.sky_lower = [0.02, 0.03, 0.08];
    let direct = bake_reflection_capture(&other, &halves).unwrap();
    let light = CaptureLight {
        sun_direction: Some(Vec3::new(-to_sun[0], -to_sun[1], -to_sun[2])),
        sun: [9.0, 6.0, 3.0],
        sky: other.sky_upper,
        sky_lower: other.sky_lower,
    };
    let relit = c.relit(&light).unwrap();
    let (worst, mean) = compare(&relit, &direct, 0.05);
    eprintln!("terms relit against the direct bake: worst {worst:.5}, mean {mean:.6}");
    // Each term is stored as halves (a relative step of 1/1024) and the sum is a half again.
    assert!(worst < 0.004, "{worst}");
    assert!(mean < 0.0005, "{mean}");
    // The stale capture, under its bake's light, is far from it.
    let (stale, _) = compare(
        &bake_reflection_capture(&scene, &halves).unwrap(),
        &direct,
        0.05,
    );
    assert!(stale > 0.5, "{stale}");
    // Relit to its own light it is the plain bake within the same rounding.
    let own = c.relit(&c.terms().unwrap().bake_light).unwrap();
    let (worst, _) = compare(
        &own,
        &bake_reflection_capture(&scene, &halves).unwrap(),
        0.05,
    );
    assert!(worst < 0.004, "{worst}");
}

#[test]
fn bad_sun_keys_are_refused() {
    assert!(SunKeys::new(&[[0.0; 3]]).is_err());
    assert!(SunKeys::new(&[[f32::NAN, 1.0, 0.0]]).is_err());
    assert!(SunKeys::new(&[[0.0, 1.0, 0.0]; 14]).is_err());
    assert_eq!(
        SunKeys::new(&[[0.0, 2.0, 0.0]]).unwrap().keys(),
        &[[0.0, 1.0, 0.0]]
    );
    assert!(SunKeys::none().keys().is_empty());
    let (_, settings) = room(16);
    let mut bytes = settings.with_relight(keys()).encode();
    // A zero key in the bytes is refused.
    let at = bytes.len() - 12;
    bytes[at..].fill(0);
    assert!(CaptureBakeSettings::decode(&bytes).is_err());
}
