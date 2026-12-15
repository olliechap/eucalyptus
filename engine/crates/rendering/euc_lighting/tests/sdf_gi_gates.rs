//! The SDF GI gates (LGT-42): the integrated GI (surface cache, radiance cache, screen probes and
//! the resolve) against the path-traced reference at Medium and High, the response to a light
//! switched on and a door opened (`test_gi_response`, the budget row "GI lag after light switch /
//! door open"), and the leaking test (a sealed room beside a sunlit one, thin walls included).
//! LGT-44 adds the white furnace (the energy row) and 300 frames of a static camera (the temporal
//! row), and holds the others to what it reached.
//!
//! The scenes are boxes in the shared rig (`common`), held by the GI caches with fields and
//! cards made as the cook's defaults make them (`common::gi`). The reference is traced once at
//! 65,536 samples a pixel (LGT-47; 4,096 before) and checked in as `tests/goldens/sdf_gi_reference.png` beside the hash of
//! the scene it was traced from: `the_reference_is_the_scene_s` fails when the scene changes
//! without it, and `EUC_LIGHTING_BLESS_REFERENCE=1` traces it again (about half an hour on
//! lavapipe). The engine's own images are goldens too (`EUC_LIGHTING_BLESS=1`), held to FLIP 0.01
//! on the software driver as every lighting golden is. GPU tests return early without an adapter.
//! No game content.

use std::path::{Path, PathBuf};

use euc_lighting::reference::PathTracer;
use euc_lighting::{GiMethod, LightDesc, LightingSettings, LIT_HDR};
use euc_math::Vec3;
use euc_renderer::QualityTier;
use euc_rhi::Device;
use euc_verify::image::{flip, Image, DEFAULT_PPD};

mod common;

use common::gi::*;
use common::*;

/// Wall thickness of the window room.
const WALL: f32 = 0.2;
/// Samples a pixel of the checked-in reference, and its seed. LGT-47 traced it again at 16
/// times LGT-42's 4,096: two traces of the room with different seeds differ by FLIP 0.023 at
/// 4,096 samples, 0.014 at 16,384, 0.011 at 32,768 and 0.0093 at 65,536 (measured: seed 8
/// against this reference), so the reference's own noise is about a fifth of High's 0.05 rather
/// than half.
const GI_REF_SPP: u32 = 65_536;
const GI_REF_SEED: u32 = 7;
/// Linear radiance to the goldens' 8 bits: the sunlit floor patch, about 4,000 nits, is white.
const GI_EXPOSURE: f32 = 1.0 / 4000.0;
const REFERENCE: &str = "sdf_gi_reference";
const BLESS_ENV: &str = "EUC_LIGHTING_BLESS";
const BLESS_REFERENCE_ENV: &str = "EUC_LIGHTING_BLESS_REFERENCE";

fn grey(base: f32) -> Surface {
    Surface::new(base, 1.0, 0.0)
}

fn block(centre: [f32; 3], size: [f32; 3], surface: Surface) -> Block {
    Block {
        centre: Vec3::new(centre[0], centre[1], centre[2]),
        size: Vec3::new(size[0], size[1], size[2]),
        surface,
    }
}

fn setup(blocks: Vec<Block>, sun: Option<LightDesc>, sky: f32, eye: Vec3, target: Vec3) -> Setup {
    Setup {
        blocks,
        sun,
        lamp: None,
        sky,
        eye,
        target,
        fov: 1.2,
        probes: None,
        tilted_floor: None,
        areas: Vec::new(),
        emitters: Vec::new(),
    }
}

/// The sun `elevation_deg` up, from azimuth `azimuth_deg` about +y (0 is +x).
fn sun(elevation_deg: f32, azimuth_deg: f32, lux: f32) -> LightDesc {
    let (e, a) = (elevation_deg.to_radians(), azimuth_deg.to_radians());
    let to_sun = Vec3::new(e.cos() * a.cos(), e.sin(), e.cos() * a.sin());
    LightDesc::directional(to_sun * -1.0, lux)
}

