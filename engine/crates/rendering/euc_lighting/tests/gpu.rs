//! GPU tests of the lighting feature on whatever adapter is present (lavapipe in CI). Each test
//! renders offscreen, reads the result back and checks values; it returns early without an
//! adapter.

use euc_lighting::settings::{AREA_SHADING, REFLECTION_METHOD};
use euc_lighting::shadow::{cascade_splits, select_cascade, split_near};
use euc_lighting::units::{brdf_cos, distance_attenuation, luminance, SurfaceParams};
use euc_lighting::{
    assign_lights, ltc, AoMethod, ClusterView, EmissiveMeshLight, EmitterMesh, GiMethod, GpuLight,
    LightDesc, LightingDebug, LightingFeature, LightingHandle, LightingSettings, ReflectionMethod,
    ShL2, ShadowBias, SkyCubemap, SkyLight, LINEAR_DEPTH, LIT_HDR,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DirectionalLight, ForwardDirectional, FrameInput, GeometryId, InstanceDesc, InstanceId,
    Mat4Ext, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId, FLAG_CAST_SHADOW,
    FLAG_HIDDEN, GBUFFER_ALBEDO, GBUFFER_NORMAL, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::{
    f32_to_f16, Device, Format, TextureAspect, TextureDesc, TextureDimension, TextureRegion,
    TextureUsage,
};

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

struct Scene {
    r: Renderer,
    lighting: LightingHandle,
    cube: GeometryId,
}

impl Scene {
    /// A renderer with the lighting feature, direct light only (no AO, no SSGI).
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting feature");
        lighting.request_capture(&[LIT_HDR, LINEAR_DEPTH]);
        lighting.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            ..LightingSettings::default()
        });
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        Some(Self { r, lighting, cube })
    }

    /// A box `size` metres across with its bottom centre at `base`.
    fn add_box(&mut self, base: Vec3, size: Vec3, color: f32, roughness: f32) {
        let scene = self.r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [color, color, color, 1.0],
            roughness,
            ..MaterialParams::default()
        });
        let center = base + Vec3::new(0.0, size.y * 0.5, 0.0);
        let mut desc = InstanceDesc::new(
            self.cube,
            at(center.x as f64, center.y as f64, center.z as f64),
        );
        desc.scale = size;
        desc.material = material;
        scene.spawn(desc).expect("instance");
    }

    fn floor(&mut self) {
        self.add_box(
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(60.0, 1.0, 60.0),
            0.5,
            1.0,
        );
    }

    /// Renders `frames` frames of `view`; returns the lit HDR and linear depth of the last.
    fn render(&mut self, view: &View, frames: u32) -> Frame {
        for _ in 0..frames {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(view),
                    time: 0.0,
                })
                .expect("frame");
        }
        let device = self.r.device();
        let read = |name: &str| {
            self.lighting
                .read_capture(device, view.id, name)
                .expect("capture")
                .to_f32()
                .expect("float texels")
        };
        Frame {
            hdr: read(LIT_HDR),
            depth: read(LINEAR_DEPTH),
            width: view.width,
        }
    }
}

struct Frame {
    hdr: Vec<[f32; 4]>,
    depth: Vec<[f32; 4]>,
    width: u32,
}

impl Frame {
    fn hdr(&self, x: u32, y: u32) -> [f32; 3] {
        let c = self.hdr[(y * self.width + x) as usize];
        [c[0], c[1], c[2]]
    }

    fn depth(&self, x: u32, y: u32) -> f32 {
        self.depth[(y * self.width + x) as usize][0]
    }
}

fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

/// World position of pixel `(x, y)` at view distance `d`.
fn world_at(view: &View, x: u32, y: u32, d: f32) -> Vec3 {
    let p = view.projection_matrix();
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let local = Vec3::new(ndc_x * d / p.at(0, 0), ndc_y * d / p.at(1, 1), -d);
    view.rotation.rotate(local) + view.position.relative_to(WorldPos::ORIGIN)
}

/// The pixel a world point lands on.
fn pixel_of(view: &View, p: Vec3) -> (u32, u32) {
    let clip = view.view_proj(WorldPos::ORIGIN).clip_point(p);
    let (x, y) = (clip[0] / clip[3], clip[1] / clip[3]);
    let px = ((x * 0.5 + 0.5) * view.width as f32) as u32;
    let py = ((0.5 - y * 0.5) * view.height as f32) as u32;
    (px.min(view.width - 1), py.min(view.height - 1))
}

fn rel(a: f32, b: f32) -> f32 {
    (a - b).abs() / b.abs().max(1e-6)
}

/// Albedo after the sRGB8 G-buffer round trip.
fn stored(linear: f32) -> f32 {
    let s = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    let q = (s * 255.0).round() / 255.0;
    if q <= 0.04045 {
        q / 12.92
    } else {
        ((q + 0.055) / 1.055).powf(2.4)
    }
}

#[test]
fn point_light_falls_off_as_the_brdf_and_inverse_square_predict() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    let light_pos = Vec3::new(0.0, 2.0, 0.0);
    let light = LightDesc::point(at(0.0, 2.0, 0.0), 2000.0, 25.0);
    s.lighting.set_light(1, light);
    let view = camera(at(0.0, 7.0, 7.0), WorldPos::ORIGIN);
    let frame = s.render(&view, 1);
    let surface = SurfaceParams {
        base_color: [stored(0.5); 3],
        roughness: 1.0,
        metallic: 0.0,
    };
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    let mut checked = 0;
    let mut near_far = (0.0f32, f32::MAX, 0.0f32, 0.0f32);
    for y in (4..SIZE).step_by(6) {
        for x in (4..SIZE).step_by(6) {
            let d = frame.depth(x, y);
            if d <= 0.0 {
                continue;
            }
            let p = world_at(&view, x, y, d);
            assert!(p.y.abs() < 0.05, "pixel {x},{y} is not on the floor: {p:?}");
            let to_light = light_pos - p;
            let dist = to_light.length();
            let n = Vec3::Y;
            let v = (eye - p).normalize_or_zero();
            let l = to_light * (1.0 / dist);
            let f = brdf_cos(n, v, l, &surface);
            let scale = light.intensity * distance_attenuation(dist, light.range_m);
            let expected = luminance(f) * scale;
            let got = luminance(frame.hdr(x, y));
            assert!(
                rel(got, expected) < 0.04,
                "pixel {x},{y} at {p:?}: got {got}, expected {expected}"
            );
            if dist < near_far.1 {
                near_far.1 = dist;
                near_far.2 = got;
            }
            if dist > near_far.0 {
                near_far.0 = dist;
                near_far.3 = got;
            }
            checked += 1;
        }
    }
    assert!(checked > 40, "only {checked} floor pixels");
    assert!(near_far.2 > near_far.3 * 4.0, "{near_far:?}");
}

