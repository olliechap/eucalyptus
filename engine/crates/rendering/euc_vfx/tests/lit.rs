//! Lit sprites (VFX-07) on whatever adapter is present (lavapipe here), against the CPU twin:
//! `euc_vfx::sprite::twin` lights each corner over `euc_renderer::forward_light::twin` and
//! interpolates it as the rasteriser does, and `euc_materials::particle::twin` shades and
//! composites. Each test returns early when there is no adapter.

mod common;

use common::capture::{neighbourhood_edge, within, OrientedBox};
use common::rig::{
    at, covers, differs, published, sprite_camera, sprites, vertex_colour_material, ForwardFixture,
    Published, Rig, Sprite, FIXTURE,
};
use euc_lighting::{LightDesc, LightingFeature, LightingHandle, SkyLight, VOLUME_PASS};
use euc_materials::particle::twin::{over, shade};
use euc_materials::{
    particle_inputs_layout_desc, MaterialInstance, ParticleBlend, ParticleLighting,
    ParticleOptions, PipelineSpec,
};
use euc_math::Vec3;
use euc_reflect::settings::SettingValue;
use euc_renderer::forward_light::twin::{
    probe_sh, volume_coord, volume_irradiance_unpublished, volume_isotropic_unpublished,
    volume_sample, ForwardInputs,
};
use euc_renderer::{ForwardDirectional, ForwardLight, FORWARD_LIGHTING_VOLUME};
use euc_vfx::sprite::twin::{
    bent_normal, corner, corner_lighting, corner_lighting_volume, interpolate, SpriteCamera,
    CORNERS,
};
use euc_vfx::{SpawnVfx, VfxFeature, VfxInstanceId, VfxSeed, VfxSystem};

const LIT: ParticleOptions = ParticleOptions {
    lighting: ParticleLighting::Lit,
    blend: ParticleBlend::Alpha,
};
const COLOR: [f32; 4] = [0.8, 0.7, 0.6, 0.6];
const BEND: f32 = 0.6;

fn effect(material: Option<&str>, shape: [f32; 3], count: u32) -> VfxSystem {
    effect_with(material, shape, count, COLOR)
}

fn effect_with(material: Option<&str>, shape: [f32; 3], count: u32, color: [f32; 4]) -> VfxSystem {
    let material = material.map_or(String::new(), |m| {
        format!(", material: Some(\"{m}\"), normal_bend: {BEND}")
    });
    let [x, y, z] = shape;
    let [r, g, b, a] = color;
    let text = format!(
        "(version: 1, name: \"lit\", category: Ambient, bounds_m: 2.0, emitters: [(name: \"e\", \
         max_particles: 64, modules: [SpawnBurst(at_s: 0.0, count: {count}), \
         Lifetime(min_s: 100.0, max_s: 100.0), ShapeBox(half_extents_m: ({x}, {y}, {z})), \
         InitSize(min_m: 0.5, max_m: 0.5), ColorOverLife(keys: [(0.0, ({r:?}, {g:?}, {b:?}, {a:?}))]), \
         Sprite(blend: Alpha, soft_m: 0.0{material})])])"
    );
    VfxSystem::from_ron(&text).expect("effect")
}

/// Adds `test.lit` (Particle, Lit, Alpha, vertex colour) and its instance `test.lit.0`.
fn add_lit_material(rig: &mut Rig) {
    add_material(rig, "test.lit", ParticleLighting::Lit);
}

/// Adds `name` (Particle, `lighting`, Alpha, vertex colour) and its instance `<name>.0`.
fn add_material(rig: &mut Rig, name: &str, lighting: ParticleLighting) {
    let mut rt = rig.runtime.lock().unwrap();
    rt.add_material(vertex_colour_material(name, lighting, ParticleBlend::Alpha))
        .unwrap();
    rt.add_instance(
        rig.r.scene_mut(),
        MaterialInstance::new(format!("{name}.0"), name),
    )
    .unwrap();
}