/// Index of the window room's door: the block that closes its window.
const DOOR: usize = 10;

/// A 6 m room, 3 m high, on a ground that runs outside, with a 2 m × 1 m window in its +x wall
/// that the sun (30° up) shines through onto the floor, and a box on the floor. With `door`
/// the window is closed by one more block (index [`DOOR`]). Almost all the light inside is
/// indirect, and the sky and the sunlit ground outside are off screen.
fn window_room(door: bool) -> Setup {
    let s = grey(0.5);
    let half = 3.0 + WALL * 0.5;
    let len = 6.0 + 2.0 * WALL;
    let mut blocks = vec![
        block([0.0, -0.5, 0.0], [16.0, 1.0, 16.0], s),
        block([0.0, 3.0 + WALL * 0.5, 0.0], [len, WALL, len], s),
        block([0.0, 1.5, -half], [len, 3.0, WALL], s),
        block([0.0, 1.5, half], [len, 3.0, WALL], s),
        block([-half, 1.5, 0.0], [WALL, 3.0, 6.0], s),
        // The +x wall around the window, z in -1..1, y in 1..2.
        block([half, 0.5, 0.0], [WALL, 1.0, 6.0], s),
        block([half, 2.5, 0.0], [WALL, 1.0, 6.0], s),
        block([half, 1.5, -2.0], [WALL, 1.0, 2.0], s),
        block([half, 1.5, 2.0], [WALL, 1.0, 2.0], s),
        Block::on_ground(-1.2, -1.0, Vec3::new(1.0, 1.2, 1.0), grey(0.7)),
    ];
    if door {
        blocks.push(block([half, 1.5, 0.0], [WALL, 1.0, 2.0], s));
    }
    setup(
        blocks,
        Some(sun(30.0, 10.0, 50_000.0)),
        3000.0,
        Vec3::new(-2.4, 1.7, 2.6),
        Vec3::new(1.0, 0.6, -1.2),
    )
}

fn tier(t: QualityTier) -> LightingSettings {
    let s = LightingSettings::for_tier(t);
    assert_eq!(s.gi_method, GiMethod::Sdf, "{t:?}");
    s
}

/// A rig of `setup` under `settings` at `size`, every block held by the GI caches.
fn gi_rig(setup: &Setup, settings: LightingSettings, size: u32) -> Option<Rig> {
    let rig = Rig::new(setup, settings, size, None)?;
    add_gi(&rig.lighting, setup);
    Some(rig)
}

/// Renders `frames` frames and averages the lit HDR of the last `averaged`.
fn shoot_lit(rig: &mut Rig, frames: u32, averaged: u32) -> Vec<[f32; 3]> {
    let pixels = (rig.view.width * rig.view.height) as usize;
    let mut hdr = vec![[0.0f32; 3]; pixels];
    for frame in 0..frames {
        rig.render();
        if frame + averaged >= frames {
            let lit = rig.read(LIT_HDR).expect("lit HDR");
            for (sum, c) in hdr.iter_mut().zip(&lit) {
                for k in 0..3 {
                    sum[k] += c[k] / averaged as f32;
                }
            }
        }
    }
    hdr
}

/// 2 × 2 box filter of a square image.
fn half(px: &[[f32; 3]], size: u32) -> Vec<[f32; 3]> {
    let s = size / 2;
    let at = |x: u32, y: u32| px[(y * size + x) as usize];
    (0..s * s)
        .map(|i| {
            let (x, y) = (i % s, i / s);
            let mut sum = [0.0; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let c = at(2 * x + dx, 2 * y + dy);
                for k in 0..3 {
                    sum[k] += c[k] * 0.25;
                }
            }
            sum
        })
        .collect()
}

// ----- the reference and the goldens -----

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

