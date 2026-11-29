//! LGT-31's golden: a baked capture with light terms relit on the GPU when the sun and the sky
//! change. A courtyard (a floor, three walls, a roof over half of it and a pillar, so the sunlit
//! patches move with the sun) is baked by the CPU tracer with sun keys every 20° of elevation
//! under one light; the lighting feature is then told of another light: another sky above and
//! below, and a sun of another colour and strength, on a key or between two. The slot it relits
//! is held to the CPU twin (`ReflectionCapture::relit`), and the reference is the capture baked
//! directly under the new light with the same paths: the slot against it, and the rendered image
//! of a glossy floor reflecting it against the image with that bake (FLIP). Relighting off, the
//! slot holds the bake's own mips and the image is the plain capture's, bit for bit. Every test
//! returns early when there is no adapter.

use std::sync::Arc;

use euc_asset_format::bc6h_decode_block;
use euc_asset_pipeline::{bc6h_encode_block, bc6h_encode_block_mode11};
use euc_lighting::captures::{block_texels, CaptureBox, CaptureDesc};
use euc_lighting::{
    AoMethod, CaptureEncoding, CaptureId, CaptureLight, GiMethod, LightDesc, LightingFeature,
    LightingHandle, LightingSettings, ReflectionCapture, ReflectionMethod, SkyLight, LIT_HDR,
};
use euc_lighting_bake::{
    bake_reflection_capture, BakeMaterial, BakeScene, BakeSun, CaptureBakeSettings, SunKeys,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, QualityTier, Renderer, RendererDesc, View,
    ViewId,
};
use euc_rhi::{f16_to_f32, f32_to_f16, Device};
use euc_verify::image::{flip, Image, DEFAULT_PPD};

const SIZE: u32 = 128;
const FACE: u32 = 32;
const ID: CaptureId = CaptureId(1);

/// The bake's light: the sun at 55° (a key), white, and a blue sky.
const BAKE_SUN_DEG: f32 = 55.0;
const BAKE_SUN: [f32; 3] = [8.0; 3];
const BAKE_SKY: [f32; 3] = [0.6, 0.7, 1.0];
const BAKE_GROUND: [f32; 3] = [0.2, 0.18, 0.15];

/// The new light: a lower, warmer, brighter sun and an evening sky.
const SUN_COLOUR: [f32; 3] = [1.0, 0.8, 0.6];
const SUN_LUX: f32 = 12.0;
const SKY: [f32; 3] = [0.9, 0.6, 0.4];
const GROUND: [f32; 3] = [0.1, 0.08, 0.05];

/// Unit direction toward a sun at `deg` of elevation, from the courtyard's open side.
fn to_sun(deg: f32) -> [f32; 3] {
    let e = deg.to_radians();
    [e.cos() * 0.6, e.sin(), e.cos() * 0.8]
}

/// Sun keys every 20° of elevation, from 15° to 75°.
fn keys() -> SunKeys {
    SunKeys::new(&[to_sun(15.0), to_sun(35.0), to_sun(55.0), to_sun(75.0)]).unwrap()
}

/// The courtyard under the sun at `sun_deg` with `sun` lux and the `sky` above and `ground`
/// below the horizon.
fn courtyard(sun_deg: f32, sun: [f32; 3], sky: [f32; 3], ground: [f32; 3]) -> BakeScene {
    let mut scene = BakeScene::new(WorldPos::ORIGIN).with_sky(sky);
    scene.sky_lower = ground;
    scene.sun = Some(BakeSun {
        direction: to_sun(sun_deg),
        illuminance: sun,
    });
    let floor = scene.material(BakeMaterial::diffuse([0.5; 3]));
    let wall = scene.material(BakeMaterial::diffuse([0.7, 0.6, 0.5]).solid());
    let pillar = scene.material(BakeMaterial::diffuse([0.3, 0.5, 0.7]).solid());
    scene.quad(
        [
            [-6.0, 0.0, -6.0],
            [-6.0, 0.0, 6.0],
            [6.0, 0.0, 6.0],
            [6.0, 0.0, -6.0],
        ],
        floor,
    );
    scene.cuboid([-6.5, 0.0, -6.0], [-6.0, 5.0, 6.0], wall);
    scene.cuboid([6.0, 0.0, -6.0], [6.5, 5.0, 6.0], wall);
    scene.cuboid([-6.5, 0.0, -6.5], [6.5, 5.0, -6.0], wall);
    scene.cuboid([-6.5, 5.0, -6.5], [6.5, 5.3, -1.0], wall);
    scene.cuboid([1.0, 0.0, 1.0], [2.0, 3.0, 2.0], pillar);
    scene
}