#[test]
fn a_box_casts_a_sun_shadow_on_the_floor() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    s.add_box(Vec3::ZERO, Vec3::ONE, 0.5, 1.0);
    // Light travels down and towards -X: the shadow falls on the -X side of the box.
    s.lighting.set_light(
        1,
        LightDesc::directional(Vec3::new(-0.5, -1.0, 0.0).normalize_or_zero(), 20_000.0),
    );
    s.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [300.0; 3],
        lower_hemisphere_color: [100.0; 3],
    });
    let view = camera(at(0.0, 6.0, 6.0), WorldPos::ORIGIN);
    let frame = s.render(&view, 1);
    let lum = |p: Vec3| {
        let (x, y) = pixel_of(&view, p);
        let d = frame.depth(x, y);
        let w = world_at(&view, x, y, d);
        assert!(w.y.abs() < 0.05, "{p:?} is not the floor at {x},{y}: {w:?}");
        luminance(frame.hdr(x, y))
    };
    let shadowed = lum(Vec3::new(-0.85, 0.0, 0.0));
    let lit = lum(Vec3::new(1.5, 0.0, 0.0));
    let lit_far = lum(Vec3::new(-2.5, 0.0, 0.0));
    // Lit floor: sun (cos = 1/|d|) plus sky; the shadow keeps only the sky.
    assert!(shadowed < lit * 0.25, "shadowed {shadowed}, lit {lit}");
    assert!(shadowed > 0.0, "the sky still lights the shadow");
    assert!(
        rel(lit, lit_far) < 0.1,
        "lit floor differs: {lit} {lit_far}"
    );
    let stats = s.lighting.stats();
    assert_eq!(stats.cascades, 4);
    assert!(stats.shadow_draws > 0);
    let timings = s.lighting.pass_timings(s.r.device());
    eprintln!("lighting pass timings (ms): {timings:?}");
}

/// LGT-61: a view with only the sun, lamps, their shadows and the sky is lit by the lean resolve, to
/// the same picture as the whole one; a feature the lean one leaves out brings the whole one back.
#[test]
fn the_lean_resolve_lights_as_the_whole_one_does() {
    // A scene each, so both draw the same frame of the shadow filter's pattern.
    let light = |whole: bool| {
        let mut s = Scene::new()?;
        s.lighting.use_whole_resolve(whole);
        s.lighting.set_settings(LightingSettings {
            contact_shadows: false,
            reflections: ReflectionMethod::Probes,
            ..s.lighting.settings()
        });
        s.floor();
        s.add_box(Vec3::ZERO, Vec3::ONE, 0.5, 0.3);
        s.lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(-0.5, -1.0, 0.0).normalize_or_zero(), 20_000.0),
        );
        s.lighting
            .set_light(2, LightDesc::point(at(1.5, 1.5, 1.0), 40_000.0, 6.0));
        s.lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: [300.0; 3],
            lower_hemisphere_color: [100.0; 3],
        });
        let view = camera(at(0.0, 6.0, 6.0), WorldPos::ORIGIN);
        let frame = s.render(&view, 2);
        assert_ne!(s.lighting.stats().lean_resolve, whole);
        Some((s, view, frame))
    };
    let (Some((mut s, view, lean)), Some((_, _, whole))) = (light(false), light(true)) else {
        return;
    };
    let bright = whole.hdr.iter().map(|c| c[1]).fold(0.0, f32::max);
    assert!(bright > 100.0, "the scene is lit: {bright}");
    for (a, b) in lean.hdr.iter().zip(&whole.hdr) {
        for (a, b) in a.iter().zip(b) {
            assert!((a - b).abs() <= 0.002 * bright, "lean {a}, whole {b}");
        }
    }
    s.lighting.set_light(3, three_area_lights()[0]);
    s.render(&view, 1);
    assert!(!s.lighting.stats().lean_resolve, "an area light");
    assert_eq!(s.lighting.stats().whole_reasons(), ["area lights"]);
}

/// A box on the floor under a sun `elevation_deg` above the horizon, shadowing with `bias` (or
/// not at all). Returns the open floor's mean luminance, away from the box and its shadow, and
/// the floor's luminance just behind the box over that beside it.
fn grazing_sun(elevation_deg: f32, bias: Option<ShadowBias>) -> Option<(f32, usize, f32)> {
    let mut s = Scene::new()?;
    s.floor();
    s.add_box(Vec3::new(0.0, 0.0, -2.0), Vec3::ONE, 0.5, 1.0);
    let e = elevation_deg.to_radians();
    // Light travels towards +Z, low over the floor: the box's shadow stretches towards +Z.
    let sun = LightDesc::directional(Vec3::new(0.0, -e.sin(), e.cos()), 20_000.0);
    let sun = match bias {
        Some(bias) => sun.with_bias(bias),
        None => sun.with_shadows(false),
    };
    s.lighting.set_light(1, sun);
    s.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [30.0; 3],
        lower_hemisphere_color: [10.0; 3],
    });
    let view = camera(at(0.0, 8.0, 4.0), at(0.0, 0.0, 0.0));
    let frame = s.render(&view, 1);
    let (mut sum, mut count) = (0.0f32, 0usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let d = frame.depth(x, y);
            if d <= 0.0 {
                continue;
            }
            let p = world_at(&view, x, y, d);
            // Open floor: beside the box's long shadow or in front of the box.
            if p.y.abs() < 0.05 && (p.x.abs() > 1.0 || p.z < -3.0) {
                sum += luminance(frame.hdr(x, y));
                count += 1;
            }
        }
    }
    let lum = |p: Vec3| {
        let (x, y) = pixel_of(&view, p);
        luminance(frame.hdr(x, y))
    };
    let contrast = lum(Vec3::new(0.0, 0.0, -1.2)) / lum(Vec3::new(2.5, 0.0, -1.2)).max(1e-6);
    Some((sum / count.max(1) as f32, count, contrast))
}