/// FNV-1a over what the reference is traced from.
fn scene_hash(setup: &Setup) -> String {
    let text = format!(
        "{:?}|{:?}|{GOLDEN}|{GI_REF_SPP}|{GI_REF_SEED}|{GI_EXPOSURE}",
        setup.reference(),
        setup.camera(GOLDEN)
    );
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in text.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn reference_paths() -> (PathBuf, PathBuf) {
    (
        goldens().join(format!("{REFERENCE}.png")),
        goldens().join(format!("{REFERENCE}.hash")),
    )
}

/// The checked-in reference of the window room, traced again first under
/// `EUC_LIGHTING_BLESS_REFERENCE`.
fn reference_image(device: &Device) -> Image {
    let setup = window_room(false);
    let (png, hash) = reference_paths();
    if std::env::var_os(BLESS_REFERENCE_ENV).is_some() {
        let traced = PathTracer::new(device, &setup.reference())
            .expect("tracer")
            .render(&setup.camera(GOLDEN), GI_REF_SPP, GI_REF_SEED)
            .expect("trace");
        to_image(&traced.pixels, GOLDEN, GI_EXPOSURE)
            .save_png(&png)
            .expect("save");
        std::fs::write(&hash, format!("{}\n", scene_hash(&setup))).expect("hash");
        eprintln!("{REFERENCE}: wrote {}", png.display());
    }
    Image::load_png(&png).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; trace it with {BLESS_REFERENCE_ENV}=1",
            png.display()
        )
    })
}

/// The engine's image against its own last approved one (FLIP mean 0.01, the module spec's
/// regression row), on the software driver only.
fn against_golden(device: &Device, name: &str, image: &Image) {
    if !device.info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let path = goldens().join(format!("{name}.png"));
    if std::env::var_os(BLESS_ENV).is_some() {
        image.save_png(&path).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = Image::load_png(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with {BLESS_ENV}=1", path.display()));
    let result = flip(&golden, image, DEFAULT_PPD, &[]).expect("flip");
    eprintln!("{name}: FLIP {:.5} against its golden", result.mean);
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}

/// `setup` under `settings` at [`RENDER`] for [`FRAMES`] frames, the last [`AVERAGED`]
/// averaged and box-filtered to [`GOLDEN`].
fn golden_shot(setup: &Setup, settings: LightingSettings, gi: bool) -> Option<Vec<[f32; 3]>> {
    let mut rig = Rig::new(setup, settings, RENDER, None)?;
    if gi {
        add_gi(&rig.lighting, setup);
    }
    let lit = shoot_lit(&mut rig, FRAMES, AVERAGED);
    assert!(rig.r.device().take_validation_errors().is_empty());
    if gi {
        assert_eq!(rig.lighting.sdf_gi_views(), 1);
    }
    Some(half(&lit, RENDER))
}

/// Linear green means of the pixels neither image clips, the reference's decoded from its 8 bits.
fn means(reference: &Image, test: &[[f32; 3]]) -> (f32, f32) {
    let decode = |s: u8| {
        let c = s as f32 / 255.0;
        let l = if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        };
        l / GI_EXPOSURE
    };
    let (mut r, mut t, mut n) = (0.0f64, 0.0f64, 0usize);
    for (p, c) in reference.rgba.chunks(4).zip(test) {
        if p[1] == 255 || c[1] * GI_EXPOSURE >= 1.0 {
            continue;
        }
        r += f64::from(decode(p[1]));
        t += f64::from(c[1]);
        n += 1;
    }
    ((r / n as f64) as f32, (t / n as f64) as f32)
}

// ----- the goldens -----

#[test]
fn the_reference_is_the_scene_s() {
    let (_, hash) = reference_paths();
    let stored = std::fs::read_to_string(&hash).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; trace it with {BLESS_REFERENCE_ENV}=1",
            hash.display()
        )
    });
    assert_eq!(
        stored.trim(),
        scene_hash(&window_room(false)),
        "the window room changed since its reference was traced: trace it again with \
         {BLESS_REFERENCE_ENV}=1"
    );
}