/// The capture 1.5 m above the floor; its box from 1 m under the floor (so the floor is inside
/// it, past the blend margin) to the walls' tops.
fn desc() -> CaptureDesc {
    CaptureDesc::new(
        WorldPos(DVec3::new(0.0, 1.5, 0.0)),
        CaptureBox::axis_aligned(
            WorldPos(DVec3::new(0.0, 2.0, 0.0)),
            Vec3::new(6.0, 3.0, 6.0),
        ),
    )
    .with_face_size(FACE)
    .with_blend(0.5)
}

fn bake_settings(encoding: CaptureEncoding) -> CaptureBakeSettings {
    CaptureBakeSettings::new(desc())
        .with_samples(16)
        .with_encoding(encoding)
}

/// The courtyard baked with terms under the bake's light.
fn relightable(encoding: CaptureEncoding) -> ReflectionCapture {
    let scene = courtyard(BAKE_SUN_DEG, BAKE_SUN, BAKE_SKY, BAKE_GROUND);
    bake_reflection_capture(&scene, &bake_settings(encoding).with_relight(keys())).unwrap()
}

/// The new sun at `deg` as a lighting directional light: its colour is scaled to luminance 1,
/// so its illuminance is the colour times the lux.
fn sun_light(deg: f32) -> LightDesc {
    let s = to_sun(deg);
    LightDesc::directional(Vec3::new(-s[0], -s[1], -s[2]), SUN_LUX).with_color(SUN_COLOUR)
}

/// The new sun's illuminance per channel, as the lighting feature sees it.
fn sun_rgb() -> [f32; 3] {
    let d = sun_light(45.0);
    d.color.map(|c| c * d.intensity)
}

/// The courtyard baked directly under the new light with the sun at `deg`: the reference.
fn direct(deg: f32) -> ReflectionCapture {
    let scene = courtyard(deg, sun_rgb(), SKY, GROUND);
    bake_reflection_capture(&scene, &bake_settings(CaptureEncoding::Half)).unwrap()
}

/// The new light with the sun at `deg`, as the lighting feature describes it.
fn light(deg: f32) -> CaptureLight {
    CaptureLight {
        sun_direction: Some(sun_light(deg).direction),
        sun: sun_rgb(),
        sky: SKY,
        sky_lower: GROUND,
    }
}

fn settings(relit: bool) -> LightingSettings {
    LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        reflections: ReflectionMethod::Probes,
        contact_shadows: false,
        volume: false,
        relit_captures: relit,
        ..LightingSettings::for_tier(QualityTier::High)
    }
}

/// A glossy metal floor over the courtyard's, seen from inside it, lit by the new light with
/// the sun at `deg`, reading `capture`.
struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    view: View,
}

impl Rig {
    fn new(
        deg: f32,
        relit: bool,
        capture: Option<ReflectionCapture>,
        compressed: bool,
    ) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).unwrap();
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).unwrap();
        lighting.request_capture(&[LIT_HDR]);
        let mut s = settings(relit);
        s.capture_bc6h = compressed;
        lighting.set_settings(s);
        lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: SKY,
            lower_hemisphere_color: GROUND,
        });
        lighting.set_light(1, sun_light(deg));
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let cube = r.scene_mut().meshes_mut().single(mesh).unwrap();
        let scene = r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [0.9, 0.9, 0.9, 1.0],
            roughness: 0.2,
            metallic: 1.0,
            ..MaterialParams::default()
        });
        let mut floor = InstanceDesc::new(cube, WorldPos(DVec3::new(0.0, -0.5, 0.0)));
        floor.scale = Vec3::new(12.0, 1.0, 12.0);
        floor.material = material;
        scene.spawn(floor).unwrap();
        if let Some(c) = capture {
            lighting
                .set_reflection_capture(ID, Some(Arc::new(c)))
                .unwrap();
        }
        let view = View::perspective(
            ViewId(0),
            WorldPos(DVec3::new(0.0, 2.0, 5.0)),
            1.1,
            SIZE,
            SIZE,
        )
        .looking_at(WorldPos(DVec3::new(0.0, 0.0, -2.0)));
        Some(Self { r, lighting, view })
    }

    /// Renders `frames` frames and reads back the last one's lit HDR.
    fn shoot(&mut self, frames: u32) -> Vec<[f32; 3]> {
        for _ in 0..frames {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&self.view),
                    time: 0.0,
                })
                .unwrap();
        }
        assert!(self.r.device().take_validation_errors().is_empty());
        self.lighting
            .read_capture(self.r.device(), self.view.id, LIT_HDR)
            .unwrap()
            .to_f32()
            .unwrap()
            .iter()
            .map(|c| [c[0], c[1], c[2]])
            .collect()
    }

    fn slot(&self) -> ReflectionCapture {
        self.lighting
            .read_reflection_capture(self.r.device(), ID)
            .unwrap()
    }
}