#[test]
fn grazing_sun_shadow_has_no_acne_and_keeps_contact() {
    let unbiased = ShadowBias {
        constant: 0.0,
        normal: 0.0,
    };
    for elevation in [4.0, 12.0, 30.0] {
        let Some((open, count, contrast)) = grazing_sun(elevation, Some(unbiased)) else {
            return;
        };
        let (unshadowed, _, _) = grazing_sun(elevation, None).unwrap();
        let (defaults, _, default_contrast) =
            grazing_sun(elevation, Some(ShadowBias::default())).unwrap();
        eprintln!(
            "sun at {elevation}°: open floor {open} unbiased, {defaults} default bias, \
             {unshadowed} unshadowed; contrast {contrast} unbiased, {default_contrast} default"
        );
        assert!(count > 1000, "only {count} open floor pixels");
        // Slope-scaled raster bias alone keeps the open floor lit; without it half the floor
        // shadowed itself at every one of these angles.
        assert!(
            open > unshadowed * 0.98,
            "{elevation}°: acne, {open} of {unshadowed}"
        );
        assert!(
            rel(defaults, unshadowed) < 0.005,
            "{elevation}°: {defaults} of {unshadowed}"
        );
        // The box still shadows the floor right behind it: no peter-panning gap at contact.
        assert!(
            contrast < 0.2,
            "{elevation}°: contact shadow is {contrast} of lit floor"
        );
        assert!(default_contrast < 0.2, "{elevation}°: {default_contrast}");
    }
}

#[test]
fn cascades_are_picked_by_view_distance() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    let mut settings = s.lighting.settings();
    settings.cascades = 4;
    settings.shadow_distance_m = 40.0;
    s.lighting.set_settings(settings);
    s.lighting.set_light(
        1,
        LightDesc::directional(Vec3::new(0.2, -1.0, 0.1), 10_000.0),
    );
    s.lighting.set_debug(LightingDebug::Cascades);
    // Low over the floor, looking towards the horizon: near pixels at the bottom.
    let view = camera(at(0.0, 1.5, 0.0), at(0.0, 0.0, -12.0));
    let frame = s.render(&view, 1);
    let near = split_near(0.1, 40.0);
    let splits = cascade_splits(near, 40.0, 4);
    let colors = [
        [1.0, 0.2, 0.2],
        [0.2, 1.0, 0.2],
        [0.2, 0.4, 1.0],
        [1.0, 1.0, 0.2],
        [0.3, 0.3, 0.3],
    ];
    let mut seen = [0u32; 5];
    for y in (0..SIZE).step_by(2) {
        let x = SIZE / 2;
        let d = frame.depth(x, y);
        if d <= 0.0 || splits.iter().any(|s| rel(d, *s) < 0.03) {
            continue;
        }
        let index = select_cascade(&splits, d).unwrap_or(4);
        let got = frame.hdr(x, y);
        let want = colors[index];
        assert!(
            (0..3).all(|i| (got[i] - want[i]).abs() < 0.05),
            "row {y} at {d} m: got {got:?}, want cascade {index} {want:?}"
        );
        seen[index] += 1;
    }
    assert!(seen.iter().filter(|n| **n > 0).count() >= 3, "{seen:?}");
}

#[test]
fn many_lights_land_in_the_right_froxels() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    let mut rng = euc_math::Rng::stream(11, euc_math::StreamId(3));
    for i in 0..300u64 {
        let p = at(
            (rng.f32() * 40.0 - 20.0) as f64,
            (rng.f32() * 6.0) as f64,
            (rng.f32() * -40.0 + 5.0) as f64,
        );
        let range = 0.5 + rng.f32() * 4.0;
        let light = if i % 3 == 0 {
            LightDesc::spot(p, Vec3::new(0.0, -1.0, 0.2), 500.0, range, 0.3, 0.6)
        } else {
            LightDesc::point(p, 500.0, range)
        };
        s.lighting.set_light(i, light);
    }
    let view = camera(at(0.0, 3.0, 4.0), at(0.0, 0.0, -10.0));
    s.render(&view, 1);
    let config = s.lighting.cluster_config();
    let max = s.lighting.settings().max_per_froxel;
    let packed = s.lighting.packed_lights();
    assert_eq!(packed.len(), 300);
    let (cpu_grid, cpu) = assign_lights(
        &ClusterView::new(&view, WorldPos::ORIGIN),
        &config,
        &packed,
        max,
    );
    let (gpu_grid, gpu) = s
        .lighting
        .read_froxels(s.r.device(), view.id)
        .expect("froxels");
    assert_eq!(cpu_grid, gpu_grid);
    let mut differ = 0;
    let mut assigned = 0;
    for (a, b) in cpu.iter().zip(&gpu) {
        assigned += b.len();
        if a != b {
            differ += 1;
        }
    }
    assert!(assigned > 300, "only {assigned} assignments");
    assert_eq!(differ, 0, "{differ} of {} froxels differ", cpu.len());
}

/// Floor luminance at `shadowed` and `lit` with a local light 4 m above a floating box.
fn local_shadow_contrast(light: LightDesc) -> Option<(f32, f32, u32)> {
    let mut s = Scene::new()?;
    s.floor();
    s.add_box(Vec3::new(0.0, 1.0, 0.0), Vec3::ONE, 0.5, 1.0);
    s.lighting.set_light(7, light.with_shadows(true));
    let view = camera(at(0.0, 6.0, 6.0), WorldPos::ORIGIN);
    let frame = s.render(&view, 1);
    let lum = |p: Vec3| {
        let (x, y) = pixel_of(&view, p);
        let w = world_at(&view, x, y, frame.depth(x, y));
        assert!(w.y.abs() < 0.05, "{p:?} is not the floor: {w:?}");
        luminance(frame.hdr(x, y))
    };
    let shadowed = lum(Vec3::new(0.85, 0.0, 0.0));
    let lit = lum(Vec3::new(1.6, 0.0, 0.0));
    Some((shadowed, lit, s.lighting.stats().local_shadow_layers))
}

#[test]
fn spot_and_point_lights_cast_shadows() {
    let down = Vec3::new(0.0, -1.0, 0.0);
    let spot = LightDesc::spot(at(0.0, 4.0, 0.0), down, 3000.0, 15.0, 0.5, 0.7);
    let Some((shadowed, lit, layers)) = local_shadow_contrast(spot) else {
        return;
    };
    assert_eq!(layers, 1);
    assert!(
        lit > 0.0 && shadowed < lit * 0.2,
        "spot: shadowed {shadowed}, lit {lit}"
    );
    let point = LightDesc::point(at(0.0, 4.0, 0.0), 3000.0, 15.0);
    let Some((shadowed, lit, layers)) = local_shadow_contrast(point) else {
        return;
    };
    assert_eq!(layers, 6);
    assert!(
        lit > 0.0 && shadowed < lit * 0.2,
        "point: shadowed {shadowed}, lit {lit}"
    );
}