#[test]
fn medium_and_high_match_the_path_traced_reference() {
    // Medium at the module spec's ceiling, 0.10 (measured on lavapipe 0.0739; LGT-44 0.0950).
    // High over its ceiling, 0.05, by POST-03's rule: the measured FLIP times 1.3, rounded up to
    // three decimals (measured 0.0697 against the 65,536-sample reference; Still open in
    // LGT-47). LGT-51's change test measures 0.0704 (High) and 0.0746 (Medium), under both. LGT-44's bound was 0.105, LGT-42's 0.196.
    let cases = [
        ("sdf_gi_medium", QualityTier::Medium, 0.100f32),
        ("sdf_gi_high", QualityTier::High, 0.091f32),
    ];
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let reference = reference_image(&device);
    let setup = window_room(false);
    // Screen-space GI, the method SDF GI replaces, for scale.
    let mut screen = tier(QualityTier::High);
    screen.gi_method = GiMethod::Screen;
    screen.surface_cache = false;
    let ssgi = golden_shot(&setup, screen, false).expect("device");
    let ssgi_flip = flip(
        &reference,
        &to_image(&ssgi, GOLDEN, GI_EXPOSURE),
        DEFAULT_PPD,
        &[],
    )
    .expect("flip")
    .mean;
    for (name, t, bound) in cases {
        let lit = golden_shot(&setup, tier(t), true).expect("device");
        let image = to_image(&lit, GOLDEN, GI_EXPOSURE);
        let result = flip(&reference, &image, DEFAULT_PPD, &[]).expect("flip");
        let (want, got) = means(&reference, &lit);
        eprintln!(
            "{name}: FLIP {:.4} (p99 {:.3}) against the reference, screen-space GI \
             {ssgi_flip:.4}; mean luminance {got:.1} against {want:.1}",
            result.mean, result.p99
        );
        assert!(result.mean <= bound, "{name}: FLIP {}", result.mean);
        // Far closer than the screen-space GI it replaces, and within 8% of the reference's
        // light (measured 4.6% under at Medium, 0.9% over at High; LGT-42 held it to 20%).
        assert!(
            result.mean <= 0.5 * ssgi_flip,
            "{name}: {} {ssgi_flip}",
            result.mean
        );
        assert!(
            (got - want).abs() <= 0.08 * want,
            "{name}: {got} against {want}"
        );
        against_golden(&device, name, &image);
    }
}

// ----- the response -----

/// The screen probes' mean irradiance over the view: the GI's indirect light.
fn indirect(rig: &Rig) -> f32 {
    mean_green(
        &rig.lighting
            .read_screen_probes(rig.r.device())
            .expect("probes"),
    )
}

fn mean_green(v: &[[f32; 4]]) -> f32 {
    v.iter().map(|c| c[1]).sum::<f32>() / v.len().max(1) as f32
}

/// Frames after `change` until the indirect light first reaches 90% of the way from its value
/// before to the one it converges to (the mean of frames 25 to 32 after), and the curve.
fn response(rig: &mut Rig, change: impl FnOnce(&mut Rig)) -> (u32, Vec<f32>) {
    for _ in 0..24 {
        rig.render();
    }
    let before = indirect(rig);
    change(rig);
    let mut curve = Vec::new();
    for _ in 0..32 {
        rig.render();
        curve.push(indirect(rig));
    }
    let after = curve[24..].iter().sum::<f32>() / 8.0;
    let frames = curve
        .iter()
        .position(|v| (v - before) / (after - before) >= 0.9)
        .map_or(u32::MAX, |i| i as u32 + 1);
    let mut out = vec![before];
    out.extend(curve.iter().map(|v| (v - before) / (after - before)));
    (frames, out)
}