/// The largest and mean error of `a` against `b`, per channel relative to `max(b, floor)`,
/// over every texel of every mip.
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

/// Linear radiance times `exposure`, sRGB-encoded into 8 bits.
fn to_image(linear: &[[f32; 3]], exposure: f32) -> Image {
    let encode = |c: f32| {
        let c = (c * exposure).clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    let rgba = linear
        .iter()
        .flat_map(|c| [encode(c[0]), encode(c[1]), encode(c[2]), 255])
        .collect();
    Image::new(SIZE, SIZE, rgba).unwrap()
}

/// An exposure that puts the image's mean luminance at 0.18.
fn exposure(linear: &[[f32; 3]]) -> f32 {
    let mean = linear
        .iter()
        .map(|c| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2])
        .sum::<f32>()
        / linear.len() as f32;
    0.18 / mean.max(1e-6)
}

fn flip_of(reference: &[[f32; 3]], test: &[[f32; 3]], exposure: f32) -> f32 {
    flip(
        &to_image(reference, exposure),
        &to_image(test, exposure),
        DEFAULT_PPD,
        &[],
    )
    .unwrap()
    .mean
}

/// The relit slot is `relit`'s: halves within a half step of the twin; BC6H blocks against
/// the texture cook's encoder of the twin's halves, the share bit for bit stated, and the slot
/// within the encoder's error of the twin.
#[test]
fn relit_slot_matches_the_cpu_relight() {
    let deg = 45.0;
    // Halves.
    let c = relightable(CaptureEncoding::Half);
    let Some(mut rig) = Rig::new(deg, true, Some(c.clone()), true) else {
        return;
    };
    rig.shoot(3);
    assert_eq!(rig.lighting.view_captures(rig.view.id), [ID]);
    let slot = rig.slot();
    assert_eq!(slot.encoding(), CaptureEncoding::Half);
    let twin = c.relit(&light(deg)).unwrap();
    let mut off = 0usize;
    let mut total = 0usize;
    for mip in 0..c.mips() {
        for (a, b) in slot.level(mip).iter().zip(twin.level(mip)) {
            for ch in 0..3 {
                total += 1;
                // One half step: 2^-10 relative, and the smallest normal half.
                if (a[ch] - b[ch]).abs() > b[ch].abs() / 1024.0 + 6.2e-5 {
                    off += 1;
                }
            }
        }
    }
    eprintln!("halves: {off} of {total} values more than a half step from the twin");
    assert_eq!(off, 0);

    // BC6H: terms and slot compressed.
    let c = relightable(CaptureEncoding::Bc6h);
    let mut rig = Rig::new(deg, true, Some(c.clone()), true).unwrap();
    rig.shoot(3);
    let slot = rig.slot();
    let device_bc = rig.r.device().caps().texture_compression_bc;
    if !device_bc {
        assert_eq!(slot.encoding(), CaptureEncoding::Half);
        return;
    }
    assert_eq!(slot.encoding(), CaptureEncoding::Bc6h);
    let twin = c.relit(&light(deg)).unwrap();
    let two_region = settings(true).capture_bc6h_two_region;
    let (mut same, mut blocks) = (0usize, 0usize);
    let mut cpu = Vec::new();
    for mip in 0..c.mips() {
        let size = FACE >> mip;
        let level = twin.level(mip);
        let got = slot.bc6h(mip).unwrap();
        let mut encoded = Vec::with_capacity(got.len());
        for (b, bytes) in got.as_chunks::<16>().0.iter().enumerate() {
            // The GPU encoder writes the two-region modes as the cook does where
            // `r.gi.capture_bc6h_two_region` is on (LGT-34; High's default), else mode 11 only.
            let texels = block_texels(&level, size, b);
            let want = if two_region {
                bc6h_encode_block(&texels)
            } else {
                bc6h_encode_block_mode11(&texels)
            };
            blocks += 1;
            same += usize::from(*bytes == want);
            assert!(bc6h_decode_block(bytes).is_ok());
            encoded.extend_from_slice(&want);
        }
        cpu.push(encoded);
    }
    let cpu = ReflectionCapture::from_bc6h(c.desc, cpu).unwrap();
    let (worst, mean) = compare(&slot, &twin, 0.05);
    let (cpu_worst, cpu_mean) = compare(&cpu, &twin, 0.05);
    eprintln!(
        "BC6H: {same} of {blocks} blocks bit for bit the cook's encoding of the twin; against \
         the twin worst {worst:.4}, mean {mean:.5} (the cook's encoding: {cpu_worst:.4}, \
         {cpu_mean:.5})"
    );
    // The GPU's sum of a texel's terms may round to the next half where the CPU's does not
    // (a fused multiply-add, the BC6H decoder), and a block of other halves is another block;
    // the slot keeps the cook's encoder's error.
    assert!(same * 2 >= blocks, "{same} of {blocks}");
    assert!(mean <= cpu_mean * 1.05 + 1e-3, "{mean} {cpu_mean}");
    assert!(worst <= cpu_worst * 1.05 + 0.02, "{worst} {cpu_worst}");
}