#[test]
fn ao_darkens_the_corner_between_wall_and_floor() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    s.add_box(
        Vec3::new(0.0, 0.0, -1.0),
        Vec3::new(8.0, 3.0, 0.4),
        0.5,
        1.0,
    );
    let mut settings = s.lighting.settings();
    settings.ao = AoMethod::Gtao;
    s.lighting.set_settings(settings);
    s.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [1000.0; 3],
        lower_hemisphere_color: [1000.0; 3],
    });
    s.lighting.set_debug(LightingDebug::Ao);
    let view = camera(at(0.0, 2.0, 3.0), at(0.0, 0.0, -0.8));
    let frame = s.render(&view, 2);
    let ao = |p: Vec3| {
        let (x, y) = pixel_of(&view, p);
        frame.hdr(x, y)[0]
    };
    let corner = ao(Vec3::new(0.0, 0.0, -0.7));
    let open = ao(Vec3::new(0.0, 0.0, 1.5));
    assert!(open > 0.85, "open floor AO {open}");
    assert!(corner < open - 0.15, "corner {corner}, open {open}");
}

#[test]
fn material_occlusion_darkens_indirect_light_with_gtao() {
    let Some(mut s) = Scene::new() else { return };
    // Two slabs under a uniform sky, one with half of its material occlusion.
    let mut slab = |x: f32, occlusion: f32| {
        let scene = s.r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [0.5, 0.5, 0.5, 1.0],
            roughness: 1.0,
            occlusion,
            ..MaterialParams::default()
        });
        let mut desc = InstanceDesc::new(s.cube, at(x as f64, -0.5, 0.0));
        desc.scale = Vec3::new(1.8, 1.0, 4.0);
        desc.material = material;
        scene.spawn(desc).expect("instance");
    };
    slab(-1.0, 1.0);
    slab(1.0, 0.5);
    s.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [1000.0; 3],
        lower_hemisphere_color: [1000.0; 3],
    });
    let view = camera(at(0.0, 4.0, 0.01), at(0.0, 0.0, 0.0));
    let open = pixel_of(&view, Vec3::new(-1.0, 0.0, 0.0));
    let occluded = pixel_of(&view, Vec3::new(1.0, 0.0, 0.0));
    let lit = s.render(&view, 2);
    let (a, b) = (
        lit.hdr(open.0, open.1)[0],
        lit.hdr(occluded.0, occluded.1)[0],
    );
    assert!(a > 0.0, "the open slab is lit by the sky: {a}");
    assert!(
        rel(b / a, 0.5) < 0.08,
        "indirect light follows the occlusion: {b} vs {a}"
    );
    // The AO view shows the product of the material's occlusion and GTAO.
    let mut settings = s.lighting.settings();
    settings.ao = AoMethod::Gtao;
    s.lighting.set_settings(settings);
    s.lighting.set_debug(LightingDebug::Ao);
    let ao = s.render(&view, 2);
    let (ao_open, ao_occluded) = (ao.hdr(open.0, open.1)[0], ao.hdr(occluded.0, occluded.1)[0]);
    assert!(ao_open > 0.85, "open slab AO {ao_open}");
    assert!(
        rel(ao_occluded / ao_open, 0.5) < 0.06,
        "material occlusion multiplies GTAO: {ao_occluded} vs {ao_open}"
    );
}

#[test]
fn screen_space_gi_bounces_light_from_a_glowing_wall() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    let wall = s.r.scene_mut().add_material(MaterialParams {
        base_color: [0.0, 0.0, 0.0, 1.0],
        emissive: [400.0, 0.0, 0.0],
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(s.cube, at(0.0, 1.5, -1.0));
    desc.scale = Vec3::new(8.0, 3.0, 0.4);
    desc.material = wall;
    s.r.scene_mut().spawn(desc).expect("wall");
    let view = camera(at(0.0, 2.0, 3.0), at(0.0, 0.5, -0.8));
    let near_wall = Vec3::new(0.0, 0.0, -0.5);
    let (x, y) = pixel_of(&view, near_wall);
    // Without GI the floor only sees the black sky.
    let dark = s.render(&view, 1).hdr(x, y);
    assert!(luminance(dark) < 1e-3, "{dark:?}");
    let mut settings = s.lighting.settings();
    settings.gi_method = GiMethod::Screen;
    s.lighting.set_settings(settings);
    let frame = s.render(&view, 6);
    let bounced = frame.hdr(x, y);
    assert!(bounced[0] > 1.0, "{bounced:?}");
    assert!(bounced[0] > 10.0 * bounced[1].max(1e-3), "{bounced:?}");
    let (fx, fy) = pixel_of(&view, Vec3::new(0.0, 0.0, 2.0));
    let far = frame.hdr(fx, fy);
    assert!(far[0] < bounced[0], "far {far:?} near {bounced:?}");
    let timings = s.lighting.pass_timings(s.r.device());
    eprintln!("lighting pass timings with SSGI (ms): {timings:?}");
}

#[test]
fn baked_probes_hold_the_sky_irradiance() {
    let Some(s) = Scene::new() else { return };
    let Scene {
        mut r, lighting, ..
    } = s;
    let up = [200.0, 300.0, 400.0];
    let down = [50.0, 40.0, 30.0];
    lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: up,
        lower_hemisphere_color: down,
    });
    let mut desc = euc_lighting::ProbeBakeDesc::new(at(-1.0, 1.0, 0.0), 2.0, [2, 1, 1]);
    desc.face_size = 16;
    desc.bounces = 1;
    let volume = euc_lighting::bake_probes(&mut r, &lighting, &desc).expect("bake");
    assert!(volume.valid.iter().all(|v| *v));
    let pi = std::f32::consts::PI;
    let side = [0, 1, 2].map(|i| pi * (up[i] + down[i]) * 0.5);
    for probe in &volume.probes {
        for (n, want) in [
            (Vec3::Y, up.map(|c| c * pi)),
            (Vec3::new(0.0, -1.0, 0.0), down.map(|c| c * pi)),
            (Vec3::X, side),
        ] {
            let got = probe.irradiance(n);
            for i in 0..3 {
                assert!(rel(got[i], want[i]) < 0.05, "{n:?}: {got:?} vs {want:?}");
            }
        }
    }
    let back = euc_lighting::ProbeVolume::from_bytes(&volume.to_bytes()).expect("round trip");
    assert_eq!(back.dims, volume.dims);
    for (a, b) in back.probes.iter().zip(&volume.probes) {
        let (ea, eb) = (a.irradiance(Vec3::Y), b.irradiance(Vec3::Y));
        assert!((0..3).all(|i| rel(ea[i], eb[i]) < 0.01));
    }
    // The bake put the settings back.
    assert_eq!(lighting.settings().ao, AoMethod::Off);
}