#[test]
fn test_gi_response() {
    for t in [QualityTier::Medium, QualityTier::High] {
        // A door opened: the window's block goes, and the sun comes in.
        let setup = window_room(true);
        let Some(mut rig) = gi_rig(&setup, tier(t), 128) else {
            return;
        };
        let (door, curve) = response(&mut rig, |rig| {
            let id = rig.instances[DOOR];
            rig.r.scene_mut().despawn(id);
            rig.lighting.remove_gi_instance(gi_key(DOOR));
        });
        eprintln!("{t:?} door: {door} frames to 90%; {curve:.2?}");
        // A light switched on: a lamp in the closed room.
        let mut rig = gi_rig(&window_room(true), tier(t), 128).expect("device");
        let (lamp, curve) = response(&mut rig, |rig| {
            let lamp = LightDesc::point(at(Vec3::new(0.0, 2.5, 0.0)), 20_000.0, 20.0);
            rig.lighting.set_light(2, lamp);
        });
        eprintln!("{t:?} lamp: {lamp} frames to 90%; {curve:.2?}");
        assert!(rig.r.device().take_validation_errors().is_empty());
        // The budget row's target, 4 frames, for the door; the lamp at what is reached, under
        // the hard limit of 8 (Still open in LGT-46: a bounce a frame through the lit image).
        // Measured on lavapipe: door 4 and 4 frames, lamp 5 and 6 at Medium and High. LGT-42
        // held both to 8.
        for (name, frames, bound) in [("door", door, 4), ("lamp", lamp, 6)] {
            assert!(
                frames <= bound,
                "{t:?} {name}: {frames} frames, at most {bound}"
            );
        }
    }
}

// ----- leaking -----

/// A sunlit room with no roof (x below 0) beside a sealed one (x above 0), the wall between
/// them `thickness` thick, the sun at noon. The camera is in the sealed room, looking at the
/// wall and the floor beside it.
fn two_rooms(thickness: f32) -> Setup {
    let s = grey(0.5);
    let t = 0.4f32;
    let mut blocks = vec![
        block([0.0, -0.5, 0.0], [20.0, 1.0, 20.0], s),
        // The wall between them.
        block([0.0, 1.5, 0.0], [thickness, 3.0, 6.0 + 2.0 * t], s),
    ];
    for side in [-1.0f32, 1.0] {
        let x = side * (3.0 + thickness * 0.25);
        let w = 6.0 - thickness * 0.5;
        // Each room's two side walls and its end wall.
        for z in [-1.0f32, 1.0] {
            blocks.push(block([x, 1.5, z * (3.0 + t * 0.5)], [w, 3.0, t], s));
        }
        blocks.push(block(
            [side * (6.0 + t * 0.5), 1.5, 0.0],
            [t, 3.0, 6.0 + 2.0 * t],
            s,
        ));
    }
    // The sealed room's roof.
    let x0 = -thickness * 0.5;
    let x1 = 6.0 + t;
    blocks.push(block(
        [(x0 + x1) * 0.5, 3.0 + t * 0.5, 0.0],
        [x1 - x0, t, 6.0 + 2.0 * t],
        s,
    ));
    setup(
        blocks,
        Some(sun(80.0, 180.0, 50_000.0)),
        3000.0,
        Vec3::new(4.5, 1.6, 2.4),
        Vec3::new(0.4, 0.4, -1.0),
    )
}

/// The luminance of the sunlit room's floor away from its walls: what the sealed room is held to
/// a share of.
fn exterior_luminance(setup: &Setup) -> f32 {
    let sun = setup.sun.expect("sun");
    let e = sun.intensity * (-sun.direction.y);
    stored(0.5) / std::f32::consts::PI * (e + std::f32::consts::PI * setup.sky)
}