fn spawn(rig: &Rig, system: &VfxSystem, x: f64, y: f64, z: f64) -> VfxInstanceId {
    let id = rig.vfx.load(system).expect("load");
    rig.vfx
        .spawn(SpawnVfx::new(id, at(x, y, z), VfxSeed(7)))
        .expect("spawn")
}

/// The lit golden's rig: floor and wall, `test.lit`, and (with `fixture`) the publisher.
fn lit_rig(fixture: bool) -> Option<Rig> {
    let extra: Vec<Box<dyn euc_renderer::RenderFeature>> = if fixture {
        vec![Box::new(ForwardFixture::default())]
    } else {
        Vec::new()
    };
    let mut rig = Rig::new(extra)?;
    rig.floor_and_wall();
    add_lit_material(&mut rig);
    rig.wait();
    Some(rig)
}

/// The opaque frame, then the lit effect spawned and drawn: (pre HDR, post HDR, ids, sprites).
/// A captured frame's HDR and ids, and the sprites drawn in it.
type Shot = (Vec<[f32; 4]>, Vec<u32>, Vec<Sprite>);

fn render_lit(rig: &mut Rig) -> (Vec<[f32; 4]>, Shot) {
    rig.frame(1);
    let pre = rig.read().hdr();
    let id = spawn(
        rig,
        &effect(Some("test.lit.0"), [0.9, 0.4, 0.3], 12),
        0.0,
        0.9,
        -0.6,
    );
    for k in 2..=4 {
        rig.frame(k);
    }
    rig.wait();
    rig.frame(5);
    let frame = rig.read();
    let samples = rig.particles(id);
    assert_eq!(samples.len(), 12);
    (pre, (frame.hdr(), frame.ids(), sprites(&samples, 0, COLOR)))
}

/// The twin at every compared pixel: `inputs` gives a corner's forward inputs.
fn lit_twin<'a>(
    rig: &Rig,
    cam: &SpriteCamera,
    sprites: &[Sprite],
    pre: &[[f32; 4]],
    ids: &[u32],
    bend: f32,
    inputs: &dyn Fn(Vec3) -> ForwardInputs<'a>,
) -> Vec<Option<([f32; 4], usize)>> {
    let light: ForwardLight = rig.r.scene().forward_light().clone();
    let lighting = |p: Vec3, n: Vec3, v: Vec3| corner_lighting(&light, &inputs(p), n, v);
    corner_twin(rig, cam, sprites, pre, ids, bend, &lighting)
}

/// The twin at every compared pixel: `lighting(p, n, v)` lights a corner at `p` along `n`,
/// seen along `v`.
fn corner_twin(
    rig: &Rig,
    cam: &SpriteCamera,
    sprites: &[Sprite],
    pre: &[[f32; 4]],
    ids: &[u32],
    bend: f32,
    lighting: &dyn Fn(Vec3, Vec3, Vec3) -> [f32; 3],
) -> Vec<Option<([f32; 4], usize)>> {
    let view = &rig.view;
    (0..pre.len())
        .map(|i| {
            if neighbourhood_edge(ids, view.width, view.height, i) {
                return None;
            }
            let covers = covers(view, cam, sprites, i)?;
            if covers.is_empty() {
                return None;
            }
            let mut out = pre[i];
            for &(k, c) in &covers {
                let s = &sprites[k];
                let to_cam = (cam.position - s.centre).normalize_or_zero();
                let values = CORNERS.map(|q| {
                    let p = corner(cam, s.centre, s.size, q);
                    let n = bent_normal(to_cam, cam.right, cam.up, q, bend);
                    let v = (cam.position - p).normalize_or_zero();
                    lighting(p, n, v)
                });
                let lighting = interpolate(values, c);
                let rgb = [s.color[0], s.color[1], s.color[2]];
                out = over(out, shade(LIT, rgb, [0.0; 3], s.color[3], lighting, 1.0));
            }
            Some((out, covers.len()))
        })
        .collect()
}