fn lamps(lighting: &LightingHandle) -> usize {
    lighting
        .packed_lights()
        .iter()
        .filter(|l| !l.is_empty())
        .count()
}

#[test]
fn prepare_runs_without_world() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    let view = camera(at(0.0, 3.0, 4.0), at(0.0, 0.0, 0.0));
    let floor = pixel_of(&view, Vec3::ZERO);
    let sky = SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [2.0, 3.0, 4.0],
        lower_hemisphere_color: [1.0, 1.0, 1.0],
    };
    {
        let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
        let lamp = world.spawn();
        world
            .insert(lamp, euc_lighting::PointLight::default())
            .unwrap();
        world
            .insert(lamp, euc_physics::WorldTransform::at(at(0.0, 1.0, 0.0)))
            .unwrap();
        let sky_entity = world.spawn();
        world.insert(sky_entity, sky).unwrap();
        s.r.extract(&world);
        // Everything the frame needs is owned by the renderer now.
    }
    let lit = s.render(&view, 1).hdr(floor.0, floor.1);
    assert_eq!(lamps(&s.lighting), 1);
    assert_eq!(s.lighting.sky_radiance(), Some(sky.radiance()));
    assert!(lit[1] > 0.0, "the extracted lamp lights the floor: {lit:?}");

    // A frame without an extract renders what the last one copied.
    let again = s.render(&view, 1).hdr(floor.0, floor.1);
    assert_eq!(lamps(&s.lighting), 1);
    assert!(rel(again[1], lit[1]) < 1e-3, "{again:?} vs {lit:?}");

    // An empty world's extract takes the lamp and the sky away.
    s.r.extract(&euc_ecs::World::new(euc_ecs::WorldDesc::default()));
    let dark = s.render(&view, 1).hdr(floor.0, floor.1);
    assert_eq!(lamps(&s.lighting), 0);
    assert_eq!(s.lighting.sky_radiance(), None);
    assert!(dark[1] < lit[1] * 0.5, "{dark:?} vs {lit:?}");
}

/// An sRGB8 G-buffer texel (as `to_f32` reads it, still encoded) to linear.
fn decode_srgb(s: f32) -> f32 {
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Test 6's three area lights: a one-sided quad, a two-sided disc and a triangle, each of range
/// 25 so the window is exercised.
fn three_area_lights() -> [LightDesc; 3] {
    [
        LightDesc::rect(
            at(-1.0, 1.2, 0.0),
            Vec3::new(0.3, -1.0, 0.0),
            Vec3::Z,
            1.5,
            0.8,
            800.0,
            25.0,
        ),
        LightDesc::disc(at(1.0, 0.6, 0.5), Vec3::X, 0.4, 1500.0, 25.0).with_two_sided(true),
        LightDesc::triangle(
            at(0.0, 1.0, -1.5),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.5, 0.6),
            600.0,
            25.0,
        ),
    ]
}

/// The CPU twin of the area-light shading: LIT_HDR on floor pixels against `predict` summed over
/// the packed lights, within `tolerance` where the prediction is above 1% of the largest.
fn area_shading_matches(
    settings: LightingSettings,
    tolerance: f32,
    predict: fn(&GpuLight, Vec3, Vec3, Vec3, &SurfaceParams) -> [f32; 3],
) {
    let Some(mut s) = Scene::new() else { return };
    s.lighting.set_settings(settings);
    s.lighting
        .request_capture(&[GBUFFER_ALBEDO, GBUFFER_NORMAL]);
    let scene = s.r.scene_mut();
    let material = scene.add_material(MaterialParams {
        base_color: [0.5, 0.5, 0.5, 1.0],
        roughness: 0.4,
        metallic: 0.3,
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(s.cube, at(0.0, -0.5, 0.0));
    desc.scale = Vec3::new(60.0, 1.0, 60.0);
    desc.material = material;
    scene.spawn(desc).expect("floor");
    for (i, light) in three_area_lights().into_iter().enumerate() {
        s.lighting.set_light(i as u64, light);
    }
    let view = camera(at(0.0, 3.0, 3.5), at(0.0, 0.0, -0.3));
    let frame = s.render(&view, 1);
    let normals = s
        .lighting
        .read_capture(s.r.device(), view.id, GBUFFER_NORMAL)
        .expect("G-buffer normal")
        .to_f32()
        .expect("float texels");
    let albedo = s
        .lighting
        .read_capture(s.r.device(), view.id, GBUFFER_ALBEDO)
        .expect("G-buffer albedo")
        .to_f32()
        .expect("float texels");
    let packed: Vec<GpuLight> = s
        .lighting
        .packed_lights()
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(packed.len(), 3);
    // LGT-18: the two-sided disc's plane (x = 1) crosses the floor; no floor pixel near it, or
    // anywhere, may hold a non-finite value.
    for y in 0..SIZE {
        for x in 0..SIZE {
            if frame.depth(x, y) > 0.0 {
                let hdr = frame.hdr(x, y);
                assert!(
                    hdr.iter().all(|c| c.is_finite()),
                    "pixel {x},{y} is not finite: {hdr:?}"
                );
            }
        }
    }
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    let mut cases = Vec::new();
    for y in (4..SIZE).step_by(6) {
        for x in (4..SIZE).step_by(6) {
            let d = frame.depth(x, y);
            if d <= 0.0 {
                continue;
            }
            let p = world_at(&view, x, y, d);
            assert!(p.y.abs() < 0.05, "pixel {x},{y} is not on the floor: {p:?}");
            let g = normals[(y * SIZE + x) as usize];
            // The albedo as stored: lavapipe encodes 0.5 one sRGB8 code below `stored(0.5)`,
            // 1.3% darker, which the point-light test's 4% absorbs.
            let a = decode_srgb(albedo[(y * SIZE + x) as usize][0]);
            let surface = SurfaceParams {
                base_color: [a; 3],
                roughness: g[2],
                metallic: g[3],
            };
            let v = (eye - p).normalize_or_zero();
            let mut want = [0.0f32; 3];
            for light in &packed {
                let c = predict(light, p, Vec3::Y, v, &surface);
                for k in 0..3 {
                    want[k] += c[k];
                }
            }
            cases.push((x, y, luminance(frame.hdr(x, y)), luminance(want)));
        }
    }
    let max = cases.iter().map(|c| c.3).fold(0.0, f32::max);
    let mut checked = 0;
    for (x, y, got, want) in cases {
        if want > 0.01 * max {
            assert!(
                rel(got, want) < tolerance,
                "pixel {x},{y}: got {got}, the CPU twin predicts {want}"
            );
            checked += 1;
        }
    }
    assert!(checked > 30, "only {checked} lit floor pixels");
}

#[test]
fn area_lights_shade_as_the_cpu_twin_predicts() {
    let base = || {
        let mut settings = LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            ..LightingSettings::default()
        };
        assert!(settings.apply(REFLECTION_METHOD, &SettingValue::Text("probes".into())));
        settings
    };
    // The f16 tables and their filtering.
    area_shading_matches(base(), 0.02, ltc::area_radiance);
    let mut point = base();
    assert!(point.apply(AREA_SHADING, &SettingValue::Text("point".into())));
    area_shading_matches(point, 0.01, ltc::area_radiance_point);
}

#[test]
fn area_lights_land_in_the_right_froxels() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    let mut rng = euc_math::Rng::stream(12, euc_math::StreamId(3));
    for i in 0..300u64 {
        let p = at(
            (rng.f32() * 40.0 - 20.0) as f64,
            (rng.f32() * 6.0) as f64,
            (rng.f32() * -40.0 + 5.0) as f64,
        );
        let range = 0.5 + rng.f32() * 4.0;
        let normal = Vec3::new(rng.f32() - 0.5, rng.f32() - 0.5, rng.f32() - 0.5);
        let (w, h) = (0.2 + rng.f32() * 2.0, 0.2 + rng.f32() * 2.0);
        let light = match i % 6 {
            0 => LightDesc::spot(p, Vec3::new(0.0, -1.0, 0.2), 500.0, range, 0.3, 0.6),
            1 => LightDesc::point(p, 500.0, range),
            2 => LightDesc::rect(p, normal, Vec3::Y, w, h, 200.0, range),
            3 => LightDesc::rect(p, normal, Vec3::Y, w, h, 200.0, range).with_two_sided(true),
            4 => LightDesc::disc(p, normal, w * 0.5, 200.0, range),
            _ => LightDesc::triangle(
                p,
                Vec3::new(w, 0.0, 0.0),
                Vec3::new(0.0, h, 0.3),
                200.0,
                range,
            ),
        };
        s.lighting.set_light(i, light);
    }
    let view = camera(at(0.0, 3.0, 4.0), at(0.0, 0.0, -10.0));
    s.render(&view, 1);
    let config = s.lighting.cluster_config();
    let max = s.lighting.settings().max_per_froxel;
    let packed = s.lighting.packed_lights();
    assert_eq!(packed.len(), 300);
    let (cpu_grid, cpu) = assign_lights(
        &ClusterView::new(&view, WorldPos::ORIGIN),
        &config,
        &packed,
        max,
    );
    let (gpu_grid, gpu) = s
        .lighting
        .read_froxels(s.r.device(), view.id)
        .expect("froxels");
    assert_eq!(cpu_grid, gpu_grid);
    let mut differ = 0;
    let mut assigned = 0;
    for (a, b) in cpu.iter().zip(&gpu) {
        assigned += b.len();
        if a != b {
            differ += 1;
        }
    }
    assert!(assigned > 300, "only {assigned} assignments");
    assert_eq!(differ, 0, "{differ} of {} froxels differ", cpu.len());
}