/// The relit capture against the capture baked directly under the new light: on a key, within
/// half rounding; between two keys, by the stated measure. The image of a glossy floor reading
/// the relit capture against the image reading the direct bake (FLIP), far below the stale
/// capture's.
#[test]
fn relit_capture_is_a_bake_under_the_new_light() {
    let c = relightable(CaptureEncoding::Half);
    let Some(mut rig) = Rig::new(35.0, true, Some(c.clone()), true) else {
        return;
    };
    rig.shoot(3);
    let on_key = compare(&rig.slot(), &direct(35.0), 0.05);
    eprintln!(
        "on a key (35°): worst {:.5}, mean {:.6}",
        on_key.0, on_key.1
    );
    assert!(on_key.0 < 0.004, "{on_key:?}");

    let deg = 45.0;
    let reference = direct(deg);
    let mut rig = Rig::new(deg, true, Some(c.clone()), true).unwrap();
    let relit_image = rig.shoot(4);
    let between = compare(&rig.slot(), &reference, 0.05);
    let mut stale_rig = Rig::new(deg, false, Some(c.clone()), true).unwrap();
    let stale_image = stale_rig.shoot(4);
    let stale = compare(&stale_rig.slot(), &reference, 0.05);
    let mut direct_rig = Rig::new(deg, true, Some(reference.clone()), true).unwrap();
    let direct_image = direct_rig.shoot(4);
    let e = exposure(&direct_image);
    let relit_flip = flip_of(&direct_image, &relit_image, e);
    let stale_flip = flip_of(&direct_image, &stale_image, e);
    eprintln!(
        "between keys (45°): capture worst {:.4}, mean {:.5} (stale {:.4}, {:.5}); \
         image FLIP {relit_flip:.4} (stale {stale_flip:.4})",
        between.0, between.1, stale.0, stale.1
    );
    assert!(
        between.1 < MEAN_BOUND && between.1 < 0.5 * stale.1,
        "{between:?} {stale:?}"
    );
    assert!(
        relit_flip < FLIP_BOUND && relit_flip < 0.5 * stale_flip,
        "{relit_flip} {stale_flip}"
    );
}

/// Between keys 20° apart, measured on lavapipe: the capture's mean error 0.137 (stale
/// 0.465) and the image's FLIP 0.0694 (stale 0.2411); the bounds are × 1.3.
const MEAN_BOUND: f64 = 0.18;
const FLIP_BOUND: f32 = 0.09;