fn published_inputs<'a>(data: &'a Published) -> impl Fn(Vec3) -> ForwardInputs<'a> + 'a {
    move |p| ForwardInputs {
        position: p,
        locals: &data.lights,
        sun_visibility: 1.0,
        probe: probe_sh(&data.view, &data.probes, p),
    }
}

/// Compares the GPU with `twin`: every compared pixel within tolerance. Returns (compared,
/// under two or more).
fn check(gpu: &[[f32; 4]], twin: &[Option<([f32; 4], usize)>]) -> (usize, usize) {
    let (mut compared, mut double) = (0, 0);
    for (i, t) in twin.iter().enumerate() {
        let Some((t, n)) = t else { continue };
        assert!(within(gpu[i], *t), "pixel {i}: gpu {:?} twin {t:?}", gpu[i]);
        compared += 1;
        if *n >= 2 {
            double += 1;
        }
    }
    (compared, double)
}

#[test]
fn lit_sprites_match_the_cpu_twin() {
    let Some(mut rig) = lit_rig(true) else {
        return;
    };
    let (pre, (post, ids, sprites)) = render_lit(&mut rig);
    let cam = sprite_camera(&rig.view);
    common::rig::assert_uncovered_unchanged(&rig.view, &cam, &sprites, &pre, &post);
    let data = published(rig.r.scene().origin());
    let inputs = published_inputs(&data);
    let twin = lit_twin(&rig, &cam, &sprites, &pre, &ids, BEND, &inputs);
    let (compared, double) = check(&post, &twin);
    assert!(compared >= 300, "{compared} compared pixels");
    assert!(double >= 40, "{double} pixels under two particles");

    // Controls: the twin without the published lighting, and without the bend, are wrong.
    let none = |_: Vec3| ForwardInputs::none();
    let unpublished = lit_twin(&rig, &cam, &sprites, &pre, &ids, BEND, &none);
    let flat = lit_twin(&rig, &cam, &sprites, &pre, &ids, 0.0, &inputs);
    let share = |other: &[Option<([f32; 4], usize)>], tolerance: f32| {
        let hits = (0..post.len())
            .filter(|&i| twin[i].is_some())
            .filter(|&i| differs(post[i], other[i].expect("same coverage").0, tolerance))
            .count();
        hits as f32 / compared as f32
    };
    let unpublished_share = share(&unpublished, 0.02);
    assert!(unpublished_share >= 0.9, "{unpublished_share}");
    let flat_share = share(&flat, 0.01);
    assert!(flat_share >= 0.3, "{flat_share}");

    assert_eq!(rig.counter(VfxFeature::NAME, "lit_runs"), 1);
    assert_eq!(rig.counter(VfxFeature::NAME, "draw_runs"), 1);
    assert_eq!(
        rig.counter(euc_materials::MaterialFeature::NAME, "particle.fallback"),
        0
    );
}

#[test]
fn lit_particles_fall_back_without_a_publisher() {
    let Some(mut rig) = lit_rig(true) else {
        return;
    };
    assert!(rig.r.set_feature_enabled(FIXTURE, false));
    let (pre, (post, ids, sprites)) = render_lit(&mut rig);
    let cam = sprite_camera(&rig.view);
    let none = |_: Vec3| ForwardInputs::none();
    let twin = lit_twin(&rig, &cam, &sprites, &pre, &ids, BEND, &none);
    let (compared, _) = check(&post, &twin);
    assert!(compared >= 300, "{compared} compared pixels");
    assert_eq!(rig.counter(VfxFeature::NAME, "lit_runs"), 1);
}