/// The radiance a probe 1 m in front of a glowing sign sees towards it; the sign registered as
/// an emissive-mesh light or not.
fn probe_towards_sign(registered: bool) -> Option<f32> {
    let s = Scene::new()?;
    let Scene {
        mut r,
        lighting,
        cube,
    } = s;
    let scene = r.scene_mut();
    let grey = scene.add_material(MaterialParams {
        base_color: [0.5, 0.5, 0.5, 1.0],
        roughness: 1.0,
        ..MaterialParams::default()
    });
    let glow = scene.add_material(MaterialParams {
        base_color: [0.0, 0.0, 0.0, 1.0],
        emissive: [30.0, 9.0, 3.0],
        roughness: 1.0,
        ..MaterialParams::default()
    });
    let mut floor = InstanceDesc::new(cube, at(0.0, -0.5, 0.0));
    floor.scale = Vec3::new(12.0, 1.0, 12.0);
    floor.material = grey;
    scene.spawn(floor).expect("floor");
    let mut sign = InstanceDesc::new(cube, at(0.0, 1.4, -2.5));
    sign.scale = Vec3::new(1.2, 0.6, 0.06);
    sign.material = glow;
    let sign = scene.spawn(sign).expect("sign");
    if registered {
        let emitter = lighting
            .add_emitter(&EmitterMesh::from_mesh(&MeshData::cube(0.5)))
            .expect("emitter");
        lighting.set_emissive_mesh(1, EmissiveMeshLight::new(emitter, sign, 200.0));
    }
    let mut desc = euc_lighting::ProbeBakeDesc::new(at(0.0, 1.4, -1.5), 1.0, [1, 1, 1]);
    desc.face_size = 16;
    desc.bounces = 1;
    let volume = euc_lighting::bake_probes(&mut r, &lighting, &desc).expect("bake");
    Some(luminance(
        volume.probes[0].radiance(Vec3::new(0.0, 0.0, -1.0)),
    ))
}

#[test]
fn probe_bakes_leave_out_emissive_mesh_lights() {
    let Some(unregistered) = probe_towards_sign(false) else {
        return;
    };
    let registered = probe_towards_sign(true).unwrap();
    eprintln!("probe towards the sign: {registered} registered, {unregistered} not");
    assert!(unregistered > 0.0);
    assert!(
        registered <= 0.1 * unregistered,
        "the bake counts the registered sign's emission: {registered} against {unregistered}"
    );
}

#[test]
fn forward_light_follows_the_lighting_sun_and_sky() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    // The brighter light casts no shadow, so the shadowed one comes first anyway.
    let mut bright =
        LightDesc::directional(Vec3::new(0.3, -1.0, 0.2), 30_000.0).with_color([1.0, 0.9, 0.8]);
    bright.casts_shadows = false;
    let sun = LightDesc::directional(Vec3::new(-0.5, -1.0, 0.0), 10_000.0);
    s.lighting.set_light(1, bright);
    s.lighting.set_light(2, sun);
    let sky = SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [300.0, 320.0, 400.0],
        lower_hemisphere_color: [100.0, 90.0, 80.0],
    };
    s.lighting.set_sky(sky);
    let view = camera(at(0.0, 3.0, 4.0), WorldPos::ORIGIN);
    s.render(&view, 1);
    let light = s.r.scene().forward_light().clone();
    let expect = |d: &LightDesc| ForwardDirectional {
        direction: d.direction,
        color: d.color.map(|c| c * d.intensity),
    };
    assert_eq!(light.directional, vec![expect(&sun), expect(&bright)]);
    assert_eq!((light.sky_up, light.sky_down), sky.radiance());

    // Without the lighting feature, the deferred fallback's light.
    let device = s.r.device().clone();
    let mut plain = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    plain
        .render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .expect("frame");
    assert_eq!(
        plain.scene().forward_light(),
        &DirectionalLight::default().forward_light()
    );
}