#[test]
fn the_sealed_room_stays_dark() {
    // The module spec's row: luminance in sealed rooms with the sun at noon at most 0.5% of the
    // exterior's, over the view; and no 8 × 8 block over 0.17% (the worst measured, 0.127% at
    // High beside the 10 cm wall, times 1.3; LGT-42's bound was 1.3%, before LGT-46 mirrored the
    // probes' back texels, which had carried light from beyond the 40 cm wall's top into a block
    // at 1.16%). Walls 40 cm, 12.5 cm (one voxel of a cooked 6 m wall's field) and 10 cm (the
    // spec's minimum for generated walls, under a voxel). Measured on lavapipe: means 0.006% at
    // Medium, 0% to 0.023% at High.
    for t in [QualityTier::Medium, QualityTier::High] {
        for thickness in [0.4f32, 0.125, 0.1] {
            let setup = two_rooms(thickness);
            let Some(mut rig) = gi_rig(&setup, tier(t), 128) else {
                return;
            };
            let lit = shoot_lit(&mut rig, 32, 4);
            assert!(rig.r.device().take_validation_errors().is_empty());
            assert_eq!(rig.lighting.sdf_gi_views(), 1);
            let exterior = exterior_luminance(&setup);
            let mean = lit.iter().map(|c| c[1]).sum::<f32>() / lit.len() as f32;
            // The brightest 8 × 8 block: where a leak would show.
            let mut blocks = vec![0.0f32; 256];
            for (i, c) in lit.iter().enumerate() {
                let (x, y) = (i % 128, i / 128);
                blocks[(y / 8) * 16 + x / 8] += c[1] / 64.0;
            }
            let worst = blocks.iter().copied().fold(0.0, f32::max);
            eprintln!(
                "{t:?}, {thickness} m: mean {mean:.2} nits ({:.3}%), brightest block {worst:.2} \
                 ({:.3}%), exterior {exterior:.0}",
                100.0 * mean / exterior,
                100.0 * worst / exterior
            );
            assert!(mean <= 0.005 * exterior, "{t:?} {thickness}: {mean}");
            assert!(worst <= 0.0017 * exterior, "{t:?} {thickness}: {worst}");
        }
    }
}

// ----- energy -----

/// A closed 6 m room whose every surface emits `emission` nits and has base colour `base`,
/// fully rough: the white furnace of the module spec's energy row. The camera looks into a
/// corner, so walls, floor and ceiling are all in view.
fn furnace(base: f32, emission: f32) -> Setup {
    let mut s = grey(base);
    s.emissive = [emission; 3];
    let t = 0.4f32;
    let half = 3.0 + t * 0.5;
    let len = 6.0 + 2.0 * t;
    setup(
        vec![
            block([0.0, -t * 0.5, 0.0], [len, t, len], s),
            block([0.0, 3.0 + t * 0.5, 0.0], [len, t, len], s),
            block([0.0, 1.5, -half], [len, 3.0, t], s),
            block([0.0, 1.5, half], [len, 3.0, t], s),
            block([-half, 1.5, 0.0], [t, 3.0, 6.0], s),
            block([half, 1.5, 0.0], [t, 3.0, 6.0], s),
        ],
        None,
        0.0,
        Vec3::new(-2.0, 1.2, 2.0),
        Vec3::new(1.5, 1.6, -1.5),
    )
}

#[test]
fn the_white_furnace_keeps_its_energy() {
    // In a closed room where every surface emits E and reflects a share ρ of what reaches it
    // under diffuse light, the radiance arriving everywhere is E / (1 − ρ); the GI's gathered
    // irradiance over π is held to it within the module spec's 2%. ρ is the cards' albedo as the
    // atlas stores it (`card_albedo`, the engine BRDF's reflectance under diffuse light, eight
    // bits).
    let (base, emission) = (0.5f32, 100.0f32);
    let setup = furnace(base, emission);
    let rho = (euc_lighting::card_albedo([stored(base); 3], 1.0, 0.0)[1] * 255.0).round() / 255.0;
    let expected = emission / (1.0 - rho);
    for t in [QualityTier::Medium, QualityTier::High] {
        let Some(mut rig) = gi_rig(&setup, tier(t), 128) else {
            return;
        };
        for _ in 0..64 {
            rig.render();
        }
        assert!(rig.r.device().take_validation_errors().is_empty());
        let probes = rig
            .lighting
            .read_screen_probes(rig.r.device())
            .expect("probes");
        let served: Vec<f32> = probes
            .iter()
            .filter(|c| c[3] > 0.0)
            .map(|c| c[1] / std::f32::consts::PI)
            .collect();
        assert!(
            served.len() * 10 >= probes.len() * 9,
            "{t:?}: {}",
            served.len()
        );
        let mean = served.iter().sum::<f32>() / served.len() as f32;
        let error = mean / expected - 1.0;
        eprintln!(
            "{t:?}: gathered radiance {mean:.1} nits against {expected:.1} ({:+.2}%)",
            100.0 * error
        );
        assert!(error.abs() <= 0.02, "{t:?}: {mean} against {expected}");
    }
}