#[test]
fn unlit_particles_bind_no_forward_lighting() {
    let Some(mut rig) = lit_rig(true) else {
        return;
    };
    // (a) Only the default sprite.
    spawn(&rig, &effect(None, [0.9, 0.4, 0.3], 12), 0.0, 0.9, -0.6);
    for k in 1..=3 {
        rig.frame(k);
    }
    let report = rig.r.last_report().clone();
    assert!(
        report.culled.iter().any(|p| p.ends_with(FIXTURE)),
        "{:?}",
        report.culled
    );
    assert_eq!(rig.counter(VfxFeature::NAME, "lit_runs"), 0);
    assert_eq!(rig.counter(VfxFeature::NAME, "draw_runs"), 1);
    let unlit_hdr = rig.read().hdr();
    let manifest = rig.runtime.lock().unwrap().pso_manifest().unwrap();
    let record = manifest
        .records
        .iter()
        .find(|r| r.label == "materials.vfx.sprite.alpha.particle.vfx_sprite")
        .unwrap_or_else(|| {
            let labels: Vec<_> = manifest.records.iter().map(|r| &r.label).collect();
            panic!("{labels:?}")
        });
    match &record.spec {
        PipelineSpec::Graphics { layouts, .. } => {
            assert_eq!(layouts[2], particle_inputs_layout_desc())
        }
        other => panic!("{other:?}"),
    }

    // (c) The same frames without the fixture feature are bit-identical.
    let Some(mut plain) = lit_rig(false) else {
        return;
    };
    spawn(&plain, &effect(None, [0.9, 0.4, 0.3], 12), 0.0, 0.9, -0.6);
    for k in 1..=3 {
        plain.frame(k);
    }
    let plain_hdr = plain.read().hdr();
    for (i, (a, b)) in unlit_hdr.iter().zip(&plain_hdr).enumerate() {
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "pixel {i}");
    }

    // (b) A lit effect makes the view read the fixture's lighting.
    spawn(
        &rig,
        &effect(Some("test.lit.0"), [0.9, 0.4, 0.3], 12),
        0.0,
        0.9,
        -0.6,
    );
    rig.wait();
    rig.frame(4);
    rig.frame(5);
    let report = rig.r.last_report();
    let pass = |name: &str| {
        report
            .passes
            .iter()
            .position(|p| p == name)
            .unwrap_or_else(|| panic!("{name}: {:?}", report.passes))
    };
    assert!(pass("view0/test.forward_fixture") < pass("view0/vfx.draw"));
    assert_eq!(rig.counter(VfxFeature::NAME, "lit_runs"), 1);
}

/// From (0, 1.0, 1.5) at twice [`camera`]'s resolution, so single particles cover 100 pixels.
fn shadow_camera() -> euc_renderer::View {
    euc_renderer::View::perspective(euc_renderer::ViewId(0), at(0.0, 1.0, 1.5), 1.0, 128, 128)
        .looking_at(at(0.0, 0.95, -0.4))
}