#[test]
fn translucent_casters_leave_shadow_maps_unchanged() {
    let Some(mut s) = Scene::new() else { return };
    s.floor();
    s.lighting.set_light(
        1,
        LightDesc::directional(Vec3::new(0.0, -1.0, -1.0), 20_000.0),
    );
    // Above the camera's frustum; with a 45° sun its shadow falls on the floor in view.
    let view = camera(at(0.0, 1.5, 4.0), at(0.0, 0.0, -1.0));
    let pane = |s: &mut Scene, translucent: bool| {
        let scene = s.r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [0.5, 0.5, 0.5, 0.4],
            ..MaterialParams::default()
        });
        if translucent {
            scene
                .set_material_flags(material, MATERIAL_FLAG_TRANSLUCENT)
                .unwrap();
        }
        let mut desc = InstanceDesc::new(s.cube, at(0.0, 4.0, 1.5));
        desc.scale = Vec3::new(3.0, 0.05, 3.0);
        desc.material = material;
        desc.flags = FLAG_CAST_SHADOW | FLAG_HIDDEN;
        scene.spawn(desc).unwrap()
    };
    let glass = pane(&mut s, true);
    let opaque = pane(&mut s, false);
    let shot = |s: &mut Scene, shown: Option<InstanceId>| {
        for id in [glass, opaque] {
            let flags = if Some(id) == shown {
                FLAG_CAST_SHADOW
            } else {
                FLAG_CAST_SHADOW | FLAG_HIDDEN
            };
            s.r.scene_mut().set_flags(id, flags).unwrap();
        }
        s.render(&view, 2).hdr
    };
    let hidden = shot(&mut s, None);
    let with_glass = shot(&mut s, Some(glass));
    let with_opaque = shot(&mut s, Some(opaque));
    let bits = |f: &[[f32; 4]]| -> Vec<u32> { f.iter().flatten().map(|c| c.to_bits()).collect() };
    assert!(
        bits(&hidden) == bits(&with_glass),
        "the glass casts no shadow"
    );
    // Control: the same pane, opaque, shadows the floor.
    let darker = hidden
        .iter()
        .zip(&with_opaque)
        .filter(|(a, b)| luminance([b[0], b[1], b[2]]) < 0.95 * luminance([a[0], a[1], a[2]]))
        .count();
    assert!(darker >= 50, "the opaque pane shadows {darker} pixels");
}

/// A sky of radiance `a + b·d` as L2 SH (bands 0 and 1 hold it exactly).
fn linear_sky_sh(a: f32, b: Vec3) -> ShL2 {
    let mut sh = ShL2::default();
    // ∫ a·Y0 = a·4π·Y0; ∫ b_i·d_i·Y1 = b_i·0.488603·4π/3.
    let c0 = a * 4.0 * std::f32::consts::PI * 0.282_095;
    let c1 = 0.488_603 * 4.0 * std::f32::consts::PI / 3.0;
    sh.coeffs[0] = [c0; 3];
    sh.coeffs[1] = [b.y * c1; 3];
    sh.coeffs[2] = [b.z * c1; 3];
    sh.coeffs[3] = [b.x * c1; 3];
    sh
}

/// With the sky as SH, a surface facing the bright side is lit more than one facing away,
/// where the two hemispheres light them alike; unset, the resolve is what it was.
#[test]
fn the_sky_sh_lights_surfaces_by_direction() {
    let Some(mut s) = Scene::new() else { return };
    let mut settings = s.lighting.settings();
    settings.reflections = ReflectionMethod::Probes;
    s.lighting.set_settings(settings);
    s.add_box(
        Vec3::new(0.0, -0.5, 0.0),
        Vec3::new(2.0, 1.0, 2.0),
        0.8,
        1.0,
    );
    s.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [100.0; 3],
        lower_hemisphere_color: [100.0; 3],
    });
    let view = camera(at(0.0, 3.0, 4.0), at(0.0, 0.0, 0.0));
    let top = Vec3::new(0.0, 0.5, 0.0);
    let front = Vec3::new(0.0, 0.0, 1.0);
    let lum = |frame: &Frame, p: Vec3| {
        let (x, y) = pixel_of(&view, p);
        luminance(frame.hdr(x, y))
    };
    let flat = s.render(&view, 1);
    let (flat_top, flat_front) = (lum(&flat, top), lum(&flat, front));
    assert!(
        flat_top > 0.0 && rel(flat_front, flat_top) < 0.05,
        "{flat_top} {flat_front}"
    );

    // Radiance 100 + 60·z: irradiance π·100 on the top, π·100 + 2π/3·60 on the front.
    s.lighting
        .set_sky_sh(Some(linear_sky_sh(100.0, Vec3::new(0.0, 0.0, 60.0))));
    let sh = s.render(&view, 1);
    let ratio = lum(&sh, front) / lum(&sh, top);
    assert!(rel(ratio, 1.4) < 0.05, "front over top {ratio}");
    assert!(
        rel(lum(&sh, top), flat_top) < 0.05,
        "{} {flat_top}",
        lum(&sh, top)
    );

    // Unset again: bit for bit the hemispheres' image.
    s.lighting.set_sky_sh(None);
    assert_eq!(s.lighting.sky_sh(), None);
    let again = s.render(&view, 1);
    assert_eq!(again.hdr, flat.hdr);
}