/// Relighting off, the slot holds the bake's own mips and the image is the one a capture with
/// no terms gives, bit for bit; on, with the light the bake was made under, nothing is relit.
#[test]
fn relighting_off_or_no_terms_changes_nothing() {
    let c = relightable(CaptureEncoding::Half);
    let Some(mut off) = Rig::new(45.0, false, Some(c.clone()), true) else {
        return;
    };
    let off_image = off.shoot(3);
    let slot = off.slot();
    // The baked capture read back as placed: its own mips.
    for mip in 0..c.mips() {
        assert_eq!(slot.level(mip), c.level(mip));
    }
    // The same mips without terms.
    let plain = ReflectionCapture::from_levels(c.desc, (0..c.mips()).map(|m| c.level(m)).collect())
        .unwrap();
    let mut no_terms = Rig::new(45.0, true, Some(plain), true).unwrap();
    assert_eq!(no_terms.shoot(3), off_image);

    // Relighting on but the light is the bake's: the slot keeps the bake's mips.
    let mut rig = Rig::new(BAKE_SUN_DEG, true, Some(c.clone()), true).unwrap();
    rig.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: BAKE_SKY,
        lower_hemisphere_color: BAKE_GROUND,
    });
    let travel = to_sun(BAKE_SUN_DEG).map(|v| -v);
    rig.lighting.set_light(
        1,
        LightDesc::directional(Vec3::new(travel[0], travel[1], travel[2]), BAKE_SUN[0]),
    );
    rig.shoot(3);
    let slot = rig.slot();
    let half = |v: f32| f16_to_f32(f32_to_f16(v));
    for mip in 0..c.mips() {
        for (a, b) in slot.level(mip).iter().zip(c.level(mip)) {
            assert_eq!(a.map(half), b.map(half));
        }
    }
}

/// Values of `a` more than a half step (2^-10 relative, and the smallest normal half) from `b`,
/// over every texel of every mip.
fn off_by_more_than_a_half_step(a: &ReflectionCapture, b: &ReflectionCapture) -> usize {
    let mut off = 0;
    for mip in 0..b.mips() {
        for (x, y) in a.level(mip).iter().zip(b.level(mip)) {
            for ch in 0..3 {
                if (x[ch] - y[ch]).abs() > y[ch].abs() / 1024.0 + 6.2e-5 {
                    off += 1;
                }
            }
        }
    }
    off
}

/// LGT-27: a streamed capture holds the sun terms of the sun's pair of keys only and swaps them
/// in place. Placed with one key's term, its slot is that capture relit; its terms swapped for
/// the pair's under the same light (nothing else moved), the slot is relit again, to the twin of
/// the new capture, which is the whole capture's relight; the capture keeps its slot. A capture
/// of other mips is refused.
#[test]
fn swapped_terms_relight_the_slot() {
    use euc_lighting::streamed_captures::{assemble_capture, split_capture};
    let deg = 45.0;
    let c = relightable(CaptureEncoding::Half);
    let (base, terms) = split_capture(&c);
    let dirs = c.terms().unwrap().sun_keys.clone();
    // 45° lies between the keys at 35° and 55°.
    let one = assemble_capture(&base, &[(dirs[1], terms[1].clone())]).unwrap();
    let pair = assemble_capture(
        &base,
        &[(dirs[1], terms[1].clone()), (dirs[2], terms[2].clone())],
    )
    .unwrap();
    let Some(mut rig) = Rig::new(deg, true, Some(one.clone()), true) else {
        return;
    };
    rig.shoot(3);
    let first = rig.slot();
    assert_eq!(
        off_by_more_than_a_half_step(&first, &one.relit(&light(deg)).unwrap()),
        0
    );
    let held = rig.lighting.view_captures(rig.view.id);
    assert_eq!(held, [ID]);

    rig.lighting
        .set_reflection_capture_terms(ID, Arc::new(pair.clone()))
        .unwrap();
    rig.shoot(2);
    let second = rig.slot();
    let twin = pair.relit(&light(deg)).unwrap();
    assert_eq!(off_by_more_than_a_half_step(&second, &twin), 0);
    // The pair's relight is the whole capture's.
    assert_eq!(
        off_by_more_than_a_half_step(&twin, &c.relit(&light(deg)).unwrap()),
        0
    );
    // And the slot did change: one key's sun is not the pair's.
    assert!(off_by_more_than_a_half_step(&first, &second) > 0);
    assert_eq!(rig.lighting.view_captures(rig.view.id), [ID]);

    // Other mips, or no terms, are refused.
    let other = relightable(CaptureEncoding::Bc6h);
    assert!(rig
        .lighting
        .set_reflection_capture_terms(ID, Arc::new(other))
        .is_err());
    assert!(rig
        .lighting
        .set_reflection_capture_terms(ID, Arc::new(c.without_terms()))
        .is_err());
    assert!(rig
        .lighting
        .set_reflection_capture_terms(CaptureId(99), Arc::new(pair))
        .is_err());
}