#[test]
fn lit_particles_take_the_sun_shadow() {
    // The slat over the effect's +X half, along the sun's ray, and a run without it.
    let slat = OrientedBox {
        position: Vec3::new(0.6, 2.6, 0.4),
        rotation: euc_math::Quat::IDENTITY,
        scale: Vec3::new(1.2, 0.08, 1.2),
    };
    let sun = Vec3::new(0.0, -1.0, -0.5).normalize_or_zero();
    let run = |with_slat: bool| -> Option<(Rig, Shot)> {
        let lighting = LightingFeature::new();
        let handle = lighting.handle();
        let mut rig = Rig::new(vec![Box::new(lighting)])?;
        rig.view = shadow_camera();
        handle.set_light(
            1,
            LightDesc::directional(sun, 20.0)
                .with_shadows(true)
                .with_contact_shadows(false),
        );
        rig.r.apply_settings(&|key| match key {
            "r.gi.method" => Some(SettingValue::Text("baked".into())),
            "r.gi.ao" => Some(SettingValue::Text("off".into())),
            _ => None,
        });
        rig.floor_and_wall();
        if with_slat {
            rig.add_box(slat.position, slat.scale);
        }
        add_lit_material(&mut rig);
        rig.wait();
        let id = spawn(
            &rig,
            &effect(Some("test.lit.0"), [1.2, 0.5, 0.3], 24),
            0.0,
            1.0,
            -0.4,
        );
        rig.frame(1);
        rig.frame(2);
        rig.wait();
        rig.frame(3);
        let frame = rig.read();
        let samples = rig.particles(id);
        let s = sprites(&samples, 0, COLOR);
        Some((rig, (frame.hdr(), frame.ids(), s)))
    };
    let Some((rig, (shown, ids, sprites))) = run(true) else {
        return;
    };
    let (_, (hidden, _, hidden_sprites)) = run(false).expect("second renderer");
    for (a, b) in sprites.iter().zip(&hidden_sprites) {
        assert_eq!(a.centre, b.centre, "the effect is the same in both runs");
    }
    let cam = sprite_camera(&rig.view);
    // A corner, or a point 0.1 m from it along X or Z, blocked toward the sun.
    let blocked = |p: Vec3| slat.cast(p, sun * -1.0).is_some();
    let class = |s: &Sprite| {
        let points: Vec<Vec3> = CORNERS
            .iter()
            .flat_map(|q| {
                let p = corner(&cam, s.centre, s.size, *q);
                [
                    p,
                    p + Vec3::new(0.1, 0.0, 0.0),
                    p - Vec3::new(0.1, 0.0, 0.0),
                    p + Vec3::new(0.0, 0.0, 0.1),
                    p - Vec3::new(0.0, 0.0, 0.1),
                ]
            })
            .collect();
        if points.iter().all(|p| blocked(*p)) {
            Some(true)
        } else if points.iter().all(|p| !blocked(*p)) {
            Some(false)
        } else {
            None
        }
    };
    let classes: Vec<Option<bool>> = sprites.iter().map(class).collect();
    let count = |want: bool| classes.iter().filter(|c| **c == Some(want)).count();
    assert!(count(true) >= 3, "{} shadowed particles", count(true));
    assert!(count(false) >= 3, "{} lit particles", count(false));
    let (mut shadowed, mut darker, mut lit, mut same) = (0, 0, 0, 0);
    // Compared pixels per particle: those where it is the first cover.
    let mut per_particle = vec![0usize; sprites.len()];
    let luminance = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    for i in 0..shown.len() {
        if neighbourhood_edge(&ids, rig.view.width, rig.view.height, i) {
            continue;
        }
        let Some(covers) = covers(&rig.view, &cam, &sprites, i) else {
            continue;
        };
        let Some(&(first, _)) = covers.first() else {
            continue;
        };
        let want = classes[first];
        if want.is_none() || covers.iter().any(|(k, _)| classes[*k] != want) {
            continue;
        }
        per_particle[first] += 1;
        if want == Some(true) {
            shadowed += 1;
            if luminance(shown[i]) < 0.9 * luminance(hidden[i]) {
                darker += 1;
            }
        } else {
            lit += 1;
            if within(shown[i], hidden[i]) {
                same += 1;
            }
        }
    }
    let floor = |want: bool| {
        (0..sprites.len())
            .filter(|&k| classes[k] == Some(want) && per_particle[k] >= 100)
            .count()
    };
    assert!(
        floor(true) >= 3 && floor(false) >= 3,
        "{} shadowed and {} lit particles with 100 compared pixels: {per_particle:?}",
        floor(true),
        floor(false)
    );
    assert!(
        darker as f32 >= 0.9 * shadowed as f32,
        "{darker} of {shadowed} darker"
    );
    assert!(same as f32 >= 0.98 * lit as f32, "{same} of {lit} the same");
}

// ---------- The lighting volume (VFX-27) ----------

/// The sky, the sun and a lamp of the volume twin test, and the `ForwardLight` lighting
/// publishes for them (the directional lights are all the twin reads of it).
const SKY: ([f32; 3], [f32; 3]) = ([0.4, 0.5, 0.7], [0.1, 0.08, 0.05]);
const VOLUME_SUN_LUX: f32 = 6.0;