// ----- temporal stability -----

/// The lit image's per-pixel steadiness over `frames` frames after `warm`: the mean over
/// pixels of σ / μ, the share of pixels whose relative variance σ² / μ² is at most 1% (the
/// module spec's row read literally), and the view's mean luminance's frame-to-frame σ / μ.
fn stability(rig: &mut Rig, warm: u32, frames: u32) -> (f32, f32, f32) {
    for _ in 0..warm {
        rig.render();
    }
    let n = (rig.view.width * rig.view.height) as usize;
    let (mut sum, mut sum2) = (vec![0.0f64; n], vec![0.0f64; n]);
    let mut means = Vec::new();
    for _ in 0..frames {
        rig.render();
        let lit = rig.read(LIT_HDR).expect("lit HDR");
        let mut m = 0.0f64;
        for (i, c) in lit.iter().enumerate() {
            let l = f64::from(c[1]);
            sum[i] += l;
            sum2[i] += l * l;
            m += l;
        }
        means.push(m / n as f64);
    }
    let f = f64::from(frames);
    let (mut cv, mut steady) = (0.0f64, 0.0f64);
    let mut counted = 0usize;
    for i in 0..n {
        let mu = sum[i] / f;
        if mu <= 1e-3 {
            continue;
        }
        let var = (sum2[i] / f - mu * mu).max(0.0);
        cv += var.sqrt() / mu;
        if var <= 0.01 * mu * mu {
            steady += 1.0;
        }
        counted += 1;
    }
    let mm = means.iter().sum::<f64>() / f;
    let mv = means.iter().map(|m| (m - mm) * (m - mm)).sum::<f64>() / f;
    let c = counted.max(1) as f64;
    (
        (cv / c) as f32,
        (steady / c) as f32,
        (mv.sqrt() / mm) as f32,
    )
}

#[test]
fn the_gi_is_stable_over_300_frames() {
    // The module spec's temporal row: a static camera for 300 frames after convergence, each
    // pixel's luminance steady. Lighting tests run without TAA or post, so this is the lit HDR
    // straight from the resolve.
    for t in [QualityTier::Medium, QualityTier::High] {
        let Some(mut rig) = gi_rig(&window_room(false), tier(t), 128) else {
            return;
        };
        let (pixel, steady, view) = stability(&mut rig, 32, 300);
        assert!(rig.r.device().take_validation_errors().is_empty());
        eprintln!(
            "{t:?}: per-pixel σ/μ {:.2}% (mean over pixels), {:.1}% of pixels with σ²/μ² at most \
             1%, the view's mean σ/μ {:.2}%",
            100.0 * pixel,
            100.0 * steady,
            100.0 * view
        );
        // Bounds by POST-03's rule, the measured values times 1.3 (LGT-51: Medium 6.82% and
        // 0.89%, High 6.31% and 0.86% on lavapipe; LGT-46's were 8.39% and 1.17%, 7.75% and
        // 1.10%). The module spec's row, read as batch 52's ruling reads it (σ²/μ² a pixel,
        // before TAA), holds for 77.1% (Medium) and 76.6% (High) of pixels against its 99%
        // (LGT-46: 58.2% and 58.9%), held here at 70%; the rest is probe ray noise where a tile's
        // probe moves between surfaces (Still open in LGT-51).
        let bound = match t {
            QualityTier::Medium => 0.089,
            _ => 0.083,
        };
        assert!(steady >= 0.70, "{t:?}: {steady} of pixels steady");
        assert!(pixel <= bound, "{t:?}: per-pixel σ/μ {pixel}");
        assert!(view <= 0.012, "{t:?}: the view's σ/μ {view}");
    }
}