/// LGT-56: a two-colour sky in a metal wall seen straight on, so the reflected direction crosses
/// the horizon half way down it. A mirror shows the hard horizon; a rough wall blends the halves
/// as `sky_share` has it, with no step at the horizon.
#[test]
fn rough_surfaces_blend_the_sky_halves() {
    let Some(mut s) = Scene::new() else { return };
    let mut settings = s.lighting.settings();
    settings.reflections = ReflectionMethod::Probes;
    s.lighting.set_settings(settings);
    let view = camera(at(0.0, 0.0, 2.0), at(0.0, 0.0, 0.0));
    let mut walls = Vec::new();
    for (i, roughness) in [0.05f32, 0.5, 1.0].into_iter().enumerate() {
        let scene = s.r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [1.0; 4],
            roughness,
            metallic: 1.0,
            ..MaterialParams::default()
        });
        let mut desc = InstanceDesc::new(s.cube, at(20.0 * i as f64, 0.0, -0.5));
        desc.scale = Vec3::new(10.0, 10.0, 1.0);
        desc.material = material;
        scene.spawn(desc).expect("instance");
        let mut view = view.clone();
        view.position = at(20.0 * i as f64, 0.0, 2.0);
        walls.push((roughness, view));
    }
    let column = |s: &mut Scene, view: &View, (up, down): (f32, f32)| -> Vec<f32> {
        s.lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: [up; 3],
            lower_hemisphere_color: [down; 3],
        });
        let frame = s.render(view, 1);
        (0..SIZE)
            .map(|y| luminance(frame.hdr(SIZE / 2, y)))
            .collect()
    };
    for (roughness, view) in walls {
        // Over the same wall under an even sky, so its reflectance divides out.
        let even = column(&mut s, &view, (100.0, 100.0));
        let split = column(&mut s, &view, (100.0, 0.0));
        let share: Vec<f32> = split.iter().zip(&even).map(|(a, b)| a / b).collect();
        for (y, got) in share.iter().enumerate() {
            // The wall faces the eye, so the reflected ray keeps its slope up or down.
            let up = (0.5 - (y as f32 + 0.5) / SIZE as f32) * 2.0 * (0.5f32).tan();
            let across = (0.5 / SIZE as f32) * 2.0 * (0.5f32).tan();
            let height = up / (1.0 + up * up + across * across).sqrt();
            let want = euc_renderer::captures::sky_share(height, roughness);
            assert!(
                (got - want).abs() < 0.02,
                "{roughness} row {y}: {got} {want}"
            );
        }
        let step = share.windows(2).map(|w| w[0] - w[1]).fold(0.0f32, f32::max);
        eprintln!("roughness {roughness}: largest step between rows {step}");
        if roughness < 0.1 {
            assert!(step > 0.5, "a mirror keeps the horizon: {step}");
        } else {
            assert!(step < 0.05, "{roughness}: {step}");
        }
    }
}

/// The cube's texel convention (Vulkan and D3D, as wgpu samples): the direction through
/// `(u, v)` of `face` (+X, −X, +Y, −Y, +Z, −Z).
fn cube_direction(face: u32, u: f32, v: f32) -> Vec3 {
    let (s, t) = (2.0 * u - 1.0, 2.0 * v - 1.0);
    let d = match face {
        0 => Vec3::new(1.0, -t, -s),
        1 => Vec3::new(-1.0, -t, s),
        2 => Vec3::new(s, 1.0, t),
        3 => Vec3::new(s, -1.0, -t),
        4 => Vec3::new(s, -t, 1.0),
        _ => Vec3::new(-s, -t, -1.0),
    };
    d.normalize_or_zero()
}

/// A mirror floor reflects the sky cubemap in the reflected direction: a cube whose colour
/// encodes the direction (the same at every mip) shows on the floor as that direction.
#[test]
fn the_sky_cubemap_is_the_specular_sky() {
    let Some(mut s) = Scene::new() else { return };
    let mut settings = s.lighting.settings();
    settings.reflections = ReflectionMethod::Probes;
    s.lighting.set_settings(settings);
    let scene = s.r.scene_mut();
    let mirror = scene.add_material(MaterialParams {
        base_color: [1.0; 4],
        roughness: 0.0,
        metallic: 1.0,
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(s.cube, at(0.0, -0.5, 0.0));
    desc.scale = Vec3::new(60.0, 1.0, 60.0);
    desc.material = mirror;
    scene.spawn(desc).expect("floor");
    s.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [50.0; 3],
        lower_hemisphere_color: [50.0; 3],
    });

    let size = 16u32;
    let mips = 5u32;
    let device = s.r.device().clone();
    let mut desc = TextureDesc::d2(
        "test.sky_cube",
        size,
        size,
        Format::Rgba16Float,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    )
    .with_mips(mips as u16);
    desc.dimension = TextureDimension::Cube;
    desc.array_layers = 6;
    let texture = device.create_texture(&desc).expect("cube");
    let radiance = |d: Vec3| {
        [
            100.0 * (1.5 + d.x),
            100.0 * (1.5 + d.y),
            100.0 * (1.5 + d.z),
        ]
    };
    for face in 0..6 {
        for mip in 0..mips {
            let n = size >> mip;
            let mut bytes = Vec::new();
            for y in 0..n {
                for x in 0..n {
                    let d = cube_direction(
                        face,
                        (x as f32 + 0.5) / n as f32,
                        (y as f32 + 0.5) / n as f32,
                    );
                    for c in radiance(d).into_iter().chain([1.0]) {
                        bytes.extend(f32_to_f16(c).to_le_bytes());
                    }
                }
            }
            let region = TextureRegion {
                mip,
                origin: [0, 0, face],
                extent: [n, n, 1],
                aspect: TextureAspect::All,
            };
            device
                .write_texture(texture, &region, &bytes, None)
                .expect("upload");
        }
    }
    let view = camera(at(0.0, 3.0, 4.0), at(0.0, 0.0, -2.0));
    let flat = s.render(&view, 1);
    s.lighting
        .set_sky_cubemap(Some(SkyCubemap { texture, mips }));
    let frame = s.render(&view, 1);
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    let mut checked = 0;
    for y in (0..SIZE).step_by(4) {
        for x in (0..SIZE).step_by(4) {
            let d = frame.depth(x, y);
            let p = world_at(&view, x, y, d);
            if p.y.abs() > 0.02 || d <= 0.0 {
                continue;
            }
            // The floor's colour is the reflected direction's, scaled by the split-sum's
            // directional albedo (the same in every channel for a white metal).
            let v = (eye - p).normalize_or_zero();
            let r = Vec3::new(-v.x, v.y, -v.z);
            let want = radiance(r);
            let got = frame.hdr(x, y);
            for c in 1..3 {
                let (g, w) = (got[c] / got[0], want[c] / want[0]);
                assert!(
                    rel(g, w) < 0.03,
                    "pixel {x},{y} reflecting {r:?}: {got:?} against {want:?}"
                );
            }
            // Under the grey hemispheres the floor was grey.
            let f = flat.hdr(x, y);
            assert!(rel(f[2], f[0]) < 1e-3, "{f:?}");
            checked += 1;
        }
    }
    assert!(checked > 30, "only {checked} floor pixels");
    s.lighting.set_sky_cubemap(None);
    assert_eq!(s.render(&view, 1).hdr, flat.hdr);
}