fn volume_sun() -> Vec3 {
    Vec3::new(0.3, -1.0, -0.5).normalize_or_zero()
}

/// A rig with lighting's feature: floor and wall, the sky, `lights`, the gi settings of the
/// shadow test, and `test.lit`, `test.volume` and `test.volume_iso`. With `capture`, lighting
/// captures its volume each frame (which keeps its pass).
fn volume_rig(lights: &[LightDesc], capture: bool) -> Option<(Rig, LightingHandle)> {
    let lighting = LightingFeature::new();
    let handle = lighting.handle();
    let mut rig = Rig::new(vec![Box::new(lighting)])?;
    rig.r.apply_settings(&|key| match key {
        "r.gi.method" => Some(SettingValue::Text("baked".into())),
        "r.gi.ao" => Some(SettingValue::Text("off".into())),
        _ => None,
    });
    handle.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: SKY.0,
        lower_hemisphere_color: SKY.1,
    });
    for (i, light) in lights.iter().enumerate() {
        handle.set_light(1 + i as u64, light.clone());
    }
    if capture {
        handle.request_capture(&[FORWARD_LIGHTING_VOLUME]);
    }
    rig.floor_and_wall();
    add_lit_material(&mut rig);
    add_material(&mut rig, "test.volume", ParticleLighting::Volume);
    add_material(
        &mut rig,
        "test.volume_iso",
        ParticleLighting::VolumeIsotropic,
    );
    rig.wait();
    Some((rig, handle))
}

/// `material`'s effect spawned over the opaque frame: (pre HDR, post HDR, ids, sprites).
fn render_effect(rig: &mut Rig, system: &VfxSystem, color: [f32; 4]) -> (Vec<[f32; 4]>, Shot) {
    rig.frame(1);
    let pre = rig.read().hdr();
    let id = spawn(rig, system, 0.0, 0.9, -0.6);
    for k in 2..=4 {
        rig.frame(k);
    }
    rig.wait();
    rig.frame(5);
    let frame = rig.read();
    let samples = rig.particles(id);
    let count = samples.len();
    assert!(count >= 12, "{count} particles");
    (pre, (frame.hdr(), frame.ids(), sprites(&samples, 0, color)))
}

/// `p`'s render pixel and view distance, as `fwd_pixel_of` and `fwd_view_distance` give them.
fn pixel_and_depth(view: &euc_renderer::View, p: Vec3) -> ([f32; 2], f32) {
    let origin = euc_math::WorldPos::ORIGIN;
    let clip = view.view_proj(origin) * euc_math::Vec4::new(p.x, p.y, p.z, 1.0);
    let w = clip.w.max(1e-6);
    let (x, y) = (clip.x / w, clip.y / w);
    let px = [
        (x * 0.5 + 0.5) * view.width as f32,
        (0.5 - y * 0.5) * view.height as f32,
    ];
    let depth = -view.view_matrix(origin).transform_point(p).z;
    (px, depth)
}

#[test]
fn volume_sprites_match_the_cpu_twin() {
    let sun = volume_sun();
    let lamp = LightDesc::point(at(-1.2, 1.6, 0.2), 600.0, 6.0);
    let lights = [
        LightDesc::directional(sun, VOLUME_SUN_LUX)
            .with_shadows(true)
            .with_contact_shadows(false),
        lamp,
    ];
    let light = ForwardLight {
        directional: vec![ForwardDirectional {
            direction: sun,
            color: [VOLUME_SUN_LUX; 3],
        }],
        sky_up: SKY.0,
        sky_down: SKY.1,
    };
    for (material, isotropic) in [("test.volume.0", false), ("test.volume_iso.0", true)] {
        let Some((mut rig, handle)) = volume_rig(&lights, true) else {
            return;
        };
        let system = effect(Some(material), [0.9, 0.4, 0.3], 12);
        let (_, (post, ids, sprites)) = render_effect(&mut rig, &system, COLOR);
        // Lighting's frame changes a little from frame to frame (its noise is per frame), so
        // the backdrop is frame 5 of the same rig without the effect.
        let (mut plain, _) = volume_rig(&lights, true).expect("second rig");
        for k in 1..=5 {
            plain.frame(k);
        }
        let pre = plain.read().hdr();
        assert_eq!(rig.r.scene().origin(), euc_math::WorldPos::ORIGIN);
        let cam = sprite_camera(&rig.view);
        common::rig::assert_uncovered_unchanged(&rig.view, &cam, &sprites, &pre, &post);
        let data = handle
            .read_volume(rig.r.device(), rig.view.id)
            .expect("the volume was captured");
        let view = rig.view.clone();
        let from_volume = |p: Vec3, n: Vec3, _v: Vec3| {
            let (px, depth) = pixel_and_depth(&view, p);
            let coord = volume_coord(&data.forward, px, depth, true);
            let cell = volume_sample(&data.forward, &data.texels, coord);
            corner_lighting_volume(&light, &cell, n, isotropic)
        };
        let twin = corner_twin(&rig, &cam, &sprites, &pre, &ids, BEND, &from_volume);
        let (compared, double) = check(&post, &twin);
        assert!(compared >= 300, "{material}: {compared} compared pixels");
        assert!(
            double >= 40,
            "{material}: {double} pixels under two particles"
        );
        assert_eq!(
            rig.counter(VfxFeature::NAME, "volume_runs"),
            1,
            "{material}"
        );
        assert_eq!(rig.counter(VfxFeature::NAME, "lit_runs"), 1, "{material}");
        assert_eq!(
            rig.counter(euc_materials::MaterialFeature::NAME, "particle.fallback"),
            0
        );

        // Controls: without the volume (the directional lights and the hemispheres), and with
        // the other volume reader, the twin is wrong for most pixels.
        let unpublished = |_: Vec3, n: Vec3, _: Vec3| {
            let lit = if isotropic {
                volume_isotropic_unpublished(&light, None)
            } else {
                volume_irradiance_unpublished(&light, None, n).map(|c| c / std::f32::consts::PI)
            };
            lit
        };
        let other = |p: Vec3, n: Vec3, v: Vec3| {
            let (px, depth) = pixel_and_depth(&view, p);
            let _ = v;
            let coord = volume_coord(&data.forward, px, depth, true);
            let cell = volume_sample(&data.forward, &data.texels, coord);
            corner_lighting_volume(&light, &cell, n, !isotropic)
        };
        for (name, control) in [
            (
                "unpublished",
                &unpublished as &dyn Fn(Vec3, Vec3, Vec3) -> [f32; 3],
            ),
            ("other reader", &other),
        ] {
            let wrong = corner_twin(&rig, &cam, &sprites, &pre, &ids, BEND, control);
            let hits = (0..post.len())
                .filter(|&i| twin[i].is_some())
                .filter(|&i| differs(post[i], wrong[i].expect("same coverage").0, 0.02))
                .count();
            let share = hits as f32 / compared as f32;
            assert!(share >= 0.5, "{material} against {name}: {share}");
        }
    }
}

/// From (0, 1.0, 2.5) with a lamp to the effect's +x and a wall between them, out of view.
fn lamp_and_wall(shadows: bool) -> [LightDesc; 1] {
    [LightDesc::point(at(2.6, 1.0, -0.6), 4000.0, 8.0).with_shadows(shadows)]
}

#[test]
fn a_lamp_shadow_darkens_volume_particles_only() {
    // Opaque sprites, so a pixel is the sprite alone whatever the shadows do behind it.
    let opaque = [0.8, 0.7, 0.6, 1.0];
    let shoot = |material: &str, shadows: bool| -> Option<(Rig, Shot)> {
        let (mut rig, _) = volume_rig(&lamp_and_wall(shadows), false)?;
        rig.add_box(Vec3::new(1.7, 1.0, -0.6), Vec3::new(0.1, 3.0, 3.6));
        rig.wait();
        let system = effect_with(Some(material), [0.8, 0.4, 0.3], 12, opaque);
        let (_, shot) = render_effect(&mut rig, &system, opaque);
        Some((rig, shot))
    };
    let luminance = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let Some((rig, (shadowed, ids, sprites))) = shoot("test.volume.0", true) else {
        return;
    };
    let (_, (open, _, open_sprites)) = shoot("test.volume.0", false).expect("second rig");
    let (_, (lit_shadowed, _, _)) = shoot("test.lit.0", true).expect("third rig");
    let (_, (lit_open, _, _)) = shoot("test.lit.0", false).expect("fourth rig");
    for (a, b) in sprites.iter().zip(&open_sprites) {
        assert_eq!(a.centre, b.centre, "the effect is the same in every run");
    }
    let cam = sprite_camera(&rig.view);
    let (mut compared, mut darker, mut same) = (0, 0, 0);
    for i in 0..shadowed.len() {
        if neighbourhood_edge(&ids, rig.view.width, rig.view.height, i) {
            continue;
        }
        match covers(&rig.view, &cam, &sprites, i) {
            Some(c) if !c.is_empty() => {}
            _ => continue,
        }
        compared += 1;
        if luminance(shadowed[i]) < 0.5 * luminance(open[i]) {
            darker += 1;
        }
        // Per-vertex lighting takes no local shadow (VFX-07): the same bits either way.
        if lit_shadowed[i].map(f32::to_bits) == lit_open[i].map(f32::to_bits) {
            same += 1;
        }
    }
    assert!(compared >= 300, "{compared} compared pixels");
    assert!(
        darker as f32 >= 0.9 * compared as f32,
        "{darker} of {compared} darker in the lamp's shadow"
    );
    assert_eq!(
        same, compared,
        "per-vertex lighting changed with the lamp's shadow"
    );
}

#[test]
fn the_volume_is_read_only_by_volume_runs() {
    let lights = [LightDesc::directional(volume_sun(), VOLUME_SUN_LUX)];
    let Some((mut rig, _)) = volume_rig(&lights, false) else {
        return;
    };
    spawn(
        &rig,
        &effect(Some("test.lit.0"), [0.9, 0.4, 0.3], 12),
        0.0,
        0.9,
        -0.6,
    );
    for k in 1..=3 {
        rig.frame(k);
    }
    let culled = |rig: &Rig| {
        let report = rig.r.last_report();
        let culled = report.culled.iter().any(|p| p.ends_with(VOLUME_PASS));
        let ran = report.passes.iter().any(|p| p.ends_with(VOLUME_PASS));
        assert_ne!(culled, ran, "{report:?}");
        culled
    };
    assert!(culled(&rig), "a per-vertex lit run reads no volume");
    assert_eq!(rig.counter(VfxFeature::NAME, "lit_runs"), 1);
    assert_eq!(rig.counter(VfxFeature::NAME, "volume_runs"), 0);

    spawn(
        &rig,
        &effect(Some("test.volume.0"), [0.9, 0.4, 0.3], 12),
        0.0,
        0.9,
        -1.2,
    );
    rig.wait();
    for k in 4..=5 {
        rig.frame(k);
    }
    assert!(!culled(&rig), "a volume run keeps lighting's volume");
    let report = rig.r.last_report();
    let pass = |name: &str| {
        report
            .passes
            .iter()
            .position(|p| p.ends_with(name))
            .unwrap_or_else(|| panic!("{name}: {:?}", report.passes))
    };
    assert!(pass(VOLUME_PASS) < pass("renderer.translucency"));
    assert_eq!(rig.counter(VfxFeature::NAME, "lit_runs"), 2);
    assert_eq!(rig.counter(VfxFeature::NAME, "volume_runs"), 1);
}
